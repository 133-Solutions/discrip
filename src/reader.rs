//! Reading sectors from a disc that may be scratched: retry, then jump past
//! what can't be read, and say exactly what was lost.

pub const SECTOR: usize = 2048;
/// DVD error correction works on blocks of 16 sectors, so damage comes in those.
const BLOCK: u32 = 16;
const CHUNK: u32 = 128;
/// Longest single jump: 2 MB, about 3 seconds of video.
const MAX_JUMP: u32 = 1024;

pub trait SectorSource {
    /// Fills `buf` from `sector` on; returns how many whole sectors were read (0 = error).
    fn read(&mut self, sector: u32, buf: &mut [u8]) -> usize;
}

#[derive(Debug, PartialEq)]
pub enum Event<'a> {
    Data(u32, &'a [u8]),
    Lost(u32, u32),
}

#[derive(Debug, PartialEq)]
pub enum ReadError {
    /// More sectors lost than allowed.
    TooDamaged(u64),
    /// The sink gave up (for example FFmpeg exited).
    Sink(String),
}

pub struct RobustReader<S> {
    pub src: S,
    pub retries: u32,
    pub max_lost: u64,
    pub lost: u64,
}

impl<S: SectorSource> RobustReader<S> {
    pub fn new(src: S, retries: u32, max_lost: u64) -> Self {
        RobustReader { src, retries, max_lost, lost: 0 }
    }

    fn full(&mut self, sector: u32, buf: &mut [u8]) -> bool {
        self.src.read(sector, buf) == buf.len() / SECTOR
    }

    /// Reads `first..=last` in order, handing every sector to `sink` once,
    /// either as data or as lost.
    pub fn read_range(
        &mut self, first: u32, last: u32,
        sink: &mut dyn FnMut(Event) -> Result<(), String>,
    ) -> Result<(), ReadError> {
        let end = last as u64 + 1;
        let mut pos = first as u64;
        let mut buf = vec![0u8; CHUNK as usize * SECTOR];
        // Near damage, read single blocks: a big read that includes a bad spot
        // fails whole, after seconds of the drive trying.
        let mut careful = 0;
        while pos < end {
            let size = if careful > 0 { BLOCK } else { CHUNK };
            careful = u32::saturating_sub(careful, 1);
            let want = (end - pos).min(size as u64) as usize;
            let mut got = self.src.read(pos as u32, &mut buf[..want * SECTOR]).min(want);
            if got == 0 {
                careful = 2 * CHUNK / BLOCK;
                let small = want.min(BLOCK as usize);
                for _ in 0..=self.retries {
                    got = self.src.read(pos as u32, &mut buf[..small * SECTOR]).min(small);
                    if got > 0 {
                        break;
                    }
                }
            }
            if got > 0 {
                sink(Event::Data(pos as u32, &buf[..got * SECTOR])).map_err(ReadError::Sink)?;
                pos += got as u64;
                continue;
            }
            pos = self.jump(pos, end, sink)?;
        }
        Ok(())
    }

    /// `pos` can't be read. Look ahead in growing steps for a good spot, then
    /// work back from it to the edge of the damage. Returns where to go on.
    fn jump(
        &mut self, pos: u64, end: u64,
        sink: &mut dyn FnMut(Event) -> Result<(), String>,
    ) -> Result<u64, ReadError> {
        let mut step = BLOCK as u64;
        let mut probe = pos;
        let mut block = vec![0u8; BLOCK as usize * SECTOR];
        let resume = loop {
            probe += step;
            if probe >= end {
                break end;
            }
            if self.lost + (probe - pos) > self.max_lost {
                return Err(ReadError::TooDamaged(self.lost + (probe - pos)));
            }
            let n = (end - probe).min(BLOCK as u64) as usize;
            if self.full(probe as u32, &mut block[..n * SECTOR]) {
                break probe;
            }
            step = (step * 2).min(MAX_JUMP as u64);
        };
        // Walk back towards the damage in quarter blocks, stopping at the first failure.
        let back = (BLOCK / 4) as u64;
        let mut good: Vec<Vec<u8>> = Vec::new();
        let mut edge = resume;
        while edge > pos + back {
            let mut b = vec![0u8; back as usize * SECTOR];
            if !self.full((edge - back) as u32, &mut b) {
                break;
            }
            edge -= back;
            good.push(b);
        }
        let lost = edge - pos;
        self.lost += lost;
        if self.lost > self.max_lost {
            return Err(ReadError::TooDamaged(self.lost));
        }
        sink(Event::Lost(pos as u32, lost as u32)).map_err(ReadError::Sink)?;
        for (i, b) in good.iter().rev().enumerate() {
            sink(Event::Data((edge + i as u64 * back) as u32, b)).map_err(ReadError::Sink)?;
        }
        Ok(resume)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    /// A disc whose sector N is filled with N's low byte.
    #[derive(Default)]
    struct Fake { bad: HashSet<u32>, flaky: HashMap<u32, u32>, reads: usize }

    impl SectorSource for Fake {
        fn read(&mut self, sector: u32, buf: &mut [u8]) -> usize {
            self.reads += 1;
            let n = (buf.len() / SECTOR) as u32;
            for s in sector..sector + n {
                if self.bad.contains(&s) {
                    return 0;
                }
                if let Some(left) = self.flaky.get_mut(&s) {
                    if *left > 0 {
                        *left -= 1;
                        return 0;
                    }
                }
            }
            for (i, c) in buf.chunks_mut(SECTOR).enumerate() {
                c.fill((sector + i as u32) as u8);
            }
            n as usize
        }
    }

    /// Runs a read and checks every sector is reported once, in order, with the right data.
    fn run(f: Fake, last: u32, max: u64) -> (Result<(), ReadError>, Vec<(u32, u32)>, RobustReader<Fake>) {
        let mut r = RobustReader::new(f, 3, max);
        let (mut next, mut lost) = (0u32, vec![]);
        let res = r.read_range(0, last, &mut |e| {
            match e {
                Event::Data(s, d) => {
                    assert_eq!(s, next);
                    for c in d.chunks(SECTOR) {
                        assert!(c.iter().all(|&b| b == next as u8));
                        next += 1;
                    }
                }
                Event::Lost(s, n) => {
                    assert_eq!(s, next);
                    next += n;
                    lost.push((s, n));
                }
            }
            Ok(())
        });
        if res.is_ok() {
            assert_eq!(next, last + 1);
        }
        (res, lost, r)
    }

    #[test]
    fn clean_disc_loses_nothing() {
        let (res, lost, _) = run(Fake::default(), 999, 0);
        assert_eq!((res, lost), (Ok(()), vec![]));
    }

    #[test]
    fn flaky_sector_is_recovered_by_retrying() {
        let f = Fake { flaky: HashMap::from([(300, 3)]), ..Default::default() };
        let (res, lost, _) = run(f, 999, 0);
        assert_eq!((res, lost), (Ok(()), vec![]));
    }

    #[test]
    fn bad_block_is_skipped_and_reported() {
        let f = Fake { bad: (400..416).collect(), ..Default::default() };
        let (res, lost, r) = run(f, 999, 500);
        assert_eq!(res, Ok(()));
        assert!(lost.iter().all(|&(s, n)| s >= 384 && s + n <= 420), "{lost:?}");
        assert!((16..=36).contains(&r.lost), "{}", r.lost);
    }

    #[test]
    fn long_scratch_is_crossed_in_few_reads() {
        let f = Fake { bad: (1000..9000).collect(), ..Default::default() };
        let (res, _, r) = run(f, 19_999, 10_000);
        assert_eq!(res, Ok(()));
        assert!((8000..8050).contains(&r.lost), "{}", r.lost);
        // Each failing read can cost seconds on a real drive.
        let clean = 20_000 / CHUNK as usize;
        assert!(r.src.reads < clean + 300, "{}", r.src.reads);
    }

    #[test]
    fn damage_up_to_the_end() {
        let f = Fake { bad: (990..1000).collect(), ..Default::default() };
        let (res, lost, _) = run(f, 999, 100);
        assert_eq!(res, Ok(()));
        assert_eq!(lost.last().map(|l| l.0 + l.1), Some(1000));
    }

    #[test]
    fn gives_up_when_too_damaged() {
        let f = Fake { bad: (100..5000).collect(), ..Default::default() };
        let (res, _, _) = run(f, 9999, 1000);
        assert!(matches!(res, Err(ReadError::TooDamaged(_))));
    }

    #[test]
    fn sink_error_stops_reading() {
        let mut r = RobustReader::new(Fake::default(), 0, 0);
        let res = r.read_range(0, 999, &mut |_| Err("gone".into()));
        assert_eq!(res, Err(ReadError::Sink("gone".into())));
    }
}
