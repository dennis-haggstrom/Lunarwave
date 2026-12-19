//! Turns file and folder names like `The.Two.Towers.2002.1080p.BluRay.mkv`
//! or `The Two Towers (2002)` into a title and a year.

use regex::Regex;
use std::sync::LazyLock;

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "wmv", "ts", "m2ts", "webm", "mpg", "mpeg", "flv", "iso",
];

static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s.\-_(\[]((?:19|20)\d{2})(?:[\s.\-_)\]]|$)").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)[\s.\-_\[(](?:2160p|1080p|720p|480p|4k|uhd|hdr|bluray|blu-ray|brrip|bdrip|web-?dl|webrip|hdtv|dvdrip|remux|x264|x265|h\.?264|h\.?265|hevc|10bit|proper|repack|extended|unrated|remastered|imax)\b.*$",
    )
    .unwrap()
});
static TMDB_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[\[{(]\s*tmdb(?:id)?[-=\s]*(\d+)\s*[\]})]").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedName {
    pub title: String,
    pub year: Option<i32>,
    /// A `[tmdbid-123]` tag in the name, as Radarr and Jellyfin write it.
    pub tmdb_id: Option<i64>,
}

pub fn parse(name: &str) -> ParsedName {
    let tmdb_id = TMDB_TAG
        .captures(name)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse().ok());
    let name = TMDB_TAG.replace_all(name, "");
    // Use the last year-like number, so "2001 A Space Odyssey (1968)" keeps its title.
    let mut year = None;
    let mut cut = name.len();
    if let Some(m) = YEAR.captures_iter(&name).filter_map(|c| c.get(1)).last() {
        if m.start() > 1 {
            year = m.as_str().parse().ok();
            cut = m.start() - 1;
        }
    }
    let mut title = name[..cut].to_string();
    title = NOISE.replace(&title, "").to_string();
    if !title.contains(' ') || title.matches('.').count() > 1 {
        title = title.replace(['.', '_'], " ");
    }
    let title = SPACES
        .replace_all(title.trim_matches(|c: char| c.is_whitespace() || "-_.([".contains(c)), " ")
        .to_string();
    ParsedName { title, year, tmdb_id }
}

pub fn is_video(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> (String, Option<i32>) {
        let r = parse(s);
        (r.title, r.year)
    }

    #[test]
    fn folder_style() {
        assert_eq!(p("The Two Towers (2002)"), ("The Two Towers".into(), Some(2002)));
        assert_eq!(p("Alien [1979]"), ("Alien".into(), Some(1979)));
    }

    #[test]
    fn scene_style() {
        assert_eq!(
            p("The.Fellowship.of.the.Ring.2001.EXTENDED.1080p.BluRay.x264"),
            ("The Fellowship of the Ring".into(), Some(2001))
        );
        assert_eq!(p("Dune_Part_Two_2024_2160p"), ("Dune Part Two".into(), Some(2024)));
    }

    #[test]
    fn title_with_number() {
        assert_eq!(p("2001 A Space Odyssey (1968)"), ("2001 A Space Odyssey".into(), Some(1968)));
        assert_eq!(p("1917 (2019)"), ("1917".into(), Some(2019)));
    }

    #[test]
    fn no_year() {
        assert_eq!(p("Willow"), ("Willow".into(), None));
        assert_eq!(p("Mr. Nobody"), ("Mr. Nobody".into(), None));
    }

    #[test]
    fn tmdb_tag() {
        let r = parse("The Hobbit (2012) [tmdbid-49051]");
        assert_eq!(r.title, "The Hobbit");
        assert_eq!(r.year, Some(2012));
        assert_eq!(r.tmdb_id, Some(49051));
    }
}
