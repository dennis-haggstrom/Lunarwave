//! Watch together: one person starts a party from the player and gets a
//! four-digit code; others type it in and their players follow along.
//! Play, pause and jumps from anyone go to everyone (Server-Sent Events).
//! Rooms live in memory and disappear after six quiet hours.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::Path;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;

struct Room {
    kind: String,
    id: i64,
    pos: f64,
    playing: bool,
    /// When `pos` was true.
    at: Instant,
    by: String,
    host: String,
    host_id: i64,
    tx: broadcast::Sender<String>,
    touched: Instant,
}

/// Watch parties one person can have open.
const ROOMS_EACH: usize = 5;

static ROOMS: LazyLock<Mutex<HashMap<String, Room>>> = LazyLock::new(Default::default);

#[derive(Serialize)]
struct State {
    code: String,
    kind: String,
    id: i64,
    /// Where it is now (already moved on by the time since the last change).
    pos: f64,
    playing: bool,
    /// Which player made the last change (so it doesn't follow itself).
    by: String,
    host: String,
    watching: usize,
}

fn state(code: &str, r: &Room) -> State {
    let pos = if r.playing { r.pos + r.at.elapsed().as_secs_f64() } else { r.pos };
    State {
        code: code.to_string(),
        kind: r.kind.clone(),
        id: r.id,
        pos,
        playing: r.playing,
        by: r.by.clone(),
        host: r.host.clone(),
        watching: r.tx.receiver_count(),
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/together", post(create))
        .route("/api/together/{code}", get(get_room).post(update))
        .route("/api/together/{code}/events", get(events))
}

#[derive(Deserialize)]
struct NewRoom {
    kind: String,
    id: i64,
    pos: f64,
    playing: bool,
    client: String,
}

async fn create(CurrentUser(me, _): CurrentUser, Json(b): Json<NewRoom>) -> Result<Json<State>, ApiError> {
    if b.kind != "movie" && b.kind != "episode" {
        return Err(ApiError::BadRequest("kind must be movie or episode".into()));
    }
    let mut rooms = ROOMS.lock().unwrap();
    rooms.retain(|_, r| r.touched.elapsed() < Duration::from_secs(6 * 3600));
    // A few each: starting one more closes this person's quietest one.
    while rooms.values().filter(|r| r.host_id == me.id).count() >= ROOMS_EACH {
        let oldest = rooms
            .iter()
            .filter(|(_, r)| r.host_id == me.id)
            .min_by_key(|(_, r)| (r.tx.receiver_count() > 0, r.touched))
            .map(|(c, _)| c.clone());
        oldest.and_then(|c| rooms.remove(&c));
    }
    if rooms.len() >= 1000 {
        return Err(ApiError::BadRequest("too many watch parties are open, try again later".into()));
    }
    let mut code;
    loop {
        code = format!("{:04}", rand_u32() % 10_000);
        if !rooms.contains_key(&code) {
            break;
        }
    }
    let (tx, _) = broadcast::channel(32);
    let r = Room {
        kind: b.kind,
        id: b.id,
        pos: b.pos.max(0.0),
        playing: b.playing,
        at: Instant::now(),
        by: b.client,
        host: me.name.clone(),
        host_id: me.id,
        tx,
        touched: Instant::now(),
    };
    let s = state(&code, &r);
    rooms.insert(code, r);
    Ok(Json(s))
}

fn rand_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.finish() as u32
}

async fn get_room(_: CurrentUser, Path(code): Path<String>) -> Result<Json<State>, ApiError> {
    let rooms = ROOMS.lock().unwrap();
    let r = rooms.get(&code).ok_or(ApiError::NotFound)?;
    Ok(Json(state(&code, r)))
}

#[derive(Deserialize)]
struct Change {
    pos: f64,
    playing: bool,
    client: String,
    /// Moving on to another film or episode (next episode).
    kind: Option<String>,
    id: Option<i64>,
}

async fn update(_: CurrentUser, Path(code): Path<String>, Json(c): Json<Change>) -> Result<Json<State>, ApiError> {
    let mut rooms = ROOMS.lock().unwrap();
    let r = rooms.get_mut(&code).ok_or(ApiError::NotFound)?;
    r.pos = c.pos.max(0.0);
    r.playing = c.playing;
    r.at = Instant::now();
    r.by = c.client;
    r.touched = Instant::now();
    if let (Some(k), Some(id)) = (c.kind, c.id) {
        r.kind = k;
        r.id = id;
    }
    let s = state(&code, r);
    if let Ok(j) = serde_json::to_string(&s) {
        let _ = r.tx.send(j);
    }
    Ok(Json(s))
}

/// The room's state now, then every change as it happens.
async fn events(_: CurrentUser, Path(code): Path<String>) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let (first, rx) = {
        let rooms = ROOMS.lock().unwrap();
        let r = rooms.get(&code).ok_or(ApiError::NotFound)?;
        (serde_json::to_string(&state(&code, r)).unwrap_or_default(), r.tx.subscribe())
    };
    let stream = futures_util::stream::unfold((Some(first), rx), |(first, mut rx)| async move {
        if let Some(f) = first {
            return Some((Ok(Event::default().data(f)), (None, rx)));
        }
        loop {
            match rx.recv().await {
                Ok(msg) => return Some((Ok(Event::default().data(msg)), (None, rx))),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}
