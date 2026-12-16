//! Turns a title's raw DVD sectors into one clean MPEG program stream:
//! only the wanted tracks, on a single timeline.
//!
//! Each VOB on a disc restarts its clock, so every timestamp is shifted to
//! follow on from what came before. The navigation pack at the start of each
//! VOBU (about half a second of video) says what time it plays at.
use crate::dvd::Cell;
use crate::reader::SECTOR;

/// Output time starts at 1 s so that early timestamps can't go below zero.
pub const BASE: i64 = 90_000;
/// A jump forward this big after damage is taken as lost video, not a new clock.
const MAX_GAP: i64 = 600 * 90_000;

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Nav {
    pub start: i64,
    pub end: i64,
    pub vob_id: u16,
    pub cell_id: u8,
    /// Time since the start of the cell, in 90 kHz ticks.
    pub elapsed: i64,
}

fn be16(b: &[u8]) -> u16 { u16::from_be_bytes([b[0], b[1]]) }
fn be32(b: &[u8]) -> u32 { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }
fn bcd(v: u8) -> i64 { (v >> 4) as i64 * 10 + (v & 15) as i64 }

/// Reads a navigation pack, or None if this sector isn't one.
pub fn parse_nav(s: &[u8]) -> Option<Nav> {
    if s.len() < SECTOR
        || s[0..4] != [0, 0, 1, 0xBA]
        || s[0x26..0x2A] != [0, 0, 1, 0xBF] || s[0x2C] != 0
        || s[0x400..0x404] != [0, 0, 1, 0xBF] || s[0x406] != 1
    {
        return None;
    }
    let t = &s[0x423..0x427];
    let fps = if t[3] >> 6 == 1 { 25 } else { 30 };
    let secs = (bcd(t[0]) * 60 + bcd(t[1])) * 60 + bcd(t[2]);
    Some(Nav {
        start: be32(&s[0x39..]) as i64,
        end: be32(&s[0x3D..]) as i64,
        vob_id: be16(&s[0x41F..]),
        cell_id: s[0x422],
        elapsed: secs * 90_000 + bcd(t[3] & 0x3F) * 90_000 / fps,
    })
}

pub fn read_pts(b: &[u8]) -> i64 {
    ((b[0] as i64 >> 1) & 7) << 30
        | (b[1] as i64) << 22
        | (b[2] as i64 >> 1) << 15
        | (b[3] as i64) << 7
        | b[4] as i64 >> 1
}

pub fn write_pts(b: &mut [u8], t: i64) {
    let t = t & 0x1_FFFF_FFFF;
    b[0] = b[0] & 0xF0 | ((t >> 30) as u8 & 7) << 1 | 1;
    b[1] = (t >> 22) as u8;
    b[2] = ((t >> 15) as u8) << 1 | 1;
    b[3] = (t >> 7) as u8;
    b[4] = (t as u8) << 1 | 1;
}

/// One subtitle track, as the contents of a VobSub .sub file and its index.
#[derive(Default)]
pub struct SubTrack {
    pub id: u8,
    pub data: Vec<u8>,
    /// (time, position in `data`)
    pub index: Vec<(i64, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Damage {
    /// Where in the output, in 90 kHz ticks from the start of the film.
    pub at: i64,
    pub sector: u32,
    pub sectors: u32,
}

pub struct Remuxer {
    audio: Option<u8>,
    pub subs: Vec<SubTrack>,
    pub out: Vec<u8>,
    pub chapters: Vec<i64>,
    pub damage: Vec<Damage>,
    cell: Cell,
    offset: i64,
    last_end: i64,
    last_vob: Option<u16>,
    /// No navigation pack seen yet in this cell.
    fresh: bool,
    /// Sectors were lost since the last navigation pack.
    gap: bool,
    /// The current VOBU is ours (not another angle's, and its clock is known).
    pass: bool,
}

impl Remuxer {
    pub fn new(audio: Option<u8>, subs: &[u8]) -> Self {
        Remuxer {
            audio,
            subs: subs.iter().map(|&id| SubTrack { id, ..Default::default() }).collect(),
            out: Vec::new(),
            chapters: Vec::new(),
            damage: Vec::new(),
            cell: Cell::default(),
            offset: 0,
            last_end: BASE,
            last_vob: None,
            fresh: true,
            gap: false,
            pass: false,
        }
    }

    /// Output time reached so far, from the start of the film.
    pub fn position(&self) -> i64 { self.last_end - BASE }

    pub fn begin_cell(&mut self, cell: &Cell) {
        self.cell = cell.clone();
        self.fresh = true;
        // A new VOB has a new clock, unknown until its first navigation pack.
        self.pass = self.pass && self.last_vob == Some(cell.vob_id) && !cell.stc_discontinuity;
    }

    pub fn lost(&mut self, sector: u32, sectors: u32) {
        self.gap = true;
        if self.cell.interleaved {
            self.pass = false; // can't tell whose sectors follow
        }
        self.damage.push(Damage { at: self.position(), sector, sectors });
    }

    pub fn sector(&mut self, s: &mut [u8]) {
        if let Some(nav) = parse_nav(s) {
            self.nav(nav);
        } else if self.pass {
            self.pack(s);
        }
    }

    fn nav(&mut self, n: Nav) {
        if self.cell.interleaved && n.vob_id != self.cell.vob_id {
            self.pass = false;
            return;
        }
        let same_clock = self.last_vob == Some(n.vob_id) && !(self.fresh && self.cell.stc_discontinuity);
        let jump = n.start + self.offset - self.last_end;
        let keep = same_clock && (jump == 0 || self.gap && (0..MAX_GAP).contains(&jump));
        if !keep {
            // Carry on from where the last VOBU ended. If the start of this cell
            // was lost, leave that much time out instead of closing the gap.
            let missing = if self.gap && self.fresh { n.elapsed } else { 0 };
            self.offset = self.last_end + missing - n.start;
        }
        if self.fresh && self.cell.chapter_start {
            self.chapters.push(n.start + self.offset - BASE);
        }
        if n.end > n.start {
            self.last_end = n.end + self.offset;
        }
        self.last_vob = Some(n.vob_id);
        self.fresh = false;
        self.gap = false;
        self.pass = true;
    }

    fn pack(&mut self, s: &mut [u8]) {
        if s[0..4] != [0, 0, 1, 0xBA] {
            return; // garbage
        }
        let mut p = 14 + (s[13] & 7) as usize;
        while p + 9 <= s.len() && s[p..p + 3] == [0, 0, 1] {
            let code = s[p + 3];
            let end = p + 6 + be16(&s[p + 4..]) as usize;
            if end > s.len() {
                return;
            }
            let media = matches!(code, 0xBD | 0xC0..=0xEF) && s[p + 6] & 0xC0 == 0x80;
            let payload = p + 9 + s[p + 8] as usize;
            if media && payload < end {
                let id = if code == 0xBD { s[payload] } else { code };
                let sub = self.subs.iter().position(|t| code == 0xBD && t.id == id);
                if code == 0xE0 || Some(id) == self.audio || sub.is_some() {
                    let flags = s[p + 7];
                    let mut pts = None;
                    if flags & 0x80 != 0 && s[p + 8] >= 5 {
                        let t = read_pts(&s[p + 9..]) + self.offset;
                        write_pts(&mut s[p + 9..], t);
                        pts = Some(t);
                        if flags & 0x40 != 0 && s[p + 8] >= 10 {
                            let t = read_pts(&s[p + 14..]) + self.offset;
                            write_pts(&mut s[p + 14..], t);
                        }
                    }
                    let out = match sub {
                        Some(i) => {
                            let t = &mut self.subs[i];
                            if let Some(pts) = pts {
                                t.index.push((pts, t.data.len()));
                            }
                            &mut t.data
                        }
                        None => &mut self.out,
                    };
                    out.extend_from_slice(&s[..13]);
                    out.push(s[13] & 0xF8); // no stuffing
                    out.extend_from_slice(&s[p..end]);
                }
            }
            p = end;
        }
    }
}

/// 0x00YYCrCb (limited-range BT.601) to RRGGBB.
pub fn palette_rgb(c: u32) -> u32 {
    let y = 1.164 * (((c >> 16) & 255) as f64 - 16.0);
    let cr = ((c >> 8) & 255) as f64 - 128.0;
    let cb = (c & 255) as f64 - 128.0;
    let q = |v: f64| v.round().clamp(0.0, 255.0) as u32;
    q(y + 1.596 * cr) << 16 | q(y - 0.813 * cr - 0.392 * cb) << 8 | q(y + 2.017 * cb)
}

impl SubTrack {
    /// The VobSub .idx text that goes with `data`.
    pub fn idx(&self, height: u32, palette: &[u32; 16], lang: &str) -> String {
        let colours: Vec<String> = palette.iter().map(|&c| format!("{:06x}", palette_rgb(c))).collect();
        let mut s = format!(
            "# VobSub index file, v7 (do not modify this line!)\nsize: 720x{height}\npalette: {}\n\nid: {}, index: {}\n",
            colours.join(", "), if lang.is_empty() { "--" } else { lang }, self.id & 0x1F,
        );
        for &(t, pos) in &self.index {
            let ms = t / 90;
            s += &format!(
                "timestamp: {:02}:{:02}:{:02}:{:03}, filepos: {:09x}\n",
                ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000, pos
            );
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(start: u32, end: u32, vob: u16, secs: u8) -> Vec<u8> {
        let mut s = vec![0u8; SECTOR];
        s[0..4].copy_from_slice(&[0, 0, 1, 0xBA]);
        s[0x26..0x2A].copy_from_slice(&[0, 0, 1, 0xBF]);
        s[0x39..0x3D].copy_from_slice(&start.to_be_bytes());
        s[0x3D..0x41].copy_from_slice(&end.to_be_bytes());
        s[0x400..0x404].copy_from_slice(&[0, 0, 1, 0xBF]);
        s[0x406] = 1;
        s[0x41F..0x421].copy_from_slice(&vob.to_be_bytes());
        s[0x425] = secs; // below 10, so BCD is the same
        s[0x426] = 0xC0; // 30 fps, frame 0
        s
    }

    fn pack(code: u8, sub: u8, pts: i64) -> Vec<u8> {
        let mut s = vec![0u8; SECTOR];
        s[0..4].copy_from_slice(&[0, 0, 1, 0xBA]);
        s[4] = 0x44;
        s[13] = 0xF8;
        s[14..18].copy_from_slice(&[0, 0, 1, code]);
        s[18..20].copy_from_slice(&((SECTOR - 20) as u16).to_be_bytes());
        s[20] = 0x80;
        s[21] = 0x80;
        s[22] = 5;
        s[23] = 0x20;
        write_pts(&mut s[23..], pts);
        s[28] = sub;
        s
    }

    fn pts_out(r: &Remuxer) -> Vec<i64> {
        r.out.chunks(SECTOR).map(|c| read_pts(&c[23..]) - BASE).collect()
    }

    fn cell(vob: u16) -> Cell {
        Cell { vob_id: vob, chapter_start: true, ..Default::default() }
    }

    #[test]
    fn pts_round_trip() {
        let mut b = [0x21u8, 0, 0, 0, 0];
        for t in [0, 1, 90_000, 0x1_2345_6789, 0x1_FFFF_FFFF] {
            write_pts(&mut b, t);
            assert_eq!(read_pts(&b), t);
            assert_eq!(b[0] >> 4, 2);
        }
    }

    #[test]
    fn new_vob_continues_the_timeline() {
        let mut r = Remuxer::new(Some(0x80), &[]);
        r.begin_cell(&cell(1));
        r.sector(&mut nav(5000, 50_000, 1, 0));
        r.sector(&mut pack(0xE0, 0, 5000));
        r.begin_cell(&cell(2));
        r.sector(&mut pack(0xE0, 0, 7)); // unknown clock: dropped
        r.sector(&mut nav(100, 45_100, 2, 0));
        r.sector(&mut pack(0xE0, 0, 100));
        assert_eq!(pts_out(&r), [0, 45_000]);
        assert_eq!(r.chapters, [0, 45_000]);
        assert_eq!(r.position(), 90_000);
    }

    #[test]
    fn loss_inside_a_vob_keeps_the_real_gap() {
        let mut r = Remuxer::new(None, &[]);
        r.begin_cell(&cell(1));
        r.sector(&mut nav(0, 45_000, 1, 0));
        r.lost(10, 16);
        r.sector(&mut nav(180_000, 225_000, 1, 2));
        r.sector(&mut pack(0xE0, 0, 180_000));
        assert_eq!(pts_out(&r), [180_000]);
        assert_eq!(r.damage, [Damage { at: 45_000, sector: 10, sectors: 16 }]);
    }

    #[test]
    fn lost_start_of_a_new_vob_is_left_out_in_time() {
        let mut r = Remuxer::new(None, &[]);
        r.begin_cell(&cell(1));
        r.sector(&mut nav(0, 45_000, 1, 0));
        r.begin_cell(&cell(2));
        r.lost(10, 16);
        r.sector(&mut nav(180_000, 225_000, 2, 2)); // 2 s into its cell
        r.sector(&mut pack(0xE0, 0, 180_000));
        assert_eq!(pts_out(&r), [45_000 + 180_000]);
    }

    #[test]
    fn other_angles_are_left_out() {
        let mut r = Remuxer::new(None, &[]);
        r.begin_cell(&Cell { interleaved: true, ..cell(1) });
        r.sector(&mut nav(0, 45_000, 1, 0));
        r.sector(&mut pack(0xE0, 0, 0));
        r.sector(&mut nav(0, 45_000, 9, 0));
        r.sector(&mut pack(0xE0, 0, 1));
        r.sector(&mut nav(45_000, 90_000, 1, 0));
        r.sector(&mut pack(0xE0, 0, 45_000));
        assert_eq!(pts_out(&r), [0, 45_000]);
    }

    #[test]
    fn only_wanted_tracks_pass() {
        let mut r = Remuxer::new(Some(0x80), &[0x21]);
        r.begin_cell(&cell(1));
        r.sector(&mut nav(0, 45_000, 1, 0));
        for (code, sub) in [(0xE0, 0), (0xBD, 0x80), (0xBD, 0x81), (0xBD, 0x20), (0xBD, 0x21), (0xBE, 0)] {
            r.sector(&mut pack(code, sub, 900));
        }
        assert_eq!(r.out.len(), 2 * SECTOR);
        assert_eq!(r.subs[0].index, [(BASE + 900, 0)]);
        let idx = r.subs[0].idx(480, &[0x00EB8080; 16], "en");
        assert!(idx.contains("id: en, index: 1\ntimestamp: 00:00:01:010, filepos: 000000000"), "{idx}");
        assert!(idx.contains("palette: ffffff,"), "{idx}");
    }

    #[test]
    fn garbage_is_ignored() {
        let mut r = Remuxer::new(Some(0x80), &[]);
        r.begin_cell(&cell(1));
        r.sector(&mut nav(0, 45_000, 1, 0));
        r.sector(&mut vec![0; SECTOR]);
        r.sector(&mut vec![0xFF; SECTOR]);
        let mut p = pack(0xE0, 0, 0);
        p[18] = 0xFF; // length runs past the sector
        r.sector(&mut p);
        assert!(r.out.is_empty());
    }
}
