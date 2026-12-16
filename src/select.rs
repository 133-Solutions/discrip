//! Choosing what to rip: the main feature and its tracks in the wanted languages.
use crate::dvd::{Audio, Subtitle, Title};

/// Titles within this much of the longest count as equally long.
const TIE_MS: i64 = 2_000;

/// The longest title. Copy protection can list fake titles that claim hours but
/// hold almost no data, so those only count if there is nothing else. Among
/// equals, widescreen wins (some discs carry both shapes), then more chapters,
/// then the lowest number.
pub fn main_feature(titles: &[Title]) -> Option<&Title> {
    let real: Vec<&Title> = titles.iter().filter(|t| !looks_fake(t)).collect();
    let pool = if real.is_empty() { titles.iter().collect() } else { real };
    let longest = pool.iter().map(|t| t.duration_ms).max()?;
    pool.into_iter()
        .filter(|t| t.duration_ms >= longest - TIE_MS && !t.cells.is_empty())
        .max_by_key(|t| (t.wide, t.chapters, std::cmp::Reverse(t.number)))
}

/// Under 300 kbit/s is not a film; the lowest DVD audio track alone is 192.
fn looks_fake(t: &Title) -> bool {
    t.duration_ms <= 0 || t.sectors() * 2048 * 8 / (t.duration_ms as u64) < 300
}

/// The first track in the most wanted language that isn't a commentary, else a
/// commentary, else the first track.
pub fn audio<'a>(t: &'a Title, langs: &[String]) -> Option<&'a Audio> {
    let find = |ok: fn(&Audio) -> bool| langs.iter().find_map(|l| t.audio.iter().find(|a| a.lang == *l && ok(a)));
    find(|a| !matches!(a.ext, 2..=4)).or_else(|| find(|_| true)).or_else(|| t.audio.first())
}

/// Every track in the wanted languages except commentaries, best language first.
pub fn subtitles<'a>(t: &'a Title, langs: &[String]) -> Vec<&'a Subtitle> {
    let mut v: Vec<&Subtitle> = Vec::new();
    for s in langs.iter().flat_map(|l| t.subs.iter().filter(move |s| s.lang == *l && s.ext < 13)) {
        if !v.iter().any(|x| x.id == s.id) {
            v.push(s);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dvd::{AudioFormat, Cell};

    fn title(number: u32, secs: i64, mbit: u64) -> Title {
        let sectors = secs as u64 * mbit * 1_000_000 / 8 / 2048;
        Title {
            number,
            duration_ms: secs * 1000,
            cells: vec![Cell { first: 0, last: sectors as u32, ..Default::default() }],
            chapters: 10,
            ..Default::default()
        }
    }

    fn pick(t: &[Title]) -> u32 { main_feature(t).unwrap().number }

    #[test]
    fn longest_wins() {
        assert_eq!(pick(&[title(1, 300, 5), title(2, 5800, 5), title(3, 900, 5)]), 2);
    }

    #[test]
    fn widescreen_wins_a_tie() {
        // Some discs carry 16:9 and 4:3 versions of the same length.
        let mut t = [title(1, 5690, 5), title(2, 5690, 5)];
        t[1].wide = true;
        assert_eq!(pick(&t), 2);
        t[0].wide = true;
        assert_eq!(pick(&t), 1);
    }

    #[test]
    fn fake_long_title_is_ignored() {
        let mut fake = title(1, 35_000, 5);
        fake.cells[0].last = 100;
        assert_eq!(pick(&[fake.clone(), title(2, 5800, 5)]), 2);
        assert_eq!(pick(&[fake]), 1);
    }

    #[test]
    fn no_titles() {
        assert!(main_feature(&[]).is_none());
    }

    fn a(id: u8, lang: &str, ext: u8) -> Audio {
        Audio { id, format: AudioFormat::Ac3, channels: 6, lang: lang.into(), ext }
    }

    fn langs(s: &str) -> Vec<String> { s.split(' ').map(String::from).collect() }

    #[test]
    fn audio_without_commentary() {
        let mut t = title(1, 100, 5);
        t.audio = vec![a(0x80, "fr", 1), a(0x81, "en", 3), a(0x82, "en", 1)];
        assert_eq!(audio(&t, &langs("en")).unwrap().id, 0x82);
        assert_eq!(audio(&t, &langs("fr en")).unwrap().id, 0x80);
        assert_eq!(audio(&t, &langs("de en")).unwrap().id, 0x82);
        t.audio = vec![a(0x80, "fr", 1), a(0x81, "es", 1)];
        assert_eq!(audio(&t, &langs("en")).unwrap().id, 0x80);
        t.audio.clear();
        assert!(audio(&t, &langs("en")).is_none());
    }

    #[test]
    fn subtitles_without_commentary_or_repeats() {
        let mut t = title(1, 100, 5);
        let s = |id, lang: &str, ext| Subtitle { id, lang: lang.into(), ext };
        t.subs = vec![s(0x20, "en", 1), s(0x21, "fr", 1), s(0x22, "en", 5), s(0x20, "en", 1), s(0x23, "en", 13)];
        let ids = |l| subtitles(&t, &langs(l)).iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids("en"), [0x20, 0x22]);
        assert_eq!(ids("fr en"), [0x21, 0x20, 0x22]);
    }
}
