//! Removing a film or a show for good (web UI, Admins only). Radarr or
//! Sonarr keeps an exclusion, so nothing downloads it again; a new request
//! lifts the exclusion (see arr.rs add_movie/add_show).
//!
//! Of a film nothing stays: its files in the library, what is left of its
//! downloads, and its copies in the recycle bin are deleted here. Radarr
//! would only move them to its own recycle bin, over minutes, while a scan
//! puts the film back in the library. A show's files are deleted by Sonarr;
//! those Sonarr doesn't know go to the recycle bin.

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
    /// "sonarr" when it deleted the files, else "recycle bin" or "deleted".
    files: String,
    /// What could not be deleted.
    left: Vec<String>,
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
    let row: Option<(String, Option<i64>, String, Option<i32>)> =
        sqlx::query_as("SELECT path, tmdb_id, title, year FROM movies WHERE id = ?")
            .bind(id)
            .fetch_optional(&s.db)
            .await?;
    let (path, tmdb_id, title, year) = row.ok_or(ApiError::NotFound)?;
    let files = film_files(Path::new(&path)).await;
    not_a_library(s, &files)?;
    // Another copy of the film that stays: then only what is surely this one's.
    let others: Vec<(Option<i64>, String, Option<i32>)> =
        sqlx::query_as("SELECT tmdb_id, title, year FROM movies WHERE id != ? AND missing = 0").bind(id).fetch_all(&s.db).await?;
    let stays = others.iter().any(|(t, name, y)| (t.is_some() && *t == tmdb_id) || (*y == year && plain(name) == plain(&title)));
    let mut film = Film::new(&path, &files, tmdb_id, &title, year, stays);

    if let Some(t) = tmdb_id.filter(|_| !stays) {
        let _ = crate::media_arr::remove_movie_by_tmdb(s, t, true).await;
    }
    // Radarr first: nothing of the film may be on its way any more.
    let folder = film.folder.clone();
    let mut in_radarr = None;
    if let (Some(radarr), Some(t)) = (&s.radarr, tmdb_id) {
        let radarrs = |e: anyhow::Error| anyhow::anyhow!("Radarr: {e:#}");
        let movie = radarr.movie(t).await.map_err(radarrs)?.filter(|m| {
            let at = m["path"].as_str().and_then(|p| p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next());
            !stays || at.map(str::to_lowercase) == folder
        });
        if let Some(m) = movie {
            radarr.stop_movie(&m).await.map_err(radarrs)?;
            let known = m["id"].as_i64().unwrap_or_default();
            match radarr.all_fetched_for(known).await {
                Ok((names, paths)) => film.fetched(names, &paths),
                Err(e) => tracing::warn!("what Radarr fetched for {title}: {e:#}"),
            }
            film.imdb.extend(m["imdbId"].as_str().filter(|i| !i.is_empty() && !stays).map(str::to_lowercase));
            in_radarr = Some((radarr, known));
        }
    }
    let downloads = downloads(s).await?;
    let mut rest = Vec::new();
    for (dir, _) in &downloads {
        rest.extend(belongs(dir.clone(), film.clone(), 1).await);
    }
    if let Some(bin) = &s.config.recycle_dir {
        // Older clean-ups kept folders of their own in there.
        rest.extend(belongs(bin.clone(), film.clone(), 3).await);
    }
    // A download with other films in it stays as it is, and is told about.
    let (rest, packs): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(_, pack)| !pack);
    let packs: Vec<PathBuf> = packs.into_iter().map(|p| p.0).collect();
    forget_jobs(s, &film, &files, &downloads, &packs).await?;

    // No scan meanwhile: it would find half a film.
    let scan = s.scan_lock.lock().await;
    let mut left = Vec::new();
    for f in &files {
        left.extend(erase(f).await);
    }
    if let Some((radarr, known)) = in_radarr {
        // It has other rights than Lunarwave, so it may manage what is left.
        radarr.remove_movie(known).await.map_err(|e| anyhow::anyhow!("Radarr: {e:#}"))?;
        for _ in 0..30 {
            if left.iter().all(|p| !p.exists()) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    }
    left.retain(|p| p.exists());
    if left.iter().any(|p| crate::names::is_video(p)) {
        return Err(ApiError::BadRequest(format!("{} could not be deleted: Lunarwave may not change it", left[0].display())));
    }
    sqlx::query("DELETE FROM movies WHERE id = ?").bind(id).execute(&s.db).await?;
    drop(scan);

    left.extend(packs);
    for (p, _) in rest {
        if not_a_library(s, std::slice::from_ref(&p)).is_ok() {
            left.extend(erase(&p).await);
        }
    }

    // Its number may be given to the next film that comes in.
    let data = &s.config.data_dir;
    let _ = tokio::fs::remove_file(data.join("previews").join(crate::preview::name(id))).await;
    let _ = tokio::fs::remove_dir_all(data.join("thumbs").join(format!("movie-{id}"))).await;
    for table in ["subtitle_fixes", "subtitle_tried", "preparing", "audio_checks", "new_versions"] {
        let _ = sqlx::query(&format!("DELETE FROM {table} WHERE kind = 'movie' AND item_id = ?")).bind(id).execute(&s.db).await;
    }
    if let Some(t) = tmdb_id.filter(|_| !stays) {
        let _ = sqlx::query("DELETE FROM requests WHERE kind = 'movie' AND tmdb_id = ?")
            .bind(t)
            .execute(&s.db)
            .await;
    }
    let left: Vec<String> = left.iter().map(|p| p.display().to_string()).collect();
    crate::activity::log(&s.db, "library", format!("Removed the film {title} (files: deleted).")).await;
    if !left.is_empty() {
        crate::activity::alert(&s.db, "library", format!("{title} is removed, but this was not deleted: {}", left.join(", "))).await;
    }
    Ok(Removed { files: "deleted".into(), left })
}

/// What a film's files, downloads and copies are recognized by.
#[derive(Clone)]
struct Film {
    /// Its own folder's name, in small letters.
    folder: Option<String>,
    imdb: Vec<String>,
    tmdb: Option<i64>,
    year: Option<i32>,
    /// Its name and year; None when another copy of the film stays.
    title: Option<(Vec<String>, i32)>,
    /// Names its files have or had, without ending: only these fit exactly.
    names: Vec<String>,
}

impl Film {
    fn new(path: &str, files: &[PathBuf], tmdb: Option<i64>, title: &str, year: Option<i32>, stays: bool) -> Self {
        let path = Path::new(path);
        // One entry that isn't the film itself: a folder of its own.
        let folder = files.first().filter(|f| files.len() == 1 && f.as_path() != path).and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned());
        let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let named = crate::names::parse(folder.as_deref().unwrap_or(&stem));
        let year = year.or(named.year);
        let names = folder.iter().chain((!stays).then_some(&stem)).map(|n| n.to_lowercase()).filter(|n| telling(n)).collect();
        Film {
            imdb: named.imdb_id.into_iter().collect(),
            tmdb: tmdb.filter(|_| !stays),
            year,
            title: year.filter(|_| !stays).map(|y| (vec![plain(title), plain(&named.title)], y)),
            names,
            folder: folder.map(|f| f.to_lowercase()),
        }
    }

    /// The releases Radarr fetched for it, and the folders they were in.
    /// One with another year may be a pack with other films in it.
    fn fetched(&mut self, names: Vec<String>, paths: &[String]) {
        let year = self.year;
        let same = |n: &&String| YEARS.find_iter(n).all(|y| y.as_str().parse().ok() == year);
        self.names.extend(names.iter().filter(same).map(|n| n.to_lowercase()));
        for p in paths {
            let mut parts = p.rsplit(['/', '\\']);
            let file = parts.next().unwrap_or_default().to_lowercase();
            self.names.extend(Path::new(&file).file_stem().map(|f| f.to_string_lossy().into_owned()));
        }
        self.names.retain(|n| telling(n));
    }

    /// Are there other films in this folder? One that is named as another
    /// film, or a second one about as big.
    fn shares(&self, folder: &Path) -> bool {
        let sizes: Vec<(bool, u64)> = films_in(folder)
            .into_iter()
            .map(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let other = !self.owns(&name) && crate::names::parse(&name).year.is_some();
                (other, std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0))
            })
            .collect();
        let most = sizes.iter().map(|s| s.1).max().unwrap_or(0);
        sizes.iter().any(|s| s.0) || sizes.iter().filter(|s| s.1 > most / 3).count() > 1
    }

    /// Is a file or folder of that name this film's?
    fn owns(&self, name: &str) -> bool {
        // "20261229T151648.Klaus (2019).mkv", as the recycle bin has them.
        let name = match name.split_once('.') {
            Some((t, rest)) if t.len() == 15 && t.as_bytes()[8] == b'T' && t.bytes().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit()) => rest,
            _ => name,
        };
        let low = name.to_lowercase();
        let low = low.strip_prefix('.').unwrap_or(&low);
        if self.names.iter().any(|n| low.strip_prefix(n.as_str()).is_some_and(|end| ENDING.is_match(end))) {
            return true;
        }
        if crate::names::episode_numbers(name, None).is_some() {
            return false;
        }
        let p = crate::names::parse(name);
        if let Some(i) = p.imdb_id.as_ref().filter(|_| !self.imdb.is_empty()) {
            return self.imdb.contains(i);
        }
        if let (Some(a), Some(b)) = (p.tmdb_id, self.tmdb) {
            return a == b;
        }
        let title = plain(&p.title);
        !title.is_empty() && self.title.as_ref().is_some_and(|(names, year)| p.year == Some(*year) && names.contains(&title))
    }
}

/// What may follow a film's name for the file to be the film's: nothing, the
/// ".1" of a second download, or an ending (".mkv", ".en.srt", "-poster.jpg").
static ENDING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^(\.\d{1,2})?$|^([.\-][a-z0-9]{1,12}){0,3}\.(mkv|mp4|m4v|avi|mov|ts|webm|srt|ass|ssa|sub|idx|sup|vtt|smi|jpg|jpeg|png|webp|nfo|txt|trickplay)$").unwrap()
});

static YEARS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\b(19|20)\d\d\b").unwrap());

/// Does the name say which film it is? "movie" and "Elf" don't; one with a
/// year or a number does, and so does a long release name.
fn telling(name: &str) -> bool {
    let p = crate::names::parse(name);
    p.year.is_some() || p.imdb_id.is_some() || p.tmdb_id.is_some() || name.len() >= 12
}

/// A title without the signs that file names leave out.
fn plain(title: &str) -> String {
    let t: String = title.to_lowercase().replace('&', "and").chars().filter(|c| c.is_alphanumeric()).collect();
    t
}

/// The folders finished film downloads come in, here and as Radarr sees them.
async fn downloads(s: &AppState) -> Result<Vec<(PathBuf, Option<String>)>, ApiError> {
    let c = &s.config;
    Ok(crate::processing::libraries(&s.db)
        .await?
        .into_iter()
        .filter(|l| l.arr.as_deref() == Some("radarr"))
        .map(|l| (PathBuf::from(l.path), l.arr_path))
        .filter(|(p, _)| !c.movie_dirs.iter().chain(&c.show_dirs).any(|m| p.starts_with(m)))
        .collect())
}

/// What in that folder is the film's, looking so many folders deep, and
/// whether it holds other films too.
async fn belongs(dir: PathBuf, film: Film, depth: usize) -> Vec<(PathBuf, bool)> {
    tokio::task::spawn_blocking(move || {
        let mut found = Vec::new();
        let mut walk = walkdir::WalkDir::new(dir).min_depth(1).max_depth(depth).into_iter();
        while let Some(e) = walk.next() {
            let Ok(e) = e else { continue };
            let name = e.file_name().to_string_lossy();
            let folder = e.file_type().is_dir();
            if film.owns(&name) {
                found.push((e.path().to_path_buf(), folder && film.shares(e.path())));
            } else if !folder || (crate::names::parse(&name).year.is_none() && !name.eq_ignore_ascii_case("shows") && !name.eq_ignore_ascii_case("tv")) {
                continue;
            }
            // Not into a film's or a show's folder.
            if folder {
                walk.skip_current_dir();
            }
        }
        found
    })
    .await
    .unwrap_or_default()
}

/// Stops converting the film, and forgets that it was done: the same
/// release, requested again, comes back under the same name.
async fn forget_jobs(s: &AppState, film: &Film, files: &[PathBuf], downloads: &[(PathBuf, Option<String>)], packs: &[PathBuf]) -> Result<(), ApiError> {
    let owns = |path: &str| {
        let p = Path::new(path);
        if packs.iter().any(|f| p.starts_with(f)) {
            return false;
        }
        files.iter().any(|f| p.starts_with(f))
            || downloads.iter().any(|(d, _)| p.strip_prefix(d).ok().and_then(|r| r.components().next()).is_some_and(|c| film.owns(&c.as_os_str().to_string_lossy())))
    };
    let jobs: Vec<(i64, String, Option<String>)> = sqlx::query_as("SELECT id, path, output FROM jobs").fetch_all(&s.db).await?;
    let mine: Vec<i64> = jobs.into_iter().filter(|(_, p, o)| owns(p) || o.as_deref().is_some_and(owns)).map(|j| j.0).collect();
    for id in &mine {
        sqlx::query("UPDATE jobs SET status = 'cancelled', finished_at = ? WHERE id = ? AND status = 'queued'").bind(crate::now()).bind(id).execute(&s.db).await?;
    }
    let running = async || s.processing.live.lock().await.iter().map(|l| l.job_id).filter(|j| mine.contains(j)).collect::<Vec<_>>();
    for id in running().await {
        s.processing.stop(id);
    }
    for _ in 0..60 {
        if running().await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    if !running().await.is_empty() {
        return Err(ApiError::BadRequest("it is being converted and could not be stopped yet. Try again in a minute".into()));
    }
    for id in &mine {
        sqlx::query("DELETE FROM jobs WHERE id = ?").bind(id).execute(&s.db).await?;
    }
    let done: Vec<(String,)> = sqlx::query_as("SELECT path FROM processed").fetch_all(&s.db).await?;
    for (p,) in done.iter().filter(|(p,)| owns(p)) {
        sqlx::query("DELETE FROM processed WHERE path = ?").bind(p).execute(&s.db).await?;
    }
    // Asked about by Radarr's paths, too.
    let seen: Vec<&Path> = downloads.iter().filter_map(|(_, a)| a.as_deref().map(Path::new)).collect();
    crate::processing::ask_again(|p| {
        owns(p) || seen.iter().any(|d| Path::new(p).strip_prefix(d).ok().and_then(|r| r.components().next()).is_some_and(|c| film.owns(&c.as_os_str().to_string_lossy())))
    });
    Ok(())
}

/// Deletes a file or a folder for good. What can't be deleted comes back.
async fn erase(p: &Path) -> Vec<PathBuf> {
    let p = p.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let Ok(kind) = std::fs::symlink_metadata(&p) else { return Vec::new() };
        let whole = if kind.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        if whole.is_ok() {
            return Vec::new();
        }
        // One file in it is somebody else's: the others go all the same.
        for e in walkdir::WalkDir::new(&p).contents_first(true).into_iter().filter_map(Result::ok) {
            let _ = if e.file_type().is_dir() { std::fs::remove_dir(e.path()) } else { std::fs::remove_file(e.path()) };
        }
        let mut left: Vec<PathBuf> = walkdir::WalkDir::new(&p).into_iter().filter_map(Result::ok).filter(|e| !e.file_type().is_dir()).map(|e| e.into_path()).collect();
        if left.is_empty() && std::fs::symlink_metadata(&p).is_ok() {
            left.push(p);
        }
        left
    })
    .await
    .unwrap_or_default()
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
    if let Some(t) = tmdb_id {
        let _ = crate::media_arr::remove_show_by_tmdb(s, t, true).await;
    }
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
    Ok(Removed { files, left: Vec::new() })
}

/// The videos in a folder and the ones in it, without trailers, samples and
/// half-made copies (".Film.subtitles.mkv").
fn films_in(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            e.depth() == 0 || !(n.starts_with('.') || e.file_type().is_dir() && crate::scanner::SKIP_DIRS.contains(&n.as_str()))
        })
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && crate::names::is_video(e.path()))
        .map(|e| e.into_path())
        .collect()
}

/// The film and the files beside it with the same name (subtitles,
/// artwork); its whole folder when the film has a folder of its own.
async fn film_files(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else { return vec![path.to_path_buf()] };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut same = Vec::new();
    let folder = dir.to_path_buf();
    let videos = tokio::task::spawn_blocking(move || films_in(&folder).len()).await.unwrap_or(0);
    if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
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

/// Never a library folder itself (or one holding it), nor Lunarwave's own
/// data, the recycle bin or a download folder with everything in it.
fn not_a_library(s: &AppState, paths: &[PathBuf]) -> Result<(), ApiError> {
    let c = &s.config;
    for p in paths {
        if c.movie_dirs.iter().chain(&c.show_dirs).chain(std::iter::once(&c.data_dir)).chain(&c.recycle_dir).any(|r| r.starts_with(p)) {
            return Err(anyhow::anyhow!("refused to remove {}: it holds a whole library", p.display()).into());
        }
    }
    Ok(())
}

/// To the recycle bin when one is set, else deleted.
async fn away(s: &AppState, paths: &[PathBuf]) -> Result<String, ApiError> {
    let bin = s.config.recycle_dir.clone();
    for p in paths {
        if !tokio::fs::try_exists(p).await.unwrap_or(false) {
            continue;
        }
        not_a_library(s, std::slice::from_ref(p))?;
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

    use crate::library_tests::{count, sql, state};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    #[test]
    fn knows_the_films_files() {
        let folder = PathBuf::from("/m/Elf (2003) [tt0319343]");
        let mut f = Film::new("/m/Elf (2003) [tt0319343]/Elf (2003) [tt0319343].mkv", &[folder], Some(10719), "Elf", Some(2003), false);
        f.fetched(vec!["Elf.2003.PROPER-G".into()], &["/downloads/complete/movies/abc/a1b2c3d4e5f6a7b8.mkv".into()]);
        for n in ["20261228T154325.Elf (2003) [tt0319343].mkv", "Elf (2003) [tt0319343]", "Elf.2003.1080p.BluRay.x264-X.1", "elf.2003.proper-g.1", "Elf (2003) [tt0319343].en.srt", "a1b2c3d4e5f6a7b8.mkv"] {
            assert!(f.owns(n), "{n}");
        }
        for n in ["Elf Pets (2003).mkv", "Elf (2003) [tt9999999]", "Elf.2011.1080p", "Elf", "Me Myself and Irene (2000) [tt0183505]", "Elf (2003) - S01E02 - Snow.mkv", "movies"] {
            assert!(!f.owns(n), "{n}");
        }
        let mut lotr = Film::new("/m/LOTR (2001)/lotr.mkv", &[PathBuf::from("/m/LOTR (2001)")], None, "LOTR", Some(2001), false);
        lotr.fetched(vec!["LOTR.Trilogy.2001-2003.1080p-G".into()], &["/downloads/movies/q/lotr.mkv".into()]);
        assert!(!lotr.owns("LOTR.The.Two.Towers.2002.2160p.mkv") && !lotr.owns("LOTR.Trilogy.2001-2003.1080p-G"));
        let it = Film::new("/m/It/It.mkv", &[PathBuf::from("/m/It")], None, "It", None, false);
        assert!(!it.owns("It.Follows.2014.1080p.BluRay.x264-GRP"));
        let f = Film::new("/m/Don't Look Up (2021)/x.mkv", &[PathBuf::from("/m/Don't Look Up (2021)")], None, "Don't Look Up", Some(2021), false);
        assert!(f.owns("Dont.Look.Up.2021.2160p.NF.WEB-DL") && f.owns("Dont Look Up (2021) [tt11286314]"));
        // A bare name says nothing: other films begin with it too.
        let mut f = Film::new("/m/Seven/movie.mkv", &[PathBuf::from("/m/Seven")], None, "Seven", None, false);
        f.fetched(vec![], &["/downloads/movies/q/sample.mkv".into()]);
        for n in ["Seven.Pounds.2008.1080p", "Seven.mkv", "movie.mkv", "sample.mkv", "Seven", "20261229T151648.movie.mkv"] {
            assert!(!f.owns(n), "{n}");
        }
        // The same words in front, but another film.
        let f = Film::new("/m/Mission Impossible (1996)/a.mkv", &[PathBuf::from("/m/Mission Impossible (1996)")], Some(954), "Mission: Impossible", Some(1996), false);
        for n in ["Mission Impossible (2000)", "Mission.Impossible.Fallout.2018.2160p", "Mission Impossible II (2000) [tt0120755]"] {
            assert!(!f.owns(n), "{n}");
        }
        // Another copy stays: only this one's own folder.
        let f = Film::new("/m/Ring Extended (2001) [tt2]/Ring (2001) [tt1].mkv", &[PathBuf::from("/m/Ring Extended (2001) [tt2]")], Some(120), "Ring", Some(2001), true);
        assert!(f.owns("20261229T151648.Ring Extended (2001) [tt2]") && !f.owns("20261229T151648.Ring (2001) [tt1].mkv") && !f.owns("Ring.2001.1080p"));
    }

    type Asked = Arc<Mutex<Vec<(String, Value)>>>;

    /// A pretend Radarr with film 5 (TMDB 7) and one download of it.
    async fn radarr(folder: String) -> (crate::arr::ArrClient, Asked) {
        use axum::extract::State;
        use axum::http::{Method, Uri};
        type S = (Asked, String);
        async fn answer(State((asked, folder)): State<S>, m: Method, uri: Uri, body: String) -> Json<Value> {
            if m != Method::GET {
                let u = uri.path_and_query().map(|p| p.as_str()).unwrap_or_default().trim_start_matches("/api/v3/");
                asked.lock().unwrap().push((format!("{m} {u}"), serde_json::from_str(&body).unwrap_or_default()));
            }
            let gone = asked.lock().unwrap().iter().any(|a| a.0.starts_with("DELETE movie/5"));
            Json(match uri.path().trim_start_matches("/api/v3/") {
                "movie" if gone => json!([]),
                "movie" => json!([{ "id": 5, "tmdbId": 7, "imdbId": "tt0000007", "monitored": true, "path": folder }]),
                "queue" => json!({ "records": [{ "id": 90, "movieId": 5 }, { "id": 91, "movieId": 6 }] }),
                "history/movie" => json!([{ "movieId": 5, "sourceTitle": "odd-name-GRP", "data": { "droppedPath": "/downloads/movies/odd-name-GRP/x.mkv" } }]),
                "exclusions" => json!([{ "id": 33, "tmdbId": 7 }, { "id": 34, "tmdbId": 8 }]),
                "movie/lookup/tmdb" => json!({ "title": "Seven", "tmdbId": 7 }),
                "qualityprofile" => json!([{ "id": 1, "name": "Any" }]),
                "rootfolder" => json!([{ "id": 1, "path": "/movies" }]),
                _ => json!({}),
            })
        }
        let asked = Asked::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let app = Router::new().fallback(answer).with_state((asked.clone(), folder));
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (crate::arr::ArrClient::new(crate::config::Arr { url, key: "k".into(), root_folder: None, quality_profile: None }), asked)
    }

    fn put(p: PathBuf) -> PathBuf {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "x").unwrap();
        p
    }

    /// Nothing of the film stays anywhere, everything else does, nothing
    /// fetches it again, and a new request does.
    #[tokio::test]
    async fn a_removed_film_is_gone_everywhere() {
        let (mut s, dir) = state().await;
        let d = dir.path();
        let (films, dl) = (d.join("films"), d.join("dl/movies"));
        let bin = d.join("dl/recycle-bin");
        s.config = Arc::new(crate::Config { recycle_dir: Some(bin.clone()), ..(*s.config).clone() });
        let (client, asked) = radarr("/movies/Seven (1995) [tt0000007]".into()).await;
        s.radarr = Some(client);
        sql(&s, "DELETE FROM libraries").await;
        sql(&s, &format!("INSERT INTO libraries (name, path, enabled, arr, arr_path, updated_at) VALUES ('D', '{}', 1, 'radarr', '/downloads/movies', '2026')", dl.display())).await;

        let own = films.join("Seven (1995) [tt0000007]");
        let film = put(own.join("Seven (1995) [tt0000007].mkv"));
        let goes = [
            film.clone(),
            put(own.join(".Seven (1995) [tt0000007].subtitles.mkv")),
            put(own.join("Seven (1995) [tt0000007].trickplay/320/0.jpg")),
            put(dl.join("Seven.1995.1080p.BluRay-X/file.mkv")),
            put(dl.join("odd-name-GRP.1/x.mkv")),
            put(bin.join("20261226T010101.Seven (1995) [tt0000007].mkv")),
            put(bin.join("Seven (1995) [tt0000007]/old.mkv")),
            put(bin.join("20261226T010101.odd-name-GRP.mkv")),
            put(bin.join("dedupe/Movies/Seven (1995) [tt0000007]/Seven.sv.srt")),
        ];
        let stays = [
            put(films.join("Seven Pounds (2008) [tt0000008]/Seven Pounds (2008).mkv")),
            put(dl.join("Seven.Pounds.2008.1080p/file.mkv")),
            put(bin.join("Seven.Pounds.2008.1080p.mkv")),
            put(bin.join("20261226T010101.Seven Pounds (2008) [tt0000008].mkv")),
            put(bin.join("dedupe/Movies/Seven Pounds (2008) [tt0000008]/a.srt")),
            put(bin.join("dedupe/Shows/Seven (1995) [tt0000099]/a.srt")),
        ];
        crate::scanner::scan(&s).await.unwrap();
        sql(&s, "UPDATE movies SET tmdb_id = 7 WHERE title = 'Seven'").await;
        sql(&s, "INSERT INTO requests (user_id, kind, tmdb_id, title, status, created_at, updated_at) SELECT id, 'movie', 7, 'Seven', 'available', '2026', '2026' FROM users LIMIT 1").await;
        let job = dl.join("Seven.1995.1080p.BluRay-X/file.mkv").display().to_string();
        sql(&s, &format!("INSERT INTO jobs (path, status, created_at) VALUES ('{job}', 'queued', '2026'), ('/other.mkv', 'queued', '2026')")).await;
        sql(&s, "INSERT INTO new_versions (job_id, job_at, path, kind, item_id, title) SELECT 90 + id, '2026', 'x', 'movie', id, title FROM movies").await;
        sql(&s, &format!("INSERT INTO processed (path, stamp, at) VALUES ('{job}', '1', '2026'), ('/other.mkv', '1', '2026')")).await;
        let id = count(&s, "SELECT id FROM movies WHERE title = 'Seven'").await;

        let r = drop_movie(&s, id).await.unwrap();
        assert_eq!((r.files.as_str(), r.left.len()), ("deleted", 0));
        for p in &goes {
            assert!(!p.exists(), "{} stayed", p.display());
        }
        for p in [&own, &dl.join("Seven.1995.1080p.BluRay-X"), &bin.join("Seven (1995) [tt0000007]")] {
            assert!(!p.exists(), "{} stayed", p.display());
        }
        for p in &stays {
            assert!(p.exists(), "{} went", p.display());
        }
        assert!(bin.exists() && dl.exists());
        for (q, n) in [("movies WHERE title = 'Seven'", 0), ("movies", 1), ("requests", 0), ("jobs", 1), ("processed", 1), ("new_versions", 1)] {
            assert_eq!(count(&s, &format!("SELECT COUNT(*) FROM {q}")).await, n, "{q}");
        }
        crate::scanner::scan(&s).await.unwrap();
        assert_eq!(count(&s, "SELECT COUNT(*) FROM movies").await, 1);
        {
            let asked = asked.lock().unwrap();
            assert_eq!(asked.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), [
                "PUT movie/5",
                "DELETE queue/90?removeFromClient=true&blocklist=false&skipRedownload=true",
                "DELETE movie/5?deleteFiles=true&addImportExclusion=true",
            ]);
            assert_eq!(asked[0].1["monitored"], false);
        }
        // Requested again: the exclusion goes, and Radarr looks for it.
        asked.lock().unwrap().retain(|a| a.0.starts_with("DELETE movie"));
        s.radarr.as_ref().unwrap().add_movie(7).await.unwrap();
        let asked = asked.lock().unwrap();
        assert_eq!((asked[1].0.as_str(), asked[2].0.as_str()), ("DELETE exclusions/33", "POST movie"));
        assert_eq!((&asked[2].1["monitored"], &asked[2].1["addOptions"]["searchForMovie"]), (&json!(true), &json!(true)));
    }

    /// Short names, packs and films kept inside another film's folder: only
    /// the removed film goes.
    #[tokio::test]
    async fn other_films_are_left_alone() {
        let (mut s, dir) = state().await;
        let d = dir.path();
        let (films, dl, bin) = (d.join("films"), d.join("dl/movies"), d.join("bin"));
        s.config = Arc::new(crate::Config { recycle_dir: Some(bin.clone()), ..(*s.config).clone() });
        let (client, _) = radarr("/movies/It".into()).await;
        s.radarr = Some(client);
        sql(&s, "DELETE FROM libraries").await;
        sql(&s, &format!("INSERT INTO libraries (name, path, enabled, arr, arr_path, updated_at) VALUES ('D', '{}', 1, 'radarr', '/downloads/movies', '2026')", dl.display())).await;
        let film = put(films.join("It/It.mkv"));
        let pack = dl.join("odd-name-GRP");
        let stays = [
            put(films.join("It/Other (2011)/Other (2011).mkv")),
            put(dl.join("It.Follows.2014.1080p.BluRay.x264-GRP/a.mkv")),
            put(bin.join("It.Follows.2014.1080p.BluRay.x264-GRP.mkv")),
            put(bin.join("20261229T151648.LOTR.The.Two.Towers.2002.2160p.mkv")),
            put(dl.join("LOTR.The.Two.Towers.2002.2160p.mkv")),
            // What Radarr fetched for it, with two films in it.
            put(pack.join("one.mkv")),
            put(pack.join("two.mkv")),
        ];
        crate::scanner::scan(&s).await.unwrap();
        sql(&s, "UPDATE movies SET tmdb_id = 7 WHERE title = 'It'").await;
        sql(&s, &format!("INSERT INTO jobs (path, status, created_at) VALUES ('{}', 'queued', '2026')", stays[5].display())).await;
        let id = count(&s, "SELECT id FROM movies WHERE title = 'It'").await;
        let r = drop_movie(&s, id).await.unwrap();
        assert!(!film.exists());
        for p in &stays {
            assert!(p.exists(), "{} went", p.display());
        }
        assert_eq!(r.left, [pack.display().to_string()]);
        assert_eq!(count(&s, "SELECT COUNT(*) FROM jobs WHERE status = 'queued'").await, 1);
        assert_eq!(count(&s, "SELECT COUNT(*) FROM movies WHERE missing = 0").await, 1);
    }

    /// Radarr can't be reached: nothing is touched, or it would fetch the
    /// film again.
    #[tokio::test]
    async fn without_radarr_nothing_is_deleted() {
        let (mut s, dir) = state().await;
        let film = put(dir.path().join("films/Seven (1995)/Seven (1995).mkv"));
        crate::scanner::scan(&s).await.unwrap();
        sql(&s, "UPDATE movies SET tmdb_id = 7").await;
        s.radarr = Some(crate::arr::ArrClient::new(crate::config::Arr { url: "http://127.0.0.1:9".into(), key: "k".into(), root_folder: None, quality_profile: None }));
        assert!(drop_movie(&s, 1).await.is_err());
        assert!(film.exists());
        assert_eq!(count(&s, "SELECT COUNT(*) FROM movies").await, 1);
    }

    /// Of two copies of a film, removing one leaves the other, also in Radarr.
    #[tokio::test]
    async fn the_other_copy_stays() {
        let (mut s, dir) = state().await;
        let films = dir.path().join("films");
        let one = put(films.join("Seven (1995)/Seven (1995).mkv"));
        let two = put(films.join("Seven Extended (1995)/Seven Extended (1995).mkv"));
        let (client, asked) = radarr("/movies/Seven (1995)".into()).await;
        s.radarr = Some(client);
        crate::scanner::scan(&s).await.unwrap();
        sql(&s, "UPDATE movies SET tmdb_id = 7").await;
        let id = count(&s, "SELECT id FROM movies WHERE path LIKE '%Extended%'").await;
        drop_movie(&s, id).await.unwrap();
        assert!(one.exists() && !two.exists());
        assert!(asked.lock().unwrap().is_empty());
    }
}
