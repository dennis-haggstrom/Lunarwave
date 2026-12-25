//! Removing a film or a show for good (web UI, Keepers only): Radarr or
//! Sonarr deletes the files and keeps an exclusion, so nothing downloads
//! it again; a new request lifts the exclusion (see arr.rs add_movie/
//! add_show). Files Radarr/Sonarr don't know go to the recycle bin.

use std::path::{Path, PathBuf};

use axum::extract::{Path as AxPath, State};
use axum::routing::delete;
use axum::{Json, Router};
use serde::Serialize;

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/movies/{id}", delete(remove_movie))
        .route("/api/admin/shows/{id}", delete(remove_show))
}

#[derive(Serialize)]
pub struct Removed {
    /// "radarr" / "sonarr" when they deleted the files, else "recycle bin"
    /// or "deleted".
    files: String,
}

async fn remove_movie(
    State(s): State<AppState>,
    _: AdminUser,
    AxPath(id): AxPath<i64>,
) -> Result<Json<Removed>, ApiError> {
    Ok(Json(finish(async move { drop_movie(&s, id).await }).await?))
}

/// Runs a removal to its end, one at a time, also when the browser stops
/// waiting: copying a big film to a recycle bin on another disk takes minutes.
pub async fn finish<F>(work: F) -> Result<Removed, ApiError>
where
    F: Future<Output = Result<Removed, ApiError>> + Send + 'static,
{
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    tokio::spawn(async move {
        let _one = ONE.lock().await;
        work.await
    })
    .await
    .map_err(|e| anyhow::anyhow!("removal: {e}"))?
}

/// Removes a film for good (also from the clean-up page).
pub async fn drop_movie(s: &AppState, id: i64) -> Result<Removed, ApiError> {
    let row: Option<(String, Option<i64>, String)> =
        sqlx::query_as("SELECT path, tmdb_id, title FROM movies WHERE id = ?")
            .bind(id)
            .fetch_optional(&s.db)
            .await?;
    let (path, tmdb_id, title) = row.ok_or(ApiError::NotFound)?;
    let mut files = String::new();
    if let (Some(radarr), Some(t)) = (&s.radarr, tmdb_id) {
        if radarr.remove_movie(t).await.map_err(|e| anyhow::anyhow!("Radarr: {e:#}"))? {
            files = "radarr".into();
        }
    }
    if files.is_empty() {
        files = away(s, &film_files(Path::new(&path)).await).await?;
    }
    sqlx::query("DELETE FROM movies WHERE id = ?").bind(id).execute(&s.db).await?;
    // Its number may be given to the next film that comes in.
    let data = &s.config.data_dir;
    let _ = tokio::fs::remove_file(data.join("previews").join(crate::preview::name(id))).await;
    let _ = tokio::fs::remove_dir_all(data.join("thumbs").join(format!("movie-{id}"))).await;
    if let Some(t) = tmdb_id {
        let _ = sqlx::query("DELETE FROM requests WHERE kind = 'movie' AND tmdb_id = ?")
            .bind(t)
            .execute(&s.db)
            .await;
    }
    crate::activity::log(&s.db, "library", format!("Removed the film {title} (files: {files}).")).await;
    Ok(Removed { files })
}

async fn remove_show(
    State(s): State<AppState>,
    _: AdminUser,
    AxPath(id): AxPath<i64>,
) -> Result<Json<Removed>, ApiError> {
    Ok(Json(finish(async move { drop_show(&s, id).await }).await?))
}

async fn drop_show(s: &AppState, id: i64) -> Result<Removed, ApiError> {
    let row: Option<(String, Option<i64>, String)> =
        sqlx::query_as("SELECT path, tmdb_id, title FROM shows WHERE id = ?")
            .bind(id)
            .fetch_optional(&s.db)
            .await?;
    let (path, tmdb_id, title) = row.ok_or(ApiError::NotFound)?;
    let mut files = String::new();
    if let (Some(sonarr), Some(tmdb), Some(t)) = (&s.sonarr, &s.tmdb, tmdb_id) {
        if let Some(tvdb) = tmdb.tvdb_id(t).await.ok().flatten() {
            if sonarr.remove_show(tvdb).await.map_err(|e| anyhow::anyhow!("Sonarr: {e:#}"))? {
                files = "sonarr".into();
            }
        }
    }
    if files.is_empty() {
        files = away(s, &[PathBuf::from(&path)]).await?;
    }
    let episodes: Vec<(i64,)> = sqlx::query_as("SELECT id FROM episodes WHERE show_id = ?").bind(id).fetch_all(&s.db).await?;
    sqlx::query("DELETE FROM shows WHERE id = ?").bind(id).execute(&s.db).await?;
    let data = &s.config.data_dir;
    for (e,) in episodes {
        let _ = tokio::fs::remove_file(data.join("said").join(format!("{e}.bin"))).await;
        let _ = tokio::fs::remove_dir_all(data.join("thumbs").join(format!("episode-{e}"))).await;
    }
    if let Some(t) = tmdb_id {
        let _ = sqlx::query("DELETE FROM requests WHERE kind = 'show' AND tmdb_id = ?")
            .bind(t)
            .execute(&s.db)
            .await;
    }
    crate::activity::log(&s.db, "library", format!("Removed the show {title} (files: {files}).")).await;
    Ok(Removed { files })
}

/// The film and the files beside it with the same name (subtitles,
/// artwork); its whole folder when the film has a folder of its own.
async fn film_files(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else { return vec![path.to_path_buf()] };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut same = Vec::new();
    let mut videos = 0;
    if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if matches!(
                p.extension().and_then(|x| x.to_str()).map(|x| x.to_ascii_lowercase()).as_deref(),
                Some("mkv" | "mp4" | "m4v" | "avi" | "mov" | "ts" | "webm")
            ) {
                videos += 1;
            }
            // "Film.mkv", "Film.en.srt", "Film-poster.jpg"; not "Film 2.mkv".
            if name.starts_with(&format!("{stem}.")) || name.starts_with(&format!("{stem}-")) {
                same.push(p);
            }
        }
    }
    // Its own folder ("Film (2019)/film.mkv"): the folder goes. Never a
    // library's top folder, which holds many films.
    if videos == 1 && dir.parent().is_some_and(|p| p.parent().is_some()) {
        let top = dir.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !matches!(top.as_str(), "movies" | "films" | "media") {
            return vec![dir.to_path_buf()];
        }
    }
    if same.is_empty() { vec![path.to_path_buf()] } else { same }
}

/// Bytes in a file, or in everything under a folder.
async fn folder_size(p: &Path) -> u64 {
    let p = p.to_path_buf();
    tokio::task::spawn_blocking(move || {
        walkdir::WalkDir::new(p).into_iter().filter_map(Result::ok).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
    })
    .await
    .unwrap_or(0)
}

/// Copies a whole folder to a new place. When anything fails (a full disk),
/// the half copy goes away and the error is returned.
async fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    // Fails when it is already there, so an older copy is never touched.
    tokio::fs::create_dir(to).await?;
    let done = async {
        let mut left = vec![(from.to_path_buf(), to.to_path_buf())];
        while let Some((src, dst)) = left.pop() {
            let mut rd = tokio::fs::read_dir(&src).await?;
            while let Some(e) = rd.next_entry().await? {
                let (p, d) = (e.path(), dst.join(e.file_name()));
                let kind = e.file_type().await?;
                if kind.is_dir() {
                    tokio::fs::create_dir(&d).await?;
                    left.push((p, d));
                } else if kind.is_symlink() {
                    tokio::fs::symlink(tokio::fs::read_link(&p).await?, &d).await?;
                } else {
                    crate::processing::copy_whole(&p, &d).await?;
                }
            }
        }
        Ok(())
    }
    .await;
    if done.is_err() {
        let _ = tokio::fs::remove_dir_all(to).await;
    }
    done
}

/// To the recycle bin when one is set, else deleted.
async fn away(s: &AppState, paths: &[PathBuf]) -> Result<String, ApiError> {
    let bin = s.config.recycle_dir.clone();
    for p in paths {
        if !tokio::fs::try_exists(p).await.unwrap_or(false) {
            continue;
        }
        // Never a library folder itself (or one holding it), nor Lunarwave's own data.
        let c = &s.config;
        if c.movie_dirs.iter().chain(&c.show_dirs).chain(std::iter::once(&c.data_dir)).any(|r| r.starts_with(p)) {
            return Err(anyhow::anyhow!("refused to remove {}: it holds a whole library", p.display()).into());
        }
        match &bin {
            Some(bin) => {
                tokio::fs::create_dir_all(bin).await.map_err(|e| anyhow::anyhow!("recycle bin: {e}"))?;
                let t = crate::now().replace([':', '-'], "");
                let dest = bin.join(format!(
                    "{}.{}",
                    &t[..15.min(t.len())],
                    p.file_name().unwrap_or_default().to_string_lossy()
                ));
                if tokio::fs::rename(p, &dest).await.is_err() {
                    // Another disk: copy it over, and only then delete it here.
                    // Whatever goes wrong before that, the original stays.
                    let (from, size) = (p.clone(), folder_size(p).await);
                    let stays = |why: String| ApiError::BadRequest(format!("{} was left where it is: {why}", from.display()));
                    if let Some((_, free)) = crate::api_admin::disk(bin).await {
                        if free < size + 1_000_000_000 {
                            return Err(stays("the recycle bin's disk is too full for it".into()));
                        }
                    }
                    let copied = if p.is_dir() { copy_folder(p, &dest).await } else { crate::processing::copy_whole(p, &dest).await };
                    copied.map_err(|e| stays(format!("it could not be copied to the recycle bin ({e})")))?;
                    let gone = if p.is_dir() { tokio::fs::remove_dir_all(p).await } else { tokio::fs::remove_file(p).await };
                    gone.map_err(|e| ApiError::BadRequest(format!("{} is in the recycle bin, but could not be deleted from the library: {e}", p.display())))?;
                }
            }
            None => {
                let r = if p.is_dir() { tokio::fs::remove_dir_all(p).await } else { tokio::fs::remove_file(p).await };
                r.map_err(|e| anyhow::anyhow!("could not delete {}: {e}", p.display()))?;
            }
        }
    }
    Ok(if bin.is_some() { "recycle bin".into() } else { "deleted".into() })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_folder_is_copied_whole() {
        let t = tempfile::tempdir().unwrap();
        let film = t.path().join("Film (2019)");
        std::fs::create_dir_all(film.join("Subs")).unwrap();
        std::fs::write(film.join("film.mkv"), "video").unwrap();
        std::fs::write(film.join("Subs/en.srt"), "text").unwrap();
        let to = t.path().join("bin");
        copy_folder(&film, &to).await.unwrap();
        assert_eq!(std::fs::read(to.join("film.mkv")).unwrap(), b"video");
        assert_eq!(std::fs::read(to.join("Subs/en.srt")).unwrap(), b"text");
        // Never over one that is already there.
        assert!(copy_folder(&film, &to).await.is_err());
        assert!(to.join("film.mkv").exists());
    }
}
