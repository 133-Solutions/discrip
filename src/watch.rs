//! Watching the drives. Each has its own thread, so two discs rip at once.
use crate::config::Config;
use crate::drive::{self, Status};
use crate::log::Log;
use crate::rip::{self, Outcome};
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(15);
/// A rip cut short (restart, power cut) starts again, but not for ever.
const MAX_STARTS: u32 = 3;

fn slot(dev: &str) -> String {
    Path::new(dev).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn status_file(cfg: &Config, dev: &str) -> PathBuf { cfg.state.join(format!("{}.status", slot(dev))) }

pub fn run(cfg: Config) {
    let threads: Vec<_> = cfg.drives.iter().cloned().map(|dev| {
        let cfg = cfg.clone();
        std::thread::spawn(move || {
            let log = crate::setup(&cfg, &dev);
            log.line("watching");
            let mut unreadable = 0;
            loop {
                if drive::exists(&dev) {
                    poll(&cfg, &log, &dev, &mut unreadable);
                }
                std::thread::sleep(POLL);
            }
        })
    }).collect();
    for t in threads {
        let _ = t.join();
    }
}

fn poll(cfg: &Config, log: &Log, dev: &str, unreadable: &mut u32) {
    let marker = cfg.state.join(format!("{}.last", slot(dev)));
    match drive::status(dev) {
        Status::Busy => return,
        Status::Empty => {
            // Putting a failed disc back in tries it again.
            let _ = fs::remove_file(&marker);
            *unreadable = 0;
            log.status("empty");
            return;
        }
        Status::Disc => {}
    }
    let Some(disc) = drive::identify(dev) else {
        *unreadable = unreadable.saturating_add(1);
        if *unreadable == 4 {
            log.line("there's a disc, but it can't be read; left alone");
            log.status("unreadable disc");
        }
        return;
    };
    *unreadable = 0;
    let starts = match next(&fs::read_to_string(&marker).unwrap_or_default(), &disc.id) {
        Next::Skip => return,
        Next::GiveUp => {
            log.line(&format!("'{}' was cut short {MAX_STARTS} times; left alone", disc.label));
            let _ = fs::write(&marker, format!("done\n{}", disc.id));
            return;
        }
        Next::Start(n) => n,
    };
    let _ = fs::write(&marker, format!("{starts}\n{}", disc.id));
    log.status(&format!("starting '{}'", disc.label));
    let result = catch_unwind(AssertUnwindSafe(|| rip::rip(cfg, log, dev, &disc)))
        .unwrap_or_else(|_| Err("a bug in discrip; see journalctl -u discrip".into()));
    let _ = fs::write(&marker, format!("done\n{}", disc.id));
    match result {
        Ok(Outcome::Done | Outcome::AlreadyHave) => {
            log.status("done; take the disc out");
            match drive::eject(dev) {
                Ok(()) => log.line("ejected"),
                Err(e) => log.line(&format!("eject failed: {e}")),
            }
        }
        Ok(Outcome::NotVideo) => log.status("not a video DVD"),
        Err(e) => {
            log.line(&format!("FAILED {e}. Disc left in the drive; take it out and put it back to retry"));
            log.status("failed; see the log");
        }
    }
}

#[derive(Debug, PartialEq)]
enum Next { Skip, GiveUp, Start(u32) }

/// The marker file holds "done" or the number of starts, then the disc's id.
fn next(marker: &str, id: &str) -> Next {
    match marker.split_once('\n') {
        Some((state, m)) if m == id => match state.parse::<u32>() {
            Err(_) => Next::Skip,
            Ok(n) if n >= MAX_STARTS => Next::GiveUp,
            Ok(n) => Next::Start(n + 1),
        },
        _ => Next::Start(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_decides_what_happens_next() {
        assert_eq!(next("", "A"), Next::Start(1));
        assert_eq!(next("done\nB", "A"), Next::Start(1));
        assert_eq!(next("done\nA", "A"), Next::Skip);
        assert_eq!(next("1\nA", "A"), Next::Start(2));
        assert_eq!(next("3\nA", "A"), Next::GiveUp);
    }
}
