//! Checks the text of a subtitle track: sound descriptions left in it
//! (SDH), the wrong language, spelling mistakes (hunspell) and whether its
//! lines line up with the other language's lines.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Serialize;
use tokio::io::AsyncWriteExt;

use crate::subfix::{clean_sdh, Cue};

/// Above this share of misspelled words a track counts as badly spelled.
pub const BAD_SPELLING: f64 = 0.02;
/// Below this share of lines that meet a line of the other language, the
/// translation doesn't belong to this film (or this cut of it).
pub const POOR_MATCH: f64 = 0.5;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Quality {
    /// Lines with sound descriptions, speaker names or music notes.
    pub sdh_lines: usize,
    /// "en" or "sv": which language the words look like.
    pub looks_like: Option<&'static str>,
    pub words: usize,
    pub misspelled: usize,
    /// The most common misspellings, most frequent first.
    pub examples: Vec<String>,
    /// Share of lines that overlap a line of the other language.
    pub match_other: Option<f64>,
}

impl Quality {
    pub fn spelling_ratio(&self) -> f64 {
        if self.words == 0 { 0.0 } else { self.misspelled as f64 / self.words as f64 }
    }
    pub fn badly_spelled(&self) -> bool {
        self.words >= 200 && self.spelling_ratio() > BAD_SPELLING
    }
    pub fn poor_match(&self) -> bool {
        self.match_other.is_some_and(|m| m < POOR_MATCH)
    }
    pub fn wrong_language(&self, code: &str) -> bool {
        self.looks_like.is_some_and(|l| l != code)
    }
    /// Lower is better: what a replacement has to beat.
    pub fn score(&self) -> f64 {
        self.spelling_ratio() + if self.poor_match() { 1.0 } else { 0.0 }
    }
}

static TAGS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"<[^>]*>|\{[^}]*\}").unwrap());
static WORD: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[\p{L}][\p{L}']*").unwrap());

/// Lines that still carry hearing-impaired extras.
pub fn sdh_lines(cues: &[Cue]) -> usize {
    cues.iter()
        .filter(|c| {
            let cleaned = clean_sdh(std::slice::from_ref(*c));
            match cleaned.first() {
                None => true,
                Some(k) => k.text.trim() != c.text.trim(),
            }
        })
        .count()
}

const EN: &[&str] = &["the", "you", "and", "is", "it", "to", "of", "what", "that", "this", "have", "with", "are", "was", "don't", "i'm", "we", "he", "she", "they"];
const SV: &[&str] = &["och", "det", "är", "jag", "du", "inte", "att", "en", "på", "vi", "har", "vad", "som", "med", "för", "han", "hon", "kan", "ska", "här"];

/// Curly apostrophes as straight ones: "don’t" is one word, spelled right.
fn straight(t: &str) -> String {
    t.replace(['\u{2019}', '\u{2018}'], "'")
}

/// Which language the words look like, by its commonest words.
pub fn language(cues: &[Cue]) -> Option<&'static str> {
    // Words Norwegian and Danish don't share with Swedish.
    const ONLY_SV: &[&str] = &["och", "är", "jag", "inte", "att", "för", "här", "vad"];
    let (mut en, mut sv, mut only_sv, mut all) = (0usize, 0usize, 0usize, 0usize);
    for c in cues {
        for w in WORD.find_iter(&TAGS.replace_all(&straight(&c.text), "")) {
            let w = w.as_str().to_lowercase();
            all += 1;
            if EN.contains(&w.as_str()) {
                en += 1;
            }
            if SV.contains(&w.as_str()) {
                sv += 1;
            }
            if ONLY_SV.contains(&w.as_str()) {
                only_sv += 1;
            }
        }
    }
    if all < 100 {
        return None;
    }
    if en > sv * 2 && en * 20 > all {
        Some("en")
    } else if sv > en * 2 && sv * 20 > all && only_sv * 3 > sv {
        Some("sv")
    } else {
        None
    }
}

/// Share of `a`'s lines that overlap in time with a line of `b`.
pub fn overlap(a: &[Cue], b: &[Cue]) -> Option<f64> {
    if a.len() < 20 || b.len() < 20 {
        return None;
    }
    let mut j = 0;
    let mut hit = 0;
    for c in a {
        while j < b.len() && b[j].end < c.start {
            j += 1;
        }
        let mut k = j;
        while k < b.len() && b[k].start <= c.end {
            let o = c.end.min(b[k].end) - c.start.max(b[k].start);
            if o * 2 >= (c.end - c.start).min(b[k].end - b[k].start).max(1) {
                hit += 1;
                break;
            }
            k += 1;
        }
    }
    Some(hit as f64 / a.len() as f64)
}

/// Misspelled words, per hunspell. Words with a capital letter are left
/// out: names and places are rarely in a dictionary.
pub async fn spelling(cues: &[Cue], code: &str) -> anyhow::Result<(usize, Vec<(String, usize)>)> {
    let dict = match code {
        "en" => "en_US",
        "sv" => "sv_SE",
        _ => anyhow::bail!("no dictionary for {code}"),
    };
    let mut words = Vec::new();
    for c in cues {
        let clean = clean_sdh(std::slice::from_ref(c));
        let text = clean.first().map(|k| straight(&k.text)).unwrap_or_default();
        for w in WORD.find_iter(&TAGS.replace_all(&text, "")) {
            let w = w.as_str().trim_matches('\'');
            if w.chars().count() < 2 || w.chars().any(|ch| ch.is_uppercase()) {
                continue;
            }
            words.push(w.to_string());
        }
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for l in ask(dict, &words).await? {
        *counts.entry(l).or_default() += 1;
    }
    let mut bad: Vec<(String, usize)> = counts.into_iter().collect();
    bad.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok((words.len(), bad))
}

/// Those of the words the dictionary doesn't know.
pub async fn unknown(words: impl Iterator<Item = &str>, code: &str) -> anyhow::Result<std::collections::HashSet<String>> {
    let words: Vec<String> = words.map(str::to_string).collect();
    Ok(ask(if code == "sv" { "sv_SE" } else { "en_US" }, &words).await?.into_iter().collect())
}

/// The misspelled ones, each time they come up.
async fn ask(dict: &str, words: &[String]) -> anyhow::Result<Vec<String>> {
    let mut child = tokio::process::Command::new("hunspell")
        // Without -i it reads the text as Latin-1 where no locale is set (as
        // in the container) and cuts words at å, ä and ö.
        .args(["-i", "UTF-8", "-d", dict, "-l"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let input = words.join("\n");
    let writer = tokio::spawn(async move {
        let _ = stdin.write_all(input.as_bytes()).await;
    });
    let out = child.wait_with_output().await?;
    let _ = writer.await;
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

pub async fn check(cues: &[Cue], code: &str, other: Option<&[Cue]>) -> Quality {
    let mut q = Quality {
        sdh_lines: sdh_lines(cues),
        looks_like: language(cues),
        match_other: other.and_then(|o| overlap(cues, o)),
        ..Default::default()
    };
    if let Ok((n, bad)) = spelling(cues, code).await {
        q.words = n;
        q.misspelled = bad.iter().map(|b| b.1).sum();
        q.examples = bad.into_iter().take(8).map(|b| b.0).collect();
    }
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(i: i64, t: &str) -> Cue {
        Cue { start: i * 3000, end: i * 3000 + 2000, text: t.into() }
    }

    #[tokio::test]
    async fn swedish_letters_are_part_of_words() {
        let c = [cue(0, "Jag förstår att du älskar henne, men hon gick från oss igår.")];
        // No hunspell on this machine: nothing to test.
        let Ok((n, bad)) = spelling(&c, "sv").await else { return };
        assert!(n > 8);
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn norwegian_is_not_swedish_and_curly_marks_are_fine() {
        let n: Vec<Cue> = (0..60).map(|i| cue(i, "Hva er det? Jeg vet ikke, og du har det med på en båt.")).collect();
        assert_eq!(language(&n), None);
        assert_eq!(WORD.find(&straight("don\u{2019}t")).unwrap().as_str(), "don't");
    }

    #[test]
    fn finds_sdh_and_language() {
        let mut c: Vec<Cue> = (0..60).map(|i| cue(i, "What is that? I don't know, and you have it.")).collect();
        c.push(cue(61, "[door creaks]"));
        c.push(cue(62, "JOHN: Come here."));
        assert_eq!(sdh_lines(&c), 2);
        assert_eq!(language(&c), Some("en"));
        let s: Vec<Cue> = (0..60).map(|i| cue(i, "Vad är det? Jag vet inte, och du har det.")).collect();
        assert_eq!(language(&s), Some("sv"));
        assert!(overlap(&c, &s).unwrap() > 0.9);
        let shifted: Vec<Cue> = s.iter().map(|x| Cue { start: x.start + 1500, end: x.end + 1500, text: x.text.clone() }).collect();
        assert!(overlap(&c[..60], &shifted).unwrap() < 0.1);
    }
}
