//! Bug reports: the Debugging tab in the apps and on the web page. Anyone
//! can describe what went wrong and add pictures; the Keeper sees them all.
//!
//! Answers ("fixed", "looking into it"…) are in bug_answers.json, which is
//! built into the server. So a report turns to Fixed exactly when the server
//! that carries the fix is running. That file is public: only the report's
//! number and a plain line about the fix go in it, never what someone wrote.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::auth::{CurrentUser, User};
use crate::error::ApiError;
use crate::{AppState, now};

const MAX_PICTURE: usize = 15 * 1024 * 1024;
const MAX_PICTURES: usize = 6;
/// Per person and day, so a stuck button can't fill the disk.
const MAX_PER_DAY: i64 = 30;
const AREAS: [&str; 7] = ["playback", "subtitles", "livetv", "requests", "look", "signin", "other"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/bugs", get(list).post(create))
        .route("/api/bugs/{id}", get(one).delete(remove))
        .route("/api/bugs/{id}/comments", post(comment))
        .route("/api/bugs/{id}/close", post(close))
        .route("/api/bugs/{id}/reopen", post(reopen))
        .route("/api/bugs/{id}/pictures", post(add_picture))
        .route("/api/bugs/{id}/pictures/{name}", get(picture))
        .layer(DefaultBodyLimit::max(MAX_PICTURE + 1024))
}

// ---------- answers ----------

#[derive(Deserialize, Clone)]
struct Answer {
    id: i64,
    /// looking | fixed | question | wontfix
    state: String,
    /// When it was answered (RFC 3339). A later "still broken" outranks it.
    at: String,
    note: String,
}

fn answers() -> &'static HashMap<i64, Answer> {
    static A: OnceLock<HashMap<i64, Answer>> = OnceLock::new();
    A.get_or_init(|| {
        let all: Vec<Answer> = serde_json::from_str(include_str!("bug_answers.json")).unwrap_or_default();
        all.into_iter().map(|a| (a.id, a)).collect()
    })
}

fn later(a: &str, b: &str) -> bool {
    match (OffsetDateTime::parse(a, &Rfc3339), OffsetDateTime::parse(b, &Rfc3339)) {
        (Ok(a), Ok(b)) => a > b,
        _ => a > b,
    }
}

/// new | looking | fixed | question | wontfix | reopened | closed, and the
/// note that belongs to it.
fn state_of(closed: Option<&str>, reopened: Option<&str>, answer: Option<&Answer>) -> (String, Option<String>) {
    if closed.is_some() {
        return ("closed".into(), answer.map(|a| a.note.clone()));
    }
    match (answer, reopened) {
        (Some(a), Some(r)) if !later(&a.at, r) => ("reopened".into(), Some(a.note.clone())),
        (Some(a), _) => (a.state.clone(), Some(a.note.clone())),
        (None, Some(_)) => ("reopened".into(), None),
        (None, None) => ("new".into(), None),
    }
}

// ---------- reports ----------

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    user_id: Option<i64>,
    user_name: String,
    title: String,
    details: String,
    area: String,
    device: String,
    app_build: String,
    created_at: String,
    reopened_at: Option<String>,
    closed_at: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Comment {
    user_name: String,
    text: String,
    at: String,
}

#[derive(Serialize)]
struct Report {
    id: i64,
    user_name: String,
    mine: bool,
    title: String,
    details: String,
    area: String,
    device: String,
    app_build: String,
    created_at: String,
    reopened_at: Option<String>,
    state: String,
    note: Option<String>,
    comments: Vec<Comment>,
    /// File names, for /api/bugs/{id}/pictures/{name}.
    pictures: Vec<String>,
}

fn folder(s: &AppState, id: i64) -> PathBuf {
    s.config.data_dir.join("bug-reports").join(id.to_string())
}

/// The report's pictures, in the order they were added.
async fn pictures(s: &AppState, id: i64) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(folder(s, id)).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let n = e.file_name().to_string_lossy().to_string();
            if picture_type(&n).is_some() {
                out.push(n);
            }
        }
    }
    out.sort();
    out
}

async fn full(s: &AppState, u: &User, r: Row) -> Result<Report, ApiError> {
    let comments = sqlx::query_as("SELECT user_name, text, at FROM bug_comments WHERE report_id = ? ORDER BY id")
        .bind(r.id)
        .fetch_all(&s.db)
        .await?;
    let (state, note) = state_of(r.closed_at.as_deref(), r.reopened_at.as_deref(), answers().get(&r.id));
    Ok(Report {
        pictures: pictures(s, r.id).await,
        mine: r.user_id == Some(u.id),
        id: r.id,
        user_name: r.user_name,
        title: r.title,
        details: r.details,
        area: r.area,
        device: r.device,
        app_build: r.app_build,
        created_at: r.created_at,
        reopened_at: r.reopened_at,
        state,
        note,
        comments,
    })
}

/// A report this person may see: their own, or any for the Keeper.
async fn allowed(s: &AppState, u: &User, id: i64) -> Result<Row, ApiError> {
    let r = sqlx::query_as::<_, Row>("SELECT * FROM bug_reports WHERE id = ?")
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    if u.is_admin || r.user_id == Some(u.id) { Ok(r) } else { Err(ApiError::NotFound) }
}

/// Your own reports; the Keeper gets everyone's. Newest first.
async fn list(State(s): State<AppState>, CurrentUser(u, _): CurrentUser) -> Result<Json<Vec<Report>>, ApiError> {
    let rows = sqlx::query_as::<_, Row>("SELECT * FROM bug_reports WHERE ? OR user_id = ? ORDER BY id DESC LIMIT 300")
        .bind(u.is_admin)
        .bind(u.id)
        .fetch_all(&s.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(full(&s, &u, r).await?);
    }
    Ok(Json(out))
}

async fn one(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>) -> Result<Json<Report>, ApiError> {
    let r = allowed(&s, &u, id).await?;
    Ok(Json(full(&s, &u, r).await?))
}

#[derive(Deserialize)]
struct NewReport {
    title: String,
    #[serde(default)]
    details: String,
    #[serde(default)]
    area: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    app_build: String,
}

fn cut(t: &str, max: usize) -> String {
    t.trim().chars().take(max).collect()
}

async fn create(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Json(n): Json<NewReport>) -> Result<Json<Report>, ApiError> {
    let title = cut(&n.title, 200);
    if title.is_empty() {
        return Err(ApiError::BadRequest("write what went wrong first".into()));
    }
    let area = if AREAS.contains(&n.area.as_str()) { n.area.as_str() } else { "other" };
    let day_ago = (OffsetDateTime::now_utc() - time::Duration::days(1)).format(&Rfc3339).unwrap_or_default();
    let (today,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM bug_reports WHERE user_id = ? AND created_at > ?")
        .bind(u.id)
        .bind(day_ago)
        .fetch_one(&s.db)
        .await?;
    if today >= MAX_PER_DAY {
        return Err(ApiError::BadRequest("that is a lot of reports for one day: try again tomorrow".into()));
    }
    let id = sqlx::query(
        "INSERT INTO bug_reports (user_id, user_name, title, details, area, device, app_build, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(u.id)
    .bind(&u.name)
    .bind(&title)
    .bind(cut(&n.details, 8000))
    .bind(area)
    .bind(cut(&n.device, 200))
    .bind(cut(&n.app_build, 60))
    .bind(now())
    .execute(&s.db)
    .await?
    .last_insert_rowid();
    crate::activity::log(&s.db, "bug", format!("{} reported a problem: {title}", u.name)).await;
    let r = allowed(&s, &u, id).await?;
    Ok(Json(full(&s, &u, r).await?))
}

#[derive(Deserialize, Default)]
struct Words {
    #[serde(default)]
    text: String,
}

async fn say(s: &AppState, u: &User, id: i64, text: &str) -> Result<(), ApiError> {
    let text = cut(text, 4000);
    if text.is_empty() {
        return Ok(());
    }
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM bug_comments WHERE report_id = ?").bind(id).fetch_one(&s.db).await?;
    if n >= 100 {
        return Err(ApiError::BadRequest("this report is full: make a new one".into()));
    }
    sqlx::query("INSERT INTO bug_comments (report_id, user_name, text, at) VALUES (?, ?, ?, ?)")
        .bind(id)
        .bind(&u.name)
        .bind(text)
        .bind(now())
        .execute(&s.db)
        .await?;
    Ok(())
}

async fn comment(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>, Json(w): Json<Words>) -> Result<Json<Report>, ApiError> {
    allowed(&s, &u, id).await?;
    if w.text.trim().is_empty() {
        return Err(ApiError::BadRequest("write something first".into()));
    }
    say(&s, &u, id, &w.text).await?;
    let r = allowed(&s, &u, id).await?;
    Ok(Json(full(&s, &u, r).await?))
}

async fn close(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>) -> Result<Json<Report>, ApiError> {
    allowed(&s, &u, id).await?;
    sqlx::query("UPDATE bug_reports SET closed_at = ? WHERE id = ?").bind(now()).bind(id).execute(&s.db).await?;
    let r = allowed(&s, &u, id).await?;
    Ok(Json(full(&s, &u, r).await?))
}

/// "Still broken": back on the list, with what is still wrong.
async fn reopen(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>, Json(w): Json<Words>) -> Result<Json<Report>, ApiError> {
    allowed(&s, &u, id).await?;
    say(&s, &u, id, &w.text).await?;
    sqlx::query("UPDATE bug_reports SET closed_at = NULL, reopened_at = ? WHERE id = ?")
        .bind(now())
        .bind(id)
        .execute(&s.db)
        .await?;
    let r = allowed(&s, &u, id).await?;
    Ok(Json(full(&s, &u, r).await?))
}

async fn remove(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    allowed(&s, &u, id).await?;
    sqlx::query("DELETE FROM bug_reports WHERE id = ?").bind(id).execute(&s.db).await?;
    let _ = tokio::fs::remove_dir_all(folder(&s, id)).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- pictures ----------

/// What the file really is, by its first bytes (never by its name).
fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if b.starts_with(b"GIF8") {
        Some("gif")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// The type of a name this module made ("1.png"); None for anything else,
/// so a made-up name can't reach outside the folder.
fn picture_type(name: &str) -> Option<&'static str> {
    let (n, ext) = name.split_once('.')?;
    if n.is_empty() || n.len() > 3 || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match ext {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

#[derive(Serialize)]
struct Added {
    name: String,
}

/// The picture itself is the body.
async fn add_picture(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>, body: Bytes) -> Result<Json<Added>, ApiError> {
    allowed(&s, &u, id).await?;
    if body.len() > MAX_PICTURE {
        return Err(ApiError::BadRequest("a picture can be up to 15 MB".into()));
    }
    let ext = sniff(&body).ok_or_else(|| ApiError::BadRequest("pictures can be PNG, JPEG, WebP or GIF".into()))?;
    let have = pictures(&s, id).await;
    if have.len() >= MAX_PICTURES {
        return Err(ApiError::BadRequest(format!("a report can have {MAX_PICTURES} pictures")));
    }
    let dir = folder(&s, id);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| ApiError::Other(e.into()))?;
    let next = have.iter().filter_map(|n| n.split_once('.')?.0.parse::<u32>().ok()).max().unwrap_or(0) + 1;
    let name = format!("{next}.{ext}");
    tokio::fs::write(dir.join(&name), &body).await.map_err(|e| ApiError::Other(e.into()))?;
    Ok(Json(Added { name }))
}

async fn picture(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path((id, name)): Path<(i64, String)>) -> Result<Response, ApiError> {
    allowed(&s, &u, id).await?;
    let kind = picture_type(&name).ok_or(ApiError::NotFound)?;
    let data = tokio::fs::read(folder(&s, id).join(&name)).await.map_err(|_| ApiError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "private, max-age=86400"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(state: &str, at: &str) -> Answer {
        Answer { id: 1, state: state.into(), at: at.into(), note: "n".into() }
    }

    #[test]
    fn answers_file_reads() {
        let all: Vec<Answer> = serde_json::from_str(include_str!("bug_answers.json")).expect("bug_answers.json");
        for a in &all {
            assert!(matches!(a.state.as_str(), "looking" | "fixed" | "question" | "wontfix"), "report {}: {}", a.id, a.state);
            assert!(OffsetDateTime::parse(&a.at, &Rfc3339).is_ok(), "report {}: at", a.id);
        }
        assert_eq!(answers().len(), all.len(), "one answer per report");
    }

    #[test]
    fn states() {
        let f = answer("fixed", "2026-12-24T10:00:00Z");
        assert_eq!(state_of(None, None, None).0, "new");
        assert_eq!(state_of(None, None, Some(&f)).0, "fixed");
        assert_eq!(state_of(None, Some("2026-12-24T11:00:00.123Z"), Some(&f)).0, "reopened");
        assert_eq!(state_of(None, Some("2026-12-24T09:00:00.123Z"), Some(&f)).0, "fixed");
        assert_eq!(state_of(Some("x"), None, Some(&f)).0, "closed");
    }

    #[test]
    fn picture_names_and_types() {
        assert_eq!(picture_type("1.png"), Some("image/png"));
        for bad in ["../1.png", "1.png/..", "a.png", ".png", "1.svg", "1.html", "1.tar.png"] {
            assert_eq!(picture_type(bad), None, "{bad}");
        }
        assert_eq!(sniff(b"<svg onload=x>"), None);
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
    }
}
