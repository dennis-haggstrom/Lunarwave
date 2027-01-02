//! Built-in Radarr (films) and Sonarr (shows) for Lunarwave.
//!
//! Manages indexers (Newznab/Torznab), download clients (SABnzbd, NZBGet,
//! qBittorrent, Transmission), quality profiles, monitored movies and shows,
//! automatic RSS sync, interactive release search, download queue tracking,
//! completed download importing, history, blocklist, and import exclusions.

pub mod api;
pub mod client;
pub mod importer;
pub mod indexer;
pub mod parser;
pub mod scorer;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::{AppState, now};
use client::DownloadClient;
use importer::ImportConfig;
use indexer::{Indexer, IndexerRelease};
use scorer::{PreferredWord, QualityProfile, ScoredRelease, Target};

/// Server-side cache of recent interactive search results so download URLs
/// (which often embed indexer API keys) never leave the server.
#[derive(Clone)]
struct CachedRelease {
    download_url: String,
    release_title: String,
    protocol: String,
    indexer_name: String,
    quality: String,
    score: i32,
    size_bytes: i64,
    season: Option<i64>,
    episodes: Vec<i64>,
    stored_at: Instant,
}

const RELEASE_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const RELEASE_CACHE_MAX: usize = 2000;
static RELEASE_CACHE: LazyLock<Mutex<HashMap<String, CachedRelease>>> = LazyLock::new(Default::default);

fn cache_releases(list: &mut [ScoredRelease]) {
    let mut cache = RELEASE_CACHE.lock().unwrap();
    let now_i = Instant::now();
    if cache.len() >= RELEASE_CACHE_MAX {
        cache.retain(|_, v| now_i.duration_since(v.stored_at) < RELEASE_CACHE_TTL);
        if cache.len() >= RELEASE_CACHE_MAX {
            cache.clear();
        }
    }
    for r in list.iter_mut() {
        let token = crate::auth::new_token()[..24].to_string();
        cache.insert(
            token.clone(),
            CachedRelease {
                download_url: r.download_url.clone(),
                release_title: r.title.clone(),
                protocol: r.protocol.clone(),
                indexer_name: r.indexer_name.clone(),
                quality: r.quality.clone(),
                score: r.custom_score,
                size_bytes: r.size_bytes,
                season: r.season,
                episodes: r.episodes.clone(),
                stored_at: now_i,
            },
        );
        r.release_id = token;
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManualGrabInput {
    pub release_id: String,
    pub kind: String,
    pub tmdb_id: i64,
    pub title: String,
    pub movie_id: Option<i64>,
    pub show_id: Option<i64>,
    pub season_number: Option<i64>,
    #[serde(default)]
    pub episode_numbers: Vec<i64>,
}

/// Resolves an opaque `release_id` from the server-side search cache and grabs it.
pub async fn grab_cached_release(s: &AppState, input: ManualGrabInput) -> Result<i64> {
    let cached = {
        let mut cache = RELEASE_CACHE.lock().unwrap();
        let now_i = Instant::now();
        cache.retain(|_, v| now_i.duration_since(v.stored_at) < RELEASE_CACHE_TTL);
        cache.get(&input.release_id).cloned()
    }
    .ok_or_else(|| anyhow!("that release search expired; search again first"))?;
    let episodes = if !input.episode_numbers.is_empty() {
        input.episode_numbers
    } else {
        cached.episodes
    };
    grab_release(
        s,
        GrabInput {
            kind: input.kind,
            tmdb_id: input.tmdb_id,
            title: input.title,
            movie_id: input.movie_id,
            show_id: input.show_id,
            season_number: input.season_number.or(cached.season),
            episode_numbers: episodes,
            release_title: cached.release_title,
            download_url: cached.download_url,
            protocol: cached.protocol,
            indexer_name: cached.indexer_name,
            quality: cached.quality,
            score: cached.score,
            size_bytes: cached.size_bytes,
        },
    )
    .await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArrSettings {
    pub movies_enabled: bool,
    pub shows_enabled: bool,
    pub rss_interval_min: i64,
    pub movie_root_folder: String,
    pub show_root_folder: String,
    pub movie_folder_format: String,
    pub movie_file_format: String,
    pub show_folder_format: String,
    pub season_folder_format: String,
    pub episode_file_format: String,
    pub import_mode_usenet: String,
    pub import_mode_torrent: String,
    pub failed_redownload: bool,
    pub last_rss_sync: Option<String>,
}

impl ArrSettings {
    pub fn default_for(s: &AppState) -> Self {
        Self {
            movies_enabled: false,
            shows_enabled: false,
            rss_interval_min: 30,
            movie_root_folder: s
                .config
                .movie_dirs
                .first()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "/media/movies".into()),
            show_root_folder: s
                .config
                .show_dirs
                .first()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "/media/tv".into()),
            movie_folder_format: "{Title} ({Year}) [tmdbid-{TmdbId}]".into(),
            movie_file_format: "{Title} ({Year}) [{Quality}]".into(),
            show_folder_format: "{Show} ({Year}) [tmdbid-{TmdbId}]".into(),
            season_folder_format: "Season {Season:00}".into(),
            episode_file_format: "{Show} - S{Season:00}E{Episode:00} - {EpisodeTitle} [{Quality}]".into(),
            import_mode_usenet: "move".into(),
            import_mode_torrent: "hardlink".into(),
            failed_redownload: true,
            last_rss_sync: None,
        }
    }

    pub fn import_config(&self, protocol: &str) -> ImportConfig {
        let mode = if protocol == "torrent" {
            self.import_mode_torrent.clone()
        } else {
            self.import_mode_usenet.clone()
        };
        ImportConfig {
            movie_folder_format: self.movie_folder_format.clone(),
            movie_file_format: self.movie_file_format.clone(),
            show_folder_format: self.show_folder_format.clone(),
            season_folder_format: self.season_folder_format.clone(),
            episode_file_format: self.episode_file_format.clone(),
            mode,
        }
    }
}

/// Seeds built-in default quality profiles on a fresh database.
pub async fn seed(db: &SqlitePool) -> Result<()> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM arr_quality_profiles")
        .fetch_one(db)
        .await?;
    if count > 0 {
        return Ok(());
    }
    let t = now();
    // Upgrades default to off (0) on built-in profiles so existing/converted
    // files are never replaced until an Admin explicitly turns upgrades on.
    let defaults = [
        (
            "HD / 4K (Balanced)",
            vec!["WEBDL-1080p", "Bluray-1080p", "WEBDL-2160p", "Bluray-2160p", "Remux-2160p"],
            "Bluray-2160p",
            0,
            0,
            100,
            vec![
                PreferredWord { word: "HDR10".into(), score: 25 },
                PreferredWord { word: "Atmos".into(), score: 15 },
                PreferredWord { word: "Nordic".into(), score: 20 },
                PreferredWord { word: "Swedish".into(), score: 20 },
            ],
            1,
        ),
        (
            "Ultra-HD (2160p)",
            vec!["WEBRip-2160p", "WEBDL-2160p", "Bluray-2160p", "Remux-2160p"],
            "Remux-2160p",
            0,
            0,
            100,
            vec![
                PreferredWord { word: "HDR10".into(), score: 25 },
                PreferredWord { word: "DV".into(), score: 15 },
                PreferredWord { word: "Atmos".into(), score: 15 },
            ],
            0,
        ),
        (
            "HD-1080p",
            vec!["HDTV-1080p", "WEBRip-1080p", "WEBDL-1080p", "Bluray-1080p", "Remux-1080p"],
            "Bluray-1080p",
            0,
            0,
            50,
            vec![],
            0,
        ),
        (
            "Any",
            vec![
                "DVD",
                "WEBRip-480p",
                "WEBDL-480p",
                "HDTV-720p",
                "WEBRip-720p",
                "WEBDL-720p",
                "Bluray-720p",
                "HDTV-1080p",
                "WEBRip-1080p",
                "WEBDL-1080p",
                "Bluray-1080p",
                "Remux-1080p",
                "WEBDL-2160p",
                "Bluray-2160p",
                "Remux-2160p",
            ],
            "Bluray-1080p",
            0,
            0,
            0,
            vec![],
            0,
        ),
    ];
    for (name, allowed, cutoff, upg, min_s, cut_s, prefs, is_def) in defaults {
        sqlx::query(
            "INSERT INTO arr_quality_profiles \
             (name, allowed_qualities, cutoff_quality, upgrade_allowed, min_score, cutoff_score, preferred_words, blocked_words, is_default, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, '[]', ?, ?)",
        )
        .bind(name)
        .bind(serde_json::to_string(&allowed)?)
        .bind(cutoff)
        .bind(upg)
        .bind(min_s)
        .bind(cut_s)
        .bind(serde_json::to_string(&prefs)?)
        .bind(is_def)
        .bind(&t)
        .execute(db)
        .await?;
    }
    Ok(())
}

pub async fn get_settings(s: &AppState) -> Result<ArrSettings> {
    let mut cfg = ArrSettings::default_for(s);
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM arr_settings")
        .fetch_all(&s.db)
        .await?;
    for (k, v) in rows {
        match k.as_str() {
            "movies_enabled" => cfg.movies_enabled = v == "1",
            "shows_enabled" => cfg.shows_enabled = v == "1",
            "rss_interval_min" => cfg.rss_interval_min = v.parse().unwrap_or(30).clamp(5, 720),
            "movie_root_folder" if !v.trim().is_empty() => cfg.movie_root_folder = v,
            "show_root_folder" if !v.trim().is_empty() => cfg.show_root_folder = v,
            "movie_folder_format" if !v.trim().is_empty() => cfg.movie_folder_format = v,
            "movie_file_format" if !v.trim().is_empty() => cfg.movie_file_format = v,
            "show_folder_format" if !v.trim().is_empty() => cfg.show_folder_format = v,
            "season_folder_format" if !v.trim().is_empty() => cfg.season_folder_format = v,
            "episode_file_format" if !v.trim().is_empty() => cfg.episode_file_format = v,
            "import_mode_usenet" if matches!(v.as_str(), "move" | "hardlink") => cfg.import_mode_usenet = v,
            "import_mode_torrent" if matches!(v.as_str(), "move" | "hardlink") => cfg.import_mode_torrent = v,
            "failed_redownload" => cfg.failed_redownload = v == "1",
            "last_rss_sync" if !v.trim().is_empty() => cfg.last_rss_sync = Some(v),
            _ => {}
        }
    }
    Ok(cfg)
}

pub async fn set_setting(db: &SqlitePool, key: &str, value: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO arr_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn save_settings(db: &SqlitePool, cfg: &ArrSettings) -> Result<()> {
    let pairs = [
        ("movies_enabled", if cfg.movies_enabled { "1" } else { "0" }.to_string()),
        ("shows_enabled", if cfg.shows_enabled { "1" } else { "0" }.to_string()),
        ("rss_interval_min", cfg.rss_interval_min.clamp(5, 720).to_string()),
        ("movie_root_folder", cfg.movie_root_folder.trim().to_string()),
        ("show_root_folder", cfg.show_root_folder.trim().to_string()),
        ("movie_folder_format", cfg.movie_folder_format.trim().to_string()),
        ("movie_file_format", cfg.movie_file_format.trim().to_string()),
        ("show_folder_format", cfg.show_folder_format.trim().to_string()),
        ("season_folder_format", cfg.season_folder_format.trim().to_string()),
        ("episode_file_format", cfg.episode_file_format.trim().to_string()),
        ("import_mode_usenet", if cfg.import_mode_usenet == "hardlink" { "hardlink" } else { "move" }.to_string()),
        ("import_mode_torrent", if cfg.import_mode_torrent == "move" { "move" } else { "hardlink" }.to_string()),
        ("failed_redownload", if cfg.failed_redownload { "1" } else { "0" }.to_string()),
    ];
    for (k, v) in pairs {
        set_setting(db, k, &v).await?;
    }
    Ok(())
}

/// Whether Lunarwave's built-in Radarr is turned on.
pub async fn movies_active(s: &AppState) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM arr_settings WHERE key = 'movies_enabled'")
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten()
        .is_some_and(|v| v == "1")
}

/// Whether Lunarwave's built-in Sonarr is turned on.
pub async fn shows_active(s: &AppState) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM arr_settings WHERE key = 'shows_enabled'")
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten()
        .is_some_and(|v| v == "1")
}

/// Loads all quality profiles from the database.
pub async fn load_profiles(db: &SqlitePool) -> Result<Vec<QualityProfile>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: i64,
        name: String,
        allowed_qualities: String,
        cutoff_quality: String,
        upgrade_allowed: bool,
        min_score: i32,
        cutoff_score: i32,
        preferred_words: String,
        blocked_words: String,
        min_size_mb_per_min: f64,
        max_size_mb_per_min: f64,
        is_default: bool,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, allowed_qualities, cutoff_quality, upgrade_allowed, min_score, cutoff_score, \
         preferred_words, blocked_words, min_size_mb_per_min, max_size_mb_per_min, is_default \
         FROM arr_quality_profiles ORDER BY is_default DESC, name COLLATE NOCASE",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| QualityProfile {
            id: r.id,
            name: r.name,
            allowed_qualities: serde_json::from_str(&r.allowed_qualities).unwrap_or_default(),
            cutoff_quality: r.cutoff_quality,
            upgrade_allowed: r.upgrade_allowed,
            min_score: r.min_score,
            cutoff_score: r.cutoff_score,
            preferred_words: serde_json::from_str(&r.preferred_words).unwrap_or_default(),
            blocked_words: serde_json::from_str(&r.blocked_words).unwrap_or_default(),
            min_size_mb_per_min: r.min_size_mb_per_min,
            max_size_mb_per_min: r.max_size_mb_per_min,
            is_default: r.is_default,
        })
        .collect())
}

pub async fn profile_by_id(db: &SqlitePool, id: Option<i64>) -> Result<QualityProfile> {
    let all = load_profiles(db).await?;
    if let Some(id) = id {
        if let Some(p) = all.iter().find(|p| p.id == id) {
            return Ok(p.clone());
        }
    }
    all.into_iter()
        .next()
        .ok_or_else(|| anyhow!("no quality profile found"))
}

pub async fn default_profile_id(db: &SqlitePool) -> Option<i64> {
    sqlx::query_scalar("SELECT id FROM arr_quality_profiles ORDER BY is_default DESC, id LIMIT 1")
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
}

pub async fn enabled_indexers(db: &SqlitePool, movies: bool, for_rss: bool) -> Result<Vec<Indexer>> {
    let col = if movies { "enable_movies" } else { "enable_shows" };
    let mode_col = if for_rss { "enable_rss" } else { "enable_search" };
    let sql = format!(
        "SELECT * FROM arr_indexers WHERE enabled = 1 AND {col} = 1 AND {mode_col} = 1 ORDER BY priority ASC, id ASC"
    );
    Ok(sqlx::query_as(&sql).fetch_all(db).await?)
}

pub async fn enabled_clients(db: &SqlitePool, protocol: Option<&str>) -> Result<Vec<DownloadClient>> {
    let all: Vec<DownloadClient> =
        sqlx::query_as("SELECT * FROM arr_clients WHERE enabled = 1 ORDER BY priority ASC, id ASC")
            .fetch_all(db)
            .await?;
    Ok(match protocol {
        Some(p) => all.into_iter().filter(|c| c.protocol() == p).collect(),
        None => all,
    })
}

async fn blocklist_for(db: &SqlitePool, kind: &str, tmdb_id: i64) -> Result<HashSet<String>> {
    let list: Vec<String> = sqlx::query_scalar(
        "SELECT lower(release_title) FROM arr_blocklist WHERE kind = ? AND tmdb_id = ?",
    )
    .bind(kind)
    .bind(tmdb_id)
    .fetch_all(db)
    .await?;
    Ok(list.into_iter().collect())
}

async fn log_history(
    db: &SqlitePool,
    kind: &str,
    tmdb_id: i64,
    title: &str,
    season: Option<i64>,
    episode: Option<i64>,
    event_type: &str,
    release_title: &str,
    quality: &str,
    score: i32,
    indexer_name: &str,
    download_client: &str,
    file_path: Option<&str>,
    details: Option<&str>,
) {
    let _ = sqlx::query(
        "INSERT INTO arr_history \
         (kind, tmdb_id, title, season_number, episode_number, event_type, release_title, quality, score, indexer_name, download_client, file_path, details, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(kind)
    .bind(tmdb_id)
    .bind(title)
    .bind(season)
    .bind(episode)
    .bind(event_type)
    .bind(release_title)
    .bind(quality)
    .bind(score)
    .bind(indexer_name)
    .bind(download_client)
    .bind(file_path)
    .bind(details)
    .bind(now())
    .execute(db)
    .await;
}

// ==================== Movies (built-in Radarr) ====================

/// Adds a film by TMDB id (or re-monitors it) and optionally starts a search.
pub async fn add_or_monitor_movie(
    s: &AppState,
    tmdb_id: i64,
    profile_id: Option<i64>,
    root_folder: Option<String>,
    minimum_availability: Option<String>,
    monitored: bool,
    search_now: bool,
) -> Result<i64> {
    // Lift any exclusion so an explicit add/request works again.
    let _ = sqlx::query("DELETE FROM arr_exclusions WHERE kind = 'movie' AND tmdb_id = ?")
        .bind(tmdb_id)
        .execute(&s.db)
        .await;

    let existing: Option<(i64, bool)> =
        sqlx::query_as("SELECT id, has_file FROM arr_movies WHERE tmdb_id = ?")
            .bind(tmdb_id)
            .fetch_optional(&s.db)
            .await?;

    let movie_id = if let Some((id, has_file)) = existing {
        sqlx::query("UPDATE arr_movies SET monitored = ?, updated_at = ? WHERE id = ?")
            .bind(monitored)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
        if has_file && !search_now {
            return Ok(id);
        }
        id
    } else {
        let cfg = get_settings(s).await?;
        let tmdb = s
            .tmdb
            .as_ref()
            .ok_or_else(|| anyhow!("search needs a TMDB key on the server"))?;
        let detail = tmdb.details(tmdb_id).await?;
        let imdb_id = tmdb
            .json(&format!("movie/{tmdb_id}/external_ids"))
            .await
            .ok()
            .and_then(|v| v["imdb_id"].as_str().filter(|s| !s.is_empty()).map(str::to_string));
        let dates = crate::release::dates_of(s, vec![("movie".into(), tmdb_id)]).await;
        let d = dates.get(&("movie".into(), tmdb_id));
        let cinema_date = d.and_then(|x| x.cinema.clone());
        let digital_date = d.and_then(|x| x.digital.clone());
        let lib_file: Option<(String, i64)> = sqlx::query_as(
            "SELECT path, COALESCE(size_bytes, 0) FROM movies WHERE tmdb_id = ? AND missing = 0 LIMIT 1",
        )
        .bind(tmdb_id)
        .fetch_optional(&s.db)
        .await?;
        let has_file = lib_file.is_some();
        let file_path = lib_file.as_ref().map(|x| x.0.clone());
        let size_bytes = lib_file.as_ref().map(|x| x.1).unwrap_or(0);
        let cur_quality = file_path
            .as_deref()
            .map(|p| parser::parse_release(p).quality)
            .filter(|q| q != "Unknown");
        let min_avail = minimum_availability
            .filter(|v| matches!(v.as_str(), "announced" | "in_cinemas" | "released"))
            .unwrap_or_else(|| "released".into());
        let status = if has_file {
            "downloaded"
        } else if movie_is_available(
            &min_avail,
            detail.release_date.as_deref(),
            cinema_date.as_deref(),
            digital_date.as_deref(),
        ) {
            "missing"
        } else {
            "unreleased"
        };
        let root = root_folder
            .filter(|r| !r.trim().is_empty())
            .unwrap_or(cfg.movie_root_folder);
        let prof = match profile_id {
            Some(p) => Some(p),
            None => default_profile_id(&s.db).await,
        };
        let t = now();
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_movies \
             (tmdb_id, imdb_id, title, year, overview, poster_path, backdrop_path, release_date, cinema_date, digital_date, runtime_min, \
              monitored, quality_profile_id, root_folder, minimum_availability, status, has_file, file_path, current_quality, size_bytes, added_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(tmdb_id)
        .bind(&imdb_id)
        .bind(&detail.title)
        .bind(detail.year().map(i64::from))
        .bind(&detail.overview)
        .bind(&detail.poster_path)
        .bind(&detail.backdrop_path)
        .bind(&detail.release_date)
        .bind(&cinema_date)
        .bind(&digital_date)
        .bind(detail.runtime)
        .bind(monitored)
        .bind(prof)
        .bind(&root)
        .bind(&min_avail)
        .bind(status)
        .bind(has_file)
        .bind(&file_path)
        .bind(&cur_quality)
        .bind(size_bytes)
        .bind(&t)
        .bind(&t)
        .fetch_one(&s.db)
        .await?;
        id
    };

    if search_now {
        let s_bg = s.clone();
        tokio::spawn(async move {
            if let Err(e) = search_and_grab_movie(&s_bg, movie_id).await {
                tracing::warn!("movie search {movie_id}: {e:#}");
            }
        });
    }
    Ok(movie_id)
}

fn movie_is_available(
    min_avail: &str,
    release_date: Option<&str>,
    cinema_date: Option<&str>,
    digital_date: Option<&str>,
) -> bool {
    if min_avail == "announced" {
        return true;
    }
    let today = crate::day::today().to_string();
    if min_avail == "in_cinemas" {
        return cinema_date
            .or(release_date)
            .is_none_or(|d| d <= today.as_str());
    }
    // "released": digital/disc date if known, otherwise 90 days after cinema/release date or past date.
    if let Some(dig) = digital_date {
        return dig <= today.as_str();
    }
    if let Some(rel) = release_date.or(cinema_date) {
        return rel <= today.as_str();
    }
    true
}

/// Interactive release search for one monitored movie.
pub async fn search_movie_releases(s: &AppState, movie_id: i64) -> Result<Vec<ScoredRelease>> {
    #[derive(sqlx::FromRow)]
    struct M {
        tmdb_id: i64,
        imdb_id: Option<String>,
        title: String,
        year: Option<i64>,
        runtime_min: Option<i64>,
        quality_profile_id: Option<i64>,
        has_file: bool,
        current_quality: Option<String>,
        current_score: i32,
    }
    let m: M = sqlx::query_as(
        "SELECT tmdb_id, imdb_id, title, year, runtime_min, quality_profile_id, has_file, current_quality, current_score \
         FROM arr_movies WHERE id = ?",
    )
    .bind(movie_id)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(|| anyhow!("monitored movie not found"))?;

    let indexers = enabled_indexers(&s.db, true, false).await?;
    if indexers.is_empty() {
        return Ok(Vec::new());
    }
    let profile = profile_by_id(&s.db, m.quality_profile_id).await?;
    let blocklist = blocklist_for(&s.db, "movie", m.tmdb_id).await?;
    let min_seeders: HashMap<i64, i64> = indexers.iter().map(|i| (i.id, i.min_seeders)).collect();

    let mut set = tokio::task::JoinSet::new();
    for idx in indexers {
        let (tmdb_id, imdb_id, title, year) = (m.tmdb_id, m.imdb_id.clone(), m.title.clone(), m.year);
        let db = s.db.clone();
        set.spawn(async move {
            match indexer::search_movie(&idx, tmdb_id, imdb_id.as_deref(), &title, year).await {
                Ok(list) => {
                    let _ = sqlx::query("UPDATE arr_indexers SET last_error = NULL WHERE id = ?")
                        .bind(idx.id)
                        .execute(&db)
                        .await;
                    list
                }
                Err(e) => {
                    let msg = indexer::redact(&format!("{e:#}"), &idx.api_key);
                    let _ = sqlx::query("UPDATE arr_indexers SET last_error = ? WHERE id = ?")
                        .bind(&msg)
                        .bind(idx.id)
                        .execute(&db)
                        .await;
                    tracing::warn!("indexer {} movie search: {msg}", idx.name);
                    Vec::new()
                }
            }
        });
    }

    let mut all = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(list) = res {
            all.extend(list);
        }
    }

    let target = Target::Movie {
        tmdb_id: m.tmdb_id,
        imdb_id: m.imdb_id.as_deref(),
        title: &m.title,
        year: m.year,
        runtime_min: m.runtime_min,
        has_file: m.has_file,
        current_quality: m.current_quality.as_deref(),
        current_score: m.current_score,
    };
    let _ = sqlx::query("UPDATE arr_movies SET last_searched_at = ? WHERE id = ?")
        .bind(now())
        .bind(movie_id)
        .execute(&s.db)
        .await;
    let mut scored = scorer::evaluate_releases(all, &target, &profile, &blocklist, &min_seeders);
    cache_releases(&mut scored);
    Ok(scored)
}

/// Automatically searches and grabs the best approved release for a movie.
pub async fn search_and_grab_movie(s: &AppState, movie_id: i64) -> Result<Option<String>> {
    // Skip if already actively downloading.
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM arr_downloads WHERE movie_id = ? AND status IN ('queued', 'downloading', 'completed', 'importing'))",
    )
    .bind(movie_id)
    .fetch_one(&s.db)
    .await?;
    if active {
        return Ok(None);
    }
    let releases = search_movie_releases(s, movie_id).await?;
    let Some(best) = releases.into_iter().find(|r| r.approved) else {
        return Ok(None);
    };
    let (tmdb_id, title): (i64, String) =
        sqlx::query_as("SELECT tmdb_id, title FROM arr_movies WHERE id = ?")
            .bind(movie_id)
            .fetch_one(&s.db)
            .await?;
    grab_release(
        s,
        GrabInput {
            kind: "movie".into(),
            tmdb_id,
            title,
            movie_id: Some(movie_id),
            show_id: None,
            season_number: None,
            episode_numbers: vec![],
            release_title: best.title.clone(),
            download_url: best.download_url,
            protocol: best.protocol,
            indexer_name: best.indexer_name,
            quality: best.quality,
            score: best.custom_score,
            size_bytes: best.size_bytes,
        },
    )
    .await?;
    Ok(Some(best.title))
}

pub async fn movie_has_file(s: &AppState, tmdb_id: i64) -> bool {
    sqlx::query_scalar::<_, bool>("SELECT COALESCE(has_file, 0) FROM arr_movies WHERE tmdb_id = ?")
        .bind(tmdb_id)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// Clears the movie's current file marker and searches for a fresh release.
pub async fn refetch_movie(s: &AppState, tmdb_id: i64) -> Result<()> {
    let id = match sqlx::query_scalar::<_, i64>("SELECT id FROM arr_movies WHERE tmdb_id = ?")
        .bind(tmdb_id)
        .fetch_optional(&s.db)
        .await?
    {
        Some(id) => {
            sqlx::query(
                "UPDATE arr_movies SET monitored = 1, has_file = 0, status = 'missing', current_quality = NULL, current_score = 0, updated_at = ? WHERE id = ?",
            )
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
            id
        }
        None => add_or_monitor_movie(s, tmdb_id, None, None, None, true, false).await?,
    };
    let _ = search_and_grab_movie(s, id).await?;
    Ok(())
}

// ==================== Shows (built-in Sonarr) ====================

/// Adds a TV show by TMDB id (or updates monitored seasons) and optionally searches.
pub async fn add_or_monitor_show(
    s: &AppState,
    tmdb_id: i64,
    picked_seasons: Option<&[i64]>,
    profile_id: Option<i64>,
    root_folder: Option<String>,
    season_folder: Option<bool>,
    monitored: bool,
    monitor_new_seasons: bool,
    search_now: bool,
) -> Result<i64> {
    let _ = sqlx::query("DELETE FROM arr_exclusions WHERE kind = 'show' AND tmdb_id = ?")
        .bind(tmdb_id)
        .execute(&s.db)
        .await;

    let existing: Option<i64> =
        sqlx::query_scalar("SELECT id FROM arr_shows WHERE tmdb_id = ?")
            .bind(tmdb_id)
            .fetch_optional(&s.db)
            .await?;

    let show_id = if let Some(id) = existing {
        sqlx::query("UPDATE arr_shows SET monitored = ?, updated_at = ? WHERE id = ?")
            .bind(monitored)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
        if let Some(picked) = picked_seasons {
            for &sn in picked {
                sqlx::query(
                    "INSERT INTO arr_seasons (show_id, season_number, monitored) VALUES (?, ?, 1) \
                     ON CONFLICT(show_id, season_number) DO UPDATE SET monitored = 1",
                )
                .bind(id)
                .bind(sn)
                .execute(&s.db)
                .await?;
                sqlx::query("UPDATE arr_episodes SET monitored = 1 WHERE show_id = ? AND season_number = ?")
                    .bind(id)
                    .bind(sn)
                    .execute(&s.db)
                    .await?;
            }
        }
        id
    } else {
        let cfg = get_settings(s).await?;
        let tmdb = s
            .tmdb
            .as_ref()
            .ok_or_else(|| anyhow!("search needs a TMDB key on the server"))?;
        let raw = tmdb.json(&format!("tv/{tmdb_id}")).await?;
        let title = raw["name"]
            .as_str()
            .ok_or_else(|| anyhow!("TMDB returned no show title"))?
            .to_string();
        let first_air = raw["first_air_date"].as_str().map(str::to_string);
        let year = first_air
            .as_deref()
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse::<i64>().ok());
        let overview = raw["overview"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        let poster_path = raw["poster_path"].as_str().map(str::to_string);
        let backdrop_path = raw["backdrop_path"].as_str().map(str::to_string);
        let network = raw["networks"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|n| n["name"].as_str())
            .map(str::to_string);
        let show_status = raw["status"].as_str().map(str::to_string);

        let ext = tmdb.json(&format!("tv/{tmdb_id}/external_ids")).await.ok();
        let tvdb_id = ext.as_ref().and_then(|v| v["tvdb_id"].as_i64()).filter(|id| *id > 0);
        let imdb_id = ext
            .as_ref()
            .and_then(|v| v["imdb_id"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let root = root_folder
            .filter(|r| !r.trim().is_empty())
            .unwrap_or(cfg.show_root_folder);
        let prof = match profile_id {
            Some(p) => Some(p),
            None => default_profile_id(&s.db).await,
        };
        let t = now();
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_shows \
             (tmdb_id, tvdb_id, imdb_id, title, year, overview, poster_path, backdrop_path, first_air_date, network, show_status, \
              monitored, monitor_new_seasons, season_folder, quality_profile_id, root_folder, added_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(tmdb_id)
        .bind(tvdb_id)
        .bind(&imdb_id)
        .bind(&title)
        .bind(year)
        .bind(&overview)
        .bind(&poster_path)
        .bind(&backdrop_path)
        .bind(&first_air)
        .bind(&network)
        .bind(&show_status)
        .bind(monitored)
        .bind(monitor_new_seasons)
        .bind(season_folder.unwrap_or(true))
        .bind(prof)
        .bind(&root)
        .bind(&t)
        .bind(&t)
        .fetch_one(&s.db)
        .await?;

        refresh_show_episodes(s, id, tmdb_id, picked_seasons).await?;
        id
    };

    if search_now {
        let s_bg = s.clone();
        let picked = picked_seasons.map(|p| p.to_vec());
        tokio::spawn(async move {
            let res = match picked {
                Some(seasons) => {
                    for sn in seasons {
                        if let Err(e) = search_season_and_grab(&s_bg, show_id, sn).await {
                            tracing::warn!("show {show_id} S{sn:02} search: {e:#}");
                        }
                    }
                    Ok(())
                }
                None => search_show_and_grab(&s_bg, show_id).await.map(|_| ()),
            };
            if let Err(e) = res {
                tracing::warn!("show search {show_id}: {e:#}");
            }
        });
    }
    Ok(show_id)
}

/// Refreshes a monitored show's seasons and episodes from TMDB and matches
/// existing episode files in Lunarwave's library.
pub async fn refresh_show_episodes(
    s: &AppState,
    show_id: i64,
    tmdb_id: i64,
    picked_seasons: Option<&[i64]>,
) -> Result<()> {
    let Some(tmdb) = &s.tmdb else {
        return Ok(());
    };
    let raw = tmdb.json(&format!("tv/{tmdb_id}")).await?;
    let monitor_new: bool = sqlx::query_scalar("SELECT monitor_new_seasons FROM arr_shows WHERE id = ?")
        .bind(show_id)
        .fetch_one(&s.db)
        .await
        .unwrap_or(true);
    let show_status = raw["status"].as_str().map(str::to_string);
    let _ = sqlx::query("UPDATE arr_shows SET show_status = ?, updated_at = ? WHERE id = ?")
        .bind(&show_status)
        .bind(now())
        .bind(show_id)
        .execute(&s.db)
        .await;

    // Existing episode files in Lunarwave's library.
    let lib_eps: HashMap<(i64, i64), (String, i64)> = sqlx::query_as::<_, (i64, i64, String, i64)>(
        "SELECT e.season, e.episode, e.path, COALESCE(e.size_bytes, 0) \
         FROM episodes e JOIN shows sh ON sh.id = e.show_id \
         WHERE sh.tmdb_id = ? AND sh.missing = 0 AND e.missing = 0",
    )
    .bind(tmdb_id)
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .map(|(sn, ep, p, sz)| ((sn, ep), (p, sz)))
    .collect();

    let seasons: Vec<i64> = raw["seasons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|sn| sn["season_number"].as_i64())
        .filter(|n| *n > 0)
        .collect();

    for sn in seasons {
        let existing_season: Option<bool> = sqlx::query_scalar(
            "SELECT monitored FROM arr_seasons WHERE show_id = ? AND season_number = ?",
        )
        .bind(show_id)
        .bind(sn)
        .fetch_optional(&s.db)
        .await?;
        let season_monitored = match (existing_season, picked_seasons) {
            (_, Some(picked)) => picked.contains(&sn),
            (Some(m), None) => m,
            (None, None) => monitor_new,
        };
        sqlx::query(
            "INSERT INTO arr_seasons (show_id, season_number, monitored) VALUES (?, ?, ?) \
             ON CONFLICT(show_id, season_number) DO UPDATE SET monitored = excluded.monitored",
        )
        .bind(show_id)
        .bind(sn)
        .bind(season_monitored)
        .execute(&s.db)
        .await?;

        let Ok(sd) = tmdb.season(tmdb_id, sn as i32).await else {
            continue;
        };
        for ep in sd.episodes {
            let ep_num = ep.episode_number as i64;
            let lib = lib_eps.get(&(sn, ep_num));
            let has_file = lib.is_some();
            let file_path = lib.map(|x| x.0.as_str());
            let size_bytes = lib.map(|x| x.1).unwrap_or(0);
            let cur_q = file_path
                .map(|p| parser::parse_release(p).quality)
                .filter(|q| q != "Unknown");
            sqlx::query(
                "INSERT INTO arr_episodes \
                 (show_id, season_number, episode_number, title, overview, air_date, monitored, has_file, file_path, current_quality, size_bytes) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT(show_id, season_number, episode_number) DO UPDATE SET \
                   title = COALESCE(excluded.title, arr_episodes.title), \
                   overview = COALESCE(excluded.overview, arr_episodes.overview), \
                   air_date = COALESCE(excluded.air_date, arr_episodes.air_date), \
                   has_file = CASE WHEN excluded.has_file = 1 THEN 1 ELSE arr_episodes.has_file END, \
                   file_path = COALESCE(excluded.file_path, arr_episodes.file_path), \
                   current_quality = COALESCE(arr_episodes.current_quality, excluded.current_quality), \
                   size_bytes = CASE WHEN excluded.size_bytes > 0 THEN excluded.size_bytes ELSE arr_episodes.size_bytes END",
            )
            .bind(show_id)
            .bind(sn)
            .bind(ep_num)
            .bind(&ep.name)
            .bind(&ep.overview)
            .bind(&ep.air_date)
            .bind(season_monitored)
            .bind(has_file)
            .bind(file_path)
            .bind(&cur_q)
            .bind(size_bytes)
            .execute(&s.db)
            .await?;
        }
    }
    Ok(())
}

/// Interactive release search for a TV show season or single episode.
pub async fn search_show_releases(
    s: &AppState,
    show_id: i64,
    season: i64,
    episode: Option<i64>,
) -> Result<Vec<ScoredRelease>> {
    #[derive(sqlx::FromRow)]
    struct Sh {
        tmdb_id: i64,
        tvdb_id: Option<i64>,
        imdb_id: Option<String>,
        title: String,
        year: Option<i64>,
        quality_profile_id: Option<i64>,
    }
    let sh: Sh = sqlx::query_as(
        "SELECT tmdb_id, tvdb_id, imdb_id, title, year, quality_profile_id FROM arr_shows WHERE id = ?",
    )
    .bind(show_id)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(|| anyhow!("monitored show not found"))?;

    let indexers = enabled_indexers(&s.db, false, false).await?;
    if indexers.is_empty() {
        return Ok(Vec::new());
    }
    let profile = profile_by_id(&s.db, sh.quality_profile_id).await?;
    let blocklist = blocklist_for(&s.db, "show", sh.tmdb_id).await?;
    let min_seeders: HashMap<i64, i64> = indexers.iter().map(|i| (i.id, i.min_seeders)).collect();

    let (has_file, current_quality, current_score) = if let Some(ep) = episode {
        sqlx::query_as::<_, (bool, Option<String>, i32)>(
            "SELECT has_file, current_quality, current_score FROM arr_episodes WHERE show_id = ? AND season_number = ? AND episode_number = ?",
        )
        .bind(show_id)
        .bind(season)
        .bind(ep)
        .fetch_optional(&s.db)
        .await?
        .unwrap_or((false, None, 0))
    } else {
        (false, None, 0)
    };

    let mut set = tokio::task::JoinSet::new();
    for idx in indexers {
        let (tmdb_id, tvdb_id, imdb_id, title) =
            (sh.tmdb_id, sh.tvdb_id, sh.imdb_id.clone(), sh.title.clone());
        let db = s.db.clone();
        set.spawn(async move {
            match indexer::search_show(&idx, tmdb_id, tvdb_id, imdb_id.as_deref(), &title, season, episode).await {
                Ok(list) => {
                    let _ = sqlx::query("UPDATE arr_indexers SET last_error = NULL WHERE id = ?")
                        .bind(idx.id)
                        .execute(&db)
                        .await;
                    list
                }
                Err(e) => {
                    let msg = indexer::redact(&format!("{e:#}"), &idx.api_key);
                    let _ = sqlx::query("UPDATE arr_indexers SET last_error = ? WHERE id = ?")
                        .bind(&msg)
                        .bind(idx.id)
                        .execute(&db)
                        .await;
                    tracing::warn!("indexer {} show search: {msg}", idx.name);
                    Vec::new()
                }
            }
        });
    }
    let mut all = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(list) = res {
            all.extend(list);
        }
    }

    let target = Target::Episode {
        tmdb_id: sh.tmdb_id,
        tvdb_id: sh.tvdb_id,
        imdb_id: sh.imdb_id.as_deref(),
        show_title: &sh.title,
        year: sh.year,
        season,
        episode,
        has_file,
        current_quality: current_quality.as_deref(),
        current_score,
        allow_season_pack: episode.is_none(),
    };
    let _ = sqlx::query("UPDATE arr_shows SET last_searched_at = ? WHERE id = ?")
        .bind(now())
        .bind(show_id)
        .execute(&s.db)
        .await;
    let mut scored = scorer::evaluate_releases(all, &target, &profile, &blocklist, &min_seeders);
    cache_releases(&mut scored);
    Ok(scored)
}

/// Searches for a specific season: prefers a season pack when multiple aired
/// episodes are missing, otherwise grabs individual episodes.
pub async fn search_season_and_grab(s: &AppState, show_id: i64, season: i64) -> Result<usize> {
    let today = crate::day::today().to_string();
    let missing_eps: Vec<i64> = sqlx::query_scalar(
        "SELECT episode_number FROM arr_episodes \
         WHERE show_id = ? AND season_number = ? AND monitored = 1 AND has_file = 0 \
         AND (air_date IS NULL OR air_date = '' OR air_date <= ?) ORDER BY episode_number",
    )
    .bind(show_id)
    .bind(season)
    .bind(&today)
    .fetch_all(&s.db)
    .await?;
    if missing_eps.is_empty() {
        return Ok(0);
    }
    let (tmdb_id, title): (i64, String) =
        sqlx::query_as("SELECT tmdb_id, title FROM arr_shows WHERE id = ?")
            .bind(show_id)
            .fetch_one(&s.db)
            .await?;

    // Check if an entire season pack is already downloading.
    let active_pack: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM arr_downloads WHERE show_id = ? AND season_number = ? AND episode_numbers = '[]' AND status IN ('queued', 'downloading', 'completed', 'importing'))",
    )
    .bind(show_id)
    .bind(season)
    .fetch_one(&s.db)
    .await?;
    if active_pack {
        return Ok(0);
    }

    let mut grabbed = 0;
    if missing_eps.len() >= 2 {
        let pack_candidates = search_show_releases(s, show_id, season, None).await?;
        if let Some(pack) = pack_candidates.into_iter().find(|r| r.approved && r.is_season_pack) {
            grab_release(
                s,
                GrabInput {
                    kind: "show".into(),
                    tmdb_id,
                    title,
                    movie_id: None,
                    show_id: Some(show_id),
                    season_number: Some(season),
                    episode_numbers: vec![],
                    release_title: pack.title,
                    download_url: pack.download_url,
                    protocol: pack.protocol,
                    indexer_name: pack.indexer_name,
                    quality: pack.quality,
                    score: pack.custom_score,
                    size_bytes: pack.size_bytes,
                },
            )
            .await?;
            return Ok(1);
        }
    }

    for ep in missing_eps {
        if search_episode_and_grab(s, show_id, season, ep).await?.is_some() {
            grabbed += 1;
        }
    }
    Ok(grabbed)
}

pub async fn search_episode_and_grab(
    s: &AppState,
    show_id: i64,
    season: i64,
    episode: i64,
) -> Result<Option<String>> {
    // Skip if already downloading this episode.
    let active_eps: Vec<String> = sqlx::query_scalar(
        "SELECT episode_numbers FROM arr_downloads WHERE show_id = ? AND season_number = ? AND status IN ('queued', 'downloading', 'completed', 'importing')",
    )
    .bind(show_id)
    .bind(season)
    .fetch_all(&s.db)
    .await?;
    for raw in active_eps {
        let eps: Vec<i64> = serde_json::from_str(&raw).unwrap_or_default();
        if eps.is_empty() || eps.contains(&episode) {
            return Ok(None);
        }
    }

    let list = search_show_releases(s, show_id, season, Some(episode)).await?;
    let Some(best) = list.into_iter().find(|r| r.approved) else {
        return Ok(None);
    };
    let (tmdb_id, title): (i64, String) =
        sqlx::query_as("SELECT tmdb_id, title FROM arr_shows WHERE id = ?")
            .bind(show_id)
            .fetch_one(&s.db)
            .await?;
    let ep_nums = if best.episodes.is_empty() {
        vec![episode]
    } else {
        best.episodes
    };
    grab_release(
        s,
        GrabInput {
            kind: "show".into(),
            tmdb_id,
            title,
            movie_id: None,
            show_id: Some(show_id),
            season_number: Some(season),
            episode_numbers: ep_nums,
            release_title: best.title.clone(),
            download_url: best.download_url,
            protocol: best.protocol,
            indexer_name: best.indexer_name,
            quality: best.quality,
            score: best.custom_score,
            size_bytes: best.size_bytes,
        },
    )
    .await?;
    Ok(Some(best.title))
}

pub async fn search_show_and_grab(s: &AppState, show_id: i64) -> Result<usize> {
    let seasons: Vec<i64> = sqlx::query_scalar(
        "SELECT season_number FROM arr_seasons WHERE show_id = ? AND monitored = 1 ORDER BY season_number",
    )
    .bind(show_id)
    .fetch_all(&s.db)
    .await?;
    let mut total = 0;
    for sn in seasons {
        total += search_season_and_grab(s, show_id, sn).await.unwrap_or(0);
    }
    Ok(total)
}

/// Returns season info for `seasons.rs` when built-in Sonarr knows the show.
pub async fn seasons_info(s: &AppState, tmdb_id: i64) -> Option<Vec<crate::arr::ArrSeason>> {
    let (show_id, show_monitored): (i64, bool) =
        sqlx::query_as("SELECT id, monitored FROM arr_shows WHERE tmdb_id = ?")
            .bind(tmdb_id)
            .fetch_optional(&s.db)
            .await
            .ok()??;
    let rows: Vec<(i64, bool, i64)> = sqlx::query_as(
        "SELECT s.season_number, s.monitored, COUNT(e.id) \
         FROM arr_seasons s LEFT JOIN arr_episodes e ON e.show_id = s.show_id AND e.season_number = s.season_number \
         WHERE s.show_id = ? GROUP BY s.season_number ORDER BY s.season_number",
    )
    .bind(show_id)
    .fetch_all(&s.db)
    .await
    .ok()?;
    if rows.is_empty() {
        return None;
    }
    Some(
        rows.into_iter()
            .map(|(number, mon, total)| crate::arr::ArrSeason {
                number,
                monitored: show_monitored && mon,
                episodes: (total > 0).then_some(total),
            })
            .collect(),
    )
}

pub async fn show_has_files(s: &AppState, tmdb_id: i64, seasons: Option<&[i64]>) -> bool {
    let Ok(Some(show_id)) = sqlx::query_scalar::<_, i64>("SELECT id FROM arr_shows WHERE tmdb_id = ?")
        .bind(tmdb_id)
        .fetch_optional(&s.db)
        .await
    else {
        return false;
    };
    let count: i64 = match seasons {
        None => sqlx::query_scalar(
            "SELECT COUNT(*) FROM arr_episodes WHERE show_id = ? AND has_file = 1",
        )
        .bind(show_id)
        .fetch_one(&s.db)
        .await
        .unwrap_or(0),
        Some(picked) => {
            let joined = crate::seasons::join(picked);
            sqlx::query_scalar(
                "SELECT COUNT(*) FROM arr_episodes WHERE show_id = ? AND has_file = 1 AND instr(',' || ? || ',', ',' || season_number || ',') > 0",
            )
            .bind(show_id)
            .bind(joined)
            .fetch_one(&s.db)
            .await
            .unwrap_or(0)
        }
    };
    count > 0
}

// ==================== Grabbing, Queue, Import, RSS ====================

#[derive(Debug, Clone, Deserialize)]
pub struct GrabInput {
    pub kind: String,
    pub tmdb_id: i64,
    pub title: String,
    pub movie_id: Option<i64>,
    pub show_id: Option<i64>,
    pub season_number: Option<i64>,
    #[serde(default)]
    pub episode_numbers: Vec<i64>,
    pub release_title: String,
    pub download_url: String,
    pub protocol: String,
    #[serde(default)]
    pub indexer_name: String,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub score: i32,
    #[serde(default)]
    pub size_bytes: i64,
}

/// Sends a release to the highest-priority enabled download client for its
/// protocol and records it in `arr_downloads` and `arr_history`.
pub async fn grab_release(s: &AppState, input: GrabInput) -> Result<i64> {
    let clients = enabled_clients(&s.db, Some(&input.protocol)).await?;
    let client = clients.into_iter().next().ok_or_else(|| {
        anyhow!(
            "no enabled {} download client is set up",
            if input.protocol == "torrent" { "torrent" } else { "Usenet" }
        )
    })?;
    let movies = input.kind == "movie";
    // Check free space on the target library (and downloads) disk before starting
    // a download, counting the extra copy made if a hard link cannot be used.
    if input.size_bytes > 0 {
        let settings = get_settings(s).await?;
        let target_dir = if movies {
            Path::new(&settings.movie_root_folder)
        } else {
            Path::new(&settings.show_root_folder)
        };
        let dl_dir = (!client.local_path.trim().is_empty())
            .then(|| Path::new(client.local_path.trim()));
        let import_cfg = settings.import_config(&input.protocol);
        importer::check_grab_space(target_dir, dl_dir, input.size_bytes as u64, &import_cfg.mode)
            .await?;
    }
    let ext_id = client::add_download(&client, &input.download_url, &input.release_title, movies)
        .await
        .map_err(|e| {
            let msg = indexer::scrub_secrets(&format!("{e:#}"), &[client.api_key.trim(), client.password.as_str()]);
            let db = s.db.clone();
            let cid = client.id;
            let msg_clone = msg.clone();
            tokio::spawn(async move {
                let _ = sqlx::query("UPDATE arr_clients SET last_error = ? WHERE id = ?")
                    .bind(&msg_clone)
                    .bind(cid)
                    .execute(&db)
                    .await;
            });
            anyhow!("{msg}")
        })?;
    let _ = sqlx::query("UPDATE arr_clients SET last_error = NULL WHERE id = ?")
        .bind(client.id)
        .execute(&s.db)
        .await;

    let t = now();
    let eps_json = serde_json::to_string(&input.episode_numbers)?;
    let (dl_id,): (i64,) = sqlx::query_as(
        "INSERT INTO arr_downloads \
         (client_id, external_id, kind, tmdb_id, title, movie_id, show_id, season_number, episode_numbers, \
          release_title, indexer_name, protocol, quality, score, size_bytes, size_left, progress, status, grabbed_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0.0, 'queued', ?, ?) RETURNING id",
    )
    .bind(client.id)
    .bind(&ext_id)
    .bind(&input.kind)
    .bind(input.tmdb_id)
    .bind(&input.title)
    .bind(input.movie_id)
    .bind(input.show_id)
    .bind(input.season_number)
    .bind(&eps_json)
    .bind(&input.release_title)
    .bind(&input.indexer_name)
    .bind(&input.protocol)
    .bind(&input.quality)
    .bind(input.score)
    .bind(input.size_bytes)
    .bind(input.size_bytes)
    .bind(&t)
    .bind(&t)
    .fetch_one(&s.db)
    .await?;

    if let Some(mid) = input.movie_id {
        let _ = sqlx::query("UPDATE arr_movies SET status = 'downloading', updated_at = ? WHERE id = ?")
            .bind(&t)
            .bind(mid)
            .execute(&s.db)
            .await;
    }

    log_history(
        &s.db,
        &input.kind,
        input.tmdb_id,
        &input.title,
        input.season_number,
        input.episode_numbers.first().copied(),
        "grabbed",
        &input.release_title,
        &input.quality,
        input.score,
        &input.indexer_name,
        &client.name,
        None,
        None,
    )
    .await;

    crate::activity::log(
        &s.db,
        "request",
        format!("Grabbed {} ({}) via {}.", input.title, input.quality, client.name),
    )
    .await;
    crate::activity::changed("requests");
    Ok(dl_id)
}

/// Active download progress by TMDB id for movies and shows (used by api_requests.rs).
pub async fn downloading_progress(s: &AppState) -> (HashMap<i64, f64>, HashMap<i64, f64>) {
    let rows: Vec<(String, i64, f64)> = sqlx::query_as(
        "SELECT kind, tmdb_id, progress FROM arr_downloads WHERE status IN ('queued', 'downloading', 'completed', 'importing')",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    let mut films: HashMap<i64, (f64, usize)> = HashMap::new();
    let mut shows: HashMap<i64, (f64, usize)> = HashMap::new();
    for (kind, tmdb_id, prog) in rows {
        let map = if kind == "movie" { &mut films } else { &mut shows };
        let e = map.entry(tmdb_id).or_default();
        e.0 += prog.clamp(0.0, 1.0);
        e.1 += 1;
    }
    let avg = |m: HashMap<i64, (f64, usize)>| -> HashMap<i64, f64> {
        m.into_iter().map(|(k, (sum, n))| (k, sum / n.max(1) as f64)).collect()
    };
    (avg(films), avg(shows))
}

/// Polls all enabled download clients, updates progress, imports completed
/// downloads, and handles failed downloads (blocklist + optional redownload).
pub async fn poll_queue_and_import(s: &AppState) -> Result<()> {
    #[derive(sqlx::FromRow)]
    struct ActiveDl {
        id: i64,
        client_id: Option<i64>,
        external_id: String,
        kind: String,
        tmdb_id: i64,
        title: String,
        movie_id: Option<i64>,
        show_id: Option<i64>,
        season_number: Option<i64>,
        episode_numbers: String,
        release_title: String,
        indexer_name: String,
        protocol: String,
        quality: String,
        score: i32,
        status: String,
    }
    let active: Vec<ActiveDl> = sqlx::query_as(
        "SELECT id, client_id, external_id, kind, tmdb_id, title, movie_id, show_id, season_number, episode_numbers, \
         release_title, indexer_name, protocol, quality, score, status \
         FROM arr_downloads WHERE status IN ('queued', 'downloading', 'completed', 'warning')",
    )
    .fetch_all(&s.db)
    .await?;
    if active.is_empty() {
        return Ok(());
    }

    let clients = enabled_clients(&s.db, None).await?;
    let mut by_client: HashMap<i64, (DownloadClient, Vec<client::ClientItem>)> = HashMap::new();
    for c in clients {
        match client::poll_items(&c).await {
            Ok(items) => {
                let _ = sqlx::query("UPDATE arr_clients SET last_error = NULL WHERE id = ?")
                    .bind(c.id)
                    .execute(&s.db)
                    .await;
                by_client.insert(c.id, (c, items));
            }
            Err(e) => {
                let msg = indexer::scrub_secrets(&format!("{e:#}"), &[c.api_key.trim(), c.password.as_str()]);
                let _ = sqlx::query("UPDATE arr_clients SET last_error = ? WHERE id = ?")
                    .bind(&msg)
                    .bind(c.id)
                    .execute(&s.db)
                    .await;
                tracing::warn!("download client {}: {msg}", c.name);
            }
        }
    }

    let settings = get_settings(s).await?;
    for dl in active {
        let Some(cid) = dl.client_id else { continue };
        let Some((client, items)) = by_client.get(&cid) else { continue };
        let rel_norm = parser::normalize_title(&dl.release_title);
        let found = items.iter().find(|it| {
            (!dl.external_id.is_empty() && it.external_id.eq_ignore_ascii_case(&dl.external_id))
                || (!rel_norm.is_empty() && parser::normalize_title(&it.name) == rel_norm)
        });
        let Some(item) = found else { continue };

        let t = now();
        let ext_id = if dl.external_id.is_empty() { &item.external_id } else { &dl.external_id };

        match item.status.as_str() {
            "queued" | "downloading" => {
                sqlx::query(
                    "UPDATE arr_downloads SET external_id = ?, size_bytes = CASE WHEN ? > 0 THEN ? ELSE size_bytes END, \
                     size_left = ?, progress = ?, status = ?, output_path = COALESCE(?, output_path), updated_at = ? WHERE id = ?",
                )
                .bind(ext_id)
                .bind(item.size_bytes)
                .bind(item.size_bytes)
                .bind(item.size_left)
                .bind(item.progress)
                .bind(&item.status)
                .bind(&item.output_path)
                .bind(&t)
                .bind(dl.id)
                .execute(&s.db)
                .await?;
            }
            "failed" => {
                let err = item.error.as_deref().unwrap_or("Download failed");
                sqlx::query(
                    "UPDATE arr_downloads SET external_id = ?, status = 'failed', error = ?, updated_at = ? WHERE id = ?",
                )
                .bind(ext_id)
                .bind(err)
                .bind(&t)
                .bind(dl.id)
                .execute(&s.db)
                .await?;
                let _ = sqlx::query(
                    "INSERT OR IGNORE INTO arr_blocklist (kind, tmdb_id, title, release_title, indexer_name, protocol, quality, reason, created_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&dl.kind)
                .bind(dl.tmdb_id)
                .bind(&dl.title)
                .bind(&dl.release_title)
                .bind(&dl.indexer_name)
                .bind(&dl.protocol)
                .bind(&dl.quality)
                .bind(err)
                .bind(&t)
                .execute(&s.db)
                .await;
                if let Some(mid) = dl.movie_id {
                    let _ = sqlx::query(
                        "UPDATE arr_movies SET status = CASE WHEN has_file = 1 THEN 'downloaded' ELSE 'missing' END, updated_at = ? WHERE id = ?",
                    )
                    .bind(&t)
                    .bind(mid)
                    .execute(&s.db)
                    .await;
                }
                log_history(
                    &s.db,
                    &dl.kind,
                    dl.tmdb_id,
                    &dl.title,
                    dl.season_number,
                    None,
                    "failed",
                    &dl.release_title,
                    &dl.quality,
                    dl.score,
                    &dl.indexer_name,
                    &client.name,
                    None,
                    Some(err),
                )
                .await;
                crate::activity::alert(
                    &s.db,
                    "request",
                    format!("Download failed for {}: {}.", dl.title, err),
                )
                .await;
                if settings.failed_redownload {
                    let s_bg = s.clone();
                    let (mid, sid, sn) = (dl.movie_id, dl.show_id, dl.season_number);
                    let eps: Vec<i64> = serde_json::from_str(&dl.episode_numbers).unwrap_or_default();
                    tokio::spawn(async move {
                        if let Some(mid) = mid {
                            let _ = search_and_grab_movie(&s_bg, mid).await;
                        } else if let (Some(sid), Some(sn)) = (sid, sn) {
                            if eps.len() == 1 {
                                let _ = search_episode_and_grab(&s_bg, sid, sn, eps[0]).await;
                            } else {
                                let _ = search_season_and_grab(&s_bg, sid, sn).await;
                            }
                        }
                    });
                }
            }
            "completed" => {
                sqlx::query(
                    "UPDATE arr_downloads SET external_id = ?, progress = 1.0, size_left = 0, status = 'completed', \
                     output_path = COALESCE(?, output_path), completed_at = COALESCE(completed_at, ?), updated_at = ? WHERE id = ?",
                )
                .bind(ext_id)
                .bind(&item.output_path)
                .bind(&t)
                .bind(&t)
                .bind(dl.id)
                .execute(&s.db)
                .await?;

                if let Some(out_path) = item.output_path.as_deref() {
                    let p = Path::new(out_path);
                    if !tokio::fs::try_exists(p).await.unwrap_or(false) {
                        if dl.status != "warning" {
                            let msg = format!("Completed path not found on disk: {out_path}");
                            let _ = sqlx::query("UPDATE arr_downloads SET status = 'warning', error = ?, updated_at = ? WHERE id = ?")
                                .bind(&msg)
                                .bind(&t)
                                .bind(dl.id)
                                .execute(&s.db)
                                .await;
                        }
                        continue;
                    }
                    if importer::waiting_for_processing(s, p).await {
                        continue;
                    }
                    let _ = import_tracked_download(s, dl.id, Some(client)).await;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Imports a single tracked download into the library (called automatically or
/// manually from the Queue tab).
pub async fn import_tracked_download(
    s: &AppState,
    download_id: i64,
    client_opt: Option<&DownloadClient>,
) -> Result<()> {
    #[derive(sqlx::FromRow)]
    struct Row {
        client_id: Option<i64>,
        external_id: String,
        kind: String,
        tmdb_id: i64,
        title: String,
        movie_id: Option<i64>,
        show_id: Option<i64>,
        season_number: Option<i64>,
        episode_numbers: String,
        release_title: String,
        indexer_name: String,
        protocol: String,
        quality: String,
        score: i32,
        output_path: Option<String>,
    }
    let dl: Row = sqlx::query_as(
        "SELECT client_id, external_id, kind, tmdb_id, title, movie_id, show_id, season_number, episode_numbers, \
         release_title, indexer_name, protocol, quality, score, output_path \
         FROM arr_downloads WHERE id = ?",
    )
    .bind(download_id)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(|| anyhow!("download not found"))?;

    let out_path = dl
        .output_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| anyhow!("download has no completed path yet"))?;
    let src = Path::new(out_path);
    if !tokio::fs::try_exists(src).await.unwrap_or(false) {
        bail!("completed file or folder does not exist at {out_path}");
    }

    let settings = get_settings(s).await?;
    let cfg = settings.import_config(&dl.protocol);
    let _ = sqlx::query("UPDATE arr_downloads SET status = 'importing', error = NULL, updated_at = ? WHERE id = ?")
        .bind(now())
        .bind(download_id)
        .execute(&s.db)
        .await;

    let owned_client = match (client_opt, dl.client_id) {
        (Some(c), _) => Some(c.clone()),
        (None, Some(cid)) => sqlx::query_as::<_, DownloadClient>("SELECT * FROM arr_clients WHERE id = ?")
            .bind(cid)
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten(),
        _ => None,
    };
    let client_name = owned_client.as_ref().map(|c| c.name.as_str()).unwrap_or("");

    let import_res: Result<()> = if dl.kind == "movie" {
        let mid = dl.movie_id.ok_or_else(|| anyhow!("movie record missing"))?;
        let imp = importer::import_movie(s, src, mid, &dl.release_title, &dl.quality, dl.score, &cfg).await?;
        let ev = if imp.upgraded { "upgraded" } else { "imported" };
        log_history(
            &s.db,
            "movie",
            dl.tmdb_id,
            &dl.title,
            None,
            None,
            ev,
            &dl.release_title,
            &dl.quality,
            dl.score,
            &dl.indexer_name,
            client_name,
            Some(&imp.dest_path),
            None,
        )
        .await;
        crate::activity::log(&s.db, "arrived", format!("Imported {} ({}).", dl.title, dl.quality)).await;
        Ok(())
    } else {
        let sid = dl.show_id.ok_or_else(|| anyhow!("show record missing"))?;
        let fallback_eps: Vec<i64> = serde_json::from_str(&dl.episode_numbers).unwrap_or_default();
        let imps = importer::import_show(
            s,
            src,
            sid,
            dl.season_number,
            &fallback_eps,
            &dl.release_title,
            &dl.quality,
            dl.score,
            &cfg,
        )
        .await?;
        for imp in &imps {
            let ev = if imp.upgraded { "upgraded" } else { "imported" };
            log_history(
                &s.db,
                "show",
                dl.tmdb_id,
                &dl.title,
                imp.season,
                imp.episode,
                ev,
                &dl.release_title,
                &dl.quality,
                dl.score,
                &dl.indexer_name,
                client_name,
                Some(&imp.dest_path),
                None,
            )
            .await;
        }
        crate::activity::log(
            &s.db,
            "arrived",
            format!("Imported {} ({} episodes).", dl.title, imps.len()),
        )
        .await;
        Ok(())
    };

    match import_res {
        Ok(()) => {
            let t = now();
            sqlx::query("UPDATE arr_downloads SET status = 'imported', error = NULL, imported_at = ?, updated_at = ? WHERE id = ?")
                .bind(&t)
                .bind(&t)
                .bind(download_id)
                .execute(&s.db)
                .await?;
            if let Some(c) = &owned_client {
                if c.remove_completed && cfg.mode == "move" {
                    let _ = client::remove_download(c, &dl.external_id, false).await;
                }
            }
            s.rescan.notify_one();
            crate::activity::changed("requests");
            Ok(())
        }
        Err(e) => {
            let msg = format!("{e:#}");
            let _ = sqlx::query("UPDATE arr_downloads SET status = 'warning', error = ?, updated_at = ? WHERE id = ?")
                .bind(&msg)
                .bind(now())
                .bind(download_id)
                .execute(&s.db)
                .await;
            Err(e)
        }
    }
}

/// Fetches RSS feeds from all enabled RSS indexers and grabs matching monitored
/// movies and aired episodes (including upgrades below cutoff).
pub async fn run_rss_sync(s: &AppState) -> Result<usize> {
    let settings = get_settings(s).await?;
    let mut grabbed = 0;

    if settings.movies_enabled {
        let indexers = enabled_indexers(&s.db, true, true).await?;
        if !indexers.is_empty() {
            let mut feed: Vec<IndexerRelease> = Vec::new();
            let min_seeders: HashMap<i64, i64> = indexers.iter().map(|i| (i.id, i.min_seeders)).collect();
            for idx in &indexers {
                match indexer::fetch_rss(idx, true).await {
                    Ok(list) => {
                        let _ = sqlx::query("UPDATE arr_indexers SET last_error = NULL, last_sync_at = ? WHERE id = ?")
                            .bind(now())
                            .bind(idx.id)
                            .execute(&s.db)
                            .await;
                        feed.extend(list);
                    }
                    Err(e) => {
                        let msg = indexer::redact(&format!("{e:#}"), &idx.api_key);
                        let _ = sqlx::query("UPDATE arr_indexers SET last_error = ? WHERE id = ?")
                            .bind(&msg)
                            .bind(idx.id)
                            .execute(&s.db)
                            .await;
                    }
                }
            }
            if !feed.is_empty() {
                #[derive(sqlx::FromRow)]
                struct MonMovie {
                    id: i64,
                    tmdb_id: i64,
                    imdb_id: Option<String>,
                    title: String,
                    year: Option<i64>,
                    runtime_min: Option<i64>,
                    quality_profile_id: Option<i64>,
                    minimum_availability: String,
                    release_date: Option<String>,
                    cinema_date: Option<String>,
                    digital_date: Option<String>,
                    has_file: bool,
                    current_quality: Option<String>,
                    current_score: i32,
                }
                let movies: Vec<MonMovie> = sqlx::query_as(
                    "SELECT id, tmdb_id, imdb_id, title, year, runtime_min, quality_profile_id, minimum_availability, \
                     release_date, cinema_date, digital_date, has_file, current_quality, current_score \
                     FROM arr_movies WHERE monitored = 1",
                )
                .fetch_all(&s.db)
                .await?;
                for m in movies {
                    if !movie_is_available(
                        &m.minimum_availability,
                        m.release_date.as_deref(),
                        m.cinema_date.as_deref(),
                        m.digital_date.as_deref(),
                    ) {
                        continue;
                    }
                    let active: bool = sqlx::query_scalar(
                        "SELECT EXISTS (SELECT 1 FROM arr_downloads WHERE movie_id = ? AND status IN ('queued', 'downloading', 'completed', 'importing'))",
                    )
                    .bind(m.id)
                    .fetch_one(&s.db)
                    .await
                    .unwrap_or(false);
                    if active {
                        continue;
                    }
                    let Ok(profile) = profile_by_id(&s.db, m.quality_profile_id).await else { continue };
                    let blocklist = blocklist_for(&s.db, "movie", m.tmdb_id).await.unwrap_or_default();
                    let target = Target::Movie {
                        tmdb_id: m.tmdb_id,
                        imdb_id: m.imdb_id.as_deref(),
                        title: &m.title,
                        year: m.year,
                        runtime_min: m.runtime_min,
                        has_file: m.has_file,
                        current_quality: m.current_quality.as_deref(),
                        current_score: m.current_score,
                    };
                    let scored = scorer::evaluate_releases(feed.clone(), &target, &profile, &blocklist, &min_seeders);
                    if let Some(best) = scored.into_iter().find(|r| r.approved) {
                        if grab_release(
                            s,
                            GrabInput {
                                kind: "movie".into(),
                                tmdb_id: m.tmdb_id,
                                title: m.title.clone(),
                                movie_id: Some(m.id),
                                show_id: None,
                                season_number: None,
                                episode_numbers: vec![],
                                release_title: best.title,
                                download_url: best.download_url,
                                protocol: best.protocol,
                                indexer_name: best.indexer_name,
                                quality: best.quality,
                                score: best.custom_score,
                                size_bytes: best.size_bytes,
                            },
                        )
                        .await
                        .is_ok()
                        {
                            grabbed += 1;
                        }
                    }
                }
            }
        }
    }

    if settings.shows_enabled {
        let indexers = enabled_indexers(&s.db, false, true).await?;
        if !indexers.is_empty() {
            let mut feed: Vec<IndexerRelease> = Vec::new();
            let min_seeders: HashMap<i64, i64> = indexers.iter().map(|i| (i.id, i.min_seeders)).collect();
            for idx in &indexers {
                match indexer::fetch_rss(idx, false).await {
                    Ok(list) => {
                        let _ = sqlx::query("UPDATE arr_indexers SET last_error = NULL, last_sync_at = ? WHERE id = ?")
                            .bind(now())
                            .bind(idx.id)
                            .execute(&s.db)
                            .await;
                        feed.extend(list);
                    }
                    Err(e) => {
                        let msg = indexer::redact(&format!("{e:#}"), &idx.api_key);
                        let _ = sqlx::query("UPDATE arr_indexers SET last_error = ? WHERE id = ?")
                            .bind(&msg)
                            .bind(idx.id)
                            .execute(&s.db)
                            .await;
                    }
                }
            }
            if !feed.is_empty() {
                let today = crate::day::today().to_string();
                #[derive(sqlx::FromRow)]
                struct MonEp {
                    show_id: i64,
                    tmdb_id: i64,
                    tvdb_id: Option<i64>,
                    imdb_id: Option<String>,
                    show_title: String,
                    year: Option<i64>,
                    quality_profile_id: Option<i64>,
                    season_number: i64,
                    episode_number: i64,
                    has_file: bool,
                    current_quality: Option<String>,
                    current_score: i32,
                }
                let eps: Vec<MonEp> = sqlx::query_as(
                    "SELECT sh.id AS show_id, sh.tmdb_id, sh.tvdb_id, sh.imdb_id, sh.title AS show_title, sh.year, sh.quality_profile_id, \
                     e.season_number, e.episode_number, e.has_file, e.current_quality, e.current_score \
                     FROM arr_episodes e JOIN arr_shows sh ON sh.id = e.show_id \
                     WHERE sh.monitored = 1 AND e.monitored = 1 AND (e.air_date IS NULL OR e.air_date = '' OR e.air_date <= ?)",
                )
                .bind(&today)
                .fetch_all(&s.db)
                .await?;
                for ep in eps {
                    let Ok(profile) = profile_by_id(&s.db, ep.quality_profile_id).await else { continue };
                    if ep.has_file && !profile.upgrade_allowed {
                        continue;
                    }
                    let blocklist = blocklist_for(&s.db, "show", ep.tmdb_id).await.unwrap_or_default();
                    let target = Target::Episode {
                        tmdb_id: ep.tmdb_id,
                        tvdb_id: ep.tvdb_id,
                        imdb_id: ep.imdb_id.as_deref(),
                        show_title: &ep.show_title,
                        year: ep.year,
                        season: ep.season_number,
                        episode: Some(ep.episode_number),
                        has_file: ep.has_file,
                        current_quality: ep.current_quality.as_deref(),
                        current_score: ep.current_score,
                        allow_season_pack: false,
                    };
                    let scored = scorer::evaluate_releases(feed.clone(), &target, &profile, &blocklist, &min_seeders);
                    if let Some(best) = scored.into_iter().find(|r| r.approved) {
                        let active: bool = sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM arr_downloads WHERE show_id = ? AND season_number = ? AND status IN ('queued', 'downloading', 'completed', 'importing'))",
                        )
                        .bind(ep.show_id)
                        .bind(ep.season_number)
                        .fetch_one(&s.db)
                        .await
                        .unwrap_or(false);
                        if active {
                            continue;
                        }
                        if grab_release(
                            s,
                            GrabInput {
                                kind: "show".into(),
                                tmdb_id: ep.tmdb_id,
                                title: ep.show_title.clone(),
                                movie_id: None,
                                show_id: Some(ep.show_id),
                                season_number: Some(ep.season_number),
                                episode_numbers: vec![ep.episode_number],
                                release_title: best.title,
                                download_url: best.download_url,
                                protocol: best.protocol,
                                indexer_name: best.indexer_name,
                                quality: best.quality,
                                score: best.custom_score,
                                size_bytes: best.size_bytes,
                            },
                        )
                        .await
                        .is_ok()
                        {
                            grabbed += 1;
                        }
                    }
                }
            }
        }
    }

    set_setting(&s.db, "last_rss_sync", &now()).await?;
    Ok(grabbed)
}

/// Imports existing films and shows from Lunarwave's library into `arr_movies`
/// and `arr_shows` (respecting `arr_exclusions`) so they can be monitored for
/// upgrades and new episodes.
pub async fn sync_library(s: &AppState) -> Result<(usize, usize)> {
    let cfg = get_settings(s).await?;
    let prof = default_profile_id(&s.db).await;
    let t = now();
    let mut added_movies = 0;
    let mut added_shows = 0;

    // Existing films in Lunarwave's library.
    #[derive(sqlx::FromRow)]
    struct LibMovie {
        tmdb_id: i64,
        title: String,
        year: Option<i64>,
        overview: Option<String>,
        poster: Option<String>,
        backdrop: Option<String>,
        release_date: Option<String>,
        runtime_min: Option<i64>,
        path: String,
        size_bytes: i64,
    }
    let movies: Vec<LibMovie> = sqlx::query_as(
        "SELECT tmdb_id, title, year, overview, poster, backdrop, release_date, runtime_min, path, COALESCE(size_bytes, 0) AS size_bytes \
         FROM movies WHERE missing = 0 AND tmdb_id IS NOT NULL \
         AND tmdb_id NOT IN (SELECT tmdb_id FROM arr_exclusions WHERE kind = 'movie')",
    )
    .fetch_all(&s.db)
    .await?;

    for m in movies {
        let q = parser::parse_release(&m.path).quality;
        let q_opt = (q != "Unknown").then_some(q);
        // Existing library films default to unmonitored (0) so syncing the
        // library never triggers automatic upgrades over already-converted files.
        let res = sqlx::query(
            "INSERT INTO arr_movies \
             (tmdb_id, title, year, overview, poster_path, backdrop_path, release_date, runtime_min, monitored, quality_profile_id, root_folder, status, has_file, file_path, current_quality, size_bytes, added_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, 'downloaded', 1, ?, ?, ?, ?, ?) \
             ON CONFLICT(tmdb_id) DO UPDATE SET \
               has_file = 1, status = 'downloaded', file_path = excluded.file_path, \
               current_quality = COALESCE(arr_movies.current_quality, excluded.current_quality), \
               size_bytes = excluded.size_bytes, updated_at = excluded.updated_at",
        )
        .bind(m.tmdb_id)
        .bind(&m.title)
        .bind(m.year)
        .bind(&m.overview)
        .bind(&m.poster)
        .bind(&m.backdrop)
        .bind(&m.release_date)
        .bind(m.runtime_min)
        .bind(prof)
        .bind(&cfg.movie_root_folder)
        .bind(&m.path)
        .bind(&q_opt)
        .bind(m.size_bytes)
        .bind(&t)
        .bind(&t)
        .execute(&s.db)
        .await?;
        if res.rows_affected() > 0 {
            added_movies += 1;
        }
    }

    // Existing shows in Lunarwave's library.
    #[derive(sqlx::FromRow)]
    struct LibShow {
        id: i64,
        tmdb_id: i64,
        title: String,
        year: Option<i64>,
        overview: Option<String>,
        poster: Option<String>,
        backdrop: Option<String>,
    }
    let shows: Vec<LibShow> = sqlx::query_as(
        "SELECT id, tmdb_id, title, year, overview, poster, backdrop FROM shows \
         WHERE missing = 0 AND tmdb_id IS NOT NULL \
         AND tmdb_id NOT IN (SELECT tmdb_id FROM arr_exclusions WHERE kind = 'show')",
    )
    .fetch_all(&s.db)
    .await?;

    for sh in shows {
        let existed: Option<i64> =
            sqlx::query_scalar("SELECT id FROM arr_shows WHERE tmdb_id = ?")
                .bind(sh.tmdb_id)
                .fetch_optional(&s.db)
                .await?;
        let arr_show_id = if let Some(id) = existed {
            id
        } else {
            // Existing library shows default to unmonitored (0) until the Admin
            // chooses which shows to monitor for future episodes/upgrades.
            let (id,): (i64,) = sqlx::query_as(
                "INSERT INTO arr_shows \
                 (tmdb_id, title, year, overview, poster_path, backdrop_path, monitored, monitor_new_seasons, season_folder, quality_profile_id, root_folder, added_at, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, 0, 0, 1, ?, ?, ?, ?) RETURNING id",
            )
            .bind(sh.tmdb_id)
            .bind(&sh.title)
            .bind(sh.year)
            .bind(&sh.overview)
            .bind(&sh.poster)
            .bind(&sh.backdrop)
            .bind(prof)
            .bind(&cfg.show_root_folder)
            .bind(&t)
            .bind(&t)
            .fetch_one(&s.db)
            .await?;
            added_shows += 1;
            id
        };

        // Sync known library episodes into arr_episodes (unmonitored by default).
        let eps: Vec<(i64, i64, Option<String>, String, i64)> = sqlx::query_as(
            "SELECT season, episode, title, path, COALESCE(size_bytes, 0) FROM episodes WHERE show_id = ? AND missing = 0",
        )
        .bind(sh.id)
        .fetch_all(&s.db)
        .await?;
        for (sn, ep, ep_title, path, sz) in eps {
            if sn <= 0 {
                continue;
            }
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO arr_seasons (show_id, season_number, monitored) VALUES (?, ?, 0)",
            )
            .bind(arr_show_id)
            .bind(sn)
            .execute(&s.db)
            .await;
            let q = parser::parse_release(&path).quality;
            let q_opt = (q != "Unknown").then_some(q);
            let _ = sqlx::query(
                "INSERT INTO arr_episodes (show_id, season_number, episode_number, title, monitored, has_file, file_path, current_quality, size_bytes) \
                 VALUES (?, ?, ?, ?, 0, 1, ?, ?, ?) \
                 ON CONFLICT(show_id, season_number, episode_number) DO UPDATE SET \
                   has_file = 1, file_path = excluded.file_path, \
                   current_quality = COALESCE(arr_episodes.current_quality, excluded.current_quality), \
                   size_bytes = excluded.size_bytes",
            )
            .bind(arr_show_id)
            .bind(sn)
            .bind(ep)
            .bind(&ep_title)
            .bind(&path)
            .bind(&q_opt)
            .bind(sz)
            .execute(&s.db)
            .await;
        }
    }

    Ok((added_movies, added_shows))
}

/// Removes a movie from built-in Radarr, stops active downloads, and records an exclusion.
pub async fn remove_movie_by_tmdb(s: &AppState, tmdb_id: i64, add_exclusion: bool) -> Result<()> {
    let info: Option<(i64, String, Option<i64>)> =
        sqlx::query_as("SELECT id, title, year FROM arr_movies WHERE tmdb_id = ?")
            .bind(tmdb_id)
            .fetch_optional(&s.db)
            .await?;
    cancel_downloads_for(s, "movie", tmdb_id).await;
    if let Some((id, title, year)) = info {
        sqlx::query("DELETE FROM arr_movies WHERE id = ?")
            .bind(id)
            .execute(&s.db)
            .await?;
        if add_exclusion {
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO arr_exclusions (kind, tmdb_id, title, year, created_at) VALUES ('movie', ?, ?, ?, ?)",
            )
            .bind(tmdb_id)
            .bind(&title)
            .bind(year)
            .bind(now())
            .execute(&s.db)
            .await;
        }
    }
    Ok(())
}

/// Removes a show from built-in Sonarr, stops active downloads, and records an exclusion.
pub async fn remove_show_by_tmdb(s: &AppState, tmdb_id: i64, add_exclusion: bool) -> Result<()> {
    let info: Option<(i64, String, Option<i64>)> =
        sqlx::query_as("SELECT id, title, year FROM arr_shows WHERE tmdb_id = ?")
            .bind(tmdb_id)
            .fetch_optional(&s.db)
            .await?;
    cancel_downloads_for(s, "show", tmdb_id).await;
    if let Some((id, title, year)) = info {
        sqlx::query("DELETE FROM arr_shows WHERE id = ?")
            .bind(id)
            .execute(&s.db)
            .await?;
        if add_exclusion {
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO arr_exclusions (kind, tmdb_id, title, year, created_at) VALUES ('show', ?, ?, ?, ?)",
            )
            .bind(tmdb_id)
            .bind(&title)
            .bind(year)
            .bind(now())
            .execute(&s.db)
            .await;
        }
    }
    Ok(())
}

async fn cancel_downloads_for(s: &AppState, kind: &str, tmdb_id: i64) {
    let dls: Vec<(i64, Option<i64>, String)> = sqlx::query_as(
        "SELECT id, client_id, external_id FROM arr_downloads WHERE kind = ? AND tmdb_id = ? AND status IN ('queued', 'downloading', 'completed', 'warning')",
    )
    .bind(kind)
    .bind(tmdb_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    for (id, cid, ext) in dls {
        if let Some(cid) = cid {
            if let Ok(Some(c)) = sqlx::query_as::<_, DownloadClient>("SELECT * FROM arr_clients WHERE id = ?")
                .bind(cid)
                .fetch_optional(&s.db)
                .await
            {
                let _ = client::remove_download(&c, &ext, true).await;
            }
        }
        let _ = sqlx::query("DELETE FROM arr_downloads WHERE id = ?")
            .bind(id)
            .execute(&s.db)
            .await;
    }
}

/// Searches all monitored missing available movies and monitored aired missing
/// show seasons (triggered by the Admin's "Search missing" button).
pub async fn search_all_missing(s: &AppState) -> Result<usize> {
    let settings = get_settings(s).await?;
    let mut grabbed = 0;
    if settings.movies_enabled {
        let rows: Vec<(i64, String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, minimum_availability, release_date, cinema_date, digital_date \
             FROM arr_movies WHERE monitored = 1 AND has_file = 0",
        )
        .fetch_all(&s.db)
        .await?;
        for (id, min_avail, rel, cin, dig) in rows {
            if movie_is_available(&min_avail, rel.as_deref(), cin.as_deref(), dig.as_deref()) {
                if search_and_grab_movie(s, id).await.ok().flatten().is_some() {
                    grabbed += 1;
                }
            }
        }
    }
    if settings.shows_enabled {
        let show_ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM arr_shows WHERE monitored = 1")
            .fetch_all(&s.db)
            .await?;
        for sid in show_ids {
            grabbed += search_show_and_grab(s, sid).await.unwrap_or(0);
        }
    }
    Ok(grabbed)
}

/// Background automation loop:
/// - Every 30 seconds: poll download clients, update progress, import finished downloads.
/// - Every `rss_interval_min`: fetch indexer RSS feeds and grab monitored releases.
/// - Every 6 hours: refresh upcoming movies/ongoing shows from TMDB.
pub async fn run_forever(s: AppState) {
    tokio::time::sleep(Duration::from_secs(20)).await;
    let mut last_rss = tokio::time::Instant::now() - Duration::from_secs(3600);
    let mut last_meta = tokio::time::Instant::now();
    loop {
        if let Err(e) = poll_queue_and_import(&s).await {
            tracing::warn!("built-in arr queue poll: {e:#}");
        }
        if let Ok(cfg) = get_settings(&s).await {
            if cfg.movies_enabled || cfg.shows_enabled {
                let rss_wait = Duration::from_secs((cfg.rss_interval_min.max(5) as u64) * 60);
                if last_rss.elapsed() >= rss_wait {
                    last_rss = tokio::time::Instant::now();
                    if let Err(e) = run_rss_sync(&s).await {
                        tracing::warn!("built-in arr RSS sync: {e:#}");
                    }
                }
                if last_meta.elapsed() >= Duration::from_secs(6 * 3600) {
                    last_meta = tokio::time::Instant::now();
                    refresh_ongoing_shows(&s).await;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

async fn refresh_ongoing_shows(s: &AppState) {
    let shows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT id, tmdb_id FROM arr_shows WHERE monitored = 1 AND COALESCE(show_status, '') NOT IN ('Ended', 'Canceled')",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    for (id, tmdb_id) in shows {
        if let Err(e) = refresh_show_episodes(s, id, tmdb_id, None).await {
            tracing::debug!("refresh show {id}: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::Query, routing::get};
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;

    #[tokio::test]
    async fn seeds_profiles_and_persists_settings() {
        let (s, _dir) = crate::library_tests::state().await;
        let profiles = load_profiles(&s.db).await.unwrap();
        assert!(profiles.len() >= 4);
        assert!(profiles.iter().any(|p| p.is_default));
        assert!(!movies_active(&s).await);
        assert!(!shows_active(&s).await);

        let mut cfg = get_settings(&s).await.unwrap();
        cfg.movies_enabled = true;
        cfg.shows_enabled = true;
        cfg.rss_interval_min = 15;
        save_settings(&s.db, &cfg).await.unwrap();

        assert!(movies_active(&s).await);
        assert!(shows_active(&s).await);
        let reloaded = get_settings(&s).await.unwrap();
        assert_eq!(reloaded.rss_interval_min, 15);
    }

    #[tokio::test]
    async fn end_to_end_movie_search_grab_poll_and_import() {
        let (s, dir) = crate::library_tests::state().await;
        let movies_dir = dir.path().join("movies_out");
        let completed_dir = dir.path().join("downloads/Arrival.2016.2160p.BluRay.HDR10-GRP");
        std::fs::create_dir_all(&movies_dir).unwrap();
        std::fs::create_dir_all(&completed_dir).unwrap();
        std::fs::write(completed_dir.join("Arrival.2016.2160p.mkv"), b"fake-video-data").unwrap();
        std::fs::write(completed_dir.join("Arrival.2016.2160p.en.srt"), b"1\n00:00:01,000 --> 00:00:02,000\nHi").unwrap();

        // Mock Newznab indexer serving two releases (1080p and 2160p HDR10).
        let idx_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
          <channel>
            <item>
              <title>Arrival.2016.1080p.WEB-DL-LOW</title>
              <guid>g1</guid>
              <enclosure url="http://idx.invalid/1.nzb" length="5000000" type="application/x-nzb"/>
              <newznab:attr name="tmdbid" value="329865"/>
            </item>
            <item>
              <title>Arrival.2016.2160p.BluRay.HDR10-GRP</title>
              <guid>g2</guid>
              <enclosure url="http://idx.invalid/2.nzb" length="20000000" type="application/x-nzb"/>
              <newznab:attr name="tmdbid" value="329865"/>
            </item>
          </channel>
        </rss>"#;
        let idx_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let idx_url = format!("http://{}", idx_listener.local_addr().unwrap());
        let idx_app = Router::new().route("/api", get(move || async move { idx_xml }));
        tokio::spawn(async move { axum::serve(idx_listener, idx_app).await.unwrap() });

        // Mock SABnzbd client that accepts addurl and reports Completed with completed_dir.
        let grabbed = Arc::new(Mutex::new(Vec::<String>::new()));
        let grabbed_post = grabbed.clone();
        let storage = completed_dir.to_string_lossy().to_string();
        let sab_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sab_url = format!("http://{}", sab_listener.local_addr().unwrap());
        let sab_app = Router::new().route(
            "/api",
            get(move |Query(q): Query<HashMap<String, String>>| {
                let storage = storage.clone();
                async move {
                    match q.get("mode").map(String::as_str) {
                        Some("queue") => Json(json!({ "queue": { "slots": [] } })),
                        Some("history") => Json(json!({
                            "history": { "slots": [{
                                "nzo_id": "nzo_42",
                                "name": "Arrival.2016.2160p.BluRay.HDR10-GRP",
                                "category": "movies",
                                "bytes": 20000000000i64,
                                "status": "Completed",
                                "storage": storage
                            }] }
                        })),
                        _ => Json(json!({ "version": "4.3.2" })),
                    }
                }
            })
            .post(move |body: String| {
                let grabbed = grabbed_post.clone();
                async move {
                    grabbed.lock().unwrap().push(body);
                    Json(json!({ "status": true, "nzo_ids": ["nzo_42"] }))
                }
            }),
        );
        tokio::spawn(async move { axum::serve(sab_listener, sab_app).await.unwrap() });

        // Configure built-in Radarr with our mock indexer + mock SABnzbd.
        let mut cfg = get_settings(&s).await.unwrap();
        cfg.movies_enabled = true;
        cfg.movie_root_folder = movies_dir.to_string_lossy().to_string();
        save_settings(&s.db, &cfg).await.unwrap();

        let t = now();
        sqlx::query(
            "INSERT INTO arr_indexers (name, kind, url, api_key, created_at, updated_at) VALUES ('MockIdx', 'newznab', ?, 'secret-key', ?, ?)",
        )
        .bind(&idx_url)
        .bind(&t)
        .bind(&t)
        .execute(&s.db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO arr_clients (name, kind, url, api_key, created_at, updated_at) VALUES ('MockSAB', 'sabnzbd', ?, 'sab-secret', ?, ?)",
        )
        .bind(&sab_url)
        .bind(&t)
        .bind(&t)
        .execute(&s.db)
        .await
        .unwrap();

        let prof_id = default_profile_id(&s.db).await;
        let (movie_id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_movies (tmdb_id, title, year, quality_profile_id, root_folder, added_at, updated_at) VALUES (329865, 'Arrival', 2016, ?, ?, ?, ?) RETURNING id",
        )
        .bind(prof_id)
        .bind(movies_dir.to_string_lossy().to_string())
        .bind(&t)
        .bind(&t)
        .fetch_one(&s.db)
        .await
        .unwrap();

        // 1. Search and grab: should pick 2160p HDR10 over 1080p WEB-DL.
        let picked = search_and_grab_movie(&s, movie_id).await.unwrap();
        assert_eq!(picked.as_deref(), Some("Arrival.2016.2160p.BluRay.HDR10-GRP"));
        assert_eq!(grabbed.lock().unwrap().len(), 1);

        // 2. Poll queue & auto-import completed file.
        poll_queue_and_import(&s).await.unwrap();
        assert!(movie_has_file(&s, 329865).await);
        let imported_file = movies_dir.join("Arrival (2016) [tmdbid-329865]/Arrival (2016) [Bluray-2160p].mkv");
        assert!(imported_file.exists(), "expected imported file at {}", imported_file.display());
        assert!(movies_dir.join("Arrival (2016) [tmdbid-329865]/Arrival (2016) [Bluray-2160p].en.srt").exists());

        // 3. History recorded both grab and import.
        let events: Vec<String> = sqlx::query_scalar("SELECT event_type FROM arr_history ORDER BY id ASC")
            .fetch_all(&s.db)
            .await
            .unwrap();
        assert_eq!(events, vec!["grabbed", "imported"]);

        // 4. API never leaks API keys or passwords.
        let admin: i64 = sqlx::query_scalar("SELECT id FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
        sqlx::query("INSERT INTO sessions (token, user_id, device, created_at) VALUES (?, ?, 'test', ?)")
            .bind(crate::auth::stored("tok"))
            .bind(admin)
            .bind(&t)
            .execute(&s.db)
            .await
            .unwrap();
        let router = crate::api::router(s.clone());
        for path in ["/api/admin/arr-native/indexers", "/api/admin/arr-native/clients"] {
            let req = axum::http::Request::builder()
                .uri(path)
                .header("authorization", "Bearer tok")
                .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1))))
                .body(axum::body::Body::empty())
                .unwrap();
            let res = router.clone().oneshot(req).await.unwrap();
            assert_eq!(res.status(), 200);
            let bytes = http_body_util::BodyExt::collect(res.into_body()).await.unwrap().to_bytes();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("secret-key") && !text.contains("sab-secret"), "leaked secret in {path}: {text}");
            assert!(text.contains("\"has_api_key\":true"), "{text}");
        }

        // 5. Removing with exclusion records exclusion.
        remove_movie_by_tmdb(&s, 329865, true).await.unwrap();
        let exc: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM arr_exclusions WHERE kind = 'movie' AND tmdb_id = 329865")
            .fetch_one(&s.db)
            .await
            .unwrap();
        assert_eq!(exc, 1);
    }

    #[tokio::test]
    async fn sync_library_leaves_existing_files_unmonitored_and_protects_converted_films() {
        let (s, _dir) = crate::library_tests::state().await;
        let t = now();
        // Existing converted film (no quality tag in filename) and existing show/episode.
        sqlx::query("INSERT INTO movies (path, title, year, tmdb_id, size_bytes, added_at) VALUES ('/media/movies/Dune (2021)/Dune (2021).mkv', 'Dune', 2021, 438631, 5000000000, ?)")
            .bind(&t)
            .execute(&s.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO shows (id, path, title, year, tmdb_id, added_at) VALUES (1, '/media/tv/Andor (2022)', 'Andor', 2022, 83867, ?)")
            .bind(&t)
            .execute(&s.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO episodes (show_id, path, season, episode, title, size_bytes, added_at) VALUES (1, '/media/tv/Andor (2022)/Season 01/Andor - S01E01.mkv', 1, 1, 'Kassa', 1000000000, ?)")
            .bind(&t)
            .execute(&s.db)
            .await
            .unwrap();

        let (m_count, s_count) = sync_library(&s).await.unwrap();
        assert_eq!((m_count, s_count), (1, 1));

        let m_mon: bool = sqlx::query_scalar("SELECT monitored FROM arr_movies WHERE tmdb_id = 438631")
            .fetch_one(&s.db)
            .await
            .unwrap();
        let sh_mon: bool = sqlx::query_scalar("SELECT monitored FROM arr_shows WHERE tmdb_id = 83867")
            .fetch_one(&s.db)
            .await
            .unwrap();
        let ep_mon: bool = sqlx::query_scalar("SELECT monitored FROM arr_episodes WHERE season_number = 1 AND episode_number = 1")
            .fetch_one(&s.db)
            .await
            .unwrap();
        assert!(!m_mon, "synced existing movie must default to unmonitored");
        assert!(!sh_mon, "synced existing show must default to unmonitored");
        assert!(!ep_mon, "synced existing episode must default to unmonitored");

        // Even with upgrades explicitly turned on, a file with unknown/converted quality is never auto-upgraded.
        let mut prof = profile_by_id(&s.db, None).await.unwrap();
        prof.upgrade_allowed = true;
        let target = Target::Movie {
            tmdb_id: 438631,
            imdb_id: None,
            title: "Dune",
            year: Some(2021),
            runtime_min: Some(155),
            has_file: true,
            current_quality: None,
            current_score: 0,
        };
        let rel = IndexerRelease {
            indexer_id: 1,
            indexer_name: "Geek".into(),
            protocol: "usenet".into(),
            title: "Dune.2021.2160p.BluRay.REMUX.HDR10-GRP".into(),
            guid: "g".into(),
            download_url: "http://idx.invalid/x".into(),
            info_url: None,
            size_bytes: 50_000_000_000,
            seeders: None,
            peers: None,
            age_days: Some(1),
            published_at: None,
            tmdb_id: Some(438631),
            imdb_id: None,
            tvdb_id: None,
        };
        let scored = scorer::evaluate_releases(vec![rel], &target, &prof, &HashSet::new(), &HashMap::new());
        assert!(!scored[0].approved, "unknown/converted existing file must never be auto-upgraded");
    }

    #[tokio::test]
    async fn keys_never_leak_in_releases_or_client_errors_and_disk_space_is_checked() {
        let (s, dir) = crate::library_tests::state().await;
        let t = now();
        let idx_secret = "INDEXER_SECRET_KEY_987654";
        let sab_secret = "SAB_SUPER_SECRET_KEY_123456";

        // Mock indexer embedding its API key in enclosure URL and guid.
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
              <channel>
                <item>
                  <title>Arrival.2016.2160p.BluRay.HDR10-GRP</title>
                  <guid>https://idx.example/details?id=1&amp;apikey={idx_secret}</guid>
                  <enclosure url="https://idx.example/get?id=1&amp;apikey={idx_secret}" length="10000000" type="application/x-nzb"/>
                  <newznab:attr name="tmdbid" value="329865"/>
                </item>
              </channel>
            </rss>"#
        );
        let idx_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let idx_url = format!("http://{}", idx_listener.local_addr().unwrap());
        let idx_app = Router::new().route("/api", get(move || async move { xml }));
        tokio::spawn(async move { axum::serve(idx_listener, idx_app).await.unwrap() });

        sqlx::query(
            "INSERT INTO arr_indexers (name, kind, url, api_key, created_at, updated_at) VALUES ('SecretIdx', 'newznab', ?, ?, ?, ?)",
        )
        .bind(&idx_url)
        .bind(idx_secret)
        .bind(&t)
        .bind(&t)
        .execute(&s.db)
        .await
        .unwrap();

        let prof_id = default_profile_id(&s.db).await;
        let (movie_id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_movies (tmdb_id, title, year, quality_profile_id, root_folder, added_at, updated_at) VALUES (329865, 'Arrival', 2016, ?, ?, ?, ?) RETURNING id",
        )
        .bind(prof_id)
        .bind(dir.path().to_string_lossy().to_string())
        .bind(&t)
        .bind(&t)
        .fetch_one(&s.db)
        .await
        .unwrap();

        let admin: i64 = sqlx::query_scalar("SELECT id FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
        sqlx::query("INSERT INTO sessions (token, user_id, device, created_at) VALUES (?, ?, 'test', ?)")
            .bind(crate::auth::stored("tok2"))
            .bind(admin)
            .bind(&t)
            .execute(&s.db)
            .await
            .unwrap();
        let router = crate::api::router(s.clone());

        // 1. /releases must return an opaque release_id and NEVER leak indexer API key or download_url.
        let req = axum::http::Request::builder()
            .uri(format!("/api/admin/arr-native/movies/{movie_id}/releases"))
            .header("authorization", "Bearer tok2")
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1))))
            .body(axum::body::Body::empty())
            .unwrap();
        let res = router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), 200);
        let text = String::from_utf8_lossy(&http_body_util::BodyExt::collect(res.into_body()).await.unwrap().to_bytes()).into_owned();
        assert!(!text.contains(idx_secret), "indexer key leaked in /releases: {text}");
        assert!(!text.contains("download_url"), "download_url should not be serialized: {text}");
        assert!(text.contains("\"release_id\":"), "expected opaque release_id in {text}");

        // 2. SABnzbd test failure (unreachable port) must NEVER leak SABnzbd API key.
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/admin/arr-native/clients/test")
            .header("authorization", "Bearer tok2")
            .header("content-type", "application/json")
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1))))
            .body(axum::body::Body::from(
                json!({ "kind": "sabnzbd", "url": "http://127.0.0.1:9", "api_key": sab_secret }).to_string(),
            ))
            .unwrap();
        let res = router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), 400);
        let err_text = String::from_utf8_lossy(&http_body_util::BodyExt::collect(res.into_body()).await.unwrap().to_bytes()).into_owned();
        assert!(!err_text.contains(sab_secret), "SABnzbd key leaked in error: {err_text}");
        assert!(!err_text.contains("apikey="), "query param leaked in error: {err_text}");

        // 3. Client URL with embedded credentials or query string must be rejected.
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/admin/arr-native/clients")
            .header("authorization", "Bearer tok2")
            .header("content-type", "application/json")
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1))))
            .body(axum::body::Body::from(
                json!({ "name": "Bad", "kind": "sabnzbd", "url": format!("http://127.0.0.1:8080/api?apikey={sab_secret}") }).to_string(),
            ))
            .unwrap();
        let res = router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), 400);

        // 4. Disk space check rejects an impossibly large download (when `df` is present on Unix).
        if crate::api_admin::disk(dir.path()).await.is_some() {
            let err = importer::check_free_space(dir.path(), u64::MAX / 2, "the library disk").await;
            assert!(err.is_err(), "expected disk space check to reject oversized file");
        }
    }
}
