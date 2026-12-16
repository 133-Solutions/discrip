mod config;
mod drive;
mod dvd;
mod ffmpeg;
mod log;
mod naming;
mod ps;
mod reader;
mod rip;
mod select;
mod watch;

use config::Config;
use log::Log;
use std::path::Path;
use std::process::exit;

const USAGE: &str = "discrip: rips DVDs' main features to MKV
  discrip            watch the drives and rip what is put in
  discrip status     what each drive is doing
  discrip info PATH  show a disc's (or .iso's) titles and what would be ripped
  discrip name LABEL MINUTES   test how a disc would be named
  discrip rip PATH   rip one disc (or .iso) now, without ejecting it
Settings are environment variables; see README.md.";

fn main() {
    let cfg = Config::from_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => watch::run(cfg),
        ["status"] => {
            for d in &cfg.drives {
                match std::fs::read_to_string(watch::status_file(&cfg, d)) {
                    Ok(s) => print!("{s}"),
                    Err(_) => println!("{d}: nothing yet"),
                }
            }
        }
        ["info", path] => info(&cfg, path),
        ["name", label, minutes] => {
            let log = Log::new("/dev/null".into(), "/dev/null".into(), "name");
            let disc = drive::DiscId { label: label.into(), id: label.into() };
            println!("{}", rip::name_for(&cfg, &log, &disc, minutes.parse().unwrap_or(0.0)));
        }
        ["rip", path] => {
            let log = setup(&cfg, path);
            let Some(disc) = drive::identify(path) else {
                eprintln!("no readable disc at {path}");
                exit(1);
            };
            if let Err(e) = rip::rip(&cfg, &log, path, &disc) {
                log.line(&format!("FAILED {e}"));
                exit(1);
            }
        }
        _ => {
            eprintln!("{USAGE}");
            exit(2);
        }
    }
}

pub fn setup(cfg: &Config, path: &str) -> Log {
    for d in [&cfg.lib, &cfg.work, &cfg.state] {
        if let Err(e) = std::fs::create_dir_all(d) {
            eprintln!("can't create {}: {e}", d.display());
            exit(1);
        }
    }
    let tag = Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    Log::new(cfg.log.clone(), watch::status_file(cfg, path), &tag)
}

fn info(cfg: &Config, path: &str) {
    let disc = drive::identify(path);
    println!("disc: {disc:?}");
    let dvd = match dvd::Dvd::open(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{path}: {e}");
            exit(1);
        }
    };
    let titles = dvd.titles();
    for t in &titles {
        println!(
            "title {}: {} {} {} chapters, {} cells ({} interleaved), {:.2} GB, {} audio, {} subtitles",
            t.number, ffmpeg::hms(t.duration_ms as u64 / 1000), if t.wide { "16:9" } else { "4:3" }, t.chapters,
            t.cells.len(), t.cells.iter().filter(|c| c.interleaved).count(),
            t.sectors() as f64 * 2048.0 / 1e9, t.audio.len(), t.subs.len()
        );
    }
    let Some(t) = select::main_feature(&titles) else { return };
    println!("main feature: title {}", t.number);
    println!("  audio: {:?}\n  subtitles: {:?}", select::audio(t), select::subtitles(t));
    if let Some(d) = disc {
        let log = Log::new("/dev/null".into(), "/dev/null".into(), "info");
        println!("  name: {}", rip::name_for(cfg, &log, &d, t.duration_ms as f64 / 60_000.0));
    }
}
