//! Evaluates indexer releases against a quality profile, blocklist,
//! preferred/blocked words, size limits, and upgrade cutoff rules.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::indexer::IndexerRelease;
use super::parser::{ParsedRelease, normalize_title, parse_release, quality_rank};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreferredWord {
    pub word: String,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityProfile {
    pub id: i64,
    pub name: String,
    pub allowed_qualities: Vec<String>,
    pub cutoff_quality: String,
    pub upgrade_allowed: bool,
    pub min_score: i32,
    pub cutoff_score: i32,
    pub preferred_words: Vec<PreferredWord>,
    pub blocked_words: Vec<String>,
    pub min_size_mb_per_min: f64,
    pub max_size_mb_per_min: f64,
    pub is_default: bool,
}

#[derive(Debug, Clone)]
pub enum Target<'a> {
    Movie {
        tmdb_id: i64,
        imdb_id: Option<&'a str>,
        title: &'a str,
        year: Option<i64>,
        runtime_min: Option<i64>,
        has_file: bool,
        current_quality: Option<&'a str>,
        current_score: i32,
    },
    Episode {
        tmdb_id: i64,
        tvdb_id: Option<i64>,
        imdb_id: Option<&'a str>,
        show_title: &'a str,
        year: Option<i64>,
        season: i64,
        episode: Option<i64>,
        has_file: bool,
        current_quality: Option<&'a str>,
        current_score: i32,
        /// When searching a whole season, accept season packs.
        allow_season_pack: bool,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct ScoredRelease {
    /// Server-side opaque token used by POST /api/admin/arr-native/grab so
    /// download URLs (which contain indexer API keys) never leave the server.
    pub release_id: String,
    pub indexer_id: i64,
    pub indexer_name: String,
    pub protocol: String,
    pub title: String,
    #[serde(skip_serializing)]
    pub guid: String,
    #[serde(skip_serializing)]
    pub download_url: String,
    #[serde(skip_serializing)]
    pub info_url: Option<String>,
    pub size_bytes: i64,
    pub seeders: Option<i64>,
    pub peers: Option<i64>,
    pub age_days: Option<i64>,
    pub published_at: Option<String>,
    pub quality: String,
    pub video_codec: Option<String>,
    pub hdr: Vec<String>,
    pub audio: Option<String>,
    pub release_group: Option<String>,
    pub season: Option<i64>,
    pub episodes: Vec<i64>,
    pub is_season_pack: bool,
    pub quality_rank: i32,
    pub custom_score: i32,
    pub total_score: i32,
    pub approved: bool,
    pub rejections: Vec<String>,
    pub is_upgrade: bool,
}

/// Evaluates and sorts releases (best approved candidates first).
pub fn evaluate_releases(
    releases: Vec<IndexerRelease>,
    target: &Target<'_>,
    profile: &QualityProfile,
    blocklist: &HashSet<String>,
    min_seeders_by_indexer: &std::collections::HashMap<i64, i64>,
) -> Vec<ScoredRelease> {
    let mut out: Vec<ScoredRelease> = releases
        .into_iter()
        .map(|r| evaluate_one(r, target, profile, blocklist, min_seeders_by_indexer))
        .collect();
    out.sort_by(|a, b| {
        b.approved
            .cmp(&a.approved)
            .then_with(|| b.total_score.cmp(&a.total_score))
            .then_with(|| b.is_season_pack.cmp(&a.is_season_pack))
            .then_with(|| b.seeders.unwrap_or(0).cmp(&a.seeders.unwrap_or(0)))
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    out
}

fn evaluate_one(
    rel: IndexerRelease,
    target: &Target<'_>,
    profile: &QualityProfile,
    blocklist: &HashSet<String>,
    min_seeders_by_indexer: &std::collections::HashMap<i64, i64>,
) -> ScoredRelease {
    let parsed = parse_release(&rel.title);
    let mut rejections = Vec::new();
    let lower_raw = rel.title.to_ascii_lowercase();

    // 1. Unwanted release types (CAM, TS, Sample, 3D, Hardcoded).
    if let Some(reason) = &parsed.unwanted_reason {
        rejections.push(reason.clone());
    }

    // 2. Blocklist check.
    if blocklist.contains(&lower_raw) {
        rejections.push("Release is blocklisted".into());
    }

    // 3. Protocol & torrent seeders check.
    if rel.protocol == "torrent" {
        let min_s = min_seeders_by_indexer.get(&rel.indexer_id).copied().unwrap_or(1);
        if let Some(s) = rel.seeders {
            if s < min_s {
                rejections.push(format!("Not enough seeders ({s} < {min_s})"));
            }
        }
    }

    // 4. Target match (movie vs episode/season).
    let (runtime_min, has_file, current_quality, current_score) = match target {
        Target::Movie {
            tmdb_id,
            imdb_id,
            title,
            year,
            runtime_min,
            has_file,
            current_quality,
            current_score,
        } => {
            if parsed.season.is_some() || !parsed.episodes.is_empty() || parsed.is_complete_series {
                rejections.push("Looks like a TV show, not a film".into());
            } else if !matches_movie(&rel, &parsed, *tmdb_id, *imdb_id, title, *year) {
                rejections.push("Title or year does not match".into());
            }
            (*runtime_min, *has_file, *current_quality, *current_score)
        }
        Target::Episode {
            tmdb_id,
            tvdb_id,
            imdb_id,
            show_title,
            year,
            season,
            episode,
            has_file,
            current_quality,
            current_score,
            allow_season_pack,
        } => {
            if !matches_show(&rel, &parsed, *tmdb_id, *tvdb_id, *imdb_id, show_title, *year) {
                rejections.push("Show title does not match".into());
            }
            if parsed.season != Some(*season) {
                rejections.push(format!("Wrong season (wanted S{season:02})"));
            } else if let Some(ep) = episode {
                let matches_ep = parsed.episodes.contains(ep)
                    || (*allow_season_pack && parsed.is_season_pack && parsed.episodes.is_empty());
                if !matches_ep {
                    rejections.push(format!("Wrong episode (wanted S{season:02}E{ep:02})"));
                }
            } else if !*allow_season_pack && parsed.is_season_pack {
                rejections.push("Season pack not requested".into());
            }
            (Some(45), *has_file, *current_quality, *current_score)
        }
    };

    // 5. Blocked words.
    for word in &profile.blocked_words {
        let w = word.trim();
        if !w.is_empty() && contains_word(&lower_raw, &w.to_ascii_lowercase()) {
            rejections.push(format!("Contains blocked term: {w}"));
        }
    }

    // 6. Allowed quality check.
    let q_pos = profile
        .allowed_qualities
        .iter()
        .position(|q| q.eq_ignore_ascii_case(&parsed.quality));
    if q_pos.is_none() {
        rejections.push(format!("Quality {} is not allowed in profile {}", parsed.quality, profile.name));
    }

    // 7. Size limits (skip for multi-episode / season packs where size is N * episode).
    let is_pack = parsed.is_season_pack || parsed.episodes.len() > 1;
    if !is_pack && rel.size_bytes > 0 {
        let mins = runtime_min.unwrap_or(100).max(15) as f64;
        let mb_per_min = (rel.size_bytes as f64 / (1024.0 * 1024.0)) / mins;
        if profile.min_size_mb_per_min > 0.0 && mb_per_min < profile.min_size_mb_per_min {
            rejections.push("File size is smaller than profile minimum".into());
        }
        if profile.max_size_mb_per_min > 0.0 && mb_per_min > profile.max_size_mb_per_min {
            rejections.push("File size is larger than profile maximum".into());
        }
    }

    // 8. Custom preferred word scoring + PROPER/REPACK bonus.
    let mut custom_score = 0;
    for pref in &profile.preferred_words {
        let w = pref.word.trim();
        if !w.is_empty() && contains_word(&lower_raw, &w.to_ascii_lowercase()) {
            custom_score += pref.score;
        }
    }
    if parsed.proper || parsed.repack {
        custom_score += 5;
    }
    if custom_score < profile.min_score {
        rejections.push(format!("Score {custom_score} is below minimum {}", profile.min_score));
    }

    // 9. Upgrade check when a file already exists.
    let q_rank = quality_rank(&parsed.quality);
    let mut is_upgrade = false;
    if has_file {
        let cur_rank = current_quality.map(quality_rank).unwrap_or(0);
        if !profile.upgrade_allowed {
            rejections.push("Upgrades are turned off for this profile".into());
        } else if cur_rank == 0 {
            // Existing files with unknown quality (for example already-converted
            // library files) are never automatically overwritten.
            rejections.push("Existing file quality is unknown; upgrades skipped to protect existing files".into());
        } else {
            let cutoff_rank = quality_rank(&profile.cutoff_quality);
            let already_at_cutoff = cur_rank >= cutoff_rank && current_score >= profile.cutoff_score;
            if already_at_cutoff {
                rejections.push("Existing file already meets quality cutoff".into());
            } else if q_rank > cur_rank {
                is_upgrade = true;
            } else if q_rank == cur_rank && custom_score > current_score {
                is_upgrade = true;
            } else {
                rejections.push("Not an upgrade over existing file".into());
            }
        }
    }

    // Total score: quality tier dominates, then custom score.
    let total_score = q_rank * 100 + custom_score;
    let approved = rejections.is_empty();

    ScoredRelease {
        release_id: String::new(),
        indexer_id: rel.indexer_id,
        indexer_name: rel.indexer_name,
        protocol: rel.protocol,
        title: rel.title,
        guid: rel.guid,
        download_url: rel.download_url,
        info_url: rel.info_url,
        size_bytes: rel.size_bytes,
        seeders: rel.seeders,
        peers: rel.peers,
        age_days: rel.age_days,
        published_at: rel.published_at,
        quality: parsed.quality,
        video_codec: parsed.video_codec,
        hdr: parsed.hdr,
        audio: parsed.audio,
        release_group: parsed.release_group,
        season: parsed.season,
        episodes: parsed.episodes,
        is_season_pack: parsed.is_season_pack,
        quality_rank: q_rank,
        custom_score,
        total_score,
        approved,
        rejections,
        is_upgrade,
    }
}

fn matches_movie(
    rel: &IndexerRelease,
    parsed: &ParsedRelease,
    tmdb_id: i64,
    imdb_id: Option<&str>,
    title: &str,
    year: Option<i64>,
) -> bool {
    if rel.tmdb_id.is_some_and(|id| id == tmdb_id) || parsed.tmdb_id == Some(tmdb_id) {
        return true;
    }
    if let Some(want_imdb) = imdb_id.filter(|i| !i.is_empty()) {
        let norm = |s: &str| s.trim_start_matches("tt").to_ascii_lowercase();
        if rel.imdb_id.as_deref().is_some_and(|i| norm(i) == norm(want_imdb))
            || parsed.imdb_id.as_deref().is_some_and(|i| norm(i) == norm(want_imdb))
        {
            return true;
        }
    }
    let want_title = normalize_title(title);
    let got_title = normalize_title(&parsed.title);
    if want_title.is_empty() || got_title != want_title {
        return false;
    }
    match (year, parsed.year) {
        (Some(w), Some(g)) => (w - g as i64).abs() <= 1,
        _ => true,
    }
}

fn matches_show(
    rel: &IndexerRelease,
    parsed: &ParsedRelease,
    tmdb_id: i64,
    tvdb_id: Option<i64>,
    imdb_id: Option<&str>,
    show_title: &str,
    year: Option<i64>,
) -> bool {
    if rel.tmdb_id == Some(tmdb_id) {
        return true;
    }
    if let Some(tvdb) = tvdb_id {
        if rel.tvdb_id == Some(tvdb) {
            return true;
        }
    }
    if let Some(want_imdb) = imdb_id.filter(|i| !i.is_empty()) {
        let norm = |s: &str| s.trim_start_matches("tt").to_ascii_lowercase();
        if rel.imdb_id.as_deref().is_some_and(|i| norm(i) == norm(want_imdb)) {
            return true;
        }
    }
    let want = normalize_title(show_title);
    let got = normalize_title(&parsed.title);
    if want.is_empty() {
        return false;
    }
    if got == want {
        return true;
    }
    // Many show releases append the premiere year ("Fallout 2024 S01E01").
    if let Some(y) = year {
        let with_year = format!("{want} {y}");
        if got == with_year {
            return true;
        }
    }
    false
}

/// Checks for a word/term boundary match in a lowercase release string.
fn contains_word(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0
            || !haystack[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric());
        let after = abs + needle.len();
        let after_ok = after >= haystack.len()
            || !haystack[after..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn sample_profile() -> QualityProfile {
        QualityProfile {
            id: 1,
            name: "HD/4K".into(),
            allowed_qualities: vec![
                "WEBDL-1080p".into(),
                "Bluray-1080p".into(),
                "WEBDL-2160p".into(),
                "Bluray-2160p".into(),
                "Remux-2160p".into(),
            ],
            cutoff_quality: "Bluray-2160p".into(),
            upgrade_allowed: true,
            min_score: 0,
            cutoff_score: 50,
            preferred_words: vec![
                PreferredWord { word: "HDR10".into(), score: 25 },
                PreferredWord { word: "Atmos".into(), score: 15 },
            ],
            blocked_words: vec!["KORSUB".into(), "FRENCH".into()],
            min_size_mb_per_min: 0.0,
            max_size_mb_per_min: 0.0,
            is_default: true,
        }
    }

    fn mk(title: &str, size: i64) -> IndexerRelease {
        IndexerRelease {
            indexer_id: 1,
            indexer_name: "Geek".into(),
            protocol: "usenet".into(),
            title: title.into(),
            guid: title.into(),
            download_url: "https://example.invalid/nzb".into(),
            info_url: None,
            size_bytes: size,
            seeders: None,
            peers: None,
            age_days: Some(2),
            published_at: None,
            tmdb_id: None,
            imdb_id: None,
            tvdb_id: None,
        }
    }

    #[test]
    fn ranks_best_quality_and_custom_score_first() {
        let p = sample_profile();
        let target = Target::Movie {
            tmdb_id: 693134,
            imdb_id: Some("tt15239678"),
            title: "Dune: Part Two",
            year: Some(2024),
            runtime_min: Some(166),
            has_file: false,
            current_quality: None,
            current_score: 0,
        };
        let list = vec![
            mk("Dune.Part.Two.2024.1080p.WEB-DL.H264-GRP", 8_000_000_000),
            mk("Dune.Part.Two.2024.2160p.BluRay.HDR10.Atmos.x265-GRP", 25_000_000_000),
            mk("Dune.Part.Two.2024.2160p.FRENCH.BluRay.x265-GRP", 24_000_000_000),
            mk("Dune.Part.Two.2024.HDCAM-BAD", 2_000_000_000),
        ];
        let scored = evaluate_releases(list, &target, &p, &HashSet::new(), &HashMap::new());
        assert!(scored[0].approved);
        assert_eq!(scored[0].quality, "Bluray-2160p");
        assert_eq!(scored[0].custom_score, 40);
        assert!(scored[1].approved);
        assert_eq!(scored[1].quality, "WEBDL-1080p");
        assert!(!scored[2].approved);
        assert!(!scored[3].approved);
    }

    #[test]
    fn respects_upgrades_and_blocklist() {
        let p = sample_profile();
        let target = Target::Movie {
            tmdb_id: 1,
            imdb_id: None,
            title: "Arrival",
            year: Some(2016),
            runtime_min: Some(116),
            has_file: true,
            current_quality: Some("WEBDL-1080p"),
            current_score: 0,
        };
        let mut bl = HashSet::new();
        bl.insert("arrival.2016.2160p.remux-bad".into());
        let list = vec![
            mk("Arrival.2016.2160p.REMUX-BAD", 50_000_000_000),
            mk("Arrival.2016.1080p.WEB-DL-SAME", 5_000_000_000),
            mk("Arrival.2016.2160p.BluRay.HDR10-GOOD", 20_000_000_000),
        ];
        let scored = evaluate_releases(list, &target, &p, &bl, &HashMap::new());
        assert!(scored[0].approved && scored[0].is_upgrade);
        assert_eq!(scored[0].title, "Arrival.2016.2160p.BluRay.HDR10-GOOD");
        assert!(!scored[1].approved);
        assert!(!scored[2].approved);
    }
}
