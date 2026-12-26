//! The phone as a remote: a playing app tells the server what it plays
//! (every few seconds) and waits for commands; a phone lists what plays
//! for the same person (an Admin sees everyone's) and sends play, pause,
//! jumps and track changes. Kept in memory only.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/remote/players", get(players))
        .route("/api/remote/players/{device}", post(report).delete(gone))
        .route("/api/remote/players/{device}/commands", get(wait_commands))
        .route("/api/remote/players/{device}/command", post(command))
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Track {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub on: bool,
}

#[derive(Deserialize)]
struct Report {
    /// "Living room TV", shown on the phone.
    name: String,
    kind: String,
    id: i64,
    title: String,
    subtitle: Option<String>,
    poster_url: Option<String>,
    pos: f64,
    duration: Option<f64>,
    playing: bool,
    #[serde(default)]
    audio: Vec<Track>,
    #[serde(default)]
    subs: Vec<Track>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Command {
    /// play | pause | toggle | seek (value = seconds) | jump (value = ± seconds)
    /// | audio (track id) | sub (track id, "" = off) | stop
    pub cmd: String,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
}

struct Player {
    user_id: i64,
    user_name: String,
    report: Report,
    at: Instant,
    queue: Vec<Command>,
    wake: Arc<Notify>,
}

static PLAYERS: LazyLock<Mutex<HashMap<String, Player>>> = LazyLock::new(Default::default);

#[derive(Serialize)]
struct Playing {
    device: String,
    name: String,
    who: String,
    kind: String,
    id: i64,
    title: String,
    subtitle: Option<String>,
    poster_url: Option<String>,
    /// Where it is now (moved on since the last report while playing).
    pos: f64,
    duration: Option<f64>,
    playing: bool,
    audio: Vec<Track>,
    subs: Vec<Track>,
}

fn fresh(p: &Player) -> bool {
    p.at.elapsed() < Duration::from_secs(20)
}

async fn players(CurrentUser(u, _): CurrentUser) -> Json<Vec<Playing>> {
    let mut map = PLAYERS.lock().unwrap();
    map.retain(|_, p| p.at.elapsed() < Duration::from_secs(600));
    let mut out: Vec<Playing> = map
        .iter()
        .filter(|(_, p)| fresh(p) && (p.user_id == u.id || u.is_admin))
        .map(|(d, p)| {
            let r = &p.report;
            Playing {
                device: d.clone(),
                name: r.name.clone(),
                who: p.user_name.clone(),
                kind: r.kind.clone(),
                id: r.id,
                title: r.title.clone(),
                subtitle: r.subtitle.clone(),
                poster_url: r.poster_url.clone(),
                pos: if r.playing { r.pos + p.at.elapsed().as_secs_f64() } else { r.pos },
                duration: r.duration,
                playing: r.playing,
                audio: r.audio.clone(),
                subs: r.subs.clone(),
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Json(out)
}

async fn report(CurrentUser(u, _): CurrentUser, Path(device): Path<String>, Json(r): Json<Report>) -> StatusCode {
    if device.len() > 64 {
        return StatusCode::BAD_REQUEST;
    }
    let mut map = PLAYERS.lock().unwrap();
    let p = map.entry(device).or_insert_with(|| Player {
        user_id: u.id,
        user_name: u.name.clone(),
        report: Report { name: String::new(), kind: String::new(), id: 0, title: String::new(), subtitle: None, poster_url: None, pos: 0.0, duration: None, playing: false, audio: vec![], subs: vec![] },
        at: Instant::now(),
        queue: vec![],
        wake: Arc::new(Notify::new()),
    });
    p.user_id = u.id;
    p.user_name = u.name.clone();
    p.report = r;
    p.at = Instant::now();
    StatusCode::NO_CONTENT
}

async fn gone(CurrentUser(u, _): CurrentUser, Path(device): Path<String>) -> StatusCode {
    let mut map = PLAYERS.lock().unwrap();
    if map.get(&device).is_some_and(|p| p.user_id == u.id) {
        if let Some(p) = map.remove(&device) {
            p.wake.notify_one();
        }
    }
    StatusCode::NO_CONTENT
}

/// The playing app waits here (up to 25 s) for what the phone asks.
async fn wait_commands(CurrentUser(u, _): CurrentUser, Path(device): Path<String>) -> Result<Json<Vec<Command>>, ApiError> {
    let take = || {
        let mut map = PLAYERS.lock().unwrap();
        match map.get_mut(&device) {
            Some(p) if p.user_id == u.id => Ok((std::mem::take(&mut p.queue), p.wake.clone())),
            _ => Err(ApiError::NotFound),
        }
    };
    let (now, wake) = take()?;
    if !now.is_empty() {
        return Ok(Json(now));
    }
    let _ = tokio::time::timeout(Duration::from_secs(25), wake.notified()).await;
    Ok(Json(take().map(|x| x.0).unwrap_or_default()))
}

async fn command(CurrentUser(u, _): CurrentUser, Path(device): Path<String>, Json(c): Json<Command>) -> Result<StatusCode, ApiError> {
    let mut map = PLAYERS.lock().unwrap();
    let p = map.get_mut(&device).filter(|p| fresh(p)).ok_or(ApiError::NotFound)?;
    if p.user_id != u.id && !u.is_admin {
        return Err(ApiError::Forbidden);
    }
    // What the phone shows changes at once, before the player's next report.
    match c.cmd.as_str() {
        "play" => p.report.playing = true,
        "pause" => p.report.playing = false,
        _ => {}
    }
    if p.queue.len() < 20 {
        p.queue.push(c);
    }
    p.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}
