//! Settings, all from environment variables. The first five are the old
//! autorip.sh's, so its service files carry over.
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub drives: Vec<String>,
    pub lib: PathBuf,
    pub work: PathBuf,
    pub state: PathBuf,
    pub log: PathBuf,
    /// "LABEL = Title (Year)" lines, for discs the lookup gets wrong.
    pub names: PathBuf,
    pub lookup: bool,
    pub crf: String,
    pub preset: String,
    pub retries: u32,
    /// Give up when more than this share of the film can't be read.
    pub max_lost_percent: u64,
}

impl Config {
    pub fn from_env() -> Config {
        let var = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into());
        let state = PathBuf::from(var("STATE", "/var/lib/discrip"));
        Config {
            drives: var("DRIVES", "/dev/sr0 /dev/sr1").split_whitespace().map(String::from).collect(),
            lib: var("LIB", "/mnt/media/movies").into(),
            work: var("WORK", "/mnt/media/.ripping").into(),
            log: var("LOG", "/var/log/discrip.log").into(),
            names: std::env::var("NAMES").map(PathBuf::from).unwrap_or_else(|_| state.join("names.txt")),
            state,
            lookup: var("LOOKUP", "1") != "0",
            crf: var("CRF", "18"),
            preset: var("PRESET", "slow"),
            retries: var("RETRIES", "3").parse().unwrap_or(3),
            max_lost_percent: var("MAX_LOST_PERCENT", "5").parse().unwrap_or(5),
        }
    }
}
