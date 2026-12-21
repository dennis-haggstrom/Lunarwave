//! The Keeper's overview for the web page: what the server holds, how it
//! converts, disk space, and who is watching right now.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::AppState;
use crate::auth::{AdminUser, User};
use crate::error::ApiError;

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/overview", get(overview))
        .route("/api/admin/backup", axum::routing::post(backup_now))
}

static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Call once at start so uptime counts from then.
pub fn mark_started() {
    LazyLock::force(&STARTED);
}

struct Playing {
    user: String,
    kind: &'static str,
    id: i64,
    position: f64,
    duration: Option<f64>,
    seen: Instant,
}

static PLAYING: LazyLock<Mutex<HashMap<i64, Playing>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The apps save progress every 10 seconds while playing: that is how we
/// know who is watching what.
/// Returns the seconds watched since the last save of the same item.
pub fn note_playing(
    user: &User,
    kind: &'static str,
    id: i64,
    position: f64,
    duration: Option<f64>,
) -> f64 {
    let mut map = PLAYING.lock().unwrap();
    let watched = match map.get(&user.id) {
        Some(p) if p.kind == kind && p.id == id && p.seen.elapsed() < Duration::from_secs(90) => {
            let d = position - p.position;
            // Not more than the time that passed (a jump forward isn't watching).
            if d > 0.0 && d <= p.seen.elapsed().as_secs_f64() + 5.0 { d } else { 0.0 }
        }
        _ => 0.0,
    };
    map.insert(
        user.id,
        Playing {
            user: user.name.clone(),
            kind,
            id,
            position,
            duration,
            seen: Instant::now(),
        },
    );
    watched
}

#[derive(Serialize)]
struct Watching {
    user: String,
    title: String,
    kind: &'static str,
    position: f64,
    duration: Option<f64>,
}

#[derive(Serialize)]
struct Disk {
    name: String,
    total_bytes: u64,
    free_bytes: u64,
}

#[derive(Serialize)]
struct Counts {
    films: i64,
    shows: i64,
    episodes: i64,
    channels: i64,
    people: i64,
    requests_waiting: i64,
}

#[derive(Serialize)]
struct Overview {
    version: &'static str,
    uptime_secs: u64,
    converter: &'static str,
    counts: Counts,
    disks: Vec<Disk>,
    watching: Vec<Watching>,
    radarr: bool,
    sonarr: bool,
    tmdb: bool,
    health: Health,
}

#[derive(Serialize)]
struct Health {
    /// Processing jobs that failed in the last 24 hours.
    failed_24h: i64,
    waiting: i64,
    running: i64,
    last_backup: Option<crate::backup::BackupInfo>,
    backups: usize,
}

async fn count(s: &AppState, sql: &str) -> i64 {
    sqlx::query_as::<_, (i64,)>(sql)
        .fetch_one(&s.db)
        .await
        .map(|r| r.0)
        .unwrap_or(0)
}

/// Total and free bytes of the disk a folder is on, from `df`.
pub(crate) async fn disk(path: &std::path::Path) -> Option<(u64, u64)> {
    let out = tokio::process::Command::new("df")
        .arg("-kP")
        .arg(path)
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    let total: u64 = cols.get(1)?.parse().ok()?;
    let free: u64 = cols.get(3)?.parse().ok()?;
    Some((total * 1024, free * 1024))
}

async fn overview(State(s): State<AppState>, _: AdminUser) -> ApiResult<Overview> {
    let counts = Counts {
        films: count(&s, "SELECT COUNT(*) FROM movies WHERE missing = 0").await,
        shows: count(&s, "SELECT COUNT(*) FROM shows WHERE missing = 0").await,
        episodes: count(&s, "SELECT COUNT(*) FROM episodes WHERE missing = 0").await,
        channels: count(&s, "SELECT COUNT(*) FROM channels WHERE missing = 0").await,
        people: count(&s, "SELECT COUNT(*) FROM users").await,
        requests_waiting: count(
            &s,
            "SELECT COUNT(*) FROM requests WHERE status IN ('requested','sent')",
        )
        .await,
    };
    let mut disks = Vec::new();
    let mut seen = Vec::new();
    let named = s
        .config
        .movie_dirs
        .iter()
        .map(|d| ("Films", d))
        .chain(s.config.show_dirs.iter().map(|d| ("Shows", d)))
        .chain(std::iter::once(("Server data", &s.config.data_dir)));
    for (name, dir) in named {
        if let Some((total, free)) = disk(dir).await {
            // Unraid user shares can sit on one pool: show each disk once.
            if seen.contains(&(total, free)) {
                continue;
            }
            seen.push((total, free));
            disks.push(Disk {
                name: name.into(),
                total_bytes: total,
                free_bytes: free,
            });
        }
    }
    let playing: Vec<(String, &'static str, i64, f64, Option<f64>)> = {
        let mut map = PLAYING.lock().unwrap();
        map.retain(|_, p| p.seen.elapsed() < Duration::from_secs(40));
        map.values()
            .map(|p| (p.user.clone(), p.kind, p.id, p.position, p.duration))
            .collect()
    };
    let mut watching = Vec::new();
    for (user, kind, id, position, duration) in playing {
        let title: Option<(String,)> = if kind == "movie" {
            sqlx::query_as("SELECT title FROM movies WHERE id = ?")
                .bind(id)
                .fetch_optional(&s.db)
                .await?
        } else {
            sqlx::query_as(
                "SELECT s.title || ' · S' || e.season || 'E' || e.episode FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id = ?",
            )
            .bind(id)
            .fetch_optional(&s.db)
            .await?
        };
        watching.push(Watching {
            user,
            title: title.map(|t| t.0).unwrap_or_else(|| "Something".into()),
            kind,
            position,
            duration,
        });
    }
    Ok(Json(Overview {
        version: env!("CARGO_PKG_VERSION"),
        uptime_secs: STARTED.elapsed().as_secs(),
        converter: crate::media::hardware(&s.config).label(),
        counts,
        disks,
        watching,
        radarr: s.radarr.is_some(),
        sonarr: s.sonarr.is_some(),
        tmdb: s.tmdb.is_some(),
        health: {
            let backups = crate::backup::list(&s);
            Health {
                failed_24h: count(
                    &s,
                    "SELECT COUNT(*) FROM jobs WHERE status = 'failed' AND finished_at >= strftime('%Y-%m-%dT%H:%M:%S', 'now', '-1 day')",
                )
                .await,
                waiting: count(&s, "SELECT COUNT(*) FROM jobs WHERE status = 'queued'").await,
                running: count(&s, "SELECT COUNT(*) FROM jobs WHERE status = 'running'").await,
                last_backup: backups.first().cloned(),
                backups: backups.len(),
            }
        },
    }))
}

/// "Back up now" on the web overview.
async fn backup_now(
    State(s): State<AppState>,
    _: AdminUser,
) -> ApiResult<Option<crate::backup::BackupInfo>> {
    Ok(Json(crate::backup::make(&s).await?))
}
