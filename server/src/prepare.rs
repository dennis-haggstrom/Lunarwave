//! Films and episodes are finished before they are shown: a new file gets its
//! commentary check and its subtitle fixes first, and only then appears in the
//! app. A better copy of something that is in the app already gets the same
//! checks, but stays visible meanwhile.
//!
//! Nothing stays hidden for ever: what can't be put right (no Swedish
//! subtitles to be found, say) is shown anyway and the Admin is told, and so
//! is whatever takes longer than MAX_HOURS.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use axum::extract::{Path as AxPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use tokio::sync::Notify;

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::processing::{self, audio_check};
use crate::{AppState, now};

pub const MAX_HOURS: i64 = 12;

/// More new films than this in one scan is a whole collection being added,
/// not something that was asked for: shown at once, as before.
pub const MANY_FILMS: usize = 40;

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/preparing", get(list))
        .route("/api/admin/preparing/{kind}/{id}/show", post(show_now))
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    kind: String,
    item_id: i64,
    hidden: bool,
    step: String,
    subtitles: bool,
    path: String,
}

/// A new file (`hidden`), or a better copy of one that is in the app already.
pub async fn add(db: &sqlx::SqlitePool, kind: &str, id: i64, hidden: bool) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO preparing (kind, item_id, since, hidden) VALUES (?, ?, ?, ?) \
         ON CONFLICT(kind, item_id) DO UPDATE SET since = CASE hidden WHEN 1 THEN since ELSE excluded.since END, \
         hidden = MAX(hidden, excluded.hidden), step = 'waiting', subtitles = 0, done = 0, note = ''",
    )
    .bind(kind)
    .bind(id)
    .bind(now())
    .bind(hidden)
    .execute(db)
    .await?;
    Ok(())
}

/// Is a file with a new size a better copy from Radarr or Sonarr, and not
/// what this server made of it itself?
pub async fn replaced(s: &AppState, path: &str) -> bool {
    let ours: Option<String> = sqlx::query_scalar("SELECT stamp FROM processed WHERE path = ?").bind(path).fetch_optional(&s.db).await.ok().flatten();
    ours != processing::stamp(Path::new(path)).await
}

/// After a library scan: there may be something to do.
pub fn wake() {
    WAKE.notify_one();
}

pub async fn run_forever(s: AppState) {
    // On its own, so a check that hangs can't keep films hidden.
    let late = s.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = show_late(&late).await {
                tracing::warn!("getting new files ready: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(5 * 60)).await;
        }
    });
    loop {
        match step(&s).await {
            // Something was finished: look again at once.
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => tracing::warn!("getting new files ready: {e:#}"),
        }
        tokio::select! {
            _ = WAKE.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(30)) => {}
        }
    }
}

/// Finishes the first file that can be. Whether there was one.
pub(crate) async fn step(s: &AppState) -> anyhow::Result<bool> {
    // Not in the middle of a scan: a film has no name yet then.
    drop(s.scan_lock.lock().await);
    sqlx::query(
        "DELETE FROM preparing WHERE (kind = 'movie' AND item_id NOT IN (SELECT id FROM movies WHERE missing = 0)) \
         OR (kind = 'episode' AND item_id NOT IN (SELECT id FROM episodes WHERE missing = 0))",
    )
    .execute(&s.db)
    .await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT p.kind, p.item_id, p.hidden, p.step, p.subtitles, COALESCE(m.path, e.path) AS path FROM preparing p \
         LEFT JOIN movies m ON p.kind = 'movie' AND m.id = p.item_id \
         LEFT JOIN episodes e ON p.kind = 'episode' AND e.id = p.item_id \
         WHERE p.done = 0 ORDER BY p.hidden DESC, substr(p.since, 1, 16), e.show_id, e.season, e.episode, p.item_id",
    )
    .fetch_all(&s.db)
    .await?;
    for r in rows {
        let path = r.path.clone();
        match one(s, r).await {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            // The others needn't wait for this one.
            Err(e) => tracing::warn!("getting {path} ready: {e:#}"),
        }
    }
    Ok(false)
}

/// Takes one file through what is left to do. False: it has to wait.
async fn one(s: &AppState, r: Row) -> anyhow::Result<bool> {
    let Some(before) = processing::stamp(Path::new(&r.path)).await else {
        // Converted to another name, or taken away: the scan finds out.
        if r.step != "moved" {
            set_step(s, &r, "moved").await?;
            s.rescan.notify_one();
        }
        return Ok(false);
    };
    if processing::is_waiting(s, &r.path).await? {
        if processing::paused(s).await {
            if r.hidden {
                show(s, &[(r.kind.clone(), r.item_id)]).await?;
                crate::activity::alert(&s.db, "arrived", format!("{} is in the app before its sound and subtitles are checked, because processing is paused.", title(s, &r).await)).await;
            }
        } else {
            set_step(s, &r, "converting").await?;
        }
        return Ok(false);
    }
    // Still being copied here.
    tokio::time::sleep(SETTLE).await;
    if processing::stamp(Path::new(&r.path)).await.as_ref() != Some(&before) {
        return Ok(false);
    }
    // A slow copy can stand still for longer than that.
    if crate::versions::is_partial(s, &r.kind, r.item_id).await? {
        return Ok(false);
    }

    let mut notes: Vec<String> = Vec::new();
    if !r.subtitles {
        set_step(s, &r, "sound").await?;
        match audio_check::check_one(s, &r.kind, &r.path, r.item_id, false).await {
            // Its fix is in the queue now; checked again after that.
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) => tracing::warn!("commentary check of {}: {e:#}", r.path),
        }
        if let Some(n) = sound_note(s, &r.path).await? {
            notes.push(n.into());
        }
        set_step(s, &r, "subtitles").await?;
        let how = crate::subfix::fix_new(s, if r.kind == "movie" { "movie" } else { "episode" }, r.item_id).await;
        // Something else took the file in the meantime (a conversion).
        if how == "skipped" && processing::is_waiting(s, &r.path).await? {
            return Ok(true);
        }
        notes.extend(subtitle_notes(s, &r.path, how).await?);
        sqlx::query("UPDATE preparing SET subtitles = 1, note = ? WHERE kind = ? AND item_id = ?")
            .bind(notes.join(", "))
            .bind(&r.kind)
            .bind(r.item_id)
            .execute(&s.db)
            .await?;
    }
    show(s, &[(r.kind.clone(), r.item_id)]).await?;
    let note: String = sqlx::query_scalar("SELECT note FROM preparing WHERE kind = ? AND item_id = ?").bind(&r.kind).bind(r.item_id).fetch_one(&s.db).await?;
    // (The note first: once it is done the version is ready, and what the note
    // says decides whether the original is deleted.)
    crate::versions::noted(s, &r.kind, r.item_id, &note).await?;
    sqlx::query("UPDATE preparing SET done = 1 WHERE kind = ? AND item_id = ?").bind(&r.kind).bind(r.item_id).execute(&s.db).await?;
    crate::versions::look(s).await?;
    tell(s, &r).await?;
    crate::media::read_library_ahead(s);
    crate::activity::changed("jobs");
    Ok(true)
}

#[cfg(not(test))]
const SETTLE: Duration = Duration::from_secs(5);
#[cfg(test)]
const SETTLE: Duration = Duration::from_millis(5);

async fn set_step(s: &AppState, r: &Row, step: &str) -> sqlx::Result<()> {
    if r.step != step {
        sqlx::query("UPDATE preparing SET step = ? WHERE kind = ? AND item_id = ?").bind(step).bind(&r.kind).bind(r.item_id).execute(&s.db).await?;
        crate::activity::changed("jobs");
    }
    Ok(())
}

/// What the commentary check could not put right.
pub(crate) async fn sound_note(s: &AppState, path: &str) -> sqlx::Result<Option<&'static str>> {
    let found: Option<(String, String)> =
        sqlx::query_as("SELECT status, COALESCE(json_extract(detail, '$.why'), '') FROM audio_checks WHERE path = ?").bind(path).fetch_optional(&s.db).await?;
    Ok(match found.as_ref().map(|(st, why)| (st.as_str(), why.as_str())) {
        None | Some(("unknown", _)) => Some("the sound couldn't be checked"),
        // Subtitles that are off are the next step's work.
        Some(("mismatch", "subtitles_off")) => None,
        Some(("mismatch", "languages")) => Some("the sound tracks are in different languages"),
        Some(("mismatch", "wrong_sound")) => Some("the sound may be a commentary"),
        Some(("mismatch", _)) => Some("one of the sound tracks may be a commentary"),
        _ => None,
    })
}

async fn subtitle_notes(s: &AppState, path: &str, how: &str) -> sqlx::Result<Vec<String>> {
    if how == "failed" {
        return Ok(vec!["fixing the subtitles failed".into()]);
    }
    if how != "missing" {
        return Ok(Vec::new());
    }
    let log: Option<String> = sqlx::query_scalar("SELECT log FROM subtitle_fixes WHERE path = ? ORDER BY id DESC LIMIT 1").bind(path).fetch_optional(&s.db).await?;
    let log = log.unwrap_or_default();
    let which = log.lines().rev().find_map(|l| l.split_once("Still missing: ")).map(|x| x.1).unwrap_or("English, Swedish");
    Ok(which.split(", ").map(|l| format!("no {l} subtitles")).collect())
}

/// Puts them in the app, as something that came just now.
async fn show(s: &AppState, items: &[(String, i64)]) -> anyhow::Result<()> {
    let t = now();
    let mut any = false;
    for (kind, id) in items {
        let was = sqlx::query("UPDATE preparing SET hidden = 0 WHERE kind = ? AND item_id = ? AND hidden = 1").bind(kind).bind(id).execute(&s.db).await?;
        if was.rows_affected() == 0 {
            continue;
        }
        any = true;
        if kind == "movie" {
            sqlx::query("UPDATE movies SET added_at = ? WHERE id = ?").bind(&t).bind(id).execute(&s.db).await?;
        } else {
            sqlx::query("UPDATE episodes SET added_at = ? WHERE id = ?").bind(&t).bind(id).execute(&s.db).await?;
            // The first of a new show brings the show with it.
            sqlx::query(
                "UPDATE shows SET added_at = ?1 WHERE id = (SELECT show_id FROM episodes WHERE id = ?2) AND NOT EXISTS \
                 (SELECT 1 FROM episodes e WHERE e.show_id = shows.id AND e.id != ?2 AND e.missing = 0 \
                  AND e.id NOT IN (SELECT item_id FROM preparing WHERE kind = 'episode' AND hidden = 1))",
            )
            .bind(&t)
            .bind(id)
            .execute(&s.db)
            .await?;
        }
    }
    if any {
        crate::api_requests::mark_arrived(s).await?;
        crate::activity::changed("requests");
        crate::activity::changed("jobs");
    }
    Ok(())
}

async fn title(s: &AppState, r: &Row) -> String {
    let t: Option<String> = sqlx::query_scalar(if r.kind == "movie" {
        "SELECT title || COALESCE(' (' || year || ')', '') FROM movies WHERE id = ?"
    } else {
        "SELECT s.title FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id = ?"
    })
    .bind(r.item_id)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    t.unwrap_or_else(|| r.path.clone())
}

/// Tells the Admin what is left, once a film, or all that came of a show, is
/// done: one message for a season, not twenty.
async fn tell(s: &AppState, r: &Row) -> anyhow::Result<()> {
    const GROUP: &str = "kind = ?1 AND (item_id = ?2 OR (?1 = 'episode' AND item_id IN \
        (SELECT id FROM episodes WHERE show_id = (SELECT show_id FROM episodes WHERE id = ?2))))";
    let left: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM preparing WHERE done = 0 AND {GROUP}")).bind(&r.kind).bind(r.item_id).fetch_one(&s.db).await?;
    if left > 0 {
        return Ok(());
    }
    let rows: Vec<(i64, String)> = sqlx::query_as(&format!("DELETE FROM preparing WHERE {GROUP} RETURNING item_id, note")).bind(&r.kind).bind(r.item_id).fetch_all(&s.db).await?;
    let mut notes = Vec::new();
    for (id, note) in rows.iter().filter(|x| !x.1.is_empty()) {
        if r.kind == "movie" {
            notes.push(note.clone());
            continue;
        }
        let (season, episode): (i64, i64) = sqlx::query_as("SELECT season, episode FROM episodes WHERE id = ?").bind(id).fetch_one(&s.db).await?;
        notes.extend(note.split(", ").map(|n| format!("{n} (S{season:02}E{episode:02})")));
    }
    if !notes.is_empty() {
        notes.sort();
        crate::activity::alert(&s.db, "arrived", format!("{} is in the app, but not everything could be put right: {}.", title(s, r).await, notes.join(", "))).await;
    }
    Ok(())
}

/// What has waited too long is shown as it is. Its checks still go on.
pub(crate) async fn show_late(s: &AppState) -> anyhow::Result<()> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT p.kind, p.item_id, p.hidden, p.step, p.subtitles, '' AS path FROM preparing p \
         WHERE p.hidden = 1 AND julianday(p.since) < julianday('now', ?)",
    )
    .bind(format!("-{MAX_HOURS} hours"))
    .fetch_all(&s.db)
    .await?;
    let items: Vec<_> = rows.iter().map(|r| (r.kind.clone(), r.item_id)).collect();
    show(s, &items).await?;
    let mut names: Vec<String> = Vec::new();
    for r in &rows {
        let t = title(s, r).await;
        if !names.contains(&t) {
            names.push(t);
        }
    }
    for t in names {
        crate::activity::alert(&s.db, "arrived", format!("{t} is in the app before its sound and subtitles are checked, because that took more than {MAX_HOURS} hours.")).await;
    }
    Ok(())
}

// ---------- for the Admin ----------

#[derive(Serialize, sqlx::FromRow)]
struct Waiting {
    kind: String,
    id: i64,
    title: String,
    step: String,
    since: String,
}

/// What is on its way into the app.
async fn list(State(s): State<AppState>, _: AdminUser) -> Result<Json<Vec<Waiting>>, ApiError> {
    Ok(Json(
        sqlx::query_as(
            "SELECT p.kind, p.item_id AS id, p.step, p.since, CASE p.kind WHEN 'movie' THEN m.title || COALESCE(' (' || m.year || ')', '') \
               ELSE sh.title || printf(' S%02dE%02d', e.season, e.episode) END AS title FROM preparing p \
             LEFT JOIN movies m ON p.kind = 'movie' AND m.id = p.item_id \
             LEFT JOIN episodes e ON p.kind = 'episode' AND e.id = p.item_id LEFT JOIN shows sh ON sh.id = e.show_id \
             WHERE p.hidden = 1 AND COALESCE(m.missing, e.missing) = 0 ORDER BY p.step IN ('waiting'), substr(p.since, 1, 16), e.show_id, e.season, e.episode",
        )
        .fetch_all(&s.db)
        .await?,
    ))
}

/// Shows one right away; its checks go on.
async fn show_now(State(s): State<AppState>, _: AdminUser, AxPath((kind, id)): AxPath<(String, i64)>) -> Result<StatusCode, ApiError> {
    show(&s, &[(kind, id)]).await.map_err(ApiError::Other)?;
    Ok(StatusCode::NO_CONTENT)
}
