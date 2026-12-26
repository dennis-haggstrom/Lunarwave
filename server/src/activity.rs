//! What happens on the server: an activity log (web Activity page), alerts
//! for the Admin's phone, live updates for the web pages (server-sent
//! events), a health check every ten minutes, and watch-time stats.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::get;
use axum::{Json, Router};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::auth::{AdminUser, CurrentUser};
use crate::error::ApiError;
use crate::{AppState, now};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/activity", get(list))
        .route("/api/admin/events", get(events))
        .route("/api/admin/stats", get(stats))
        .route("/api/alerts", get(alerts))
        .route("/api/me/history", get(my_history))
}

/// Everything the web pages may want to hear about, as JSON lines.
static EVENTS: LazyLock<broadcast::Sender<String>> = LazyLock::new(|| broadcast::channel(256).0);

/// Something changed that a page shows ("jobs", "streams", "subtitles",
/// "requests"…). Repeats within a second are dropped.
pub fn changed(what: &str) {
    static LAST: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
    {
        let mut last = LAST.lock().unwrap();
        if last.get(what).is_some_and(|t| t.elapsed() < Duration::from_millis(1000)) {
            return;
        }
        last.insert(what.to_string(), Instant::now());
    }
    let _ = EVENTS.send(serde_json::json!({ "type": "changed", "what": what }).to_string());
}

#[derive(Serialize, sqlx::FromRow, Clone)]
pub struct Entry {
    pub id: i64,
    pub at: String,
    pub level: String,
    pub kind: String,
    pub text: String,
}

/// Write one line to the activity log (and tell open web pages).
pub async fn log(db: &SqlitePool, kind: &str, text: impl Into<String>) {
    write(db, "info", kind, text.into()).await;
}

/// Like [log], and the Admin's phone shows it as a notification.
pub async fn alert(db: &SqlitePool, kind: &str, text: impl Into<String>) {
    let text = text.into();
    tracing::warn!("alert: {text}");
    write(db, "alert", kind, text).await;
}

async fn write(db: &SqlitePool, level: &str, kind: &str, text: String) {
    let at = now();
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO activity (at, level, kind, text) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(&at)
    .bind(level)
    .bind(kind)
    .bind(&text)
    .fetch_one(db)
    .await;
    if let Ok(id) = id {
        let e = Entry { id, at, level: level.into(), kind: kind.into(), text };
        let _ = EVENTS.send(serde_json::json!({ "type": "activity", "entry": e }).to_string());
        // Keep a year or 20 000 lines, whichever is less.
        if id % 500 == 0 {
            let _ = sqlx::query(
                "DELETE FROM activity WHERE id < ? - 20000 OR at < strftime('%Y-%m-%dT%H:%M:%S', 'now', '-365 days')",
            )
            .bind(id)
            .execute(db)
            .await;
        }
    }
}

#[derive(Deserialize)]
struct ListQuery {
    /// Older than this id (paging back).
    before: Option<i64>,
    kind: Option<String>,
    q: Option<String>,
    limit: Option<i64>,
}

async fn list(
    State(s): State<AppState>,
    _: AdminUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<Vec<Entry>>, ApiError> {
    let like = q.q.as_deref().filter(|t| !t.trim().is_empty()).map(|t| format!("%{}%", t.trim()));
    let rows = sqlx::query_as::<_, Entry>(
        "SELECT id, at, level, kind, text FROM activity \
         WHERE (? IS NULL OR id < ?) AND (? IS NULL OR kind = ? OR (? = 'alert' AND level = 'alert')) AND (? IS NULL OR text LIKE ?) \
         ORDER BY id DESC LIMIT ?",
    )
    .bind(q.before)
    .bind(q.before)
    .bind(&q.kind)
    .bind(&q.kind)
    .bind(&q.kind)
    .bind(&like)
    .bind(&like)
    .bind(q.limit.unwrap_or(100).clamp(1, 500))
    .fetch_all(&s.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct AlertQuery {
    after: Option<i64>,
}

/// New alerts for the Admin's phone (it asks every 15 minutes). Without
/// `after`, only the newest id, so a new phone doesn't get old alerts.
async fn alerts(
    State(s): State<AppState>,
    _: AdminUser,
    Query(q): Query<AlertQuery>,
) -> Result<Json<Vec<Entry>>, ApiError> {
    let Some(after) = q.after else {
        let rows = sqlx::query_as::<_, Entry>(
            "SELECT id, at, level, kind, '' AS text FROM activity ORDER BY id DESC LIMIT 1",
        )
        .fetch_all(&s.db)
        .await?;
        return Ok(Json(rows));
    };
    let rows = sqlx::query_as::<_, Entry>(
        "SELECT id, at, level, kind, text FROM activity WHERE level = 'alert' AND id > ? ORDER BY id LIMIT 20",
    )
    .bind(after)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(rows))
}

/// An event about something in the activity log, in Swedish.
fn in_swedish(msg: String) -> String {
    let Ok(mut e) = serde_json::from_str::<serde_json::Value>(&msg) else { return msg };
    if let Some(text) = e.pointer_mut("/entry/text") {
        *text = crate::words::swedish(text.as_str().unwrap_or_default()).into();
    }
    e.to_string()
}

/// Live updates for the web pages. EventSource can't send headers, so the
/// sign-in token comes as `?token=`.
async fn events(AdminUser(me): AdminUser) -> Sse<impl Stream<Item = Result<Event, std::convert::Infallible>>> {
    let rx = EVENTS.subscribe();
    let swedish = me.lang.as_deref() == Some("sv");
    let stream = futures_util::stream::unfold(rx, move |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(msg) => return Some((Ok(Event::default().data(if swedish { in_swedish(msg) } else { msg })), rx)),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
}

// ---------- watch time ----------

/// Add the seconds watched since the last progress save (the apps save
/// every 10 seconds; jumps and pauses don't count).
pub async fn add_watch(db: &SqlitePool, user_id: i64, kind: &str, item_id: i64, secs: f64) {
    if !(secs > 0.0 && secs <= 60.0) {
        return;
    }
    let day = crate::day::today().to_string();
    let _ = sqlx::query(
        "INSERT INTO watch_time (user_id, day, kind, item_id, secs) VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(user_id, day, kind, item_id) DO UPDATE SET secs = secs + excluded.secs",
    )
    .bind(user_id)
    .bind(day)
    .bind(kind)
    .bind(item_id)
    .bind(secs)
    .execute(db)
    .await;
}

#[derive(Serialize)]
struct Stats {
    people: Vec<PersonStats>,
    /// Hours watched per day, the last 14 days (oldest first).
    days: Vec<(String, f64)>,
    top: Vec<TopItem>,
}

#[derive(Serialize, sqlx::FromRow)]
struct PersonStats {
    name: String,
    week_hours: f64,
    month_hours: f64,
    last_title: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct TopItem {
    title: String,
    kind: String,
    hours: f64,
    people: i64,
}

const TITLE: &str = "CASE w.kind WHEN 'movie' THEN (SELECT title FROM movies WHERE id = w.item_id) \
    ELSE (SELECT s.title FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id = w.item_id) END";

async fn stats(State(s): State<AppState>, _: AdminUser) -> Result<Json<Stats>, ApiError> {
    let people = sqlx::query_as::<_, PersonStats>(&format!(
        "SELECT u.name, \
           COALESCE((SELECT SUM(secs) FROM watch_time WHERE user_id = u.id AND day >= ?1), 0) / 3600.0 AS week_hours, \
           COALESCE((SELECT SUM(secs) FROM watch_time WHERE user_id = u.id AND day >= ?2), 0) / 3600.0 AS month_hours, \
           (SELECT {TITLE} FROM watch_time w WHERE w.user_id = u.id ORDER BY w.day DESC, w.rowid DESC LIMIT 1) AS last_title \
         FROM users u ORDER BY week_hours DESC, u.name"
    ))
    .bind(crate::day::days_ago(6))
    .bind(crate::day::days_ago(29))
    .fetch_all(&s.db)
    .await?;
    let per_day: Vec<(String, f64)> = sqlx::query_as(
        "SELECT day, SUM(secs) / 3600.0 FROM watch_time WHERE day >= ? GROUP BY day",
    )
    .bind(crate::day::days_ago(13))
    .fetch_all(&s.db)
    .await?;
    let today = crate::day::today();
    let days = (0..14)
        .rev()
        .map(|back| {
            let d = (today - time::Duration::days(back)).to_string();
            let h = per_day.iter().find(|(x, _)| *x == d).map(|x| x.1).unwrap_or(0.0);
            (d, h)
        })
        .collect();
    let top = sqlx::query_as::<_, TopItem>(&format!(
        "SELECT title, kind, SUM(h) AS hours, COUNT(DISTINCT user_id) AS people FROM \
           (SELECT {TITLE} AS title, CASE w.kind WHEN 'movie' THEN 'film' ELSE 'show' END AS kind, w.secs / 3600.0 AS h, w.user_id \
            FROM watch_time w WHERE w.day >= ?) \
         WHERE title IS NOT NULL GROUP BY title, kind ORDER BY hours DESC LIMIT 6"
    ))
    .bind(crate::day::days_ago(29))
    .fetch_all(&s.db)
    .await?;
    Ok(Json(Stats { people, days, top }))
}

#[derive(Serialize, sqlx::FromRow)]
struct HistoryItem {
    day: String,
    kind: String,
    item_id: i64,
    title: Option<String>,
    minutes: f64,
}

/// Your own history: what you watched, per day, newest first.
async fn my_history(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
) -> Result<Json<Vec<HistoryItem>>, ApiError> {
    let rows = sqlx::query_as::<_, HistoryItem>(&format!(
        "SELECT w.day, w.kind, w.item_id, {TITLE} AS title, w.secs / 60.0 AS minutes FROM watch_time w \
         WHERE w.user_id = ? ORDER BY w.day DESC, w.rowid DESC LIMIT 200"
    ))
    .bind(me.id)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(rows))
}

// ---------- health check ----------

/// Every ten minutes: disks nearly full, Radarr/Sonarr not answering,
/// conversions failing. Each problem alerts once (and says when it's over).
pub async fn health_forever(s: AppState) {
    tokio::time::sleep(Duration::from_secs(120)).await;
    let mut down: HashMap<&'static str, u32> = HashMap::new();
    let mut told: HashMap<String, Instant> = HashMap::new();
    let mut tell = |key: String, every: Duration| -> bool {
        if told.get(&key).is_some_and(|t| t.elapsed() < every) {
            return false;
        }
        told.insert(key, Instant::now());
        true
    };
    loop {
        // Disks.
        let dirs = s
            .config
            .movie_dirs
            .iter()
            .map(|d| ("Films", d))
            .chain(s.config.show_dirs.iter().map(|d| ("Shows", d)))
            .chain(std::iter::once(("Server data", &s.config.data_dir)));
        for (name, dir) in dirs {
            if let Some((total, free)) = crate::api_admin::disk(dir).await {
                let gb = free as f64 / 1e9;
                if total > 0 && gb < 10.0 && tell(format!("disk {name}"), Duration::from_secs(12 * 3600)) {
                    alert(&s.db, "health", format!("The disk for {name} is nearly full: {gb:.0} GB free.")).await;
                }
            }
        }
        // Radarr and Sonarr.
        for (name, client) in [("Radarr", &s.radarr), ("Sonarr", &s.sonarr)] {
            let Some(c) = client else { continue };
            let ok = tokio::time::timeout(Duration::from_secs(20), c.check()).await.is_ok_and(|r| r.is_ok());
            let n = down.entry(name).or_default();
            if ok {
                if *n >= 2 {
                    log(&s.db, "health", format!("{name} answers again.")).await;
                }
                *n = 0;
            } else {
                *n += 1;
                // Twice in a row (20 minutes), so a restart doesn't alert.
                if *n == 2 {
                    alert(&s.db, "health", format!("{name} isn't answering. Requests can't reach it.")).await;
                }
            }
        }
        // Conversions.
        let failed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM jobs WHERE status = 'failed' AND finished_at >= strftime('%Y-%m-%dT%H:%M:%S', 'now', '-1 hour')",
        )
        .fetch_one(&s.db)
        .await
        .unwrap_or(0);
        if failed >= 3 && tell("jobs".into(), Duration::from_secs(6 * 3600)) {
            alert(&s.db, "health", format!("{failed} conversions failed in the last hour. See Processing › History.")).await;
        }
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}

/// While something runs (a conversion job, a stream being converted, a
/// subtitle fix), open web pages hear about it every 3 seconds, so their
/// progress bars move without the page asking.
pub async fn pulse_forever(s: AppState) {
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        if EVENTS.receiver_count() == 0 {
            continue;
        }
        let jobs = !s.processing.live.lock().await.is_empty();
        let streams = !crate::media::live_streams().is_empty();
        let fixes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subtitle_fixes WHERE status = 'running'")
            .fetch_one(&s.db)
            .await
            .unwrap_or(0);
        if jobs || streams || fixes > 0 {
            let _ = EVENTS.send(
                serde_json::json!({ "type": "pulse", "jobs": jobs, "streams": streams, "subtitles": fixes > 0 }).to_string(),
            );
        }
    }
}
