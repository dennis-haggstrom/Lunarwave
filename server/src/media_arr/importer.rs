//! Completed download importer: moves or hardlinks finished films and
//! TV episodes (including multi-episode season packs) into Lunarwave's
//! movie and show libraries, bringing matching subtitles and safely
//! replacing older files on upgrades.
//!
//! Safety guarantees:
//! - Checks free disk space on both the destination library and recycle bin
//!   before copying or replacing any file, counting the extra copy made if a
//!   hard link cannot be used.
//! - When `recycle_dir` is configured, existing videos and subtitles are NEVER
//!   silently overwritten or permanently deleted: cross-device moves copy
//!   atomically into `recycle_dir` first and abort without touching the
//!   existing file if recycling fails.
//! - Never overwrites a better or equal quality file (or an existing file of
//!   unknown/converted quality) during season-pack or automatic imports.
//! - Never replaces or recycles a multi-episode file unless the incoming files
//!   cover every episode held in that file.

use std::collections::{HashMap, HashSet};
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

/// Pure check comparing available bytes against `needed_bytes + DISK_HEADROOM_BYTES`.
pub fn ensure_space(free_bytes: u64, needed_bytes: u64, label: &str) -> Result<()> {
    let required = needed_bytes.saturating_add(DISK_HEADROOM_BYTES);
    if free_bytes < required {
        let free_gb = free_bytes as f64 / 1e9;
        let need_gb = required as f64 / 1e9;
        bail!("not enough disk space on {label}: {free_gb:.1} GB free, {need_gb:.1} GB needed");
    }
    Ok(())
}

/// Verifies that the disk containing `dir` has at least `needed_bytes + DISK_HEADROOM_BYTES`
/// free (using `df`). If `df` is unavailable on a non-Unix host, returns `Ok(())`.
pub async fn check_free_space(dir: &Path, needed_bytes: u64, label: &str) -> Result<()> {
    let probe_dir = existing_ancestor(dir);
    let Some((_, free)) = crate::api_admin::disk(&probe_dir).await else {
        return Ok(());
    };
    ensure_space(free, needed_bytes, label)
}

/// Parses Linux `/proc/self/mountinfo` content and returns the mount ID
/// owning `path` (longest matching mount point).
///
/// This distinguishes two Docker bind mounts (e.g. `/downloads` and `/movies`)
/// backed by the same host filesystem, which share an identical `st_dev` yet
/// still fail `hard_link` and `rename` with `EXDEV`.
pub(crate) fn mount_id_from_mountinfo(mountinfo: &str, path: &Path) -> Option<u64> {
    let mut best: Option<(usize, u64)> = None;
    for line in mountinfo.lines() {
        let mut fields = line.split_whitespace();
        let Some(Ok(mount_id)) = fields.next().map(str::parse::<u64>) else {
            continue;
        };
        let (Some(_parent_id), Some(_maj_min), Some(_root), Some(raw_mp)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let mp_str = raw_mp
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        let mp = Path::new(&mp_str);
        if path == mp || path.starts_with(mp) {
            let len = mp_str.len();
            if best.map(|(bl, _)| len > bl).unwrap_or(true) {
                best = Some((len, mount_id));
            }
        }
    }
    best.map(|(_, id)| id)
}

#[cfg(target_os = "linux")]
fn linux_mount_id(path: &Path) -> Option<u64> {
    let info = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    mount_id_from_mountinfo(&info, &canon)
}

/// Returns true only when both paths resolve to the exact same OS mount/device
/// so `hard_link` and same-device `rename` will not fall back to copying.
pub fn same_mount(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let pa = existing_ancestor(a);
        let pb = existing_ancestor(b);
        let same_dev = match (std::fs::metadata(&pa), std::fs::metadata(&pb)) {
            (Ok(ma), Ok(mb)) => ma.dev() == mb.dev(),
            _ => return false,
        };
        if !same_dev {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            if let (Some(id_a), Some(id_b)) = (linux_mount_id(&pa), linux_mount_id(&pb)) {
                return id_a == id_b;
            }
        }
        true
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        false
    }
}

/// Probes whether `src_file` can actually be hard-linked into `dest_dir`.
/// Checks `same_mount` first (catching cross-device and separate Docker bind
/// mounts), then verifies with a temporary zero-copy probe link so filesystems
/// that do not support hard links (e.g. FAT/exFAT/some FUSE shares) are also
/// detected before any file is copied.
async fn can_hardlink_to_dir(src_file: &Path, dest_dir: &Path) -> bool {
    let probe_dir = existing_ancestor(dest_dir);
    if !same_mount(src_file, &probe_dir) {
        return false;
    }
    let probe = probe_dir.join(format!(".{}.lunarwave-hl-probe", crate::unique()));
    if tokio::fs::hard_link(src_file, &probe).await.is_ok() {
        let _ = tokio::fs::remove_file(&probe).await;
        true
    } else {
        false
    }
}

/// Returns true when two paths report the same underlying disk capacity/free space
/// (for example two Unraid Docker bind mounts backed by the same array).
pub async fn same_backing_disk(a: &Path, b: &Path) -> bool {
    if same_mount(a, b) {
        return true;
    }
    let pa = existing_ancestor(a);
    let pb = existing_ancestor(b);
    match (crate::api_admin::disk(&pa).await, crate::api_admin::disk(&pb).await) {
        (Some((ta, fa)), Some((tb, fb))) => {
            ta == tb && fa.abs_diff(fb) < 64 * 1024 * 1024
        }
        _ => false,
    }
}

/// Bytes needed on the target library disk before grabbing a release of `size_bytes`.
///
/// When a hard link / same-mount rename cannot be used between the download
/// folder and library folder, importing will make an extra copy of `size_bytes`.
/// If both folders sit on the same backing disk (or the download folder is
/// unknown), both the download and the extra copy count against the same free
/// space (`2 * size_bytes`).
pub fn required_grab_space(
    size_bytes: u64,
    _mode: &str,
    can_hardlink: bool,
    same_disk: bool,
) -> u64 {
    if size_bytes == 0 {
        return 0;
    }
    if !can_hardlink && same_disk {
        size_bytes.saturating_mul(2)
    } else {
        size_bytes
    }
}

/// Checks free disk space before grabbing a download, accounting for the extra
/// copy that will be made on import when a hard link cannot be used.
pub async fn check_grab_space(
    target_dir: &Path,
    download_dir: Option<&Path>,
    size_bytes: u64,
    mode: &str,
) -> Result<()> {
    if size_bytes == 0 {
        return Ok(());
    }
    let (can_hl, same_disk) = match download_dir.filter(|p| !p.as_os_str().is_empty()) {
        Some(dl) => (same_mount(dl, target_dir), same_backing_disk(dl, target_dir).await),
        // Unknown download path: conservatively assume hardlink may fail on the same backing disk.
        None => (false, true),
    };
    let needed_target = required_grab_space(size_bytes, mode, can_hl, same_disk);
    check_free_space(target_dir, needed_target, "the library disk").await?;
    if let Some(dl) = download_dir.filter(|p| !p.as_os_str().is_empty()) {
        if !same_disk {
            check_free_space(dl, size_bytes, "the downloads disk").await?;
        }
    }
    Ok(())
}

/// Computes bytes that will be newly allocated on `dest_dir`'s disk during import
/// (counting every file whose source is not on the same mount and therefore will
/// require an extra copy when a hard link or rename cannot be used, plus any
/// replaced files copied to a recycle bin on the same backing disk).
pub fn required_import_space(
    incoming_sizes: &[u64],
    can_hardlink_or_rename: bool,
    recycled_bytes_on_same_disk: u64,
) -> u64 {
    let extra_copy: u64 = if can_hardlink_or_rename {
        0
    } else {
        incoming_sizes.iter().copied().fold(0u64, u64::saturating_add)
    };
    extra_copy.saturating_add(recycled_bytes_on_same_disk)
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

/// Lists sidecar subtitle files next to `video` matching its file stem.
async fn matching_subtitles(video: &Path) -> Vec<(PathBuf, String)> {
    let Some(dir) = video.parent() else { return Vec::new() };
    let v_stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else { return Vec::new() };
    let mut out = Vec::new();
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
        if low.starts_with(&format!("{v_stem}.")) {
            out.push((p, name[v_stem.len()..].to_string()));
        }
    }
    out
}

/// All `(season, episode)` pairs held by one video file on disk, combining:
/// 1. `arr_episodes` rows pointing to `file_path`
/// 2. Lunarwave's `episodes` table rows pointing to `file_path`
/// 3. Multi-episode tags parsed from the file's own name (e.g. `S01E01E02`)
async fn episodes_covered_by_file(
    s: &AppState,
    show_id: i64,
    tmdb_id: i64,
    file_path: &Path,
) -> Result<HashSet<(i64, i64)>> {
    let path_str = file_path.to_string_lossy().to_string();
    let mut covered: HashSet<(i64, i64)> = HashSet::new();

    let arr_rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT season_number, episode_number FROM arr_episodes WHERE show_id = ? AND file_path = ?",
    )
    .bind(show_id)
    .bind(&path_str)
    .fetch_all(&s.db)
    .await?;
    covered.extend(arr_rows);

    let lib_rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT e.season, e.episode FROM episodes e JOIN shows sh ON sh.id = e.show_id \
         WHERE sh.tmdb_id = ? AND e.path = ? AND e.missing = 0",
    )
    .bind(tmdb_id)
    .bind(&path_str)
    .fetch_all(&s.db)
    .await?;
    covered.extend(lib_rows);

    if let Some(stem) = file_path.file_stem().map(|x| x.to_string_lossy()) {
        let parsed = parse_release(&stem);
        if let Some(sn) = parsed.season {
            for ep in parsed.episodes {
                covered.insert((sn, ep));
            }
        }
    }
    Ok(covered)
}

/// Extracts all `(season, episode)` pairs an incoming video file provides.
fn incoming_episodes_of(
    video: &Path,
    single_video: bool,
    fallback_season: Option<i64>,
    fallback_episodes: &[i64],
) -> Vec<(i64, i64)> {
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parsed = parse_release(&stem);
    if let (Some(sn), false) = (parsed.season, parsed.episodes.is_empty()) {
        return parsed.episodes.into_iter().map(|ep| (sn, ep)).collect();
    }
    let parent_name = video
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned());
    if let Some((sn, ep)) = names::episode_numbers(&stem, parent_name.as_deref()) {
        return vec![(sn as i64, ep as i64)];
    }
    if single_video && !fallback_episodes.is_empty() {
        if let Some(sn) = fallback_season {
            return fallback_episodes.iter().map(|&ep| (sn, ep)).collect();
        }
    }
    Vec::new()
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

    // Pre-check disk space counting extra copy when hardlink/rename cannot be used.
    let vid_size = tokio::fs::metadata(&video).await.map(|m| m.len()).unwrap_or(0);
    let subs = matching_subtitles(&video).await;
    let mut incoming_sizes = vec![vid_size];
    for (sp, _) in &subs {
        incoming_sizes.push(tokio::fs::metadata(sp).await.map(|m| m.len()).unwrap_or(0));
    }
    let old_recycle_same_disk = match (&existing_file, &s.config.recycle_dir) {
        (Some(old), Some(bin)) if !same_mount(old, bin) && same_backing_disk(bin, &dest_dir).await => {
            tokio::fs::metadata(old).await.map(|m| m.len()).unwrap_or(0)
        }
        _ => 0,
    };
    let can_hl_or_ren = if cfg.mode == "hardlink" {
        can_hardlink_to_dir(&video, &dest_dir).await
    } else {
        same_mount(&video, &dest_dir)
    };
    let need_bytes = required_import_space(&incoming_sizes, can_hl_or_ren, old_recycle_same_disk);
    check_free_space(&dest_dir, need_bytes, "the library disk").await?;

    let old_slice: Vec<PathBuf> = existing_file.into_iter().collect();
    let upgraded = replace_or_place_video(s, &video, &dest_file, &old_slice, &cfg.mode).await?;
    bring_subtitles(s, &video, &dest_dir, &file_stem, &cfg.mode).await?;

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
///
/// Safety guards:
/// - Skips any episode that already has a better, equal, or unknown-quality file on disk.
/// - If an existing file holds several episodes (e.g. `S01E01E02`), refuses to replace
///   or recycle it unless the incoming download's eligible files cover ALL of those episodes.
/// - Checks total free disk space for all incoming files (counting the extra copy when a
///   hard link cannot be used) plus any recycled files before touching the library.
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

    #[derive(sqlx::FromRow)]
    struct EpRow {
        id: i64,
        title: Option<String>,
        has_file: bool,
        file_path: Option<String>,
        current_quality: Option<String>,
        current_score: i32,
    }

    struct Planned {
        video: PathBuf,
        episodes: Vec<(i64, i64)>,
        quality: String,
        dest_dir: PathBuf,
        dest_file: PathBuf,
        file_stem: String,
        old_files: Vec<PathBuf>,
        ep_rows: Vec<(i64, i64, Option<i64>)>,
    }

    let mut planned: Vec<Planned> = Vec::new();
    let mut skipped_existing = 0usize;
    let single_video = videos.len() == 1;

    // Phase 1: Inspect every incoming video and check per-episode quality guards.
    for video in &videos {
        let eps = incoming_episodes_of(video, single_video, fallback_season, fallback_episodes);
        if eps.is_empty() {
            continue;
        }
        let stem = video
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file_q = parse_release(&stem).quality;
        let q = if file_q != "Unknown" { file_q } else { rel_q.to_string() };

        let mut eligible = true;
        let mut old_files: Vec<PathBuf> = Vec::new();
        let mut ep_rows: Vec<(i64, i64, Option<i64>)> = Vec::new();
        let mut first_title: Option<String> = None;

        for &(sn, ep) in &eps {
            let er: Option<EpRow> = sqlx::query_as(
                "SELECT id, title, has_file, file_path, current_quality, current_score \
                 FROM arr_episodes WHERE show_id = ? AND season_number = ? AND episode_number = ?",
            )
            .bind(show_id)
            .bind(sn)
            .bind(ep)
            .fetch_optional(&s.db)
            .await?;

            if first_title.is_none() {
                first_title = er.as_ref().and_then(|r| r.title.clone());
            }

            let existing = er
                .as_ref()
                .and_then(|r| r.file_path.as_deref())
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.exists());

            if let Some(ref er_val) = er {
                if er_val.has_file && existing.is_some()
                    && !may_replace_existing(
                        profile.upgrade_allowed,
                        er_val.current_quality.as_deref(),
                        er_val.current_score,
                        &q,
                        score,
                    )
                {
                    eligible = false;
                    break;
                }
            }
            if let Some(old_p) = existing {
                if !old_files.contains(&old_p) {
                    old_files.push(old_p);
                }
            }
            ep_rows.push((sn, ep, er.map(|r| r.id)));
        }

        if !eligible {
            skipped_existing += 1;
            continue;
        }

        let (sn0, ep0) = eps[0];
        let ep_title = if eps.len() == 1 { first_title.as_deref() } else { None };
        let dest_dir = if row.season_folder {
            let sf = format_episode_name(
                &cfg.season_folder_format,
                &row.title,
                row.year,
                row.tmdb_id,
                sn0,
                ep0,
                ep_title,
                Some(&q),
            );
            root.join(&show_folder).join(sf)
        } else {
            root.join(&show_folder)
        };
        let file_stem = if eps.len() == 1 {
            format_episode_name(
                &cfg.episode_file_format,
                &row.title,
                row.year,
                row.tmdb_id,
                sn0,
                ep0,
                ep_title,
                Some(&q),
            )
        } else {
            // Preserve multi-episode range in filename (e.g. Show - S01E01E02 [Quality]).
            let ep_tags: String = eps.iter().map(|(_, e)| format!("E{e:02}")).collect();
            super::parser::sanitize_name(&format!("{} - S{sn0:02}{ep_tags} [{q}]", row.title))
        };
        let ext = video.extension().and_then(|e| e.to_str()).unwrap_or("mkv");
        let dest_file = dest_dir.join(format!("{file_stem}.{ext}"));
        if dest_file.exists() && dest_file != *video && !old_files.contains(&dest_file) {
            old_files.push(dest_file.clone());
        }

        planned.push(Planned {
            video: video.clone(),
            episodes: eps,
            quality: q,
            dest_dir,
            dest_file,
            file_stem,
            old_files,
            ep_rows,
        });
    }

    // Phase 2: Multi-episode existing file protection.
    // Never replace or recycle a file that holds multiple episodes unless the
    // eligible incoming files cover ALL of those episodes.
    let mut multi_ep_old: HashSet<PathBuf> = HashSet::new();
    loop {
        let covered_by_new: HashSet<(i64, i64)> = planned
            .iter()
            .flat_map(|p| p.episodes.iter().copied())
            .collect();

        let mut blocked_old: HashSet<PathBuf> = HashSet::new();
        multi_ep_old.clear();
        let all_old: HashSet<PathBuf> = planned
            .iter()
            .flat_map(|p| p.old_files.iter().cloned())
            .collect();
        for old_p in all_old {
            let held = episodes_covered_by_file(s, show_id, row.tmdb_id, &old_p).await?;
            if held.len() > 1 {
                if !held.iter().all(|ep| covered_by_new.contains(ep)) {
                    tracing::info!(
                        "import kept multi-episode file {}: new files do not cover all {} episodes",
                        old_p.display(),
                        held.len()
                    );
                    blocked_old.insert(old_p);
                } else {
                    multi_ep_old.insert(old_p);
                }
            }
        }
        if blocked_old.is_empty() {
            break;
        }
        let before = planned.len();
        planned.retain(|p| !p.old_files.iter().any(|o| blocked_old.contains(o)));
        skipped_existing += before - planned.len();
        if planned.is_empty() {
            break;
        }
    }

    if planned.is_empty() {
        if skipped_existing > 0 {
            bail!("all {skipped_existing} episodes were kept to protect existing or multi-episode files");
        }
        bail!("could not match any episode files in {}", source.display());
    }

    // Phase 3: Check total free disk space for the whole batch (counting the extra
    // copy made if a hard link / same-mount rename cannot be used, plus recycled files).
    let mut total_incoming: Vec<u64> = Vec::new();
    let mut all_can_avoid_copy = true;
    let mut unique_old_to_recycle: Vec<PathBuf> = Vec::new();
    for p in &planned {
        let sz = tokio::fs::metadata(&p.video).await.map(|m| m.len()).unwrap_or(0);
        total_incoming.push(sz);
        for (sp, _) in matching_subtitles(&p.video).await {
            total_incoming.push(tokio::fs::metadata(&sp).await.map(|m| m.len()).unwrap_or(0));
        }
        let can_avoid = if cfg.mode == "hardlink" {
            can_hardlink_to_dir(&p.video, &p.dest_dir).await
        } else {
            same_mount(&p.video, &p.dest_dir)
        };
        if !can_avoid {
            all_can_avoid_copy = false;
        }
        for old in &p.old_files {
            if !unique_old_to_recycle.contains(old) {
                unique_old_to_recycle.push(old.clone());
            }
        }
    }
    let mut recycle_total = 0u64;
    let mut recycle_same_disk = 0u64;
    if let Some(bin) = &s.config.recycle_dir {
        let bin_same_as_root = same_backing_disk(bin, &root).await;
        for old in &unique_old_to_recycle {
            let sz = tokio::fs::metadata(old).await.map(|m| m.len()).unwrap_or(0);
            if !same_mount(old, bin) {
                recycle_total = recycle_total.saturating_add(sz);
                if bin_same_as_root {
                    recycle_same_disk = recycle_same_disk.saturating_add(sz);
                }
            }
        }
        if recycle_total > 0 {
            check_free_space(bin, recycle_total, "the recycle bin's disk").await?;
        }
    }
    let need_lib = required_import_space(&total_incoming, all_can_avoid_copy, recycle_same_disk);
    check_free_space(&root, need_lib, "the library disk").await?;

    // Track which old files are shared or multi-episode so we only recycle them
    // AFTER every new file replacing them is safely in place.
    let mut old_ref_counts: HashMap<PathBuf, usize> = HashMap::new();
    for p in &planned {
        for old in &p.old_files {
            *old_ref_counts.entry(old.clone()).or_default() += 1;
        }
    }
    let mut deferred_old_pending: HashSet<PathBuf> = old_ref_counts
        .iter()
        .filter(|(p, cnt)| **cnt > 1 || multi_ep_old.contains(*p))
        .map(|(p, _)| p.clone())
        .collect();

    // Commit files whose destination collides with a deferred old file last so
    // any sibling replacements finish before an in-place replacement runs.
    planned.sort_by_key(|p| {
        deferred_old_pending
            .iter()
            .any(|old| same_path(old, &p.dest_file))
    });

    // Phase 4: Commit each planned file, then recycle any remaining deferred old
    // files once — never recycling or deleting any path that was just imported.
    let mut imported = Vec::new();
    let mut imported_dests: Vec<PathBuf> = Vec::new();
    for p in &planned {
        tokio::fs::create_dir_all(&p.dest_dir)
            .await
            .with_context(|| format!("create {}", p.dest_dir.display()))?;

        // Recycle non-deferred old files inline; defer shared/multi-episode old files until all replacements succeed.
        let inline_olds: Vec<PathBuf> = p
            .old_files
            .iter()
            .filter(|o| {
                !deferred_old_pending.contains(*o)
                    && !imported_dests.iter().any(|d| same_path(d, o))
            })
            .cloned()
            .collect();
        let inline_upgraded =
            replace_or_place_video(s, &p.video, &p.dest_file, &inline_olds, &cfg.mode).await?;
        // If `p.dest_file` replaced a deferred old file in place, it has already
        // been recycled/removed by `replace_or_place_video` — never touch the new file!
        imported_dests.push(p.dest_file.clone());
        deferred_old_pending.retain(|o| !same_path(o, &p.dest_file));
        bring_subtitles(s, &p.video, &p.dest_dir, &p.file_stem, &cfg.mode).await?;

        let upgraded = inline_upgraded || !p.old_files.is_empty();
        let size_bytes = tokio::fs::metadata(&p.dest_file)
            .await
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        let dest_str = p.dest_file.to_string_lossy().to_string();

        for &(sn, ep, ep_id) in &p.ep_rows {
            if let Some(id) = ep_id {
                sqlx::query(
                    "UPDATE arr_episodes SET has_file = 1, file_path = ?, current_quality = ?, current_score = ?, size_bytes = ? WHERE id = ?",
                )
                .bind(&dest_str)
                .bind(&p.quality)
                .bind(score)
                .bind(size_bytes)
                .bind(id)
                .execute(&s.db)
                .await?;
            } else {
                sqlx::query(
                    "INSERT OR IGNORE INTO arr_seasons (show_id, season_number, monitored) VALUES (?, ?, 1)",
                )
                .bind(show_id)
                .bind(sn)
                .execute(&s.db)
                .await?;
                sqlx::query(
                    "INSERT INTO arr_episodes (show_id, season_number, episode_number, monitored, has_file, file_path, current_quality, current_score, size_bytes) \
                     VALUES (?, ?, ?, 1, 1, ?, ?, ?, ?) \
                     ON CONFLICT(show_id, season_number, episode_number) DO UPDATE SET has_file = 1, file_path = excluded.file_path, current_quality = excluded.current_quality, current_score = excluded.current_score, size_bytes = excluded.size_bytes",
                )
                .bind(show_id)
                .bind(sn)
                .bind(ep)
                .bind(&dest_str)
                .bind(&p.quality)
                .bind(score)
                .bind(size_bytes)
                .execute(&s.db)
                .await?;
            }
            imported.push(ImportedFile {
                dest_path: dest_str.clone(),
                size_bytes,
                season: Some(sn),
                episode: Some(ep),
                upgraded,
            });
        }
    }

    // All new files covering any shared/multi-episode old files are now committed:
    // safely recycle any old files that were not replaced in place.
    for old_p in deferred_old_pending.drain() {
        if imported_dests.iter().any(|d| same_path(d, &old_p)) {
            continue;
        }
        recycle_or_delete_file(s, &old_p).await?;
    }

    if cfg.mode == "move" && source.is_dir() && skipped_existing == 0 {
        cleanup_empty_download_dir(s, source).await;
    }
    Ok(imported)
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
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

/// Safely stages `src` into `dest_file`'s folder (checking disk space first,
/// including the extra copy made when a hard link cannot be used), moves any
/// existing files (`old_files` and/or an existing `dest_file`) safely into
/// `recycle_dir`, and only then commits `dest_file`.
async fn replace_or_place_video(
    s: &AppState,
    src: &Path,
    dest_file: &Path,
    old_files: &[PathBuf],
    mode: &str,
) -> Result<bool> {
    if src == dest_file {
        return Ok(false);
    }
    let dest_dir = dest_file
        .parent()
        .ok_or_else(|| anyhow!("invalid destination path"))?;
    let src_size = tokio::fs::metadata(src).await.map(|m| m.len()).unwrap_or(0);

    // Collect every existing file that will be replaced (old_files and/or dest_file).
    let mut to_replace: Vec<PathBuf> = Vec::new();
    for old in old_files {
        if tokio::fs::try_exists(old).await.unwrap_or(false)
            && old != src
            && !to_replace.iter().any(|p| p == old)
        {
            to_replace.push(old.clone());
        }
    }
    if tokio::fs::try_exists(dest_file).await.unwrap_or(false)
        && dest_file != src
        && !to_replace.iter().any(|p| p == dest_file)
    {
        to_replace.push(dest_file.to_path_buf());
    }

    // Check recycle bin space up front if we're replacing any file and recycle_dir is set.
    let mut old_copy_same_disk = 0u64;
    if !to_replace.is_empty() {
        if let Some(bin) = &s.config.recycle_dir {
            let mut old_total = 0u64;
            for p in &to_replace {
                let sz = tokio::fs::metadata(p).await.map(|m| m.len()).unwrap_or(0);
                if !same_mount(p, bin) {
                    old_total = old_total.saturating_add(sz);
                }
            }
            if old_total > 0 {
                check_free_space(bin, old_total, "the recycle bin's disk").await?;
                if same_backing_disk(bin, dest_dir).await {
                    old_copy_same_disk = old_total;
                }
            }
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
            // Hard link failed: count the full extra copy (+ any recycle copy on the same disk).
            check_free_space(
                dest_dir,
                src_size.saturating_add(old_copy_same_disk),
                "the library disk",
            )
            .await?;
            if let Err(e) = crate::processing::copy_whole(src, &tmp).await {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(e.into());
            }
            false
        }
    } else if tokio::fs::rename(src, &tmp).await.is_ok() {
        true
    } else {
        check_free_space(
            dest_dir,
            src_size.saturating_add(old_copy_same_disk),
            "the library disk",
        )
        .await?;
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

/// Places a sidecar subtitle file at `dst`, NEVER overwriting an existing
/// subtitle: any existing file at `dst` is moved to `recycle_dir` first (and
/// if recycling fails, `dst` is left untouched).
async fn place_sidecar(s: &AppState, src: &Path, dst: &Path, mode: &str) -> Result<()> {
    if src == dst {
        return Ok(());
    }
    let dest_dir = dst
        .parent()
        .ok_or_else(|| anyhow!("invalid subtitle destination"))?;
    let src_size = tokio::fs::metadata(src).await.map(|m| m.len()).unwrap_or(0);
    let tmp = temp_dest(dst);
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

    // Never overwrite an existing subtitle: move the old one to the recycle bin first.
    if tokio::fs::try_exists(dst).await.unwrap_or(false) {
        if let Err(e) = recycle_or_delete_file(s, dst).await {
            if moved_by_rename {
                let _ = tokio::fs::rename(&tmp, src).await;
            } else {
                let _ = tokio::fs::remove_file(&tmp).await;
            }
            return Err(e);
        }
    }

    if let Err(e) = tokio::fs::rename(&tmp, dst).await {
        if moved_by_rename {
            let _ = tokio::fs::rename(&tmp, src).await;
        } else {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        return Err(e.into());
    }

    if mode == "move" && !moved_by_rename {
        let _ = tokio::fs::remove_file(src).await;
    }
    Ok(())
}

fn temp_dest(dst: &Path) -> PathBuf {
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    dst.with_file_name(format!(".{name}.lunarwave-import"))
}

/// Brings along sidecar subtitle files sitting next to the imported video,
/// moving any existing subtitle at the destination to the recycle bin first.
async fn bring_subtitles(
    s: &AppState,
    video: &Path,
    dest_dir: &Path,
    dest_stem: &str,
    mode: &str,
) -> Result<()> {
    for (p, suffix) in matching_subtitles(video).await {
        let dst = dest_dir.join(format!("{dest_stem}{suffix}"));
        place_sidecar(s, &p, &dst, mode).await?;
    }
    Ok(())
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
    async fn existing_subtitle_is_moved_to_recycle_bin_never_overwritten() {
        let (mut s, dir) = crate::library_tests::state().await;
        let movies_root = dir.path().join("movies");
        let dest_dir = movies_root.join("Dune (2021) [tmdbid-438631]");
        let dl = dir.path().join("dl/Dune.2021.2160p.BluRay-GRP");
        std::fs::create_dir_all(&dest_dir).unwrap();
        std::fs::create_dir_all(&dl).unwrap();

        let existing_sub = dest_dir.join("Dune (2021) [Bluray-2160p].sv.srt");
        std::fs::write(&existing_sub, b"old-hand-synced-swedish-sub").unwrap();
        let new_video = dl.join("Dune.2021.2160p.mkv");
        let new_sub = dl.join("Dune.2021.2160p.sv.srt");
        std::fs::write(&new_video, b"movie-4k-bytes").unwrap();
        std::fs::write(&new_sub, b"new-downloaded-swedish-sub").unwrap();

        // 1. If recycle_dir is broken, existing subtitle MUST NOT be overwritten!
        let bad_bin = dir.path().join("bad-recycle-file");
        std::fs::write(&bad_bin, b"blocker").unwrap();
        s.config = Arc::new(crate::Config { recycle_dir: Some(bad_bin), ..(*s.config).clone() });
        let err = place_sidecar(&s, &new_sub, &existing_sub, "move").await;
        assert!(err.is_err(), "must refuse to overwrite existing subtitle when recycle fails");
        assert_eq!(std::fs::read(&existing_sub).unwrap(), b"old-hand-synced-swedish-sub");
        assert!(new_sub.exists(), "new subtitle must remain intact on rollback");

        // 2. End-to-end movie import with a valid recycle_dir: old subtitle moves into
        //    recycle_dir first, then the new subtitle takes its place without overwriting.
        let good_bin = dir.path().join("recycle-subs");
        s.config = Arc::new(crate::Config { recycle_dir: Some(good_bin.clone()), ..(*s.config).clone() });
        let (movie_id,): (i64,) = sqlx::query_as(
            "INSERT INTO arr_movies (tmdb_id, title, year, root_folder, added_at, updated_at) VALUES (438631, 'Dune', 2021, ?, '2026', '2026') RETURNING id",
        )
        .bind(movies_root.to_string_lossy().to_string())
        .fetch_one(&s.db)
        .await
        .unwrap();

        import_movie(&s, &dl, movie_id, "Dune.2021.2160p.BluRay-GRP", "Bluray-2160p", 50, &test_cfg("hardlink"))
            .await
            .unwrap();
        assert_eq!(std::fs::read(&existing_sub).unwrap(), b"new-downloaded-swedish-sub");
        assert!(new_sub.exists(), "hardlink mode should leave source subtitle intact");
        let recycled: Vec<_> = std::fs::read_dir(&good_bin).unwrap().filter_map(Result::ok).collect();
        assert_eq!(recycled.len(), 1);
        assert_eq!(std::fs::read(recycled[0].path()).unwrap(), b"old-hand-synced-swedish-sub");
    }

    #[tokio::test]
    async fn multi_episode_file_is_kept_unless_new_files_cover_all_episodes() {
        let (mut s, dir) = crate::library_tests::state().await;
        let shows_root = dir.path().join("tv");
        let season_dir = shows_root.join("Andor (2022) [tmdbid-83867]/Season 01");
        let bin = dir.path().join("recycle-multi");
        std::fs::create_dir_all(&season_dir).unwrap();
        s.config = Arc::new(crate::Config { recycle_dir: Some(bin.clone()), ..(*s.config).clone() });

        let multi_old = season_dir.join("Andor - S01E01E02 [WEBDL-1080p].mkv");
        std::fs::write(&multi_old, b"combined-ep1-and-ep2").unwrap();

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
        let old_str = multi_old.to_string_lossy().to_string();
        sqlx::query(
            "INSERT INTO arr_episodes (show_id, season_number, episode_number, title, has_file, file_path, current_quality) \
             VALUES (?, 1, 1, 'Kassa', 1, ?, 'WEBDL-1080p'), (?, 1, 2, 'That Would Be Me', 1, ?, 'WEBDL-1080p'), (?, 1, 3, 'Reckoning', 0, NULL, NULL)",
        )
        .bind(show_id)
        .bind(&old_str)
        .bind(show_id)
        .bind(&old_str)
        .bind(show_id)
        .execute(&s.db)
        .await
        .unwrap();

        // 1. Partial download (only E01 in 2160p): MUST NOT replace or recycle the E01+E02 file!
        let partial_dl = dir.path().join("dl/Andor.S01E01.2160p.BluRay");
        std::fs::create_dir_all(&partial_dl).unwrap();
        std::fs::write(partial_dl.join("Andor.S01E01.2160p.BluRay.mkv"), b"ep1-4k").unwrap();
        let res = import_show(
            &s,
            &partial_dl,
            show_id,
            Some(1),
            &[1],
            "Andor.S01E01.2160p.BluRay",
            "Bluray-2160p",
            50,
            &test_cfg("move"),
        )
        .await;
        assert!(res.is_err(), "partial replacement of multi-episode file must be rejected");
        assert!(multi_old.exists(), "multi-episode file must stay untouched");
        assert_eq!(std::fs::read(&multi_old).unwrap(), b"combined-ep1-and-ep2");
        assert!(!bin.exists(), "recycle bin must not receive the multi-episode file");

        // 2. Partial pack (E01 + E03, still missing E02): imports E03 only and keeps E01+E02 intact.
        let partial_pack = dir.path().join("dl/Andor.S01.partial.2160p.BluRay");
        std::fs::create_dir_all(&partial_pack).unwrap();
        std::fs::write(partial_pack.join("Andor.S01E01.2160p.BluRay.mkv"), b"ep1-4k").unwrap();
        std::fs::write(partial_pack.join("Andor.S01E03.2160p.BluRay.mkv"), b"ep3-4k").unwrap();
        let imported_partial = import_show(
            &s,
            &partial_pack,
            show_id,
            Some(1),
            &[],
            "Andor.S01.2160p.BluRay",
            "Bluray-2160p",
            50,
            &test_cfg("hardlink"),
        )
        .await
        .unwrap();
        assert_eq!(imported_partial.len(), 1);
        assert_eq!(imported_partial[0].episode, Some(3));
        assert!(multi_old.exists(), "multi-episode file must stay untouched when E02 is missing");
        assert!(!bin.exists(), "recycle bin must stay empty");

        // 3. Complete download (covers BOTH E01 and E02 in 2160p): replaces both and recycles old file once.
        let full_dl = dir.path().join("dl/Andor.S01.2160p.BluRay");
        std::fs::create_dir_all(&full_dl).unwrap();
        std::fs::write(full_dl.join("Andor.S01E01.2160p.BluRay.mkv"), b"ep1-4k").unwrap();
        std::fs::write(full_dl.join("Andor.S01E02.2160p.BluRay.mkv"), b"ep2-4k").unwrap();
        let imported = import_show(
            &s,
            &full_dl,
            show_id,
            Some(1),
            &[],
            "Andor.S01.2160p.BluRay",
            "Bluray-2160p",
            50,
            &test_cfg("move"),
        )
        .await
        .unwrap();
        assert_eq!(imported.len(), 2);
        assert!(!multi_old.exists(), "old multi-episode file should now be moved to recycle bin");
        assert!(season_dir.join("Andor - S01E01 - Kassa [Bluray-2160p].mkv").exists());
        assert!(season_dir.join("Andor - S01E02 - That Would Be Me [Bluray-2160p].mkv").exists());
        let recycled: Vec<_> = std::fs::read_dir(&bin).unwrap().filter_map(Result::ok).collect();
        assert_eq!(recycled.len(), 1);
        assert_eq!(std::fs::read(recycled[0].path()).unwrap(), b"combined-ep1-and-ep2");
    }

    #[tokio::test]
    async fn multi_episode_file_replaced_by_same_name_keeps_new_file() {
        let (mut s, dir) = crate::library_tests::state().await;
        let shows_root = dir.path().join("tv");
        let season_dir = shows_root.join("Andor (2022) [tmdbid-83867]/Season 01");
        let bin = dir.path().join("recycle-same-name");
        std::fs::create_dir_all(&season_dir).unwrap();
        s.config = Arc::new(crate::Config { recycle_dir: Some(bin.clone()), ..(*s.config).clone() });

        let same_path_file = season_dir.join("Andor - S01E01E02 [Bluray-2160p].mkv");
        std::fs::write(&same_path_file, b"old-two-ep-v1").unwrap();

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
        let file_str = same_path_file.to_string_lossy().to_string();
        sqlx::query(
            "INSERT INTO arr_episodes (show_id, season_number, episode_number, title, has_file, file_path, current_quality, current_score) \
             VALUES (?, 1, 1, 'Kassa', 1, ?, 'Bluray-2160p', 10), (?, 1, 2, 'That Would Be Me', 1, ?, 'Bluray-2160p', 10)",
        )
        .bind(show_id)
        .bind(&file_str)
        .bind(show_id)
        .bind(&file_str)
        .execute(&s.db)
        .await
        .unwrap();

        // 1. With a recycle bin: replacing the 2-episode file with a new one having the exact same name
        //    must recycle only the old file and keep the newly imported file in place.
        let dl1 = dir.path().join("dl/Andor.S01E01E02.2160p.BluRay.PROPER");
        std::fs::create_dir_all(&dl1).unwrap();
        std::fs::write(dl1.join("Andor.S01E01E02.2160p.BluRay.PROPER.mkv"), b"new-two-ep-v2").unwrap();
        let imp1 = import_show(
            &s,
            &dl1,
            show_id,
            Some(1),
            &[1, 2],
            "Andor.S01E01E02.2160p.BluRay.PROPER",
            "Bluray-2160p",
            50,
            &test_cfg("move"),
        )
        .await
        .unwrap();
        assert_eq!(imp1.len(), 2);
        assert!(same_path_file.exists(), "newly imported two-episode file must still exist (with recycle bin)");
        assert_eq!(std::fs::read(&same_path_file).unwrap(), b"new-two-ep-v2");
        let recycled: Vec<_> = std::fs::read_dir(&bin).unwrap().filter_map(Result::ok).collect();
        assert_eq!(recycled.len(), 1, "only the old file should have been moved to the recycle bin");
        assert_eq!(std::fs::read(recycled[0].path()).unwrap(), b"old-two-ep-v1");

        // 2. Without a recycle bin: replacing the same 2-episode file again with the exact same name
        //    must NOT delete the newly imported file afterwards.
        s.config = Arc::new(crate::Config { recycle_dir: None, ..(*s.config).clone() });
        let dl2 = dir.path().join("dl/Andor.S01E01E02.2160p.BluRay.REPACK");
        std::fs::create_dir_all(&dl2).unwrap();
        std::fs::write(dl2.join("Andor.S01E01E02.2160p.BluRay.REPACK.mkv"), b"new-two-ep-v3").unwrap();
        let imp2 = import_show(
            &s,
            &dl2,
            show_id,
            Some(1),
            &[1, 2],
            "Andor.S01E01E02.2160p.BluRay.REPACK",
            "Bluray-2160p",
            100,
            &test_cfg("move"),
        )
        .await
        .unwrap();
        assert_eq!(imp2.len(), 2);
        assert!(same_path_file.exists(), "newly imported two-episode file must still exist (without recycle bin)");
        assert_eq!(std::fs::read(&same_path_file).unwrap(), b"new-two-ep-v3");
    }

    #[tokio::test]
    async fn free_space_check_counts_extra_copy_when_hardlink_unavailable() {
        let ten_gb = 10_000_000_000u64;
        // Hardlink usable on same mount: only the single 10 GB download is needed.
        assert_eq!(required_grab_space(ten_gb, "hardlink", true, true), ten_gb);
        assert!(ensure_space(15_000_000_000, required_grab_space(ten_gb, "hardlink", true, true), "disk").is_ok());

        // Hardlink NOT usable on same backing disk (e.g. separate Unraid bind mounts on one array):
        // must count BOTH the 10 GB download AND the 10 GB extra copy = 20 GB (+ 1 GB headroom).
        let needed = required_grab_space(ten_gb, "hardlink", false, true);
        assert_eq!(needed, 20_000_000_000);
        assert!(ensure_space(15_000_000_000, needed, "disk").is_err(), "15 GB free is not enough for download + extra copy");
        assert!(ensure_space(22_000_000_000, needed, "disk").is_ok(), "22 GB free is enough for 20 GB + 1 GB headroom");

        // Import-time batch check: counts full extra copy when hardlink/rename can't be used, plus recycled files.
        let batch_no_hl = required_import_space(&[ten_gb, ten_gb], false, 5_000_000_000);
        assert_eq!(batch_no_hl, 25_000_000_000);
        assert!(ensure_space(10_000_000_000, batch_no_hl, "disk").is_err());
        assert!(ensure_space(27_000_000_000, batch_no_hl, "disk").is_ok());
        let batch_with_hl = required_import_space(&[ten_gb, ten_gb], true, 5_000_000_000);
        assert_eq!(batch_with_hl, 5_000_000_000);

        // Two Docker bind mounts sharing the same major:minor (st_dev) still have distinct mount IDs.
        let mountinfo = "\
100 1 0:42 / / rw,relatime - overlay overlay rw
101 100 0:55 /downloads /downloads rw,relatime - fuse.shfs shfs rw
102 100 0:55 /movies /movies rw,relatime - fuse.shfs shfs rw
";
        let dl_mnt = mount_id_from_mountinfo(mountinfo, Path::new("/downloads/Dune/Dune.mkv"));
        let mv_mnt = mount_id_from_mountinfo(mountinfo, Path::new("/movies/Dune (2021)"));
        assert_eq!(dl_mnt, Some(101));
        assert_eq!(mv_mnt, Some(102));
        assert_ne!(dl_mnt, mv_mnt, "separate bind mounts on the same array must not look like the same mount");

        // Live grab-space check on Unix (where `df` is available): rejects oversized grab.
        let (_s, dir) = crate::library_tests::state().await;
        if crate::api_admin::disk(dir.path()).await.is_some() {
            let err = check_grab_space(dir.path(), None, 1_000_000_000_000_000, "hardlink").await;
            assert!(err.is_err(), "check_grab_space must reject a download exceeding disk free space");
        }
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
