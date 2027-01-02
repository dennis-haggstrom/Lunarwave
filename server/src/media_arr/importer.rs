//! Completed download importer: moves or hardlinks finished films and
//! TV episodes (including multi-episode season packs) into Lunarwave's
//! movie and show libraries, bringing matching subtitles and safely
//! replacing older files on upgrades.
//!
//! Safety guarantees:
//! - Checks free disk space on both the destination library and recycle bin
//!   before copying or replacing any file.
//! - When `recycle_dir` is configured, an existing file is NEVER permanently
//!   deleted: cross-device moves copy atomically into `recycle_dir` first and
//!   abort without touching the existing file if recycling fails.
//! - Never overwrites a better or equal quality file (or an existing file of
//!   unknown/converted quality) during season-pack or automatic imports.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use walkdir::WalkDir;

use super::parser::{format_episode_name, format_movie_name, parse_release, quality_rank};
use crate::{AppState, names, now};

const SUB_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup"];
/// Minimum free disk headroom kept on library and recycle-bin disks (1 GB).
pub const DISK_HEADROOM_BYTES: u64 = 1_000_000_000;

#[derive(Debug, Clone)]
pub struct ImportConfig {
    pub movie_folder_format: String,
    pub movie_file_format: String,
    pub show_folder_format: String,
    pub season_folder_format: String,
    pub episode_file_format: String,
    /// "move" or "hardlink".
    pub mode: String,
}

#[derive(Debug, Clone)]
pub struct ImportedFile {
    pub dest_path: String,
    pub size_bytes: i64,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub upgraded: bool,
}

/// Finds importable video files inside `source` (a single file or folder),
/// ignoring samples, trailers, extras, hidden files, and disc images.
pub fn find_videos(source: &Path) -> Vec<PathBuf> {
    if source.is_file() {
        return if is_importable_video(source) {
            vec![source.to_path_buf()]
        } else {
            Vec::new()
        };
    }
    let mut videos: Vec<(PathBuf, u64)> = WalkDir::new(source)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            e.depth() == 0
                || !(n.starts_with('.')
                    || (e.file_type().is_dir() && crate::scanner::SKIP_DIRS.contains(&n.as_str())))
        })
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && is_importable_video(e.path()))
        .map(|e| {
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            (e.into_path(), size)
        })
        .collect();
    videos.sort_by(|a, b| b.1.cmp(&a.1));
    videos.into_iter().map(|(p, _)| p).collect()
}

fn is_importable_video(path: &Path) -> bool {
    if !names::is_convertible(path) {
        return false;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    !name.starts_with('.') && !name.contains("sample") && !name.contains("-trailer")
}

/// Checks whether Lunarwave's Processing queue is still working on any video
/// inside `source`. If so, the importer waits until conversion finishes.
pub async fn waiting_for_processing(s: &AppState, source: &Path) -> bool {
    let videos = {
        let p = source.to_path_buf();
        tokio::task::spawn_blocking(move || find_videos(&p))
            .await
            .unwrap_or_default()
    };
    for v in videos {
        let p = v.to_string_lossy().to_string();
        if crate::processing::is_waiting(s, &p).await.unwrap_or(false) {
            return true;
        }
    }
    false
}

/// Verifies that the disk containing `dir` has at least `needed_bytes + DISK_HEADROOM_BYTES`
/// free (using `df`). If `df` is unavailable on a non-Unix host, returns `Ok(())`.
pub async fn check_free_space(dir: &Path, needed_bytes: u64, label: &str) -> Result<()> {
    let probe_dir = existing_ancestor(dir);
    let Some((_, free)) = crate::api_admin::disk(&probe_dir).await else {
        return Ok(());
    };
    let required = needed_bytes.saturating_add(DISK_HEADROOM_BYTES);
    if free < required {
        let free_gb = free as f64 / 1e9;
        let need_gb = required as f64 / 1e9;
        bail!("not enough disk space on {label}: {free_gb:.1} GB free, {need_gb:.1} GB needed");
    }
    Ok(())
}

fn existing_ancestor(path: &Path) -> PathBuf {
    let mut cur = path.to_path_buf();
    while !cur.exists() {
        let Some(parent) = cur.parent() else { break };
        cur = parent.to_path_buf();
    }
    cur
}

/// Whether an incoming file (`new_quality`, `new_score`) is allowed to replace
/// an existing file on disk. Protects existing files of unknown/converted
/// quality and rejects downgrades or equal-quality overwrites.
fn may_replace_existing(
    upgrade_allowed: bool,
    current_quality: Option<&str>,
    current_score: i32,
    new_quality: &str,
    new_score: i32,
) -> bool {
    if !upgrade_allowed {
        return false;
    }
    let cur_rank = current_quality.map(quality_rank).unwrap_or(0);
    if cur_rank == 0 {
        // Existing file has unknown quality (e.g. converted library file): never auto-replace.
        return false;
    }
    let new_rank = quality_rank(new_quality);
    if new_rank > cur_rank {
        true
    } else if new_rank == cur_rank {
        new_score > current_score
    } else {
        false
    }
}

/// Imports a completed movie download into the movie root folder.
pub async fn import_movie(
    s: &AppState,
    source: &Path,
    movie_id: i64,
    release_title: &str,
    quality: &str,
    score: i32,
    cfg: &ImportConfig,
) -> Result<ImportedFile> {
    #[derive(sqlx::FromRow)]
    struct MRow {
        tmdb_id: i64,
        imdb_id: Option<String>,
        title: String,
        year: Option<i64>,
        root_folder: String,
        quality_profile_id: Option<i64>,
        has_file: bool,
        file_path: Option<String>,
        current_quality: Option<String>,
        current_score: i32,
    }
    let row: MRow = sqlx::query_as(
        "SELECT tmdb_id, imdb_id, title, year, root_folder, quality_profile_id, has_file, file_path, current_quality, current_score \
         FROM arr_movies WHERE id = ?",
    )
    .bind(movie_id)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(|| anyhow!("monitored movie not found"))?;

    let root = pick_root(&row.root_folder, &s.config.movie_dirs)?;
    let src = source.to_path_buf();
    let videos = tokio::task::spawn_blocking(move || find_videos(&src)).await?;
    let video = videos
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no video file found in {}", source.display()))?;
    let ext = video.extension().and_then(|e| e.to_str()).unwrap_or("mkv");

    let parsed = parse_release(release_title);
    let q = if !quality.is_empty() { quality } else { &parsed.quality };

    // Protect existing movie file against downgrades or replacing unknown/converted quality.
    let existing_file = row
        .file_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.exists());
    if row.has_file && existing_file.is_some() {
        let profile = super::profile_by_id(&s.db, row.quality_profile_id).await?;
        if !may_replace_existing(
            profile.upgrade_allowed,
            row.current_quality.as_deref(),
            row.current_score,
            q,
            score,
        ) {
            bail!(
                "kept existing film file for {} ({} is not an upgrade over {})",
                row.title,
                q,
                row.current_quality.as_deref().unwrap_or("existing")
            );
        }
    }

    let folder_name = format_movie_name(
        &cfg.movie_folder_format,
        &row.title,
        row.year,
        row.tmdb_id,
        row.imdb_id.as_deref(),
        Some(q),
    );
    let file_stem = format_movie_name(
        &cfg.movie_file_format,
        &row.title,
        row.year,
        row.tmdb_id,
        row.imdb_id.as_deref(),
        Some(q),
    );
    let dest_dir = root.join(&folder_name);
    let dest_file = dest_dir.join(format!("{file_stem}.{ext}"));

    tokio::fs::create_dir_all(&dest_dir)
        .await
        .with_context(|| format!("create {}", dest_dir.display()))?;

    let upgraded = replace_or_place_video(s, &video, &dest_file, existing_file.as_deref(), &cfg.mode).await?;
    bring_subtitles(&video, &dest_dir, &file_stem, &cfg.mode).await;

    if cfg.mode == "move" && source.is_dir() {
        cleanup_empty_download_dir(s, source).await;
    }

    let size_bytes = tokio::fs::metadata(&dest_file).await.map(|m| m.len() as i64).unwrap_or(0);
    let dest_str = dest_file.to_string_lossy().to_string();
    let t = now();
    sqlx::query(
        "UPDATE arr_movies SET status = 'downloaded', has_file = 1, file_path = ?, current_quality = ?, current_score = ?, size_bytes = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&dest_str)
    .bind(q)
    .bind(score)
    .bind(size_bytes)
    .bind(&t)
    .bind(movie_id)
    .execute(&s.db)
    .await?;

    Ok(ImportedFile {
        dest_path: dest_str,
        size_bytes,
        season: None,
        episode: None,
        upgraded,
    })
}

/// Imports one or many episodes from a completed TV download (single episode or season pack).
/// Skips any episode that already has a better, equal, or unknown-quality file on disk.
pub async fn import_show(
    s: &AppState,
    source: &Path,
    show_id: i64,
    fallback_season: Option<i64>,
    fallback_episodes: &[i64],
    release_title: &str,
    quality: &str,
    score: i32,
    cfg: &ImportConfig,
) -> Result<Vec<ImportedFile>> {
    #[derive(sqlx::FromRow)]
    struct ShRow {
        tmdb_id: i64,
        title: String,
        year: Option<i64>,
        season_folder: bool,
        root_folder: String,
        quality_profile_id: Option<i64>,
    }
    let row: ShRow = sqlx::query_as(
        "SELECT tmdb_id, title, year, season_folder, root_folder, quality_profile_id FROM arr_shows WHERE id = ?",
    )
    .bind(show_id)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(|| anyhow!("monitored show not found"))?;

    let profile = super::profile_by_id(&s.db, row.quality_profile_id).await?;
    let root = pick_root(&row.root_folder, &s.config.show_dirs)?;
    let src = source.to_path_buf();
    let videos = tokio::task::spawn_blocking(move || find_videos(&src)).await?;
    if videos.is_empty() {
        bail!("no video files found in {}", source.display());
    }

    let show_folder = format_episode_name(
        &cfg.show_folder_format,
        &row.title,
        row.year,
        row.tmdb_id,
        0,
        0,
        None,
        None,
    );
    let parsed_rel = parse_release(release_title);
    let rel_q = if !quality.is_empty() { quality } else { &parsed_rel.quality };

    let mut imported = Vec::new();
    let mut skipped_existing = 0usize;

    for video in &videos {
        let stem = video
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent_name = video
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned());
        let (season, episode) = if let Some((sn, ep)) =
            names::episode_numbers(&stem, parent_name.as_deref())
        {
            (sn as i64, ep as i64)
        } else if videos.len() == 1 && fallback_episodes.len() == 1 {
            let Some(sn) = fallback_season else { continue };
            (sn, fallback_episodes[0])
        } else {
            continue;
        };

        // Prefer the individual file's parsed quality when present, else release quality.
        let file_q = parse_release(&stem).quality;
        let q = if file_q != "Unknown" { file_q.as_str() } else { rel_q };

        #[derive(sqlx::FromRow)]
        struct EpRow {
            id: i64,
            title: Option<String>,
            has_file: bool,
            file_path: Option<String>,
            current_quality: Option<String>,
            current_score: i32,
        }
        let ep_row: Option<EpRow> = sqlx::query_as(
            "SELECT id, title, has_file, file_path, current_quality, current_score \
             FROM arr_episodes WHERE show_id = ? AND season_number = ? AND episode_number = ?",
        )
        .bind(show_id)
        .bind(season)
        .bind(episode)
        .fetch_optional(&s.db)
        .await?;

        let existing_file = ep_row
            .as_ref()
            .and_then(|r| r.file_path.as_deref())
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.exists());

        // Never let a season pack or worse release overwrite a better, equal, or unknown-quality episode.
        if let Some(ref er) = ep_row {
            if er.has_file && existing_file.is_some()
                && !may_replace_existing(
                    profile.upgrade_allowed,
                    er.current_quality.as_deref(),
                    er.current_score,
                    q,
                    score,
                )
            {
                skipped_existing += 1;
                tracing::info!(
                    "import skipped {} S{:02}E{:02}: existing {} kept over {}",
                    row.title,
                    season,
                    episode,
                    er.current_quality.as_deref().unwrap_or("existing"),
                    q
                );
                continue;
            }
        }

        let ep_title = ep_row.as_ref().and_then(|r| r.title.as_deref());
        let dest_dir = if row.season_folder {
            let sf = format_episode_name(
                &cfg.season_folder_format,
                &row.title,
                row.year,
                row.tmdb_id,
                season,
                episode,
                ep_title,
                Some(q),
            );
            root.join(&show_folder).join(sf)
        } else {
            root.join(&show_folder)
        };
        let file_stem = format_episode_name(
            &cfg.episode_file_format,
            &row.title,
            row.year,
            row.tmdb_id,
            season,
            episode,
            ep_title,
            Some(q),
        );
        let ext = video.extension().and_then(|e| e.to_str()).unwrap_or("mkv");
        let dest_file = dest_dir.join(format!("{file_stem}.{ext}"));

        tokio::fs::create_dir_all(&dest_dir)
            .await
            .with_context(|| format!("create {}", dest_dir.display()))?;

        let upgraded = replace_or_place_video(s, video, &dest_file, existing_file.as_deref(), &cfg.mode).await?;
        bring_subtitles(video, &dest_dir, &file_stem, &cfg.mode).await;

        let size_bytes = tokio::fs::metadata(&dest_file).await.map(|m| m.len() as i64).unwrap_or(0);
        let dest_str = dest_file.to_string_lossy().to_string();

        if let Some(er) = ep_row {
            sqlx::query(
                "UPDATE arr_episodes SET has_file = 1, file_path = ?, current_quality = ?, current_score = ?, size_bytes = ? WHERE id = ?",
            )
            .bind(&dest_str)
            .bind(q)
            .bind(score)
            .bind(size_bytes)
            .bind(er.id)
            .execute(&s.db)
            .await?;
        } else {
            sqlx::query(
                "INSERT OR IGNORE INTO arr_seasons (show_id, season_number, monitored) VALUES (?, ?, 1)",
            )
            .bind(show_id)
            .bind(season)
            .execute(&s.db)
            .await?;
            sqlx::query(
                "INSERT INTO arr_episodes (show_id, season_number, episode_number, monitored, has_file, file_path, current_quality, current_score, size_bytes) \
                 VALUES (?, ?, ?, 1, 1, ?, ?, ?, ?) \
                 ON CONFLICT(show_id, season_number, episode_number) DO UPDATE SET has_file = 1, file_path = excluded.file_path, current_quality = excluded.current_quality, current_score = excluded.current_score, size_bytes = excluded.size_bytes",
            )
            .bind(show_id)
            .bind(season)
            .bind(episode)
            .bind(&dest_str)
            .bind(q)
            .bind(score)
            .bind(size_bytes)
            .execute(&s.db)
            .await?;
        }

        imported.push(ImportedFile {
            dest_path: dest_str,
            size_bytes,
            season: Some(season),
            episode: Some(episode),
            upgraded,
        });
    }

    if imported.is_empty() {
        if skipped_existing > 0 {
            bail!("all {skipped_existing} episodes already have equal or better files");
        }
        bail!("could not match any episode files in {}", source.display());
    }
    if cfg.mode == "move" && source.is_dir() && skipped_existing == 0 {
        cleanup_empty_download_dir(s, source).await;
    }
    Ok(imported)
}

fn pick_root(configured: &str, fallbacks: &[PathBuf]) -> Result<PathBuf> {
    if !configured.trim().is_empty() {
        return Ok(PathBuf::from(configured.trim()));
    }
    fallbacks
        .first()
        .cloned()
        .ok_or_else(|| anyhow!("no root folder is set up"))
}

/// Safely stages `src` into `dest_file`'s folder (checking disk space first),
/// moves any existing file (`old_file` and/or an existing `dest_file`) safely
/// into `recycle_dir` (with cross-device copy-then-delete, never silently
/// deleting on failure), and only then commits `dest_file`.
async fn replace_or_place_video(
    s: &AppState,
    src: &Path,
    dest_file: &Path,
    old_file: Option<&Path>,
    mode: &str,
) -> Result<bool> {
    if src == dest_file {
        return Ok(false);
    }
    let dest_dir = dest_file
        .parent()
        .ok_or_else(|| anyhow!("invalid destination path"))?;
    let src_size = tokio::fs::metadata(src).await.map(|m| m.len()).unwrap_or(0);

    // Collect every existing file that will be replaced (old_file and/or dest_file).
    let mut to_replace: Vec<PathBuf> = Vec::new();
    if let Some(old) = old_file {
        if tokio::fs::try_exists(old).await.unwrap_or(false) && old != src {
            to_replace.push(old.to_path_buf());
        }
    }
    if tokio::fs::try_exists(dest_file).await.unwrap_or(false)
        && dest_file != src
        && !to_replace.iter().any(|p| p == dest_file)
    {
        to_replace.push(dest_file.to_path_buf());
    }

    // Check recycle bin space up front if we're replacing any file and recycle_dir is set.
    if !to_replace.is_empty() {
        if let Some(bin) = &s.config.recycle_dir {
            let mut old_total = 0u64;
            for p in &to_replace {
                old_total = old_total.saturating_add(tokio::fs::metadata(p).await.map(|m| m.len()).unwrap_or(0));
            }
            check_free_space(bin, old_total, "the recycle bin's disk").await?;
        }
    }

    // Stage into a hidden temp path in dest_dir first so existing files stay untouched if staging fails.
    let tmp = temp_dest(dest_file);
    if tokio::fs::try_exists(&tmp).await.unwrap_or(false) {
        let _ = tokio::fs::remove_file(&tmp).await;
    }

    let moved_by_rename = if mode == "hardlink" {
        if tokio::fs::hard_link(src, &tmp).await.is_ok() {
            false
        } else {
            check_free_space(dest_dir, src_size, "the library disk").await?;
            if let Err(e) = crate::processing::copy_whole(src, &tmp).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(e.into());
            }
            false
        }
    } else if tokio::fs::rename(src, &tmp).await.is_ok() {
        true
    } else {
        check_free_space(dest_dir, src_size, "the library disk").await?;
        if let Err(e) = crate::processing::copy_whole(src, &tmp).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e.into());
        }
        false
    };

    // Safely recycle/remove replaced files BEFORE moving tmp into dest_file.
    // If recycling fails, undo staging and leave the original library file intact!
    let mut upgraded = false;
    for old in &to_replace {
        if let Err(e) = recycle_or_delete_file(s, old).await {
            if moved_by_rename {
                let _ = tokio::fs::rename(&tmp, src).await;
            } else {
                let _ = tokio::fs::remove_file(&tmp).await;
            }
            return Err(e);
        }
        upgraded = true;
    }

    // Commit staged file to dest_file.
    if let Err(e) = tokio::fs::rename(&tmp, dest_file).await {
        if moved_by_rename {
            let _ = tokio::fs::rename(&tmp, src).await;
        } else {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        return Err(e.into());
    }

    // In move mode after cross-device copy, remove the download source only now that dest_file is committed.
    if mode == "move" && !moved_by_rename {
        let _ = tokio::fs::remove_file(src).await;
    }

    Ok(upgraded)
}

/// Moves `old_p` to `recycle_dir` when configured (falling back to atomic
/// cross-device copy + delete, and returning an error instead of permanently
/// deleting if recycling fails). Only deletes directly when `recycle_dir` is `None`.
async fn recycle_or_delete_file(s: &AppState, old_p: &Path) -> Result<()> {
    if !tokio::fs::try_exists(old_p).await.unwrap_or(false) {
        return Ok(());
    }
    match &s.config.recycle_dir {
        Some(bin) => {
            tokio::fs::create_dir_all(bin)
                .await
                .with_context(|| format!("could not open recycle bin {}", bin.display()))?;
            let stamp = now().replace([':', '-'], "");
            let name = old_p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "old".into());
            let mut dst = bin.join(format!("{}.{}", &stamp[..15.min(stamp.len())], name));
            if tokio::fs::try_exists(&dst).await.unwrap_or(false) {
                dst = bin.join(format!("{}.{}.{}", &stamp[..15.min(stamp.len())], crate::unique(), name));
            }
            if tokio::fs::rename(old_p, &dst).await.is_ok() {
                return Ok(());
            }
            // Cross-device (e.g. Unraid shares on different disks/pools):
            // verify free space, copy atomically into recycle_dir, and ONLY THEN delete old_p.
            let size = tokio::fs::metadata(old_p).await.map(|m| m.len()).unwrap_or(0);
            check_free_space(bin, size, "the recycle bin's disk").await?;
            let tmp = bin.join(format!(".{}.lunarwave-recycle", crate::unique()));
            if let Err(e) = crate::processing::copy_whole(old_p, &tmp).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                bail!(
                    "{} was left untouched: could not copy it to the recycle bin ({e})",
                    old_p.display()
                );
            }
            if let Err(e) = tokio::fs::rename(&tmp, &dst).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                bail!(
                    "{} was left untouched: could not place it in the recycle bin ({e})",
                    old_p.display()
                );
            }
            tokio::fs::remove_file(old_p).await.with_context(|| {
                format!(
                    "{} was copied to the recycle bin, but could not be removed from the library",
                    old_p.display()
                )
            })?;
            Ok(())
        }
        None => {
            tokio::fs::remove_file(old_p)
                .await
                .with_context(|| format!("could not delete {}", old_p.display()))?;
            Ok(())
        }
    }
}

/// Places a sidecar subtitle file at `dst` by moving, hardlinking, or copy-then-rename.
async fn place_sidecar(src: &Path, dst: &Path, mode: &str) -> Result<()> {
    if src == dst {
        return Ok(());
    }
    if mode == "hardlink" {
        if tokio::fs::hard_link(src, dst).await.is_ok() {
            return Ok(());
        }
        let tmp = temp_dest(dst);
        if let Err(e) = crate::processing::copy_whole(src, &tmp).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e.into());
        }
        tokio::fs::rename(&tmp, dst).await?;
        return Ok(());
    }
    if tokio::fs::rename(src, dst).await.is_ok() {
        return Ok(());
    }
    let tmp = temp_dest(dst);
    if let Err(e) = crate::processing::copy_whole(src, &tmp).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e.into());
    }
    tokio::fs::rename(&tmp, dst).await?;
    let _ = tokio::fs::remove_file(src).await;
    Ok(())
}

fn temp_dest(dst: &Path) -> PathBuf {
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    dst.with_file_name(format!(".{name}.lunarwave-import"))
}

/// Brings along sidecar subtitle files sitting next to the imported video.
async fn bring_subtitles(video: &Path, dest_dir: &Path, dest_stem: &str, mode: &str) {
    let Some(dir) = video.parent() else { return };
    let v_stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else { return };
    while let Ok(Some(e)) = rd.next_entry().await {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !SUB_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let low = name.to_lowercase();
        let suffix = if low.starts_with(&format!("{v_stem}.")) {
            &name[v_stem.len()..]
        } else {
            continue;
        };
        let dst = dest_dir.join(format!("{dest_stem}{suffix}"));
        let _ = place_sidecar(&p, &dst, mode).await;
    }
}

/// Removes a per-release download folder if no video files remain inside it.
/// Never removes a library root, data_dir, recycle_dir, or configured client local_path.
async fn cleanup_empty_download_dir(s: &AppState, dir: &Path) {
    let c = &s.config;
    if c.movie_dirs
        .iter()
        .chain(&c.show_dirs)
        .chain(std::iter::once(&c.data_dir))
        .chain(&c.recycle_dir)
        .any(|r| r == dir || r.starts_with(dir))
    {
        return;
    }
    let protected: Vec<String> = sqlx::query_scalar(
        "SELECT local_path FROM arr_clients WHERE local_path <> '' UNION SELECT path FROM libraries WHERE path <> ''",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    if protected.iter().any(|p| {
        let pp = Path::new(p);
        pp == dir || pp.starts_with(dir)
    }) {
        return;
    }
    let p = dir.to_path_buf();
    let has_videos = tokio::task::spawn_blocking(move || !find_videos(&p).is_empty())
        .await
        .unwrap_or(true);
    if !has_videos {
        let _ = tokio::fs::remove_dir_all(dir).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_cfg(mode: &str) -> ImportConfig {
        ImportConfig {
            movie_folder_format: "{Title} ({Year}) [tmdbid-{TmdbId}]".into(),
            movie_file_format: "{Title} ({Year}) [{Quality}]".into(),
            show_folder_format: "{Show} ({Year}) [tmdbid-{TmdbId}]".into(),
            season_folder_format: "Season {Season:00}".into(),
            episode_file_format: "{Show} - S{Season:00}E{Episode:00} - {EpisodeTitle} [{Quality}]".into(),
            mode: mode.into(),
        }
    }

    #[tokio::test]
    async fn imports_movie_with_subtitles_and_skips_sample() {
        let (s, dir) = crate::library_tests::state().await;
        let movies_root = dir.path().join("movies");
        let dl = dir.path().join("dl/Dune.2021.2160p.BluRay-GRP");
        std::fs::create_dir_all(&movies_root).unwrap();
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(dl.join("Dune.2021.2160p.mkv"), b"real movie bytes").unwrap();
        std::fs::write(dl.join("Dune.2021.2160p.sv.srt"), b"1\n00:00:01,000 --> 00:00:02,000\nHej").unwrap();
        std::fs::write(dl.join("Dune.2021.sample.mkv"), b"sample").unwrap();

        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_movies (tmdb_id, title, year, root_folder, added_at, updated_at) VALUES (438631, 'Dune', 2021, ?, '2026', '2026') RETURNING id",
        )
        .bind(movies_root.to_string_lossy().to_string())
        .fetch_one(&s.db)
        .await
        .unwrap();

        let res = import_movie(&s, &dl, id, "Dune.2021.2160p.BluRay-GRP", "Bluray-2160p", 50, &test_cfg("move"))
            .await
            .unwrap();
        assert!(!res.upgraded);
        let dest = PathBuf::from(&res.dest_path);
        assert!(dest.exists());
        assert_eq!(dest.file_name().unwrap(), "Dune (2021) [Bluray-2160p].mkv");
        assert!(dest.parent().unwrap().join("Dune (2021) [Bluray-2160p].sv.srt").exists());
        assert!(!dl.exists(), "empty download folder should be cleaned up");
    }

    #[tokio::test]
    async fn season_pack_never_overwrites_better_or_unknown_episode() {
        let (s, dir) = crate::library_tests::state().await;
        let shows_root = dir.path().join("tv");
        let existing_dir = shows_root.join("Andor (2022) [tmdbid-83867]/Season 01");
        let dl = dir.path().join("dl/Andor.S01.1080p.WEB-DL");
        std::fs::create_dir_all(&existing_dir).unwrap();
        std::fs::create_dir_all(&dl).unwrap();

        let ep1_old = existing_dir.join("Andor - S01E01 - Kassa [Remux-2160p].mkv");
        let ep2_converted = existing_dir.join("Andor - S01E02 - That Would Be Me.mkv");
        std::fs::write(&ep1_old, b"4k-remux-original").unwrap();
        std::fs::write(&ep2_converted, b"converted-existing").unwrap();

        std::fs::write(dl.join("Andor.S01E01.1080p.WEB-DL.mkv"), b"worse-1080p").unwrap();
        std::fs::write(dl.join("Andor.S01E02.1080p.WEB-DL.mkv"), b"worse-over-converted").unwrap();
        std::fs::write(dl.join("Andor.S01E03.1080p.WEB-DL.mkv"), b"missing-ep3").unwrap();

        let prof_id = super::super::default_profile_id(&s.db).await;
        sqlx::query("UPDATE arr_quality_profiles SET upgrade_allowed = 1 WHERE id = ?")
            .bind(prof_id)
            .execute(&s.db)
            .await
            .unwrap();
        let (show_id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_shows (tmdb_id, title, year, quality_profile_id, root_folder, added_at, updated_at) VALUES (83867, 'Andor', 2022, ?, ?, '2026', '2026') RETURNING id",
        )
        .bind(prof_id)
        .bind(shows_root.to_string_lossy().to_string())
        .fetch_one(&s.db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO arr_episodes (show_id, season_number, episode_number, title, has_file, file_path, current_quality) \
             VALUES (?, 1, 1, 'Kassa', 1, ?, 'Remux-2160p'), (?, 1, 2, 'That Would Be Me', 1, ?, NULL), (?, 1, 3, 'Reckoning', 0, NULL, NULL)",
        )
        .bind(show_id)
        .bind(ep1_old.to_string_lossy().to_string())
        .bind(show_id)
        .bind(ep2_converted.to_string_lossy().to_string())
        .bind(show_id)
        .execute(&s.db)
        .await
        .unwrap();

        let imported = import_show(
            &s,
            &dl,
            show_id,
            Some(1),
            &[],
            "Andor.S01.1080p.WEB-DL",
            "WEBDL-1080p",
            0,
            &test_cfg("hardlink"),
        )
        .await
        .unwrap();
        // Only the missing E03 was imported; E01 (Remux-2160p) and E02 (unknown/converted) stay untouched!
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].episode, Some(3));
        assert_eq!(std::fs::read(&ep1_old).unwrap(), b"4k-remux-original");
        assert_eq!(std::fs::read(&ep2_converted).unwrap(), b"converted-existing");
        assert!(existing_dir.join("Andor - S01E03 - Reckoning [WEBDL-1080p].mkv").exists());
    }

    #[tokio::test]
    async fn upgrade_moves_old_file_to_recycle_bin_and_refuses_delete_if_bin_broken() {
        let (mut s, dir) = crate::library_tests::state().await;
        let movies_root = dir.path().join("movies");
        let existing_dir = movies_root.join("Dune (2021) [tmdbid-438631]");
        let dl = dir.path().join("dl/Dune.2021.2160p.BluRay-GRP");
        std::fs::create_dir_all(&existing_dir).unwrap();
        std::fs::create_dir_all(&dl).unwrap();

        let old_file = existing_dir.join("Dune (2021) [WEBDL-1080p].mkv");
        std::fs::write(&old_file, b"old-1080p-bytes").unwrap();
        std::fs::write(dl.join("Dune.2021.2160p.mkv"), b"new-2160p-bytes").unwrap();

        let prof_id = super::super::default_profile_id(&s.db).await;
        sqlx::query("UPDATE arr_quality_profiles SET upgrade_allowed = 1 WHERE id = ?")
            .bind(prof_id)
            .execute(&s.db)
            .await
            .unwrap();
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_movies (tmdb_id, title, year, quality_profile_id, root_folder, has_file, file_path, current_quality, added_at, updated_at) \
             VALUES (438631, 'Dune', 2021, ?, ?, 1, ?, 'WEBDL-1080p', '2026', '2026') RETURNING id",
        )
        .bind(prof_id)
        .bind(movies_root.to_string_lossy().to_string())
        .bind(old_file.to_string_lossy().to_string())
        .fetch_one(&s.db)
        .await
        .unwrap();

        // 1. If recycle_dir is unusable (points at a regular file), old_file MUST NOT be deleted!
        let bad_bin = dir.path().join("not-a-dir");
        std::fs::write(&bad_bin, b"blocker").unwrap();
        s.config = Arc::new(crate::Config { recycle_dir: Some(bad_bin), ..(*s.config).clone() });
        let err = import_movie(&s, &dl, id, "Dune.2021.2160p.BluRay-GRP", "Bluray-2160p", 50, &test_cfg("move")).await;
        assert!(err.is_err(), "upgrade must fail when recycle_dir cannot be used");
        assert!(old_file.exists(), "old file must remain untouched when recycle fails");
        assert_eq!(std::fs::read(&old_file).unwrap(), b"old-1080p-bytes");
        assert!(dl.join("Dune.2021.2160p.mkv").exists(), "source download must remain intact on rollback");

        // 2. With a real recycle_dir, old_file lands safely in recycle_dir and new file is imported.
        let good_bin = dir.path().join("recycle");
        s.config = Arc::new(crate::Config { recycle_dir: Some(good_bin.clone()), ..(*s.config).clone() });
        let res = import_movie(&s, &dl, id, "Dune.2021.2160p.BluRay-GRP", "Bluray-2160p", 50, &test_cfg("move"))
            .await
            .unwrap();
        assert!(res.upgraded);
        assert!(!old_file.exists());
        assert_eq!(std::fs::read(&res.dest_path).unwrap(), b"new-2160p-bytes");
        let recycled: Vec<_> = std::fs::read_dir(&good_bin).unwrap().filter_map(Result::ok).collect();
        assert_eq!(recycled.len(), 1);
        assert_eq!(std::fs::read(recycled[0].path()).unwrap(), b"old-1080p-bytes");
    }

    #[tokio::test]
    async fn imports_season_pack_into_season_folder() {
        let (s, dir) = crate::library_tests::state().await;
        let shows_root = dir.path().join("tv");
        let dl = dir.path().join("dl/Andor.S01.2160p.WEB-DL");
        std::fs::create_dir_all(&shows_root).unwrap();
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(dl.join("Andor.S01E01.2160p.mkv"), b"ep1").unwrap();
        std::fs::write(dl.join("Andor.S01E02.2160p.mkv"), b"ep2").unwrap();

        let (show_id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_shows (tmdb_id, title, year, root_folder, added_at, updated_at) VALUES (83867, 'Andor', 2022, ?, '2026', '2026') RETURNING id",
        )
        .bind(shows_root.to_string_lossy().to_string())
        .fetch_one(&s.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO arr_episodes (show_id, season_number, episode_number, title) VALUES (?, 1, 1, 'Kassa'), (?, 1, 2, 'That Would Be Me')")
            .bind(show_id)
            .bind(show_id)
            .execute(&s.db)
            .await
            .unwrap();

        let imported = import_show(
            &s,
            &dl,
            show_id,
            Some(1),
            &[],
            "Andor.S01.2160p.WEB-DL",
            "WEBDL-2160p",
            20,
            &test_cfg("hardlink"),
        )
        .await
        .unwrap();
        assert_eq!(imported.len(), 2);
        assert!(shows_root.join("Andor (2022) [tmdbid-83867]/Season 01/Andor - S01E01 - Kassa [WEBDL-2160p].mkv").exists());
        assert!(shows_root.join("Andor (2022) [tmdbid-83867]/Season 01/Andor - S01E02 - That Would Be Me [WEBDL-2160p].mkv").exists());
        // Hardlink keeps the seeding source intact.
        assert!(dl.join("Andor.S01E01.2160p.mkv").exists());
    }
}
