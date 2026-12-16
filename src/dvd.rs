//! The disc itself: titles, streams and decrypted sectors, through libdvdread
//! (which loads libdvdcss) and the C shim in csrc/shim.c.
use crate::reader::{SectorSource, SECTOR};
use std::ffi::{c_char, c_int, c_void, CString};

#[repr(C)]
#[derive(Default)]
struct CTitle {
    vts: i32,
    chapters: i32,
    wide: i32,
    height: i32,
    duration_ms: i64,
    ncells: i32,
    naudio: i32,
    nsubs: i32,
    palette: [u32; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CCell {
    first: u32,
    last: u32,
    vob_id: i32,
    cell_id: i32,
    interleaved: i32,
    stc_discontinuity: i32,
    chapter_start: i32,
    duration_ms: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CStream {
    id: i32,
    format: i32,
    channels: i32,
    ext: i32,
    lang: [u8; 4],
}

extern "C" {
    fn dr_open(path: *const c_char) -> *mut c_void;
    fn dr_close(d: *mut c_void);
    fn dr_vmg(d: *mut c_void) -> *mut c_void;
    fn dr_ifo_close(i: *mut c_void);
    fn dr_title_count(vmg: *mut c_void) -> c_int;
    fn dr_read_title(
        d: *mut c_void, vmg: *mut c_void, n: c_int, t: *mut CTitle,
        cells: *mut CCell, maxcells: c_int, audio: *mut CStream, subs: *mut CStream,
    ) -> c_int;
    fn dr_open_vobs(d: *mut c_void, vts: c_int) -> *mut c_void;
    fn dr_close_vobs(f: *mut c_void);
    fn dr_read(f: *mut c_void, sector: u32, count: c_int, buf: *mut u8) -> c_int;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub first: u32,
    pub last: u32,
    pub vob_id: u16,
    pub cell_id: u8,
    /// Other angles' sectors are mixed into this cell's range.
    pub interleaved: bool,
    pub stc_discontinuity: bool,
    pub chapter_start: bool,
    pub duration_ms: i64,
}

impl Cell {
    pub fn sectors(&self) -> u64 {
        (self.last as u64 + 1).saturating_sub(self.first as u64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioFormat { Ac3, Mpeg, Lpcm, Dts }

#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    pub id: u8,
    pub format: AudioFormat,
    pub channels: u8,
    pub lang: String,
    /// DVD code extension: 3 and 4 are director's commentary, 2 is for the visually impaired.
    pub ext: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subtitle {
    pub id: u8,
    pub lang: String,
    /// DVD code extension: 5-7 captions, 9 forced, 13-15 director's commentary.
    pub ext: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Title {
    pub number: u32,
    pub vts: i32,
    pub chapters: u32,
    pub wide: bool,
    pub height: u32,
    pub duration_ms: i64,
    pub cells: Vec<Cell>,
    pub audio: Vec<Audio>,
    pub subs: Vec<Subtitle>,
    /// 0x00YYCrCb
    pub palette: [u32; 16],
}

impl Title {
    pub fn sectors(&self) -> u64 {
        self.cells.iter().map(Cell::sectors).sum()
    }
}

pub struct Dvd { dvd: *mut c_void, vmg: *mut c_void }

impl Dvd {
    /// Fails if this is not a video DVD.
    pub fn open(path: &str) -> Result<Dvd, String> {
        let c = CString::new(path).map_err(|e| e.to_string())?;
        unsafe {
            let dvd = dr_open(c.as_ptr());
            if dvd.is_null() {
                return Err("can't open the disc".into());
            }
            let vmg = dr_vmg(dvd);
            if vmg.is_null() {
                dr_close(dvd);
                return Err("no readable DVD-Video index".into());
            }
            Ok(Dvd { dvd, vmg })
        }
    }

    pub fn titles(&self) -> Vec<Title> {
        let n = unsafe { dr_title_count(self.vmg) };
        (1..=n).filter_map(|i| self.title(i)).collect()
    }

    fn title(&self, n: c_int) -> Option<Title> {
        let mut t = CTitle::default();
        let mut cells = [CCell::default(); 256];
        let mut audio = [CStream::default(); 8];
        let mut subs = [CStream::default(); 32];
        let rc = unsafe {
            dr_read_title(self.dvd, self.vmg, n, &mut t, cells.as_mut_ptr(), 256,
                audio.as_mut_ptr(), subs.as_mut_ptr())
        };
        if rc != 0 {
            return None;
        }
        let lang = |s: &CStream| {
            s.lang.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect::<String>()
        };
        Some(Title {
            number: n as u32,
            vts: t.vts,
            chapters: t.chapters as u32,
            wide: t.wide != 0,
            height: t.height as u32,
            duration_ms: t.duration_ms,
            palette: t.palette,
            cells: cells[..t.ncells as usize].iter().filter(|c| c.last >= c.first).map(|c| Cell {
                first: c.first,
                last: c.last,
                vob_id: c.vob_id as u16,
                cell_id: c.cell_id as u8,
                interleaved: c.interleaved != 0,
                stc_discontinuity: c.stc_discontinuity != 0,
                chapter_start: c.chapter_start != 0,
                duration_ms: c.duration_ms,
            }).collect(),
            audio: audio[..t.naudio as usize].iter().map(|a| Audio {
                id: a.id as u8,
                format: match a.format {
                    0 => AudioFormat::Ac3,
                    4 => AudioFormat::Lpcm,
                    6 => AudioFormat::Dts,
                    _ => AudioFormat::Mpeg,
                },
                channels: a.channels as u8,
                lang: lang(a),
                ext: a.ext as u8,
            }).collect(),
            subs: subs[..t.nsubs as usize].iter()
                .map(|s| Subtitle { id: s.id as u8, lang: lang(s), ext: s.ext as u8 })
                .collect(),
        })
    }

    pub fn vobs(&self, vts: i32) -> Result<Vobs<'_>, String> {
        let f = unsafe { dr_open_vobs(self.dvd, vts) };
        if f.is_null() {
            return Err(format!("can't open the video files of title set {vts}"));
        }
        Ok(Vobs { file: f, bad: test_bad(), _dvd: self })
    }
}

impl Drop for Dvd {
    fn drop(&mut self) {
        unsafe {
            dr_ifo_close(self.vmg);
            dr_close(self.dvd);
        }
    }
}

/// One title set's VOB files as a run of 2048-byte sectors, decrypted.
pub struct Vobs<'a> { file: *mut c_void, bad: Vec<(u32, u32)>, _dvd: &'a Dvd }

/// DISCRIP_TEST_BAD="100-200,900-950" makes those sectors unreadable, to test damage handling.
fn test_bad() -> Vec<(u32, u32)> {
    std::env::var("DISCRIP_TEST_BAD").unwrap_or_default().split(',')
        .filter_map(|r| r.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
        .collect()
}

impl SectorSource for Vobs<'_> {
    fn read(&mut self, sector: u32, buf: &mut [u8]) -> usize {
        let end = sector + (buf.len() / SECTOR) as u32;
        if self.bad.iter().any(|&(a, b)| sector <= b && a < end) {
            return 0;
        }
        let n = unsafe { dr_read(self.file, sector, (buf.len() / SECTOR) as c_int, buf.as_mut_ptr()) };
        n.max(0) as usize
    }
}

impl Drop for Vobs<'_> {
    fn drop(&mut self) {
        unsafe { dr_close_vobs(self.file) }
    }
}
