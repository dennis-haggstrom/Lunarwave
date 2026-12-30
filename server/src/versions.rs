//! Where a converted film or episode is on its way into the library: waiting,
//! converting, waiting for Radarr/Sonarr, being copied in, checked, ready.
//!
//! "Converted" is not "ready": the new file is copied under the name of the
//! old one, which takes minutes for a big film, and its sound and subtitles
//! are checked after that. Until the last byte is there the library's file is
//! only the first part of the film.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::auth::CurrentUser;
use crate::error::ApiError;
use crate::{AppState, names, now, processing};

/// A copy that has not grown for this long has stopped.
const STUCK_MIN: i64 = 30;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/versions", get(list))
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: i64,
    job_id: i64,
    job_at: String,
    path: String,
    output: Option<String>,
    kind: String,
    item_id: Option<i64>,
    folder: Option<String>,
    title: String,
    state: String,
    size: Option<i64>,
    seen_size: Option<i64>,
    seen_at: Option<String>,
    converted_at: Option<String>,
    placed_at: Option<String>,
    ready_at: Option<String>,
    stamp: Option<String>,
    note: String,
}

pub async fn run_forever(s: AppState) {
    loop {
        if let Err(e) = look(&s).await {
            tracing::warn!("following new versions: {e:#}");
        }
        if let Err(e) = crate::originals::clear(&s).await {
            tracing::warn!("deleting originals: {e:#}");
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

/// Sees how far every one of them is.
pub(crate) async fn look(s: &AppState) -> anyhow::Result<()> {
    static ONE: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);
    let _one = ONE.lock().await;
    // The ones to come, and what was converted in the last days.
    let new: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id, created_at, path FROM jobs j WHERE action = 'flow' AND julianday(created_at) > julianday('now', '-7 days') \
         AND NOT EXISTS (SELECT 1 FROM new_versions v WHERE v.job_id = j.id AND v.job_at = j.created_at) ORDER BY created_at, id",
    )
    .fetch_all(&s.db)
    .await?;
    for (job, at, path) in new {
        if !names::is_video(Path::new(&path)) {
            continue;
        }
        let (kind, title) = guess(s, &path).await;
        // Run again: the earlier try no longer counts.
        sqlx::query("UPDATE new_versions SET state = 'gone' WHERE path = ? AND state != 'ready'").bind(&path).execute(&s.db).await?;
        sqlx::query("INSERT INTO new_versions (job_id, job_at, path, kind, title) VALUES (?, ?, ?, ?, ?)")
            .bind(job)
            .bind(at)
            .bind(&path)
            .bind(kind)
            .bind(title)
            .execute(&s.db)
            .await?;
    }
    let rows: Vec<Row> = sqlx::query_as("SELECT * FROM new_versions WHERE state NOT IN ('ready', 'failed', 'gone') ORDER BY id").fetch_all(&s.db).await?;
    for mut r in rows {
        let (id, was) = (r.id, r.state.clone());
        if let Err(e) = advance(s, &mut r).await {
            tracing::warn!("following the new version of {}: {e:#}", r.path);
            continue;
        }
        save(s, &r).await?;
        if r.state != was {
            tracing::info!("new version {id}, {}: {}", r.title, r.state);
            crate::activity::changed("jobs");
        }
    }
    sqlx::query("DELETE FROM new_versions WHERE state IN ('gone', 'failed') AND julianday(job_at) < julianday('now', '-30 days')").execute(&s.db).await?;
    Ok(())
}

async fn save(s: &AppState, r: &Row) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE new_versions SET output = ?, kind = ?, item_id = ?, folder = ?, title = ?, state = ?, size = ?, seen_size = ?, seen_at = ?, \
         converted_at = ?, placed_at = ?, ready_at = ?, stamp = ?, note = ? WHERE id = ?",
    )
    .bind(&r.output)
    .bind(&r.kind)
    .bind(r.item_id)
    .bind(&r.folder)
    .bind(&r.title)
    .bind(&r.state)
    .bind(r.size)
    .bind(r.seen_size)
    .bind(&r.seen_at)
    .bind(&r.converted_at)
    .bind(&r.placed_at)
    .bind(&r.ready_at)
    .bind(&r.stamp)
    .bind(&r.note)
    .bind(r.id)
    .execute(&s.db)
    .await?;
    Ok(())
}

async fn advance(s: &AppState, r: &mut Row) -> anyhow::Result<()> {
    if r.converted_at.is_none() {
        let job: Option<(String, Option<i64>, Option<String>, Option<String>, Option<String>)> =
            sqlx::query_as("SELECT status, size_after, output, finished_at, note FROM jobs WHERE id = ? AND created_at = ?").bind(r.job_id).bind(&r.job_at).fetch_optional(&s.db).await?;
        let Some((status, size, output, at, note)) = job else {
            r.state = "gone".into();
            return Ok(());
        };
        match status.as_str() {
            "queued" => r.state = "waiting".into(),
            "running" => r.state = "converting".into(),
            "failed" => {
                r.state = "failed".into();
                r.note = note.unwrap_or_default();
            }
            "done" if size.is_some() && output.is_some() => {
                // A film of the library that was fine as it was.
                if output.as_deref() == Some(&r.path) && library_root(s, &r.path).is_some() && note.as_deref() == Some("nothing to change") {
                    r.state = "gone".into();
                    return Ok(());
                }
                r.size = size;
                r.output = output;
                r.converted_at = at.or_else(|| Some(now()));
                r.state = "importing".into();
            }
            // Stopped, or not a file for this flow.
            _ => r.state = "gone".into(),
        }
    }
    whose(s, r).await?;
    if r.converted_at.is_some() && r.state != "gone" {
        follow(s, r).await?;
    }
    Ok(())
}

/// The converted file on its way into the library.
async fn follow(s: &AppState, r: &mut Row) -> anyhow::Result<()> {
    let (Some(size), Some(converted), Some(output)) = (r.size, r.converted_at.clone(), r.output.clone()) else { return Ok(()) };
    if r.placed_at.is_some() {
        return checked_yet(s, r).await;
    }
    let known = match r.item_id {
        Some(id) => path_of(s, &r.kind, id).await?,
        None => None,
    };
    let file = if library_root(s, &output).is_some() { Some(PathBuf::from(&output)) } else { library_file(s, r, known.as_deref()).await };
    let meta = match &file {
        Some(f) => tokio::fs::metadata(f).await.ok(),
        None => None,
    };
    let Some((file, meta)) = file.zip(meta) else {
        r.state = if waited(&converted, 24 * 60) && !exists(&output).await { "gone" } else { "importing" }.into();
        return Ok(());
    };
    let there = meta.len() as i64;
    let whole = there == size;
    if whole || put_right_already(s, &file, &meta, there, size, &converted, &output).await? {
        if known.as_deref() != file.to_str() {
            // Under a new name, or new here: the scan has to find it first.
            r.state = "checking".into();
            static ASKED: LazyLock<Mutex<HashMap<i64, Instant>>> = LazyLock::new(Default::default);
            let ask = {
                let mut asked = ASKED.lock().unwrap();
                let due = asked.get(&r.id).is_none_or(|t| t.elapsed() > Duration::from_secs(300));
                if due {
                    asked.insert(r.id, Instant::now());
                }
                due
            };
            if ask {
                s.rescan.notify_one();
            }
            return Ok(());
        }
        let Some(id) = r.item_id else { return Ok(()) };
        r.placed_at = Some(now());
        r.state = "checking".into();
        // Whatever was on its way for the same film before is history.
        sqlx::query("UPDATE new_versions SET state = 'gone' WHERE kind = ? AND item_id = ? AND id < ? AND state != 'ready'").bind(&r.kind).bind(id).bind(r.id).execute(&s.db).await?;
        if whole {
            let table = if r.kind == "movie" { "movies" } else { "episodes" };
            // The scan may have seen half of it: it needn't look again.
            sqlx::query(&format!("UPDATE {table} SET size_bytes = ? WHERE id = ?")).bind(there).bind(id).execute(&s.db).await?;
            let waits: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM preparing WHERE kind = ? AND item_id = ? AND done = 0)").bind(&r.kind).bind(id).fetch_one(&s.db).await?;
            if !waits && library_root(s, &r.path).is_none() {
                crate::prepare::add(&s.db, &r.kind, id, false).await?;
            }
            crate::prepare::wake();
        }
        save(s, r).await?;
        return checked_yet(s, r).await;
    }
    // Not when this server changed the old one meanwhile (its subtitles).
    let foreign = crate::prepare::replaced(s, &file.to_string_lossy()).await;
    let grew = foreign && r.seen_size.is_some_and(|n| n != there);
    let written = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    let fresh = foreign && written.zip(unix(&converted)).is_some_and(|(w, c)| w >= c);
    let coming = foreign && matches!(r.state.as_str(), "copying" | "stuck");
    if grew || r.seen_at.is_none() {
        r.seen_at = Some(now());
    }
    r.seen_size = Some(there);
    if there < size && (grew || fresh || coming) {
        r.state = if r.seen_at.as_deref().is_some_and(|t| waited(t, STUCK_MIN)) { "stuck" } else { "copying" }.into();
    } else {
        // Still the old one. Neither here nor among the downloads: deleted.
        r.state = if waited(&converted, 60) && !exists(&output).await { "gone" } else { "importing" }.into();
    }
    Ok(())
}

/// The new file came in and had its subtitles put in before anyone looked
/// (after a restart, say), so its size is a little different.
async fn put_right_already(s: &AppState, file: &Path, meta: &std::fs::Metadata, there: i64, size: i64, converted: &str, output: &str) -> anyhow::Result<bool> {
    let near = (there - size).abs() < size / 20;
    let written = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    if !near || !written.zip(unix(converted)).is_some_and(|(w, c)| w >= c) || exists(output).await {
        return Ok(false);
    }
    let path = file.to_string_lossy();
    if crate::prepare::replaced(s, &path).await {
        return Ok(false);
    }
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM subtitle_fixes WHERE path = ? AND julianday(started_at) > julianday(?))").bind(path.as_ref()).bind(converted).fetch_one(&s.db).await?)
}

/// Nothing is left to check: ready.
async fn checked_yet(s: &AppState, r: &mut Row) -> anyhow::Result<()> {
    let Some(id) = r.item_id else { return Ok(()) };
    let waits: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM preparing WHERE kind = ? AND item_id = ? AND done = 0)").bind(&r.kind).bind(id).fetch_one(&s.db).await?;
    let Some(path) = path_of(s, &r.kind, id).await?.filter(|_| !waits) else { return Ok(()) };
    let Some(stamp) = processing::stamp(Path::new(&path)).await else { return Ok(()) };
    // As it is now: the subtitles are in it.
    r.size = stamp.split_once(':').and_then(|x| x.0.parse().ok()).or(r.size);
    r.stamp = Some(stamp);
    r.ready_at = Some(now());
    r.state = "ready".into();
    crate::activity::log(&s.db, "arrived", format!("The new version of {} is ready.", r.title)).await;
    Ok(())
}

/// The checks of prepare.rs are done; `note` is what could not be put right.
pub(crate) async fn checked(s: &AppState, kind: &str, id: i64, note: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE new_versions SET note = ? WHERE kind = ? AND item_id = ? AND state = 'checking'").bind(note).bind(kind).bind(id).execute(&s.db).await?;
    look(s).await
}

/// Is only a part of the file there yet?
pub(crate) async fn is_partial(s: &AppState, kind: &str, id: i64) -> anyhow::Result<bool> {
    look(s).await?;
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM new_versions WHERE kind = ? AND item_id = ? AND state IN ('copying', 'stuck'))").bind(kind).bind(id).fetch_one(&s.db).await?)
}

// ---------- which film it is ----------

/// Film or episode, and a name to show until Radarr/Sonarr has said more.
async fn guess(s: &AppState, path: &str) -> (&'static str, String) {
    let p = Path::new(path);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let arr: Option<String> = match processing::libraries(&s.db).await {
        Ok(all) => all.into_iter().filter(|l| p.starts_with(&l.path)).max_by_key(|l| l.path.len()).and_then(|l| l.arr),
        Err(_) => None,
    };
    let numbers = names::episode_numbers(&stem, None);
    let show = s.config.show_dirs.iter().any(|d| p.starts_with(d)) || arr.as_deref() == Some("sonarr") || (arr.is_none() && numbers.is_some() && !s.config.movie_dirs.iter().any(|d| p.starts_with(d)));
    let n = names::parse(&stem);
    match (show, n.year) {
        (true, _) => ("episode", stem.replace('.', " ")),
        (_, Some(y)) => ("movie", format!("{} ({y})", n.title)),
        _ => ("movie", n.title),
    }
}

/// Finds the film or episode it belongs to.
async fn whose(s: &AppState, r: &mut Row) -> anyhow::Result<()> {
    if r.item_id.is_none() {
        // A file of the library itself.
        for p in [Some(&r.path), r.output.as_ref()].into_iter().flatten() {
            r.item_id = sqlx::query_scalar(if r.kind == "movie" { "SELECT id FROM movies WHERE path = ?" } else { "SELECT id FROM episodes WHERE path = ?" }).bind(p).fetch_optional(&s.db).await?;
            if r.item_id.is_some() {
                break;
            }
        }
    }
    if r.item_id.is_none() && r.folder.is_none() && library_root(s, &r.path).is_none() {
        ask_arr(s, r).await;
    }
    if let (None, Some(folder)) = (r.item_id, &r.folder) {
        r.item_id = by_folder(s, r, folder).await?;
    }
    if let (None, Some(size)) = (r.item_id, r.size) {
        // Nobody knows its name, but a file of exactly this size came in.
        r.item_id = sqlx::query_scalar(if r.kind == "movie" { "SELECT id FROM movies WHERE size_bytes = ? AND missing = 0" } else { "SELECT id FROM episodes WHERE size_bytes = ? AND missing = 0" })
            .bind(size)
            .fetch_optional(&s.db)
            .await?;
    }
    if let Some(id) = r.item_id {
        let title: Option<String> = sqlx::query_scalar(if r.kind == "movie" {
            "SELECT title || COALESCE(' (' || year || ')', '') FROM movies WHERE id = ?"
        } else {
            "SELECT s.title || printf(' S%02dE%02d', e.season, e.episode) FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id = ?"
        })
        .bind(id)
        .fetch_optional(&s.db)
        .await?;
        match title {
            Some(t) => r.title = t,
            None => r.item_id = None,
        }
    }
    Ok(())
}

/// Radarr/Sonarr know what they fetched the file for, whatever it is called.
/// Asked at most every five minutes for one file.
async fn ask_arr(s: &AppState, r: &mut Row) {
    static ASKED: LazyLock<Mutex<HashMap<i64, Instant>>> = LazyLock::new(Default::default);
    let films = r.kind == "movie";
    let Some(client) = (if films { &s.radarr } else { &s.sonarr }) else { return };
    {
        let mut asked = ASKED.lock().unwrap();
        if asked.get(&r.id).is_some_and(|t| t.elapsed() < Duration::from_secs(300)) {
            return;
        }
        asked.insert(r.id, Instant::now());
    }
    match client.fetched_for(films, &r.path).await {
        Ok(Some((folder, title))) => {
            r.folder = Some(folder);
            if films {
                r.title = title;
            }
        }
        Ok(None) => {}
        Err(e) => tracing::debug!("what {} was fetched for: {e:#}", r.path),
    }
}

async fn by_folder(s: &AppState, r: &Row, folder: &str) -> sqlx::Result<Option<i64>> {
    if r.kind == "movie" {
        let all: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM movies ORDER BY missing, id").fetch_all(&s.db).await?;
        return Ok(all.into_iter().find(|(_, p)| Path::new(p).parent().and_then(Path::file_name).is_some_and(|n| n == folder)).map(|x| x.0));
    }
    let Some((season, episode)) = numbers_of(&r.path) else { return Ok(None) };
    let all: Vec<(i64, String)> = sqlx::query_as("SELECT e.id, s.path FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.season = ? AND e.episode = ? ORDER BY e.missing, e.id")
        .bind(season)
        .bind(episode)
        .fetch_all(&s.db)
        .await?;
    Ok(all.into_iter().find(|(_, p)| Path::new(p).file_name().is_some_and(|n| n == folder)).map(|x| x.0))
}

fn numbers_of(path: &str) -> Option<(i32, i32)> {
    let p = Path::new(path);
    let season = p.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
    names::episode_numbers(&p.file_stem()?.to_string_lossy(), season.as_deref())
}

fn library_root<'a>(s: &'a AppState, path: &str) -> Option<&'a PathBuf> {
    s.config.movie_dirs.iter().chain(&s.config.show_dirs).find(|d| Path::new(path).starts_with(d))
}

async fn path_of(s: &AppState, kind: &str, id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(if kind == "movie" { "SELECT path FROM movies WHERE id = ?" } else { "SELECT path FROM episodes WHERE id = ?" }).bind(id).fetch_optional(&s.db).await
}

/// The film's file in the library, also when the new one has another name
/// than the old one or is the first: the newest in its folder.
async fn library_file(s: &AppState, r: &Row, known: Option<&str>) -> Option<PathBuf> {
    if let Some(k) = known.map(PathBuf::from)
        && tokio::fs::try_exists(&k).await.unwrap_or(false)
    {
        return Some(k);
    }
    let film = r.kind == "movie";
    let dirs: Vec<PathBuf> = match known.and_then(|k| Path::new(k).parent()) {
        Some(d) => vec![d.to_owned()],
        None => {
            let folder = r.folder.as_ref()?;
            if film { &s.config.movie_dirs } else { &s.config.show_dirs }.iter().map(|d| d.join(folder)).collect()
        }
    };
    let numbers = numbers_of(&r.path);
    let roots: HashSet<PathBuf> = s.config.movie_dirs.iter().chain(&s.config.show_dirs).cloned().collect();
    tokio::task::spawn_blocking(move || {
        dirs.iter()
            // Films that lie loose in the main folder say nothing about each other.
            .filter(|d| !roots.contains(*d))
            .flat_map(|d| walkdir::WalkDir::new(d).max_depth(if film { 1 } else { 2 }).into_iter().filter_map(Result::ok))
            .filter(|e| e.file_type().is_file() && names::is_video(e.path()) && !e.file_name().to_string_lossy().starts_with('.'))
            .filter(|e| film || (numbers.is_some() && numbers_of(&e.path().to_string_lossy()) == numbers))
            .max_by_key(|e| e.metadata().ok().and_then(|m| m.modified().ok()))
            .map(|e| e.into_path())
    })
    .await
    .ok()?
}

async fn exists(path: &str) -> bool {
    tokio::fs::try_exists(path).await.unwrap_or(false)
}

fn unix(at: &str) -> Option<i64> {
    time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339).ok().map(|t| t.unix_timestamp())
}

fn waited(since: &str, minutes: i64) -> bool {
    unix(since).is_some_and(|t| time::OffsetDateTime::now_utc().unix_timestamp() - t >= minutes * 60)
}

// ---------- for the app ----------

#[derive(Deserialize)]
struct Which {
    kind: Option<String>,
    id: Option<i64>,
}

#[derive(Serialize)]
struct Version {
    kind: String,
    /// The film or episode; none while it is not in the library.
    id: Option<i64>,
    title: String,
    state: String,
    /// Of converting or copying, 0 to 100.
    percent: Option<f64>,
    eta_secs: Option<f64>,
    /// Of the new file, once it is converted.
    size: Option<i64>,
    /// What plays until then; none if it is a new film.
    old_size: Option<i64>,
    converted_at: Option<String>,
    ready_at: Option<String>,
    /// What could not be put right, or why it failed.
    notes: Vec<String>,
}

/// All of the last two weeks for the Admin, or those of one film or episode.
/// Others only hear that a film is being copied in: it can't be played to the
/// end just then.
async fn list(State(s): State<AppState>, CurrentUser(user, _): CurrentUser, Query(q): Query<Which>) -> Result<Json<Vec<Version>>, ApiError> {
    let one = q.kind.as_deref().zip(q.id);
    if one.is_none() && !user.is_admin {
        return Ok(Json(Vec::new()));
    }
    let rows: Vec<Row> = match one {
        Some((kind, id)) => sqlx::query_as("SELECT * FROM new_versions WHERE kind = ? AND item_id = ? AND state != 'gone' ORDER BY id DESC LIMIT 1").bind(kind).bind(id).fetch_all(&s.db).await?,
        None => {
            sqlx::query_as(
                "SELECT * FROM new_versions v WHERE state != 'gone' AND (state NOT IN ('ready', 'failed') OR julianday(COALESCE(ready_at, job_at)) > julianday('now', '-14 days')) \
                 AND NOT EXISTS (SELECT 1 FROM new_versions x WHERE x.kind = v.kind AND x.item_id = v.item_id AND x.id > v.id AND x.state != 'gone') \
                 ORDER BY state = 'failed', state = 'ready', CASE state WHEN 'checking' THEN 0 WHEN 'copying' THEN 1 WHEN 'stuck' THEN 1 WHEN 'importing' THEN 2 WHEN 'converting' THEN 3 ELSE 4 END, \
                 ready_at DESC, id LIMIT 100",
            )
            .fetch_all(&s.db)
            .await?
        }
    };
    let live = s.processing.live.lock().await.clone();
    let mut out = Vec::new();
    for r in rows {
        if !user.is_admin && !matches!(r.state.as_str(), "copying" | "stuck") {
            continue;
        }
        let path = match r.item_id {
            Some(id) => path_of(&s, &r.kind, id).await?,
            None => None,
        };
        if r.state == "ready" {
            // Another file has come since, from somewhere else.
            let Some(p) = &path else { continue };
            if processing::stamp(Path::new(p)).await != r.stamp && crate::prepare::replaced(&s, p).await {
                continue;
            }
        }
        let job = live.iter().find(|l| r.state == "converting" && l.job_id == r.job_id);
        let before = matches!(r.state.as_str(), "waiting" | "converting" | "importing" | "failed");
        out.push(Version {
            percent: match r.state.as_str() {
                "converting" => job.map(|l| l.percent),
                "copying" | "stuck" => r.seen_size.zip(r.size).map(|(a, b)| 100.0 * a as f64 / b.max(1) as f64),
                _ => None,
            },
            eta_secs: job.and_then(|l| l.eta_secs),
            old_size: match path.filter(|_| before) {
                Some(p) => tokio::fs::metadata(&p).await.ok().map(|m| m.len() as i64),
                None => None,
            },
            notes: match r.state.as_str() {
                "failed" if !r.note.is_empty() => vec![r.note],
                "ready" => r.note.split(", ").filter(|n| !n.is_empty()).map(str::to_string).collect(),
                _ => Vec::new(),
            },
            kind: r.kind,
            id: r.item_id,
            title: if user.is_admin { r.title } else { String::new() },
            state: r.state,
            size: r.size,
            converted_at: r.converted_at,
            ready_at: r.ready_at,
        });
    }
    Ok(Json(out))
}
