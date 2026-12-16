//! Settings: /etc/discrip.conf, with environment variables winning over it.
//! deploy/discrip.conf explains each one.
use std::collections::HashMap;
use std::path::PathBuf;

const KEYS: &[&str] = &[
    "DRIVES", "LIB", "WORK", "STATE", "LOG", "NAMES", "LOOKUP", "CRF", "PRESET", "LANGS", "SURROUND", "RETRIES",
    "MAX_LOST_PERCENT", "WEB",
];
const PRESETS: &[&str] = &[
    "ultrafast", "superfast", "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow",
];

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
    pub crf: u32,
    pub preset: String,
    /// Two-letter codes, the preferred one first.
    pub langs: Vec<String>,
    /// Keep the original surround track beside the stereo one.
    pub surround: bool,
    pub retries: u32,
    /// Give up when more than this share of the film can't be read.
    pub max_lost_percent: u64,
    /// Address and port of the status page; None = off.
    pub web: Option<String>,
}

impl Config {
    pub fn load() -> Result<Config, String> {
        let file = std::env::var("DISCRIP_CONF").unwrap_or_else(|_| "/etc/discrip.conf".into());
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{file}: {e}")),
        };
        let mut set = parse(&text).map_err(|e| format!("{file}: {e}"))?;
        set.extend(KEYS.iter().filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?))));
        Config::from_settings(&set)
    }

    fn from_settings(set: &HashMap<String, String>) -> Result<Config, String> {
        let get = |k: &str, d: &str| set.get(k).filter(|v| !v.is_empty()).cloned().unwrap_or_else(|| d.into());
        let number = |k: &str, d: &str, max: u32| {
            let v = get(k, d);
            v.parse::<u32>().ok().filter(|n| *n <= max).ok_or(format!("{k} must be a number from 0 to {max}, not '{v}'"))
        };
        let yes = |k: &str| match get(k, "1").as_str() {
            "1" => Ok(true),
            "0" => Ok(false),
            v => Err(format!("{k} must be 1 (yes) or 0 (no), not '{v}'")),
        };
        let preset = get("PRESET", "slow");
        if !PRESETS.contains(&preset.as_str()) {
            return Err(format!("PRESET must be one of {}, not '{preset}'", PRESETS.join(", ")));
        }
        let langs: Vec<String> = get("LANGS", "en").split_whitespace().map(str::to_lowercase).collect();
        if let Some(l) = langs.iter().find(|l| l.len() != 2 || !l.chars().all(|c| c.is_ascii_lowercase())) {
            return Err(format!("LANGS takes two-letter codes such as 'en fr', not '{l}'"));
        }
        let state = PathBuf::from(get("STATE", "/var/lib/discrip"));
        Ok(Config {
            drives: get("DRIVES", "/dev/sr0 /dev/sr1").split_whitespace().map(String::from).collect(),
            lib: get("LIB", "/mnt/media/movies").into(),
            work: get("WORK", "/mnt/media/.ripping").into(),
            log: get("LOG", "/var/log/discrip.log").into(),
            names: set.get("NAMES").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| state.join("names.txt")),
            state,
            lookup: yes("LOOKUP")?,
            crf: number("CRF", "18", 51)?,
            preset,
            langs,
            surround: yes("SURROUND")?,
            retries: number("RETRIES", "3", 100)?,
            max_lost_percent: number("MAX_LOST_PERCENT", "5", 100)?.into(),
            web: Some(get("WEB", "127.0.0.1:8765")).filter(|w| w != "off"),
        })
    }
}

/// KEY=VALUE lines; # starts a comment line; quotes round a value are optional.
fn parse(text: &str) -> Result<HashMap<String, String>, String> {
    text.lines().enumerate()
        .map(|(i, l)| (i + 1, l.trim()))
        .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'))
        .map(|(n, l)| {
            let (k, v) = l.split_once('=').ok_or(format!("line {n} isn't KEY=VALUE: '{l}'"))?;
            let (k, v) = (k.trim(), v.trim());
            if !KEYS.contains(&k) {
                return Err(format!("line {n}: there's no setting called '{k}'"));
            }
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
            Ok((k.to_string(), v.to_string()))
        }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Result<Config, String> { Config::from_settings(&parse(text)?) }

    #[test]
    fn defaults_and_values() {
        let c = load("").unwrap();
        assert_eq!((c.crf, c.preset.as_str(), c.surround), (18, "slow", true));
        assert_eq!(c.langs, ["en"]);
        let c = load("# hi\n CRF = 20\nLIB=\"/my films\"\nLANGS=fr EN\nWEB=off\nSURROUND=0\nPRESET=\n").unwrap();
        assert_eq!((c.crf, c.lib.to_str().unwrap(), c.web, c.surround), (20, "/my films", None, false));
        assert_eq!(c.langs, ["fr", "en"]);
        assert_eq!(c.preset, "slow", "empty means default");
    }

    #[test]
    fn mistakes_are_named() {
        for (text, want) in [
            ("CRF=best", "CRF must be"), ("CRF=52", "CRF must be"), ("PRESET=quick", "PRESET must be"),
            ("LANGS=english", "two-letter"), ("QUALITY=1", "no setting called 'QUALITY'"), ("\nhello", "line 2"),
            ("LOOKUP=yes", "LOOKUP must be"),
        ] {
            let e = load(text).unwrap_err();
            assert!(e.contains(want), "{text}: {e}");
        }
    }

    #[test]
    fn shipped_file_is_the_defaults() {
        let shipped = load(include_str!("../deploy/discrip.conf")).unwrap();
        assert_eq!(format!("{shipped:?}"), format!("{:?}", load("").unwrap()));
    }
}
