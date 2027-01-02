//! Parses scene and P2P release titles (movies, TV episodes, season packs)
//! into structured quality, codec, HDR, audio, language and naming details.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Ranked qualities supported by built-in profiles (lowest to highest).
pub const ALL_QUALITIES: &[&str] = &[
    "SDTV",
    "DVD",
    "WEBRip-480p",
    "WEBDL-480p",
    "Bluray-480p",
    "HDTV-720p",
    "WEBRip-720p",
    "WEBDL-720p",
    "Bluray-720p",
    "HDTV-1080p",
    "WEBRip-1080p",
    "WEBDL-1080p",
    "Bluray-1080p",
    "Remux-1080p",
    "HDTV-2160p",
    "WEBRip-2160p",
    "WEBDL-2160p",
    "Bluray-2160p",
    "Remux-2160p",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParsedRelease {
    pub raw: String,
    pub title: String,
    pub year: Option<i32>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub season: Option<i64>,
    pub episodes: Vec<i64>,
    pub is_season_pack: bool,
    pub is_complete_series: bool,
    pub resolution: Option<String>,
    pub source: Option<String>,
    pub quality: String,
    pub video_codec: Option<String>,
    pub hdr: Vec<String>,
    pub audio: Option<String>,
    pub release_group: Option<String>,
    pub proper: bool,
    pub repack: bool,
    pub is_unwanted: bool,
    pub unwanted_reason: Option<String>,
}

static MULTI_EP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])s(\d{1,3})[ ._-]?e(\d{1,4})(?:(?:[ ._-]?[-~]?[ ._-]?e(\d{1,4}))+)")
        .unwrap()
});
static SINGLE_EP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[^a-z0-9])s(\d{1,3})[ ._-]?e(\d{1,4})(?:[^0-9]|$)|(?:^|[^0-9])(\d{1,2})x(\d{2,3})(?:[^0-9]|$)",
    )
    .unwrap()
});
static SEASON_PACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])(?:s(\d{1,3})|season[ ._-]*(\d{1,3}))(?:[^a-z0-9]|$)").unwrap()
});
static COMPLETE_SERIES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:complete[ ._-]*series|s0?1[ ._-]*[-~][ ._-]*s0?\d+|seasons?[ ._-]*1[ ._-]*[-~][ ._-]*\d+)\b")
        .unwrap()
});
static RES_2160: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:2160p|4k|uhd)\b").unwrap());
static RES_1080: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b1080[pi]\b").unwrap());
static RES_720: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b720p\b").unwrap());
static RES_480: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:480p|576p)\b").unwrap());

static SRC_REMUX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bremux\b").unwrap());
static SRC_BLURAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:blu-?ray|bdrip|brrip|bdremux|uhd[ ._-]*blu-?ray)\b").unwrap()
});
static SRC_WEBDL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:web-?dl|webdl|(?:amzn|nf|dsnp|atvp|hmax|max|hulu|pcok|pmtp|stan|crav|it|ma)[ ._-]+web)\b")
        .unwrap()
});
static SRC_WEBRIP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:web-?rip|webrip)\b").unwrap());
static SRC_WEB_GENERIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bweb\b").unwrap());
static SRC_HDTV: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:hdtv|pdtv|dsr|tvrip)\b").unwrap());
static SRC_DVD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:dvdrip|dvd-?r|dvdr|dvd)\b").unwrap());
static SRC_CAM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:hdcam|camrip|cam|hdts|telesync|tsrip|telecine|tc|workprint|wp|hd-?tc|screener|dvdscr|r5)\b")
        .unwrap()
});

static CODEC_HEVC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:x265|h\.?265|hevc)\b").unwrap());
static CODEC_AVC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:x264|h\.?264|avc)\b").unwrap());
static CODEC_AV1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bav1\b").unwrap());

static HDR_DV: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:dv|dovi|dolby[ ._-]?vision)\b").unwrap());
static HDR_10PLUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bhdr10\+|hdr10plus\b").unwrap());
static HDR_10: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bhdr(?:10)?\b").unwrap());
static HDR_HLG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bhlg\b").unwrap());

static AUDIO_ATMOS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\batmos\b").unwrap());
static AUDIO_TRUEHD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\btruehd\b").unwrap());
static AUDIO_DTSHD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bdts-?hd(?:[ ._-]?ma)?\b").unwrap());
static AUDIO_DTSX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bdts-?x\b").unwrap());
static AUDIO_DDP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:ddp|dd\+|e-?ac-?3|eac3)(?:[ ._-]?[12567]\.?[01])?(?:[^a-z0-9]|$)")
        .unwrap()
});
static AUDIO_AC3: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:dd[ ._-]?[25]\.?[01]|ac-?3|ac3)(?:[ ._-]?[25]\.?[01])?(?:[^a-z0-9]|$)")
        .unwrap()
});
static AUDIO_AAC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\baac(?:[ ._-]?[12567]\.?[01])?(?:[^a-z0-9]|$)").unwrap());
static AUDIO_OPUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bopus(?:[ ._-]?[12567]\.?[01])?(?:[^a-z0-9]|$)").unwrap());

static GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-([A-Za-z0-9]{2,20})(?:\.[a-z0-9]{2,4})?$").unwrap());
static SAMPLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:sample|trailer|teaser|extras?)\b").unwrap());
static PROPER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bproper\b").unwrap());
static REPACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:repack|rerip)\b").unwrap());
static HARDCODED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:hc|hardcoded|korsub|hcsub|subbed\.hc)\b").unwrap()
});
static THREE_D: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:3d|hsbs|sbs|hou)\b").unwrap());
static EP_CUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[\s.\-_\[(](?:s\d{1,3}(?:e\d{1,4})?|season[ ._-]*\d{1,3}|\d{1,2}x\d{2,3}|complete[ ._-]*series)\b.*$")
        .unwrap()
});
static BAD_FILE_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
static MULTI_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Numeric rank for comparing two qualities (higher is better).
pub fn quality_rank(name: &str) -> i32 {
    match name.to_ascii_lowercase().as_str() {
        "cam" => 1,
        "telesync" => 2,
        "sdtv" => 10,
        "dvd" => 15,
        "webrip-480p" => 20,
        "webdl-480p" => 25,
        "bluray-480p" => 30,
        "hdtv-720p" => 40,
        "webrip-720p" => 50,
        "webdl-720p" => 55,
        "bluray-720p" => 60,
        "hdtv-1080p" => 70,
        "webrip-1080p" => 80,
        "webdl-1080p" => 85,
        "bluray-1080p" => 90,
        "remux-1080p" => 95,
        "hdtv-2160p" => 100,
        "webrip-2160p" => 110,
        "webdl-2160p" => 115,
        "bluray-2160p" => 120,
        "remux-2160p" => 125,
        _ => 0,
    }
}

/// Parses a release name (from an indexer, download client, or file on disk).
pub fn parse_release(raw: &str) -> ParsedRelease {
    let trimmed = raw.trim();
    let base = crate::names::parse(trimmed);

    // Episode / season extraction.
    let mut season = None;
    let mut episodes = Vec::new();
    let mut is_season_pack = false;
    let is_complete_series = COMPLETE_SERIES.is_match(trimmed);

    if let Some(c) = MULTI_EP.captures(trimmed) {
        season = c.get(1).and_then(|m| m.as_str().parse().ok());
        if let Some(first) = c.get(2).and_then(|m| m.as_str().parse::<i64>().ok()) {
            let full = c.get(0).map(|m| m.as_str()).unwrap_or("");
            let ep_re = Regex::new(r"(?i)e(\d{1,4})").unwrap();
            let found: Vec<i64> = ep_re
                .captures_iter(full)
                .filter_map(|m| m.get(1)?.as_str().parse::<i64>().ok())
                .collect();
            if found.len() == 2 && full.contains('-') && found[1] > found[0] && found[1] - found[0] <= 24 {
                episodes.extend(found[0]..=found[1]);
            } else if !found.is_empty() {
                episodes.extend(found);
            } else {
                episodes.push(first);
            }
        }
    } else if let Some(c) = SINGLE_EP.captures(trimmed) {
        if let (Some(s), Some(e)) = (c.get(1), c.get(2)) {
            season = s.as_str().parse().ok();
            if let Ok(ep) = e.as_str().parse() {
                episodes.push(ep);
            }
        } else if let (Some(s), Some(e)) = (c.get(3), c.get(4)) {
            season = s.as_str().parse().ok();
            if let Ok(ep) = e.as_str().parse() {
                episodes.push(ep);
            }
        }
    } else if let Some(c) = SEASON_PACK.captures(trimmed) {
        season = c.get(1).or(c.get(2)).and_then(|m| m.as_str().parse().ok());
        if season.is_some() {
            is_season_pack = true;
        }
    }
    episodes.sort_unstable();
    episodes.dedup();

    // Clean title: if it looks like a show release, strip from S01E01 / Season 1 onward.
    let title = if season.is_some() || is_complete_series {
        let cut = EP_CUT.replace(trimmed, "").to_string();
        let p = crate::names::parse(&cut);
        if !p.title.is_empty() { p.title } else { base.title }
    } else {
        base.title
    };

    // Resolution.
    let resolution = if RES_2160.is_match(trimmed) {
        Some("2160p".to_string())
    } else if RES_1080.is_match(trimmed) {
        Some("1080p".to_string())
    } else if RES_720.is_match(trimmed) {
        Some("720p".to_string())
    } else if RES_480.is_match(trimmed) {
        Some("480p".to_string())
    } else {
        None
    };

    // Source & combined quality name.
    let (source, is_cam) = if SRC_CAM.is_match(trimmed) {
        (Some("CAM".to_string()), true)
    } else if SRC_REMUX.is_match(trimmed) {
        (Some("Remux".to_string()), false)
    } else if SRC_BLURAY.is_match(trimmed) {
        (Some("Bluray".to_string()), false)
    } else if SRC_WEBDL.is_match(trimmed) {
        (Some("WEBDL".to_string()), false)
    } else if SRC_WEBRIP.is_match(trimmed) {
        (Some("WEBRip".to_string()), false)
    } else if SRC_WEB_GENERIC.is_match(trimmed) {
        (Some("WEBDL".to_string()), false)
    } else if SRC_HDTV.is_match(trimmed) {
        (Some("HDTV".to_string()), false)
    } else if SRC_DVD.is_match(trimmed) {
        (Some("DVD".to_string()), false)
    } else {
        (None, false)
    };

    let quality = combine_quality(source.as_deref(), resolution.as_deref());

    let video_codec = if CODEC_AV1.is_match(trimmed) {
        Some("AV1".to_string())
    } else if CODEC_HEVC.is_match(trimmed) {
        Some("HEVC".to_string())
    } else if CODEC_AVC.is_match(trimmed) {
        Some("H264".to_string())
    } else {
        None
    };

    let mut hdr = Vec::new();
    if HDR_DV.is_match(trimmed) {
        hdr.push("DV".to_string());
    }
    if HDR_10PLUS.is_match(trimmed) {
        hdr.push("HDR10+".to_string());
    } else if HDR_10.is_match(trimmed) {
        hdr.push("HDR10".to_string());
    }
    if HDR_HLG.is_match(trimmed) {
        hdr.push("HLG".to_string());
    }

    let audio = if AUDIO_TRUEHD.is_match(trimmed) && AUDIO_ATMOS.is_match(trimmed) {
        Some("TrueHD Atmos".to_string())
    } else if AUDIO_TRUEHD.is_match(trimmed) {
        Some("TrueHD".to_string())
    } else if AUDIO_DTSX.is_match(trimmed) {
        Some("DTS-X".to_string())
    } else if AUDIO_DTSHD.is_match(trimmed) {
        Some("DTS-HD MA".to_string())
    } else if AUDIO_DDP.is_match(trimmed) && AUDIO_ATMOS.is_match(trimmed) {
        Some("DD+ Atmos".to_string())
    } else if AUDIO_DDP.is_match(trimmed) {
        Some("DD+".to_string())
    } else if AUDIO_AC3.is_match(trimmed) {
        Some("AC3".to_string())
    } else if AUDIO_OPUS.is_match(trimmed) {
        Some("Opus".to_string())
    } else if AUDIO_AAC.is_match(trimmed) {
        Some("AAC".to_string())
    } else {
        None
    };

    let release_group = GROUP
        .captures(trimmed)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .filter(|g| !matches!(g.to_ascii_lowercase().as_str(), "dl" | "rip" | "ray" | "264" | "265" | "hd" | "ma" | "10bit"));

    let unwanted_reason = if is_cam {
        Some("CAM/TS/Screener release".to_string())
    } else if SAMPLE.is_match(trimmed) {
        Some("Sample or trailer".to_string())
    } else if HARDCODED.is_match(trimmed) {
        Some("Hardcoded subtitles".to_string())
    } else if THREE_D.is_match(trimmed) {
        Some("3D release".to_string())
    } else {
        None
    };

    ParsedRelease {
        raw: trimmed.to_string(),
        title,
        year: base.year,
        imdb_id: base.imdb_id,
        tmdb_id: base.tmdb_id,
        season,
        episodes,
        is_season_pack,
        is_complete_series,
        resolution,
        source,
        quality,
        video_codec,
        hdr,
        audio,
        release_group,
        proper: PROPER.is_match(trimmed),
        repack: REPACK.is_match(trimmed),
        is_unwanted: unwanted_reason.is_some(),
        unwanted_reason,
    }
}

fn combine_quality(source: Option<&str>, res: Option<&str>) -> String {
    match (source, res) {
        (Some("CAM"), _) => "CAM".into(),
        (Some("Remux"), Some("2160p")) => "Remux-2160p".into(),
        (Some("Remux"), _) => "Remux-1080p".into(),
        (Some("Bluray"), Some("2160p")) => "Bluray-2160p".into(),
        (Some("Bluray"), Some("1080p")) => "Bluray-1080p".into(),
        (Some("Bluray"), Some("720p")) => "Bluray-720p".into(),
        (Some("Bluray"), _) => "Bluray-480p".into(),
        (Some("WEBDL"), Some("2160p")) => "WEBDL-2160p".into(),
        (Some("WEBDL"), Some("1080p")) => "WEBDL-1080p".into(),
        (Some("WEBDL"), Some("720p")) => "WEBDL-720p".into(),
        (Some("WEBDL"), _) => "WEBDL-480p".into(),
        (Some("WEBRip"), Some("2160p")) => "WEBRip-2160p".into(),
        (Some("WEBRip"), Some("1080p")) => "WEBRip-1080p".into(),
        (Some("WEBRip"), Some("720p")) => "WEBRip-720p".into(),
        (Some("WEBRip"), _) => "WEBRip-480p".into(),
        (Some("HDTV"), Some("2160p")) => "HDTV-2160p".into(),
        (Some("HDTV"), Some("1080p")) => "HDTV-1080p".into(),
        (Some("HDTV"), Some("720p")) => "HDTV-720p".into(),
        (Some("HDTV"), _) => "SDTV".into(),
        (Some("DVD"), _) => "DVD".into(),
        (None, Some("2160p")) => "WEBDL-2160p".into(),
        (None, Some("1080p")) => "WEBDL-1080p".into(),
        (None, Some("720p")) => "WEBDL-720p".into(),
        (None, Some("480p")) => "WEBDL-480p".into(),
        _ => "Unknown".into(),
    }
}

/// Normalizes a title for fuzzy comparison (alphanumeric lowercase, "&" -> "and").
pub fn normalize_title(s: &str) -> String {
    let lower = s
        .to_lowercase()
        .replace('&', " and ")
        .replace(['\'', '\u{2019}', '`'], "");
    let cleaned: String = lower
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    // Strip leading articles for robust matching ("The Matrix" vs "Matrix").
    let trimmed = if words.len() > 1 && matches!(words[0], "the" | "a" | "an") {
        &words[1..]
    } else {
        &words[..]
    };
    trimmed.join(" ")
}

/// Sanitizes a file or folder segment so it is safe on Linux, macOS and Windows.
pub fn sanitize_name(s: &str) -> String {
    let replaced = BAD_FILE_CHARS.replace_all(s, " ");
    let collapsed = MULTI_SPACE.replace_all(&replaced, " ");
    collapsed.trim().trim_matches('.').to_string()
}

/// Formats a movie folder or file name from a template such as
/// `{Title} ({Year}) [tmdbid-{TmdbId}]`.
pub fn format_movie_name(
    template: &str,
    title: &str,
    year: Option<i64>,
    tmdb_id: i64,
    imdb_id: Option<&str>,
    quality: Option<&str>,
) -> String {
    let mut out = template.to_string();
    out = out.replace("{Title}", title);
    out = out.replace("{Year}", &year.map(|y| y.to_string()).unwrap_or_default());
    out = out.replace("{TmdbId}", &tmdb_id.to_string());
    out = out.replace("{ImdbId}", imdb_id.unwrap_or_default());
    out = out.replace("{Quality}", quality.unwrap_or_default());
    // Clean up empty brackets/parens left by missing optional fields.
    out = out
        .replace("()", "")
        .replace("[]", "")
        .replace("[tmdbid-]", "")
        .replace("[imdbid-]", "");
    sanitize_name(&out)
}

/// Formats a show folder, season folder, or episode file name from a template.
pub fn format_episode_name(
    template: &str,
    show_title: &str,
    year: Option<i64>,
    tmdb_id: i64,
    season: i64,
    episode: i64,
    ep_title: Option<&str>,
    quality: Option<&str>,
) -> String {
    let mut out = template.to_string();
    out = out.replace("{Show}", show_title);
    out = out.replace("{Title}", show_title);
    out = out.replace("{Year}", &year.map(|y| y.to_string()).unwrap_or_default());
    out = out.replace("{TmdbId}", &tmdb_id.to_string());
    out = out.replace("{Season:00}", &format!("{season:02}"));
    out = out.replace("{Season}", &season.to_string());
    out = out.replace("{Episode:00}", &format!("{episode:02}"));
    out = out.replace("{Episode}", &episode.to_string());
    out = out.replace("{EpisodeTitle}", ep_title.unwrap_or_default());
    out = out.replace("{Quality}", quality.unwrap_or_default());
    out = out
        .replace("()", "")
        .replace("[]", "")
        .replace(" -  - ", " - ")
        .trim_end_matches(" -")
        .to_string();
    sanitize_name(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_movie_remux_and_hdr() {
        let p = parse_release("Dune.Part.Two.2024.2160p.UHD.BluRay.REMUX.DV.HDR10.TrueHD.Atmos.7.1-FraMeSToR");
        assert_eq!(p.title, "Dune Part Two");
        assert_eq!(p.year, Some(2024));
        assert_eq!(p.quality, "Remux-2160p");
        assert_eq!(p.hdr, vec!["DV", "HDR10"]);
        assert_eq!(p.audio.as_deref(), Some("TrueHD Atmos"));
        assert_eq!(p.release_group.as_deref(), Some("FraMeSToR"));
        assert!(!p.is_unwanted);
    }

    #[test]
    fn parses_single_and_multi_episodes_and_packs() {
        let single = parse_release("Severance.S02E03.1080p.ATVP.WEB-DL.DDP5.1.Atmos.H.265-NTb");
        assert_eq!(single.title, "Severance");
        assert_eq!(single.season, Some(2));
        assert_eq!(single.episodes, vec![3]);
        assert!(!single.is_season_pack);
        assert_eq!(single.quality, "WEBDL-1080p");
        assert_eq!(single.video_codec.as_deref(), Some("HEVC"));
        assert_eq!(single.audio.as_deref(), Some("DD+ Atmos"));

        let multi = parse_release("The.Last.of.Us.S01E01E02.2160p.WEB-DL.H265-FLUX");
        assert_eq!(multi.season, Some(1));
        assert_eq!(multi.episodes, vec![1, 2]);

        let range = parse_release("Andor.S01E01-E03.1080p.DSNP.WEB-DL-NTb");
        assert_eq!(range.season, Some(1));
        assert_eq!(range.episodes, vec![1, 2, 3]);

        let pack = parse_release("Fallout.2024.S01.2160p.AMZN.WEB-DL.DDP5.1.HDR.H.265-FLUX");
        assert_eq!(pack.title, "Fallout");
        assert_eq!(pack.season, Some(1));
        assert!(pack.episodes.is_empty());
        assert!(pack.is_season_pack);
        assert_eq!(pack.quality, "WEBDL-2160p");
    }

    #[test]
    fn flags_unwanted_releases() {
        assert!(parse_release("Deadpool.2024.1080p.HDCAM-X").is_unwanted);
        assert!(parse_release("Dune.2021.1080p.SAMPLE.mkv").is_unwanted);
        assert!(parse_release("Avatar.2022.1080p.3D.HSBS.BluRay-X").is_unwanted);
    }

    #[test]
    fn formats_clean_names() {
        assert_eq!(
            format_movie_name(
                "{Title} ({Year}) [tmdbid-{TmdbId}]",
                "Spider-Man: No Way Home",
                Some(2021),
                634649,
                None,
                Some("Bluray-2160p")
            ),
            "Spider-Man No Way Home (2021) [tmdbid-634649]"
        );
        assert_eq!(
            format_episode_name(
                "{Show} - S{Season:00}E{Episode:00} - {EpisodeTitle} [{Quality}]",
                "Andor",
                Some(2022),
                83867,
                1,
                10,
                Some("One Way Out"),
                Some("WEBDL-2160p")
            ),
            "Andor - S01E10 - One Way Out [WEBDL-2160p]"
        );
    }
}
