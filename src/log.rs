//! The log file, and one small status file per drive.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone)]
pub struct Log { file: PathBuf, status: PathBuf, tag: String }

impl Log {
    pub fn new(file: PathBuf, status: PathBuf, tag: &str) -> Log {
        Log { file, status, tag: tag.into() }
    }

    pub fn line(&self, msg: &str) {
        let l = format!("{} {}: {msg}\n", now(), self.tag);
        print!("{l}");
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = f.write_all(l.as_bytes()); // one write, so two drives' lines don't mix
        }
    }

    /// What this drive is doing right now; `discrip status` shows it.
    pub fn status(&self, msg: &str) {
        let tmp = self.status.with_extension("tmp");
        if fs::write(&tmp, format!("{} {}: {msg}\n", now(), self.tag)).is_ok() {
            let _ = fs::rename(&tmp, &self.status);
        }
    }
}

fn now() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}
