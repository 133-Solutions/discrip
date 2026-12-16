//! The status page: what the drives are doing and everything ripped so far.
//! It can only be looked at. GET is all it answers, and nothing in the request
//! but the path is used.
use crate::config::Config;
use crate::log::Log;
use crate::{history, watch};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("page.html");
const MAX_CONNECTIONS: usize = 16;

pub fn serve(cfg: &Config) {
    let Some(addr) = &cfg.web else { return };
    let log = Log::new(cfg.log.clone(), "/dev/null".into(), "web");
    let mut told = false;
    let listener = loop {
        match TcpListener::bind(addr) {
            Ok(l) => break l,
            Err(e) if !told => log.line(&format!("can't open the status page on {addr}: {e}; still trying")),
            Err(_) => {}
        }
        told = true;
        std::thread::sleep(Duration::from_secs(30)); // the network may not be up yet
    };
    log.line(&format!("status page on http://{addr}/"));
    let open = Arc::new(AtomicUsize::new(0));
    for c in listener.incoming() {
        let Ok(c) = c else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        if open.load(Ordering::Relaxed) >= MAX_CONNECTIONS { continue; }
        let (cfg, busy) = (cfg.clone(), Open::new(&open));
        std::thread::spawn(move || {
            let _busy = busy;
            let _ = answer(&cfg, c);
        });
    }
}

/// Counts a connection until it's dropped, panic or not.
struct Open(Arc<AtomicUsize>);
impl Open {
    fn new(n: &Arc<AtomicUsize>) -> Open {
        n.fetch_add(1, Ordering::Relaxed);
        Open(n.clone())
    }
}
impl Drop for Open {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::Relaxed); }
}

fn answer(cfg: &Config, mut c: TcpStream) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(5)))?;
    c.set_write_timeout(Some(Duration::from_secs(10)))?;
    let (mut req, mut buf, start) = (Vec::new(), [0u8; 2048], Instant::now());
    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = c.read(&mut buf)?;
        if n == 0 || req.len() > 16_384 || start.elapsed() > Duration::from_secs(10) { return Ok(()); }
        req.extend_from_slice(&buf[..n]);
    }
    let (status, kind, body) = route(&String::from_utf8_lossy(&req), || state(cfg).to_string());
    write!(
        c, "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
        X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'none'; \
        style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; img-src data:\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    c.write_all(body.as_bytes())
}

fn route(req: &str, state: impl Fn() -> String) -> (&'static str, &'static str, String) {
    let mut first = req.lines().next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    match (method, path.split('?').next().unwrap_or("")) {
        ("GET", "/") => ("200 OK", "text/html", PAGE.into()),
        ("GET", "/api/state") => ("200 OK", "application/json", state()),
        ("GET", _) => ("404 Not Found", "text/plain", "not found\n".into()),
        _ => ("405 Method Not Allowed", "text/plain", "only GET\n".into()),
    }
}

fn state(cfg: &Config) -> Value {
    let mut past = history::all(&history::file(cfg));
    past.reverse();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "now": history::now(),
        "drives": watch::statuses(cfg),
        "history": past,
        "free_bytes": free_bytes(cfg),
        "settings": {
            "library": cfg.lib, "crf": cfg.crf, "preset": cfg.preset, "languages": cfg.langs,
            "surround": cfg.surround, "lookup": cfg.lookup,
        },
    })
}

fn free_bytes(cfg: &Config) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(cfg.lib.as_os_str().as_bytes()).ok()?;
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut s) == 0).then(|| s.f_bavail * s.f_frsize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_two_pages() {
        let get = |req| route(req, || "{}".into());
        assert_eq!(get("GET / HTTP/1.1\r\n").1, "text/html");
        assert_eq!(get("GET /api/state?x=1 HTTP/1.1\r\n").2, "{}");
        assert!(get("GET /../etc/passwd HTTP/1.1\r\n").0.starts_with("404"));
        assert!(get("POST / HTTP/1.1\r\n").0.starts_with("405"));
        assert!(get("").0.starts_with("405"));
    }
}
