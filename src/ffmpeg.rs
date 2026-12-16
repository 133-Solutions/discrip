//! Driving FFmpeg: looking at samples, building the encode, reading progress.
use crate::dvd::{Audio, AudioFormat};
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crop { pub w: u32, pub h: u32, pub x: u32, pub y: u32 }

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameCount { pub frames: u32, pub repeated: u32 }

impl FrameCount {
    /// Film (24 fps) on an NTSC disc repeats a field on every other frame.
    fn film(&self) -> bool {
        self.frames >= 24 && (40..=60).contains(&(self.repeated * 100 / self.frames))
    }
}

/// Runs a command with `input` on stdin; returns (stdout, stderr).
fn pipe(cmd: &mut Command, input: &[u8]) -> Result<(String, String), String> {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("can't run {:?}: {e}", cmd.get_program()))?;
    let mut stdin = child.stdin.take().unwrap();
    let out = std::thread::scope(|s| {
        // It may stop reading early, once it has enough frames; that's fine.
        s.spawn(move || { let _ = stdin.write_all(input); });
        child.wait_with_output()
    }).map_err(|e| e.to_string())?;
    Ok((String::from_utf8_lossy(&out.stdout).into(), String::from_utf8_lossy(&out.stderr).into()))
}

const PROBE: [&str; 6] = ["-analyzeduration", "30M", "-probesize", "50M", "-f", "mpeg"];

pub fn sample_crop(sample: &[u8]) -> Option<Crop> {
    let (_, err) = pipe(Command::new("ffmpeg").args(["-hide_banner", "-nostats"]).args(PROBE)
        .args(["-i", "pipe:0", "-map", "0:v:0", "-frames:v", "200",
            "-vf", "cropdetect=limit=24:round=2:reset=0", "-f", "null", "-"]), sample).ok()?;
    parse_cropdetect(&err)
}

pub fn sample_frames(sample: &[u8]) -> FrameCount {
    pipe(Command::new("ffprobe").args(["-v", "error"]).args(PROBE)
        .args(["-select_streams", "v:0", "-show_entries", "frame=repeat_pict",
            "-of", "default=nw=1", "-i", "pipe:0"]), sample)
        .map(|(out, _)| parse_frames(&out)).unwrap_or_default()
}

/// cropdetect refines as it goes; its last word covers all it saw.
pub fn parse_cropdetect(log: &str) -> Option<Crop> {
    let last = log.lines().rev().find_map(|l| l.split("crop=").nth(1))?;
    let n: Vec<u32> = last.split_whitespace().next()?.split(':').map(|v| v.parse().ok()).collect::<Option<_>>()?;
    match n[..] {
        [w, h, x, y] if w > 0 && h > 0 => Some(Crop { w, h, x, y }),
        _ => None,
    }
}

pub fn parse_frames(out: &str) -> FrameCount {
    let mut c = FrameCount::default();
    for v in out.lines().filter_map(|l| l.trim().strip_prefix("repeat_pict=")) {
        c.frames += 1;
        c.repeated += (v != "0") as u32;
    }
    c
}

/// The smallest crop that cuts nothing in any sample. None = leave the picture
/// whole, also when the result is implausible (all the samples were dark).
pub fn combine_crops(crops: &[Crop], width: u32, height: u32) -> Option<Crop> {
    let x = crops.iter().map(|c| c.x).min()?;
    let y = crops.iter().map(|c| c.y).min()?;
    let r = crops.iter().map(|c| c.x + c.w).max()?.min(width);
    let b = crops.iter().map(|c| c.y + c.h).max()?.min(height);
    let c = Crop { w: r.checked_sub(x)? & !1, h: b.checked_sub(y)? & !1, x, y };
    let whole = c.w == width && c.h == height;
    (!whole && c.w >= width / 2 && c.h >= height / 2).then_some(c)
}

pub fn is_film(samples: &[FrameCount]) -> bool {
    let seen: Vec<_> = samples.iter().filter(|s| s.frames >= 24).collect();
    !seen.is_empty() && seen.iter().filter(|s| s.film()).count() * 10 >= seen.len() * 8
}

pub struct Encode<'a> {
    pub crop: Option<Crop>,
    pub film: bool,
    pub pal: bool,
    pub audio: Option<&'a Audio>,
    pub surround: bool,
    pub crf: u32,
    pub preset: &'a str,
    pub output: &'a str,
}

/// Matches HandBrake's "HQ 480p30 Surround": x264 high@3.1, AAC stereo plus the
/// original surround track.
pub fn encode_args(e: &Encode) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-nostats", "-y", "-copyts"].map(String::from).to_vec();
    let mut add = |s: &[&str]| a.extend(s.iter().map(|s| s.to_string()));
    add(&PROBE);
    add(&["-i", "pipe:0", "-map", "0:v:0"]);
    let mut vf: Vec<String> = Vec::new();
    if e.film {
        vf.push("fps=24000/1001".into());
    } else {
        // idet marks which frames are really interlaced; bwdif touches only those.
        vf.push("idet".into());
        vf.push("bwdif=mode=send_frame:deint=interlaced".into());
    }
    if let Some(c) = e.crop {
        vf.push(format!("crop={}:{}:{}:{}", c.w, c.h, c.x, c.y));
    }
    add(&["-vf", &vf.join(","), "-fps_mode", "vfr"]);
    add(&["-c:v", "libx264", "-preset", e.preset, "-crf", &e.crf.to_string(), "-profile:v", "high", "-level", "3.1", "-pix_fmt", "yuv420p"]);
    let colour = if e.pal { "bt470bg" } else { "smpte170m" };
    add(&["-color_primaries", colour, "-color_trc", "smpte170m", "-colorspace", colour, "-color_range", "tv"]);
    if let Some(t) = e.audio {
        add(&["-map", "0:a:0", "-c:a:0", "aac", "-b:a:0", "160k", "-ac:a:0", "2", "-filter:a:0", "aresample=async=1000"]);
        if e.surround && t.channels > 2 {
            let codec = if t.format == AudioFormat::Lpcm { "ac3" } else { "copy" };
            add(&["-map", "0:a:0", "-c:a:1", codec]);
        }
    }
    add(&["-max_muxing_queue_size", "4096", "-progress", "pipe:1", "-f", "matroska", e.output]);
    a
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Progress { pub out_us: i64, pub fps: f64, pub done: bool }

/// Collects FFmpeg's `-progress` key=value lines; one report per block.
#[derive(Default)]
pub struct ProgressParser { cur: Progress }

impl ProgressParser {
    pub fn line(&mut self, l: &str) -> Option<Progress> {
        let (k, v) = l.trim().split_once('=')?;
        match k {
            "out_time_us" => self.cur.out_us = v.trim().parse().unwrap_or(self.cur.out_us), // "N/A" at first
            "fps" => self.cur.fps = v.trim().parse().unwrap_or(0.0),
            "progress" => {
                self.cur.done = v == "end";
                return Some(self.cur);
            }
            _ => {}
        }
        None
    }
}

/// (percent, seconds left) given the position, the length and the time spent.
pub fn estimate(pos_s: f64, total_s: f64, spent_s: f64) -> (f64, Option<u64>) {
    if total_s <= 0.0 {
        return (0.0, None);
    }
    let part = (pos_s / total_s).clamp(0.0, 1.0);
    let left = (part > 0.0).then(|| (spent_s * (1.0 - part) / part) as u64);
    (part * 100.0, left)
}

pub fn hms(s: u64) -> String { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_blocks() {
        let mut p = ProgressParser::default();
        let mut got = vec![];
        for l in "frame=0\nfps=0.00\nout_time_us=N/A\nprogress=continue\nframe=1439\nfps=59.94\nout_time_us=60000000\nspeed=2.5x\nprogress=continue\nout_time_us=61000000\nprogress=end\n".lines() {
            got.extend(p.line(l));
        }
        assert_eq!(got, [
            Progress { out_us: 0, fps: 0.0, done: false },
            Progress { out_us: 60_000_000, fps: 59.94, done: false },
            Progress { out_us: 61_000_000, fps: 59.94, done: true },
        ]);
        assert_eq!(p.line("rubbish"), None);
    }

    #[test]
    fn eta() {
        assert_eq!(estimate(25.0, 100.0, 60.0), (25.0, Some(180)));
        assert_eq!(estimate(0.0, 100.0, 5.0), (0.0, None));
        assert_eq!(estimate(-1.0, 100.0, 5.0), (0.0, None));
        assert_eq!(estimate(120.0, 100.0, 5.0), (100.0, Some(0)));
        assert_eq!(estimate(1.0, 0.0, 5.0), (0.0, None));
        assert_eq!(hms(3725), "1:02:05");
    }

    #[test]
    fn crops() {
        let log = "[x] x1:0 crop=720:360:0:60\n[x] crop=720:362:0:58\n[x] done\n";
        let c = parse_cropdetect(log).unwrap();
        assert_eq!(c, Crop { w: 720, h: 362, x: 0, y: 58 });
        assert_eq!(parse_cropdetect("crop=-704:-464:714:476"), None);
        assert_eq!(parse_cropdetect(""), None);
        let dark = Crop { w: 100, h: 50, x: 300, y: 200 };
        let tall = Crop { w: 716, h: 468, x: 2, y: 6 };
        assert_eq!(combine_crops(&[c, dark, tall], 720, 480), Some(Crop { w: 720, h: 468, x: 0, y: 6 }));
        assert_eq!(combine_crops(&[dark], 720, 480), None);
        assert_eq!(combine_crops(&[Crop { w: 720, h: 480, x: 0, y: 0 }], 720, 480), None);
        assert_eq!(combine_crops(&[], 720, 480), None);
    }

    #[test]
    fn film_detection() {
        let film = parse_frames(&"repeat_pict=1\nrepeat_pict=0\n".repeat(50));
        let video = parse_frames(&"repeat_pict=0\n".repeat(100));
        assert_eq!(film, FrameCount { frames: 100, repeated: 50 });
        assert!(is_film(&[film; 5]));
        assert!(!is_film(&[video; 5]));
        assert!(!is_film(&[film, film, video]));
        assert!(!is_film(&[]));
    }

    #[test]
    fn surround_is_kept_beside_stereo() {
        let a = Audio { id: 0x80, format: AudioFormat::Ac3, channels: 6, lang: "en".into(), ext: 1 };
        let with = |audio: Option<Audio>, surround| encode_args(&Encode { crop: None, film: true, pal: false, audio: audio.as_ref(), surround, crf: 18, preset: "slow", output: "o" }).join(" ");
        let mk = |audio| with(audio, true);
        assert!(!with(Some(a.clone()), false).contains("a:1"));
        assert!(mk(Some(a.clone())).contains("-c:a:1 copy"));
        assert!(!mk(Some(Audio { channels: 2, ..a.clone() })).contains("a:1"));
        assert!(mk(Some(Audio { format: AudioFormat::Lpcm, ..a })).contains("-c:a:1 ac3"));
        assert!(!mk(None).contains("0:a"));
    }
}
