//! Every rip there's been, one JSON object per line in STATE/history.jsonl.
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// When it ended, in seconds since 1970.
    pub time: u64,
    pub name: String,
    /// The disc's own label, and its identity.
    pub label: String,
    pub disc: String,
    pub drive: String,
    pub film_seconds: u64,
    /// 0 = the film was already in the library.
    pub rip_seconds: u64,
    pub path: String,
    pub bytes: u64,
    pub damaged_spots: usize,
    pub lost_percent: f64,
    /// Why it failed; empty = it worked.
    pub error: String,
}

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

pub fn file(cfg: &Config) -> PathBuf { cfg.state.join("history.jsonl") }

pub fn add(file: &Path, e: &Entry) -> std::io::Result<()> {
    let cut = fs::read(file).is_ok_and(|t| t.last().is_some_and(|b| *b != b'\n')); // a power cut mid-line
    let line = format!("{}{}\n", if cut { "\n" } else { "" }, serde_json::to_string(e)?);
    let mut f = OpenOptions::new().create(true).append(true).open(file)?;
    f.write_all(line.as_bytes())?;
    f.sync_data()
}

/// Oldest first. A line that can't be read is skipped.
pub fn all(file: &Path) -> Vec<Entry> {
    let text = fs::read(file).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The film ripped from this very disc, if it's still where it was put.
pub fn ripped(file: &Path, disc: &str) -> Option<Entry> {
    all(file).into_iter().rev().find(|e| e.disc == disc && e.error.is_empty() && Path::new(&e.path).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_discs() {
        let dir = std::env::temp_dir().join(format!("discrip-history-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (f, film) = (dir.join("h"), dir.join("a.mkv"));
        let e = Entry { name: "A".into(), disc: "D".into(), path: film.to_string_lossy().into(), ..Default::default() };
        assert!(all(&f).is_empty());
        add(&f, &e).unwrap();
        assert_eq!(ripped(&f, "D"), None, "the film is gone");
        fs::write(&film, "x").unwrap();
        assert_eq!(ripped(&f, "D"), Some(e.clone()));
        assert_eq!(ripped(&f, "other"), None);
        OpenOptions::new().append(true).open(&f).unwrap().write_all(b"{\"name\":\"cut").unwrap();
        add(&f, &Entry { error: "bad".into(), ..e.clone() }).unwrap();
        let names: Vec<_> = all(&f).into_iter().map(|e| e.error).collect();
        assert_eq!(names, ["", "bad"], "the cut-off line is skipped, the next one isn't");
        assert!(ripped(&f, "D").is_some());
        fs::remove_dir_all(&dir).unwrap();
    }
}
