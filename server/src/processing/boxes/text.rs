//! Texts in settings: {variables}, and matching as FileFlows does it.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

/// What the boxes know, by lower-case name.
#[derive(Debug, Clone, Default)]
pub struct Vars(pub BTreeMap<String, String>);

impl Vars {
    pub fn set(&mut self, name: &str, value: impl ToString) {
        self.0.insert(name.trim().trim_matches(['{', '}']).to_lowercase(), value.to_string());
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(&name.trim().trim_matches(['{', '}']).to_lowercase()).map(String::as_str)
    }
    /// Puts the variables in: "{movie.Title} S{season:00}". One that isn't
    /// known stays as it is written.
    pub fn fill(&self, t: &str) -> String {
        static HOLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([A-Za-z_][\w.\-]*)(?:[:|](0+))?\}").expect("a pattern"));
        HOLE.replace_all(t, |c: &regex::Captures| match (self.get(&c[1]), c.get(2)) {
            (None, _) => c[0].to_string(),
            (Some(v), None) => v.to_string(),
            (Some(v), Some(zeros)) => format!("{v:0>w$}", w = zeros.len()),
        })
        .into_owned()
    }
}

/// The lines of a setting, empty ones left out.
pub fn lines(t: &str) -> Vec<&str> {
    t.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

/// "find => replace" lines.
pub fn arrows(t: &str) -> Vec<(String, String)> {
    t.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split_once("=>").map_or((l.trim().into(), String::new()), |(a, b)| (a.trim().into(), b.trim().into())))
        .collect()
}

/// text (the same), *text* (has it), text* (begins), *text (ends), !… (not),
/// /pattern/ (regular expression), >=5 and such for numbers. Letters' case
/// makes no difference. Nothing asked for matches everything.
pub fn matches(value: &str, wanted: &str) -> bool {
    let w = wanted.trim();
    if w.is_empty() {
        return true;
    }
    if let Some(rest) = w.strip_prefix('!').filter(|r| !r.starts_with('=')) {
        return !matches(value, rest);
    }
    if w.len() > 1 && w.starts_with('/') && w.ends_with('/') {
        return expression(&w[1..w.len() - 1]).is_match(value);
    }
    if w.starts_with(['<', '>', '=', '!']) || w.contains("><") || w.contains("<>") {
        if let Some(n) = number(value) {
            return compare(n, w);
        }
    }
    let (v, w) = (value.trim().to_lowercase(), w.strip_prefix('=').unwrap_or(w).to_lowercase());
    match (w.strip_prefix('*'), w.strip_suffix('*')) {
        (Some(_), Some(_)) if w.len() > 1 => v.contains(&w[1..w.len() - 1]),
        (Some(end), None) => v.ends_with(end),
        (None, Some(start)) => v.starts_with(start),
        (Some(_), Some(_)) => true,
        _ => v == w,
    }
}

pub fn expression(p: &str) -> Regex {
    Regex::new(&format!("(?i){p}")).unwrap_or_else(|_| Regex::new("$^").expect("a pattern"))
}

pub fn number(t: &str) -> Option<f64> {
    t.trim().replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite())
}

/// >5 >=5 <5 <=5 =5 !=5, 2><10 (between) and 2<>10 (outside).
pub fn compare(n: f64, how: &str) -> bool {
    let h = how.trim();
    let near = |a: f64| (n - a).abs() < 1e-6;
    for (sign, between) in [("><", true), ("<>", false)] {
        if let Some((a, b)) = h.split_once(sign).and_then(|(a, b)| Some((number(a)?, number(b)?))) {
            return (a.min(b)..=a.max(b)).contains(&n) == between;
        }
    }
    let of = |sign: &str| h.strip_prefix(sign).and_then(number);
    if let Some(a) = of(">=") {
        n >= a || near(a)
    } else if let Some(a) = of("<=") {
        n <= a || near(a)
    } else if let Some(a) = of("!=") {
        !near(a)
    } else if let Some(a) = of(">") {
        n > a && !near(a)
    } else if let Some(a) = of("<") {
        n < a && !near(a)
    } else {
        number(h.trim_start_matches('=')).is_none_or(near)
    }
}

/// Seconds, from "90", "01:30" or "00:01:30.5".
pub fn seconds(t: &str) -> Option<f64> {
    if t.trim().is_empty() {
        return None;
    }
    t.trim().split(':').try_fold(0.0, |sum, p| Some(sum * 60.0 + number(p)?))
}

/// Splits a command line: spaces part the words, quotes keep them together.
pub fn words(t: &str) -> Vec<String> {
    let (mut out, mut word, mut quote, mut any) = (Vec::new(), String::new(), None, false);
    for c in t.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => (quote, any) = (Some(c), true),
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// Is it the same language? "eng", "en" and "English" are.
pub fn same_language(a: &str, b: &str) -> bool {
    let (a, b) = (code3(a), code3(b));
    !a.is_empty() && a == b
}

/// Languages as their three-letter code: English name, 2 and 3 letters.
const LANGUAGES: &[(&str, &str, &[&str])] = &[
    ("eng", "en", &["english"]),
    ("swe", "sv", &["swedish", "svenska"]),
    ("nor", "no", &["norwegian", "nob", "nno", "nb", "nn", "norsk"]),
    ("dan", "da", &["danish", "dansk"]),
    ("fin", "fi", &["finnish", "suomi"]),
    ("ice", "is", &["icelandic", "isl"]),
    ("ger", "de", &["german", "deu", "deutsch"]),
    ("fre", "fr", &["french", "fra", "français"]),
    ("spa", "es", &["spanish", "español", "castilian"]),
    ("ita", "it", &["italian", "italiano"]),
    ("por", "pt", &["portuguese", "português"]),
    ("dut", "nl", &["dutch", "nld", "nederlands"]),
    ("pol", "pl", &["polish", "polski"]),
    ("rus", "ru", &["russian"]),
    ("ukr", "uk", &["ukrainian"]),
    ("cze", "cs", &["czech", "ces"]),
    ("hun", "hu", &["hungarian"]),
    ("gre", "el", &["greek", "ell"]),
    ("tur", "tr", &["turkish"]),
    ("ara", "ar", &["arabic"]),
    ("heb", "he", &["hebrew"]),
    ("hin", "hi", &["hindi"]),
    ("jpn", "ja", &["japanese"]),
    ("kor", "ko", &["korean"]),
    ("chi", "zh", &["chinese", "zho", "cn", "mandarin", "cantonese"]),
    ("tha", "th", &["thai"]),
    ("vie", "vi", &["vietnamese"]),
    ("ind", "id", &["indonesian"]),
    ("rum", "ro", &["romanian", "ron"]),
];

/// The three-letter code; what isn't known comes back in lower case.
pub fn code3(l: &str) -> String {
    let l = l.trim().to_lowercase();
    if l == "und" {
        return String::new();
    }
    LANGUAGES.iter().find(|(a, b, names)| l == *a || l == *b || names.contains(&l.as_str())).map_or(l, |x| x.0.to_string())
}

/// The two-letter code.
pub fn code2(l: &str) -> String {
    let c = code3(l);
    LANGUAGES.iter().find(|x| x.0 == c).map_or(c, |x| x.1.to_string())
}

/// The language a track's title names.
pub fn language_in(title: &str) -> Option<String> {
    title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 3)
        .find_map(|w| LANGUAGES.iter().find(|x| x.2.contains(&w.to_lowercase().as_str())).map(|x| x.0.to_string()))
}

pub fn escape_xml(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A name that is one piece of a path: nothing in it leads elsewhere.
pub fn file_name(t: &str) -> String {
    let t: String = t.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'..='\x1f') { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.trim_matches(['.', ' ']).to_string()
}
