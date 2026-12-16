//! Watching the drives. Each has its own thread, so two discs rip at once.
use crate::config::Config;
use crate::drive::{self, Status};
use crate::history;
use crate::log::{Log, Status as Shown};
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

/// What every drive is doing, as last written down.
pub fn statuses(cfg: &Config) -> Vec<Shown> {
    cfg.drives.iter().map(|d| {
        fs::read_to_string(status_file(cfg, d)).ok().and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| Shown { drive: slot(d), text: "nothing yet".into(), ..Default::default() })
    }).collect()
}

pub fn run(cfg: Config) {
    if cfg.web.is_some() {
        let cfg = cfg.clone();
        std::thread::spawn(move || crate::web::serve(&cfg));
    }
    let threads: Vec<_> = cfg.drives.iter().cloned().map(|dev| {
        let cfg = cfg.clone();
        std::thread::spawn(move || {
            let log = crate::setup(&cfg, &dev);
            log.line("watching");
            let mut unreadable = 0;
            loop {
                if drive::exists(&dev) {
                    poll(&cfg, &log, &dev, &mut unreadable);
                } else {
                    log.status("no drive here");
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
            // Putting a failed disc back in tries it again. A finished one is
            // remembered: some trays close by themselves after a few minutes,
            // and would otherwise be opened again all day.
            if !fs::read_to_string(&marker).is_ok_and(|m| m.starts_with("ripped\n")) {
                let _ = fs::remove_file(&marker);
            }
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
    let text = fs::read_to_string(&marker).unwrap_or_default();
    let starts = match next(&text, &disc.id, || history::ripped(&history::file(cfg), &disc.id).is_some()) {
        Next::Skip => {
            if text.starts_with("ripped\n") {
                log.status("already ripped; take the disc out");
            }
            return;
        }
        Next::GiveUp => {
            let error = format!("cut short {MAX_STARTS} times; left alone");
            log.line(&format!("'{}' was {error}", disc.label));
            log.status("failed; see the log");
            let _ = history::add(&history::file(cfg), &history::Entry {
                time: history::now(), name: disc.label.clone(), label: disc.label.clone(), disc: disc.id.clone(),
                drive: dev.into(), error, ..Default::default()
            });
            let _ = fs::write(&marker, format!("done\n{}", disc.id));
            return;
        }
        Next::Start(n) => n,
    };
    let _ = fs::write(&marker, format!("{starts}\n{}", disc.id));
    log.status(&format!("starting '{}'", disc.label));
    let result = catch_unwind(AssertUnwindSafe(|| rip::rip(cfg, log, dev, &disc)))
        .unwrap_or_else(|_| Err("a bug in discrip; see journalctl -u discrip".into()));
    let ripped = history::ripped(&history::file(cfg), &disc.id).is_some();
    let _ = fs::write(&marker, format!("{}\n{}", if ripped { "ripped" } else { "done" }, disc.id));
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

/// The marker file holds "ripped", "done" or the number of starts, then the
/// disc's id. A ripped disc starts again only if its film has gone.
fn next(marker: &str, id: &str, have_film: impl Fn() -> bool) -> Next {
    match marker.split_once('\n') {
        Some((state, m)) if m == id => match state.parse::<u32>() {
            Err(_) if state == "ripped" && !have_film() => Next::Start(1),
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
        let go = |marker, id| next(marker, id, || true);
        assert_eq!(go("", "A"), Next::Start(1));
        assert_eq!(go("done\nB", "A"), Next::Start(1));
        assert_eq!(go("done\nA", "A"), Next::Skip);
        assert_eq!(go("1\nA", "A"), Next::Start(2));
        assert_eq!(go("3\nA", "A"), Next::GiveUp);
        assert_eq!(go("ripped\nA", "A"), Next::Skip);
        assert_eq!(go("ripped\nB", "A"), Next::Start(1));
        assert_eq!(next("ripped\nA", "A", || false), Next::Start(1), "the film was deleted");
    }
}
