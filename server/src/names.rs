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
/// `[tt0120737]`, `{imdb-tt0120737}` or `[imdbid-tt0120737]`, also without brackets.
static IMDB_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\[{(]\s*(?:imdb(?:id)?[-=\s]*)?(tt\d{7,9})\s*[\]})]|(?:^|[\s._-])(tt\d{7,9})(?:$|[\s._-])").unwrap()
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedName {
    pub title: String,
    pub year: Option<i32>,
    /// A `[tmdbid-123]` tag in the name, as Radarr and Jellyfin write it.
    pub tmdb_id: Option<i64>,
    /// IMDb's number ("tt0120737"), which names a film exactly.
    pub imdb_id: Option<String>,
}

pub fn parse(name: &str) -> ParsedName {
    let tmdb_id = TMDB_TAG
        .captures(name)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse().ok());
    let imdb_id = IMDB_TAG.captures(name).and_then(|c| c.get(1).or(c.get(2))).map(|m| m.as_str().to_ascii_lowercase());
    let name = TMDB_TAG.replace_all(name, "");
    let name = IMDB_TAG.replace_all(&name, " ");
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
        .replace_all(
            title.trim_matches(|c: char| c.is_whitespace() || "-_.([".contains(c)),
            " ",
        )
        .to_string();
    ParsedName {
        title,
        year,
        tmdb_id,
        imdb_id,
    }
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
        assert_eq!(
            p("The Two Towers (2002)"),
            ("The Two Towers".into(), Some(2002))
        );
        assert_eq!(p("Alien [1979]"), ("Alien".into(), Some(1979)));
    }

    #[test]
    fn scene_style() {
        assert_eq!(
            p("The.Fellowship.of.the.Ring.2001.EXTENDED.1080p.BluRay.x264"),
            ("The Fellowship of the Ring".into(), Some(2001))
        );
        assert_eq!(
            p("Dune_Part_Two_2024_2160p"),
            ("Dune Part Two".into(), Some(2024))
        );
    }

    #[test]
    fn title_with_number() {
        assert_eq!(
            p("2001 A Space Odyssey (1968)"),
            ("2001 A Space Odyssey".into(), Some(1968))
        );
        assert_eq!(p("1917 (2019)"), ("1917".into(), Some(2019)));
    }

    #[test]
    fn no_year() {
        assert_eq!(p("Willow"), ("Willow".into(), None));
        assert_eq!(p("Mr. Nobody"), ("Mr. Nobody".into(), None));
    }

    #[test]
    fn imdb_tag() {
        for n in ["The Hobbit (2012) [tt0903624]", "The Hobbit (2012) {imdb-tt0903624}", "The.Hobbit.2012.tt0903624.1080p", "The Hobbit [imdbid-tt0903624] (2012)"] {
            let r = parse(n);
            assert_eq!((r.title.as_str(), r.year, r.imdb_id.as_deref()), ("The Hobbit", Some(2012), Some("tt0903624")), "{n}");
        }
        assert_eq!(parse("Attack (2016)").imdb_id, None);
    }

    #[test]
    fn tmdb_tag() {
        let r = parse("The Hobbit (2012) [tmdbid-49051]");
        assert_eq!(r.title, "The Hobbit");
        assert_eq!(r.year, Some(2012));
        assert_eq!(r.tmdb_id, Some(49051));
    }
}

static EPISODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])s(\d{1,3})[ ._-]?e(\d{1,4})(?:[ ._-]?e?(\d{1,4}))?|(?:^|[^0-9])(\d{1,2})x(\d{2,3})(?:[^0-9]|$)").unwrap()
});
static SEASON_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:season|series|staffel|s[äa]song)[ ._-]*(\d{1,3})$|^s(\d{1,3})$").unwrap()
});
static EP_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])(?:e|ep|episode)[ ._-]?(\d{1,4})(?:[^0-9]|$)").unwrap()
});

/// Season and episode numbers from a file name like `Show.S01E02.mkv`,
/// `1x02` or, inside a `Season 1` folder, `Episode 2`.
pub fn episode_numbers(file_stem: &str, season_dir: Option<&str>) -> Option<(i32, i32)> {
    if let Some(c) = EPISODE.captures(file_stem) {
        if let (Some(s), Some(e)) = (c.get(1), c.get(2)) {
            return Some((s.as_str().parse().ok()?, e.as_str().parse().ok()?));
        }
        if let (Some(s), Some(e)) = (c.get(4), c.get(5)) {
            return Some((s.as_str().parse().ok()?, e.as_str().parse().ok()?));
        }
    }
    let season = season_dir.and_then(season_number)?;
    let e = EP_ONLY.captures(file_stem)?.get(1)?.as_str().parse().ok()?;
    Some((season, e))
}

pub fn season_number(dir: &str) -> Option<i32> {
    if dir.eq_ignore_ascii_case("specials") {
        return Some(0);
    }
    let c = SEASON_DIR.captures(dir.trim())?;
    c.get(1).or(c.get(2))?.as_str().parse().ok()
}

#[cfg(test)]
mod episode_tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(
            episode_numbers("The.Expanse.S02E05.1080p", None),
            Some((2, 5))
        );
        assert_eq!(
            episode_numbers("Andor - s01e10 - One Way Out", None),
            Some((1, 10))
        );
        assert_eq!(episode_numbers("Rings of Power 1x03", None), Some((1, 3)));
        assert_eq!(episode_numbers("Episode 4", Some("Season 2")), Some((2, 4)));
        assert_eq!(episode_numbers("random file", Some("Season 2")), None);
        assert_eq!(episode_numbers("Dune 2021", None), None);
    }

    #[test]
    fn seasons() {
        assert_eq!(season_number("Season 01"), Some(1));
        assert_eq!(season_number("S3"), Some(3));
        assert_eq!(season_number("Specials"), Some(0));
        assert_eq!(season_number("Extras"), None);
    }
}

/// Videos the converter can work on: disc images (.iso) and the pieces of
/// a copied Blu-ray/DVD folder (BDMV, VIDEO_TS) are left alone.
pub fn is_convertible(path: &std::path::Path) -> bool {
    if !is_video(path) {
        return false;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("iso") {
        return false;
    }
    !path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy();
        s.eq_ignore_ascii_case("BDMV") || s.eq_ignore_ascii_case("VIDEO_TS")
    })
}
