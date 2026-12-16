//! From a disc label such as HOTEL_TRANSYLVANIA_3 to "Hotel Transylvania 3 -
//! Summer Vacation (2018)", the form Jellyfin matches best.
//!
//! Order: a line in the names file, then Wikidata (no account or key needed;
//! only the cleaned label is sent), then the tidied label by itself.
use serde_json::Value;
use std::time::Duration;

/// Words studios add to labels that aren't part of the title.
const NOISE: &[&str] = &[
    "dvd", "dvdvideo", "video", "disc", "disc1", "disc2", "disk", "d1", "d2", "ws", "fs", "widescreen", "fullscreen",
    "16x9", "4x3", "ntsc", "pal", "r1", "r2", "dolby", "se",
];

/// "HOTEL_TRANSYLVANIA_3" -> "Hotel Transylvania 3"; None if nothing useful is left.
pub fn clean_label(label: &str) -> Option<String> {
    let spaced: String = label.chars().map(|c| if c == '_' || c == '.' || c.is_whitespace() { ' ' } else { c }).collect();
    let mut words: Vec<String> = spaced.split_whitespace().map(str::to_lowercase).collect();
    // Noise only comes at the end; "Disc" could start a real title.
    while words.last().is_some_and(|w| {
        NOISE.contains(&w.as_str())
    }) || words.len() >= 2 && {
        let n = words.len();
        words[n - 1].parse::<u8>().is_ok() && matches!(words[n - 2].as_str(), "disc" | "disk" | "side")
    } {
        words.pop();
    }
    if words.is_empty() {
        return None;
    }
    Some(words.iter().map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" "))
}

/// Safe as a file and folder name on Linux and Windows.
pub fn sanitize(name: &str) -> String {
    let s = name.replace(": ", " - ").replace(['/', '\\', ':', '|'], "-");
    let s: String = s.chars().filter(|c| !c.is_control() && !"<>\"?*".contains(*c)).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.trim_matches(|c| c == '.' || c == ' ').to_string()
}

/// Names file: one "LABEL = Title (Year)" per line, # for comments.
pub fn from_names_file(text: &str, label: &str) -> Option<String> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(label.trim()))
        .map(|(_, v)| sanitize(v))
        .filter(|v| !v.is_empty())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Film {
    pub names: Vec<String>,
    pub year: u32,
    pub minutes: Option<f64>,
}

/// Only letters and digits, so spacing and punctuation don't matter.
fn squash(s: &str) -> String {
    s.replace('&', "and").chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The same film by name, whatever the punctuation ("3 - Summer" and "3 Summer").
pub fn same(a: &str, b: &str) -> bool {
    a == b || !squash(a).is_empty() && squash(a) == squash(b)
}

/// Films among Wikidata entities, in the order of `ids`.
pub fn parse_entities(json: &Value, ids: &[String]) -> Vec<Film> {
    ids.iter().filter_map(|id| {
        let e = &json["entities"][id];
        let desc = e["descriptions"]["en"]["value"].as_str().unwrap_or("").to_lowercase();
        if !desc.contains("film") || ["series", "game", "soundtrack", "character", "album"].iter().any(|w| desc.contains(w)) {
            return None;
        }
        // Titles that are the same in every language are stored once, under "mul".
        let mut names: Vec<String> = ["en", "mul"].iter()
            .filter_map(|l| e["labels"][l]["value"].as_str().map(String::from)).collect();
        names.extend(["en", "mul"].iter().flat_map(|l| e["aliases"][l].as_array().into_iter().flatten())
            .filter_map(|a| a["value"].as_str().map(String::from)));
        if names.is_empty() {
            return None;
        }
        let values = |p: &str| e["claims"][p].as_array().cloned().unwrap_or_default().into_iter()
            .map(|c| c["mainsnak"]["datavalue"]["value"].clone()).collect::<Vec<_>>();
        let year = values("P577").iter()
            .filter_map(|v| v["time"].as_str()?.get(1..5)?.parse().ok()).min()?;
        let minutes = values("P2047").iter()
            .filter(|v| v["unit"].as_str().is_some_and(|u| u.ends_with("/Q7727")))
            .find_map(|v| v["amount"].as_str()?.trim_start_matches('+').parse().ok());
        Some(Film { names, year, minutes })
    }).collect()
}

/// The film that fits the label and running time, or None if unsure.
/// A wrong name is worse than a plain one.
pub fn choose(films: &[Film], title: &str, disc_minutes: f64) -> Option<String> {
    let want = squash(title);
    let mut scored: Vec<(i32, &Film)> = films.iter().filter_map(|f| {
        let exact = f.names.iter().any(|n| squash(n) == want);
        let starts = want.len() >= 4 && f.names.iter().any(|n| squash(n).starts_with(&want));
        // PAL discs run 4% fast.
        let off = f.minutes.map(|m| (m - disc_minutes).abs().min((m * 24.0 / 25.0 - disc_minutes).abs()));
        let time = match off {
            Some(d) if d <= 4.0 => 3,
            Some(d) if d <= 10.0 => 1,
            Some(d) if d > 25.0 => return None,
            Some(_) => -1,
            None => 0,
        };
        match (exact, starts) {
            (true, _) => Some((4 + time, f)),
            (_, true) if time >= 0 => Some((1 + time, f)),
            _ => None,
        }
    }).collect();
    scored.sort_by_key(|(s, _)| -s);
    let (best, film) = *scored.first()?;
    if scored.iter().skip(1).any(|(s, f)| *s == best && f.year != film.year) {
        return None; // a remake we can't tell apart
    }
    Some(sanitize(&format!("{} ({})", film.names[0], film.year)))
}

fn get(params: &[(&str, &str)]) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20))
        .user_agent(concat!("discrip/", env!("CARGO_PKG_VERSION"), " (DVD title lookup)")).build();
    let mut tries = 0;
    loop {
        tries += 1;
        let mut r = agent.get("https://www.wikidata.org/w/api.php").query("format", "json");
        for (k, v) in params {
            r = r.query(k, v);
        }
        let wait = match r.call() {
            Ok(r) => return serde_json::from_str(&r.into_string().map_err(|e| e.to_string())?).map_err(|e| e.to_string()),
            Err(e) if tries == 4 => return Err(match e {
                ureq::Error::Status(code, _) => format!("Wikidata answered {code}"),
                ureq::Error::Transport(t) => format!("no connection to Wikidata: {}", t.kind()),
            }),
            // Asked too fast, or it's busy: it says how long to wait.
            Err(ureq::Error::Status(_, r)) => r.header("retry-after").and_then(|v| v.parse().ok()).unwrap_or(20).min(90),
            Err(_) => 20,
        };
        std::thread::sleep(Duration::from_secs(wait));
    }
}

pub fn wikidata(title: &str, disc_minutes: f64) -> Result<Option<String>, String> {
    let mut ids: Vec<String> = Vec::new();
    let r = get(&[("action", "wbsearchentities"), ("search", title), ("language", "en"), ("limit", "20")])?;
    ids.extend(r["search"].as_array().into_iter().flatten().filter_map(|e| e["id"].as_str().map(String::from)));
    // Full-text search limited to films, for titles buried under namesakes.
    let q = format!("{title} haswbstatement:P31=Q11424");
    let r = get(&[("action", "query"), ("list", "search"), ("srsearch", &q), ("srlimit", "15")])?;
    for e in r["query"]["search"].as_array().into_iter().flatten() {
        if let Some(id) = e["title"].as_str() {
            if !ids.iter().any(|x| x == id) {
                ids.push(id.into());
            }
        }
    }
    if ids.is_empty() {
        return Ok(None);
    }
    let r = get(&[
        ("action", "wbgetentities"), ("ids", &ids.join("|")), ("languages", "en|mul"),
        ("props", "labels|aliases|descriptions|claims"),
    ])?;
    Ok(choose(&parse_entities(&r, &ids), title, disc_minutes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn labels() {
        for (label, want) in [
            ("HOTEL_TRANSYLVANIA_3", Some("Hotel Transylvania 3")),
            ("MY_BIG_FAT_GREEK_WEDDING", Some("My Big Fat Greek Wedding")),
            ("ALIEN_DISC_1", Some("Alien")),
            ("CARS_WS", Some("Cars")),
            ("MATRIX_16X9_NTSC", Some("Matrix")),
            ("APOLLO_13", Some("Apollo 13")),
            ("DVD_VIDEO", None),
            ("", None),
        ] {
            assert_eq!(clean_label(label).as_deref(), want, "{label}");
        }
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(sanitize("Hotel Transylvania 3: Summer Vacation (2018)"), "Hotel Transylvania 3 - Summer Vacation (2018)");
        assert_eq!(sanitize("Face/Off (1997)"), "Face-Off (1997)");
        assert_eq!(sanitize("What?  \"Yes\"..."), "What Yes");
        assert_eq!(sanitize("../../etc"), "-..-etc");
    }

    #[test]
    fn names_file_wins_and_ignores_case() {
        let t = "# mine\nMBFGW = My Big Fat Greek Wedding (2002)\nEMPTY =\n";
        assert_eq!(from_names_file(t, "mbfgw").as_deref(), Some("My Big Fat Greek Wedding (2002)"));
        assert_eq!(from_names_file(t, "EMPTY"), None);
        assert_eq!(from_names_file(t, "OTHER"), None);
    }

    fn film(name: &str, year: u32, minutes: Option<f64>) -> Film {
        Film { names: vec![name.into()], year, minutes }
    }

    #[test]
    fn running_time_tells_remakes_apart() {
        let f = [film("The Lion King", 2019, Some(118.0)), film("The Lion King", 1994, Some(88.0))];
        assert_eq!(choose(&f, "The Lion King", 88.5).as_deref(), Some("The Lion King (1994)"));
        let f = [film("The Lion King", 2019, None), film("The Lion King", 1994, None)];
        assert_eq!(choose(&f, "The Lion King", 88.5), None);
    }

    #[test]
    fn punctuation_does_not_make_a_new_film() {
        assert!(same("Hotel Transylvania 3 - Summer Vacation (2018)", "Hotel Transylvania 3 Summer Vacation (2018)"));
        assert!(!same("The Lion King (1994)", "The Lion King (2019)"));
        assert!(!same("...", "?"));
    }

    #[test]
    fn partial_and_exact_matches() {
        let f = [film("Hotel Transylvania 3: Summer Vacation", 2018, Some(97.0))];
        assert_eq!(choose(&f, "Hotel Transylvania 3", 97.4).as_deref(), Some("Hotel Transylvania 3 - Summer Vacation (2018)"));
        let f = [film("Hotel Transylvania 2", 2015, Some(89.0)), film("Hotel Transylvania", 2012, Some(91.0))];
        assert_eq!(choose(&f, "Hotel Transylvania", 91.0).as_deref(), Some("Hotel Transylvania (2012)"));
        assert_eq!(choose(&[film("Something Else", 2000, Some(91.0))], "Hotel Transylvania", 91.0), None);
        assert_eq!(choose(&[film("Alien", 1979, Some(117.0))], "Alien", 45.0), None);
    }

    #[test]
    fn wikidata_entities() {
        let claim = |v: Value| json!([{"mainsnak": {"datavalue": {"value": v}}}]);
        let j = json!({"entities": {
            "Q1": {"descriptions": {"en": {"value": "2018 video game"}}, "labels": {"en": {"value": "X"}}},
            "Q2": {"descriptions": {"en": {"value": "2018 animated film"}}, "labels": {"mul": {"value": "X"}},
                "aliases": {"en": [{"value": "Y"}]},
                "claims": {"P577": claim(json!({"time": "+2018-06-30T00:00:00Z"})),
                    "P2047": claim(json!({"amount": "+97", "unit": "http://www.wikidata.org/entity/Q7727"}))}}
        }});
        let films = parse_entities(&j, &["Q1".into(), "Q2".into()]);
        assert_eq!(films, [Film { names: vec!["X".into(), "Y".into()], year: 2018, minutes: Some(97.0) }]);
    }
}
