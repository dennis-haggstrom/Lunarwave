//! Completed download importer: moves or hardlinks finished films and
//! TV episodes (including multi-episode season packs) into Lunarwave's
//! movie and show libraries, bringing matching subtitles and safely
//! replacing older files on upgrades.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use walkdir::WalkDir;

use super::parser::{format_episode_name, format_movie_name, parse_release};
use crate::{AppState, names, now};

const SUB_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup"];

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
    let row: Option<(i64, Option<String>, String, Option<i64>, String, Option<String>)> =
        sqlx::query_as(
            "SELECT tmdb_id, imdb_id, title, year, root_folder, file_path FROM arr_movies WHERE id = ?",
        )
        .bind(movie_id)
        .fetch_optional(&s.db)
        .await?;
    let (tmdb_id, imdb_id, title, year, root_folder, old_path) =
        row.ok_or_else(|| anyhow!("monitored movie not found"))?;
    let root = pick_root(&root_folder, &s.config.movie_dirs)?;
    let src = source.to_path_buf();
    let videos = tokio::task::spawn_blocking(move || find_videos(&src)).await?;
    let video = videos
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no video file found in {}", source.display()))?;
    let ext = video
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mkv");

    let parsed = parse_release(release_title);
    let q = if !quality.is_empty() { quality } else { &parsed.quality };

    let folder_name = format_movie_name(
        &cfg.movie_folder_format,
        &title,
        year,
        tmdb_id,
        imdb_id.as_deref(),
        Some(q),
    );
    let file_stem = format_movie_name(
        &cfg.movie_file_format,
        &title,
        year,
        tmdb_id,
        imdb_id.as_deref(),
        Some(q),
    );
    let dest_dir = root.join(&folder_name);
    let dest_file = dest_dir.join(format!("{file_stem}.{ext}"));

    tokio::fs::create_dir_all(&dest_dir)
        .await
        .with_context(|| format!("create {}", dest_dir.display()))?;
    place_file(&video, &dest_file, &cfg.mode).await?;
    bring_subtitles(&video, &dest_dir, &file_stem, &cfg.mode).await;

    let upgraded = remove_old_file(s, old_path.as_deref(), &dest_file).await;
    if cfg.mode == "move" && source.is_dir() {
        cleanup_empty_download_dir(source).await;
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
    let row: Option<(i64, String, Option<i64>, bool, String)> = sqlx::query_as(
        "SELECT tmdb_id, title, year, season_folder, root_folder FROM arr_shows WHERE id = ?",
    )
    .bind(show_id)
    .fetch_optional(&s.db)
    .await?;
    let (tmdb_id, show_title, year, use_season_folder, root_folder) =
        row.ok_or_else(|| anyhow!("monitored show not found"))?;
    let root = pick_root(&root_folder, &s.config.show_dirs)?;
    let src = source.to_path_buf();
    let videos = tokio::task::spawn_blocking(move || find_videos(&src)).await?;
    if videos.is_empty() {
        bail!("no video files found in {}", source.display());
    }

    let show_folder = format_episode_name(
        &cfg.show_folder_format,
        &show_title,
        year,
        tmdb_id,
        0,
        0,
        None,
        None,
    );
    let parsed_rel = parse_release(release_title);
    let q = if !quality.is_empty() { quality } else { &parsed_rel.quality };

    let mut imported = Vec::new();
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

        let ep_row: Option<(i64, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, title, file_path FROM arr_episodes WHERE show_id = ? AND season_number = ? AND episode_number = ?",
        )
        .bind(show_id)
        .bind(season)
        .bind(episode)
        .fetch_optional(&s.db)
        .await?;
        let ep_title = ep_row.as_ref().and_then(|r| r.1.as_deref());
        let old_path = ep_row.as_ref().and_then(|r| r.2.clone());

        let dest_dir = if use_season_folder {
            let sf = format_episode_name(
                &cfg.season_folder_format,
                &show_title,
                year,
                tmdb_id,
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
            &show_title,
            year,
            tmdb_id,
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
        place_file(video, &dest_file, &cfg.mode).await?;
        bring_subtitles(video, &dest_dir, &file_stem, &cfg.mode).await;

        let upgraded = remove_old_file(s, old_path.as_deref(), &dest_file).await;
        let size_bytes = tokio::fs::metadata(&dest_file).await.map(|m| m.len() as i64).unwrap_or(0);
        let dest_str = dest_file.to_string_lossy().to_string();

        if let Some((ep_id, _, _)) = ep_row {
            sqlx::query(
                "UPDATE arr_episodes SET has_file = 1, file_path = ?, current_quality = ?, current_score = ?, size_bytes = ? WHERE id = ?",
            )
            .bind(&dest_str)
            .bind(q)
            .bind(score)
            .bind(size_bytes)
            .bind(ep_id)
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
        bail!("could not match any episode files in {}", source.display());
    }
    if cfg.mode == "move" && source.is_dir() {
        cleanup_empty_download_dir(source).await;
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

/// Places `src` at `dst` by moving, hardlinking, or atomic copy-then-rename.
async fn place_file(src: &Path, dst: &Path, mode: &str) -> Result<()> {
    if src == dst {
        return Ok(());
    }
    if mode == "hardlink" {
        if tokio::fs::hard_link(src, dst).await.is_ok() {
            return Ok(());
        }
        // Cross-filesystem fallback: copy atomically so seeding stays intact.
        let tmp = temp_dest(dst);
        let res = crate::processing::copy_whole(src, &tmp).await;
        if let Err(e) = res {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e.into());
        }
        tokio::fs::rename(&tmp, dst).await?;
        return Ok(());
    }
    // Move mode: fast rename first, fallback to copy+delete across filesystems.
    if tokio::fs::rename(src, dst).await.is_ok() {
        return Ok(());
    }
    let tmp = temp_dest(dst);
    let res = crate::processing::copy_whole(src, &tmp).await;
    if let Err(e) = res {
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
        let _ = place_file(&p, &dst, mode).await;
    }
}

/// Removes or recycles an older file that was replaced by an upgrade.
async fn remove_old_file(s: &AppState, old_path: Option<&str>, new_path: &Path) -> bool {
    let Some(old) = old_path.filter(|p| !p.is_empty()) else {
        return false;
    };
    let old_p = Path::new(old);
    if old_p == new_path || !tokio::fs::try_exists(old_p).await.unwrap_or(false) {
        return false;
    }
    if let Some(bin) = &s.config.recycle_dir {
        if tokio::fs::create_dir_all(bin).await.is_ok() {
            let stamp = now().replace([':', '-'], "");
            let name = old_p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "old".into());
            let dst = bin.join(format!("{}.{}", &stamp[..15.min(stamp.len())], name));
            if tokio::fs::rename(old_p, &dst).await.is_ok() {
                return true;
            }
        }
    }
    let _ = tokio::fs::remove_file(old_p).await;
    true
}

/// Removes a download folder if no video files remain inside it.
async fn cleanup_empty_download_dir(dir: &Path) {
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
