//! The log file, and one small JSON status file per drive.
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone)]
pub struct Log { file: PathBuf, status: PathBuf, tag: String }

/// What a drive is doing right now; `discrip status` and the web page show it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub time: u64,
    pub drive: String,
    pub text: String,
    pub film: Option<String>,
    pub percent: Option<f64>,
    pub fps: Option<f64>,
    pub seconds_left: Option<u64>,
}

impl Log {
    pub fn new(file: PathBuf, status: PathBuf, tag: &str) -> Log {
        Log { file, status, tag: tag.into() }
    }

    pub fn line(&self, msg: &str) {
        let l = format!("{} {}: {msg}\n", local(crate::history::now()), self.tag);
        print!("{l}");
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = f.write_all(l.as_bytes()); // one write, so two drives' lines don't mix
        }
    }

    pub fn status(&self, msg: &str) { self.show(Status { text: msg.into(), ..Default::default() }) }

    pub fn show(&self, s: Status) {
        let s = Status { time: crate::history::now(), drive: self.tag.clone(), ..s };
        let tmp = self.status.with_extension("tmp");
        if fs::write(&tmp, serde_json::to_string(&s).unwrap_or_default()).is_ok() {
            let _ = fs::rename(&tmp, &self.status);
        }
    }
}

/// "2026-01-31 18:05:00" in the machine's time zone.
pub fn local(secs: u64) -> String {
    unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}
