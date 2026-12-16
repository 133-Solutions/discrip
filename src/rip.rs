//! One disc, start to finish.
use crate::config::Config;
use crate::drive::DiscId;
use crate::dvd::{Dvd, Subtitle, Title};
use crate::ffmpeg::{self, hms, Encode};
use crate::history::{self, Entry};
use crate::log::{Log, Status};
use crate::ps::{self, Remuxer};
use crate::reader::{Event, ReadError, RobustReader, SectorSource, SECTOR};
use crate::{naming, select};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub enum Outcome { Done, AlreadyHave, NotVideo }

/// Kills FFmpeg if the rip stops early for any reason.
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn name_for(cfg: &Config, log: &Log, disc: &DiscId, minutes: f64) -> String {
    if let Some(n) = fs::read_to_string(&cfg.names).ok().and_then(|t| naming::from_names_file(&t, &disc.label)) {
        return n;
    }
    let Some(plain) = naming::clean_label(&disc.label) else {
        return naming::sanitize(&format!("Unknown Disc {}", disc.id.replace('|', " ")));
    };
    if cfg.lookup {
        match naming::wikidata(&plain, minutes) {
            Ok(Some(n)) => return n,
            Ok(None) => log.line(&format!("no sure match for '{plain}' on Wikidata; using the disc label (to fix: add '{} = Title (Year)' to {})", disc.label, cfg.names.display())),
            Err(e) => log.line(&format!("title lookup failed ({e}); using the disc label")),
        }
    }
    let n = naming::sanitize(&plain);
    if n.is_empty() { "Unknown Disc".into() } else { n }
}

pub fn rip(cfg: &Config, log: &Log, path: &str, disc: &DiscId) -> Result<Outcome, String> {
    let start = Instant::now();
    let mut e = Entry {
        name: naming::clean_label(&disc.label).unwrap_or_else(|| disc.label.clone()),
        label: disc.label.clone(), disc: disc.id.clone(), drive: path.into(), ..Default::default()
    };
    let result = rip_disc(cfg, log, path, disc, &mut e);
    // A film that was there already is noted too, so its disc is known next time.
    let there = matches!(result, Ok(Outcome::AlreadyHave)) && !e.path.is_empty();
    if there || matches!(result, Ok(Outcome::Done) | Err(_)) {
        e.time = history::now();
        e.rip_seconds = if there { 0 } else { start.elapsed().as_secs() };
        e.error = result.as_ref().err().cloned().unwrap_or_default();
        if let Err(x) = history::add(&history::file(cfg), &e) {
            log.line(&format!("can't write the history: {x}"));
        }
    }
    result
}

/// Fills in `e` as it finds things out, so a failure is recorded with what was known.
fn rip_disc(cfg: &Config, log: &Log, path: &str, disc: &DiscId, e: &mut Entry) -> Result<Outcome, String> {
    if let Some(had) = history::ripped(&history::file(cfg), &disc.id) {
        log.line(&format!("this disc is already ripped, as {}", had.path));
        return Ok(Outcome::AlreadyHave);
    }
    let dvd = match Dvd::open(path) {
        Ok(d) => d,
        Err(e) => {
            log.line(&format!("'{}' is not a video DVD ({e}); left alone", disc.label));
            return Ok(Outcome::NotVideo);
        }
    };
    let titles = dvd.titles();
    let title = select::main_feature(&titles).ok_or("no playable title on the disc")?;
    let name = name_for(cfg, log, disc, title.duration_ms as f64 / 60_000.0);
    e.name = name.clone();
    e.film_seconds = title.duration_ms as u64 / 1000;
    let out_dir = cfg.lib.join(&name);
    let out = out_dir.join(format!("{name}.mkv"));
    if let Some(have) = in_library(&cfg.lib, &name) {
        log.line(&format!("'{name}' is already in the library, as {}", have.display()));
        e.path = have.to_string_lossy().into();
        e.bytes = fs::metadata(&have).map(|m| m.len()).unwrap_or(0);
        return Ok(Outcome::AlreadyHave);
    }
    log.line(&format!(
        "ripping '{name}' (disc '{}', title {} of {}, {}, {} chapters)",
        disc.label, title.number, titles.len(), hms(title.duration_ms as u64 / 1000), title.chapters
    ));

    log.show(Status { text: "looking at the picture".into(), film: Some(name.clone()), ..Default::default() });
    let slot = Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let work = cfg.work.join(format!("{name}.{slot}"));
    let kept_log = cfg.work.join(format!("{name}.log"));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|x| format!("{}: {x}", work.display()))?;
    let result = encode(cfg, log, &dvd, title, e, &work);
    let result = result.and_then(|made| {
        fs::create_dir_all(&out_dir).and_then(|_| fs::rename(&made, &out))
            .map_err(|x| format!("moving into the library: {x}"))
    });
    match &result {
        Ok(()) => { let _ = fs::remove_file(&kept_log); }
        Err(_) => { let _ = fs::rename(work.join("ffmpeg.log"), &kept_log); }
    }
    let _ = fs::remove_dir_all(&work);
    result.map_err(|x| format!("{x} (FFmpeg's log: {})", kept_log.display()))?;
    e.path = out.to_string_lossy().into();
    e.bytes = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    log.line(&format!("finished '{name}' ({:.1} GB)", e.bytes as f64 / 1e9));
    Ok(Outcome::Done)
}

/// A film already there, under this name give or take punctuation.
fn in_library(lib: &Path, name: &str) -> Option<PathBuf> {
    let folders = fs::read_dir(lib).ok()?.flatten().filter(|d| naming::same(&d.file_name().to_string_lossy(), name));
    folders.flat_map(|d| fs::read_dir(d.path()).into_iter().flatten().flatten())
        .map(|f| f.path())
        .find(|f| f.extension().is_some_and(|e| ["mkv", "mp4", "m4v", "avi"].iter().any(|x| e.eq_ignore_ascii_case(x))))
}

/// Short stretches from across the film, for crop and film/video detection.
fn samples(src: &mut dyn SectorSource, title: &Title) -> Vec<Vec<u8>> {
    const COUNT: u64 = 8;
    const LEN: u64 = 3000; // 6 MB, roughly 8 seconds
    (1..=COUNT).filter_map(|i| {
        let mut skip = title.sectors() * i / (COUNT + 1);
        let cell = title.cells.iter().find(|c| {
            let here = skip < c.sectors();
            if !here { skip -= c.sectors(); }
            here
        })?;
        let start = cell.first as u64 + skip;
        let end = (start + LEN).min(cell.last as u64 + 1);
        let mut data = Vec::new();
        let mut pos = start;
        let mut buf = vec![0u8; 128 * SECTOR];
        while pos < end {
            let n = (end - pos).min(128) as usize;
            let got = src.read(pos as u32, &mut buf[..n * SECTOR]);
            if got == 0 { break; } // damaged here; the others will do
            data.extend_from_slice(&buf[..got * SECTOR]);
            pos += got as u64;
        }
        // Whole VOBUs only: a picture cut off at the end decodes to junk, which
        // would look like picture where there are black bars.
        let navs: Vec<usize> = data.chunks(SECTOR).enumerate()
            .filter(|(_, s)| ps::parse_nav(s).is_some()).map(|(i, _)| i).collect();
        let (first, last) = (*navs.first()?, *navs.last()?);
        data.truncate(last * SECTOR);
        Some(data.split_off(first * SECTOR)).filter(|d| !d.is_empty())
    }).collect()
}

fn encode(cfg: &Config, log: &Log, dvd: &Dvd, title: &Title, entry: &mut Entry, work: &Path) -> Result<PathBuf, String> {
    let audio = select::audio(title, &cfg.langs);
    let subs = select::subtitles(title, &cfg.langs);
    let mut vobs = dvd.vobs(title.vts)?;

    let shots = samples(&mut vobs, title);
    let crops: Vec<_> = shots.iter().filter_map(|s| ffmpeg::sample_crop(s)).collect();
    let crop = ffmpeg::combine_crops(&crops, 720, title.height);
    let film = title.height == 480 && ffmpeg::is_film(&shots.iter().map(|s| ffmpeg::sample_frames(s)).collect::<Vec<_>>());
    drop(shots);
    log.line(&format!(
        "{}, crop {}, audio {}, {} subtitle track(s)",
        if film { "film (23.976 fps)" } else { "video, deinterlacing where needed" },
        crop.map(|c| format!("{}x{}", c.w, c.h)).unwrap_or_else(|| "none".into()),
        audio.map(|a| format!("{} {:?} {} ch", if a.lang.is_empty() { "??" } else { &a.lang }, a.format, a.channels)).unwrap_or_else(|| "none".into()),
        subs.len()
    ));

    let main = work.join("main.mkv");
    let args = ffmpeg::encode_args(&Encode {
        crop, film, pal: title.height == 576, audio,
        surround: cfg.surround, crf: cfg.crf, preset: &cfg.preset, output: &main.to_string_lossy(),
    });
    let errlog = fs::File::create(work.join("ffmpeg.log")).map_err(|e| e.to_string())?;
    let mut ff = Running(Command::new("ffmpeg").args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped())
        .stderr(errlog.try_clone().map_err(|e| e.to_string())?)
        .spawn().map_err(|e| format!("can't run ffmpeg: {e}"))?);
    let mut stdin = ff.0.stdin.take().unwrap();
    let stdout = ff.0.stdout.take().unwrap();

    let total = title.duration_ms as f64 / 1000.0;
    let watcher = {
        let (log, name) = (log.clone(), entry.name.clone());
        std::thread::spawn(move || watch(&log, &name, stdout, total))
    };

    let mut mux = Remuxer::new(audio.map(|a| a.id), &subs.iter().map(|s| s.id).collect::<Vec<_>>());
    let max_lost = title.sectors() * cfg.max_lost_percent / 100;
    let percent = |lost: u64| lost as f64 * 100.0 / title.sectors() as f64;
    let mut reader = RobustReader::new(vobs, cfg.retries, max_lost);
    for cell in &title.cells {
        mux.begin_cell(cell);
        let mut sector = [0u8; SECTOR];
        let read = reader.read_range(cell.first, cell.last, &mut |e| {
            match e {
                Event::Data(_, data) => {
                    for s in data.as_chunks::<SECTOR>().0 {
                        sector = *s;
                        mux.sector(&mut sector);
                    }
                }
                Event::Lost(at, n) => {
                    mux.lost(at, n);
                    log.line(&format!("can't read {n} sectors ({} KB) at {}, sector {at}; skipped", n * 2, hms(mux.position() as u64 / 90_000)));
                }
            }
            if mux.out.len() >= 1 << 18 {
                stdin.write_all(&mux.out).map_err(|e| e.to_string())?;
                mux.out.clear();
            }
            Ok(())
        });
        (entry.damaged_spots, entry.lost_percent) = (mux.damage.len(), percent(reader.lost));
        read.map_err(|e| match e {
            ReadError::TooDamaged(n) => format!("too damaged: more than {}% unreadable ({n} sectors)", cfg.max_lost_percent),
            ReadError::Sink(e) => format!("FFmpeg stopped early: {e}"),
        })?;
    }
    stdin.write_all(&mux.out).map_err(|e| format!("FFmpeg stopped early: {e}"))?;
    drop(stdin);
    let status = ff.0.wait().map_err(|e| e.to_string())?;
    let _ = watcher.join();
    if !status.success() {
        return Err(format!("FFmpeg failed ({status})"));
    }
    if !mux.damage.is_empty() {
        log.line(&format!(
            "{} damaged spot(s), {:.2}% of the film ({:.1} MB) skipped",
            mux.damage.len(), percent(reader.lost), reader.lost as f64 * 2048.0 / 1e6
        ));
    }
    let made = finish(work, &main, &entry.name, title, &subs, &mux, audio.map(|a| a.lang.as_str()), errlog)?;
    let got = duration(&made)?;
    if got < total * 0.95 {
        return Err(format!("the result is {} long, the film {}", hms(got as u64), hms(total as u64)));
    }
    Ok(made)
}

/// Follows FFmpeg's progress into the status file, and every 5% into the log.
fn watch(log: &Log, film: &str, stdout: impl std::io::Read, total: f64) {
    let start = Instant::now();
    let mut parser = ffmpeg::ProgressParser::default();
    let (mut shown, mut written) = (0u32, Instant::now() - Duration::from_secs(60));
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Some(p) = parser.line(&line) else { continue };
        let pos = p.out_us as f64 / 1e6 - ps::BASE as f64 / 90_000.0;
        let (pct, left) = ffmpeg::estimate(pos, total, start.elapsed().as_secs_f64());
        let text = format!("{pct:.1}% at {:.0} fps, {} left", p.fps, left.map(hms).unwrap_or_else(|| "?".into()));
        if written.elapsed() >= Duration::from_secs(2) {
            log.show(Status {
                text: "ripping".into(), film: Some(film.into()), percent: Some(pct), fps: Some(p.fps), seconds_left: left,
                ..Default::default()
            });
            written = Instant::now();
        }
        if pct as u32 / 5 > shown / 5 && !p.done {
            shown = pct as u32;
            log.line(&text);
        }
    }
}

/// Adds subtitles, chapters and track names. Copies only, so it takes seconds.
#[allow(clippy::too_many_arguments)]
fn finish(
    work: &Path, main: &Path, name: &str, title: &Title, subs: &[&Subtitle], mux: &Remuxer,
    audio_lang: Option<&str>, errlog: fs::File,
) -> Result<PathBuf, String> {
    let io = |e: std::io::Error| e.to_string();
    let meta = work.join("meta.txt");
    fs::write(&meta, metadata(name, &mux.chapters, mux.position())).map_err(io)?;
    let out = work.join("final.mkv");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-nostats", "-y", "-copyts", "-i"]).arg(main);
    cmd.args(["-f", "ffmetadata", "-i"]).arg(&meta);
    let mut maps: Vec<String> = ["-map", "0", "-map_metadata", "1", "-map_chapters", "1"].map(String::from).to_vec();
    if let Some(l) = audio_lang {
        maps.extend(["-metadata:s:a".into(), format!("language={}", iso639_2(l))]);
    }
    for (n, (track, sub)) in mux.subs.iter().zip(subs).filter(|(t, _)| !t.index.is_empty()).enumerate() {
        let idx = work.join(format!("sub{n}.idx"));
        fs::write(work.join(format!("sub{n}.sub")), &track.data).map_err(io)?;
        fs::write(&idx, track.idx(title.height, &title.palette, &sub.lang)).map_err(io)?;
        cmd.args(["-f", "vobsub", "-i"]).arg(&idx);
        maps.extend(["-map".into(), format!("{}:s:0", n + 2), format!("-metadata:s:s:{n}"), format!("language={}", iso639_2(&sub.lang))]);
        let label = match sub.ext { 5..=7 => Some("SDH"), 9 => Some("Forced"), _ => None };
        if let Some(l) = label {
            maps.extend([format!("-metadata:s:s:{n}"), format!("title={l}")]);
        }
        maps.extend([format!("-disposition:s:{n}"), if sub.ext == 9 { "forced" } else { "0" }.into()]);
    }
    cmd.args(maps).args(["-c", "copy", "-output_ts_offset", "-1", "-f", "matroska"]).arg(&out);
    let status = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(errlog).status().map_err(io)?;
    if !status.success() {
        return Err(format!("FFmpeg failed while adding subtitles and chapters ({status})"));
    }
    Ok(out)
}

fn iso639_2(two: &str) -> &str {
    match two { "en" => "eng", "fr" => "fra", "es" => "spa", "de" => "deu", "it" => "ita", "ja" => "jpn", "" => "und", o => o }
}

fn metadata(name: &str, chapters: &[i64], end: i64) -> String {
    let esc: String = name.chars().flat_map(|c| if "=;#\\".contains(c) { vec!['\\', c] } else { vec![c] }).collect();
    let mut s = format!(";FFMETADATA1\ntitle={esc}\n");
    for (i, &c) in chapters.iter().enumerate() {
        let stop = chapters.get(i + 1).copied().unwrap_or(end).max(c);
        // Discs often end with a dummy chapter of half a second.
        if i > 0 && stop - c < 90_000 { continue; }
        s += &format!("[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle=Chapter {}\n", c / 90, stop / 90, i + 1);
    }
    s
}

fn duration(f: &Path) -> Result<f64, String> {
    let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(f).output().map_err(|e| e.to_string())?;
    String::from_utf8_lossy(&o.stdout).trim().parse().map_err(|_| "the result can't be read back".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_film_already_there() {
        let lib = std::env::temp_dir().join(format!("discrip-lib-{}", std::process::id()));
        let have = lib.join("Film 3 Summer (2018)");
        fs::create_dir_all(&have).unwrap();
        assert_eq!(in_library(&lib, "Film 3 - Summer (2018)"), None, "an empty folder isn't a film");
        fs::write(have.join("a.mkv"), "x").unwrap();
        assert_eq!(in_library(&lib, "Film 3 - Summer (2018)"), Some(have.join("a.mkv")));
        assert_eq!(in_library(&lib, "Film 2 (2015)"), None);
        fs::remove_dir_all(&lib).unwrap();
    }

    #[test]
    fn chapters_and_title() {
        let s = metadata("A=B (2000)", &[0, 900_000, 1_800_000], 1_845_000);
        assert!(s.starts_with(";FFMETADATA1\ntitle=A\\=B (2000)\n"));
        assert!(s.contains("START=10000\nEND=20000\ntitle=Chapter 2"));
        assert!(!s.contains("Chapter 3"), "half-second dummy chapter is dropped");
    }
}
