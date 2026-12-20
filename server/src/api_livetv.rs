//! Live TV for the apps: channels, now and next, the guide, favourites,
//! and the stream itself, relayed so the provider login stays here.

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::auth::{AdminUser, CurrentUser};
use crate::error::ApiError;
use crate::{AppState, iptv, now};

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/livetv/settings",
            get(get_settings).put(put_settings).delete(delete_settings),
        )
        .route("/api/livetv/refresh", post(refresh))
        .route("/api/livetv/channels", get(channels))
        .route("/api/livetv/guide", get(guide))
        .route("/api/livetv/countries", axum::routing::put(set_countries))
        .route("/api/livetv/channels/{id}/favourite", post(favourite))
        .route("/api/livetv/channels/{id}/stream", get(stream))
}

fn unix_now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[derive(Serialize)]
struct Settings {
    configured: bool,
    mode: Option<String>,
    m3u_url: Option<String>,
    xmltv_url: Option<String>,
    xtream_server: Option<String>,
    xtream_user: Option<String>,
    has_password: bool,
    last_refresh: Option<String>,
    last_error: Option<String>,
    channel_count: i64,
    programme_count: i64,
}

#[derive(sqlx::FromRow)]
struct SourceRow {
    mode: String,
    m3u_url: Option<String>,
    xmltv_url: Option<String>,
    xtream_server: Option<String>,
    xtream_user: Option<String>,
    xtream_pass: Option<String>,
    last_refresh: Option<String>,
    last_error: Option<String>,
}

async fn settings(s: &AppState) -> Result<Settings, ApiError> {
    let row: Option<SourceRow> = sqlx::query_as(
        "SELECT mode, m3u_url, xmltv_url, xtream_server, xtream_user, xtream_pass, last_refresh, last_error FROM iptv_source WHERE id = 1",
    )
    .fetch_optional(&s.db)
    .await?;
    let (channel_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM channels WHERE missing = 0")
            .fetch_one(&s.db)
            .await?;
    let (programme_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM programmes")
        .fetch_one(&s.db)
        .await?;
    Ok(match row {
        None => Settings {
            configured: false,
            mode: None,
            m3u_url: None,
            xmltv_url: None,
            xtream_server: None,
            xtream_user: None,
            has_password: false,
            last_refresh: None,
            last_error: None,
            channel_count,
            programme_count,
        },
        Some(r) => Settings {
            configured: true,
            mode: Some(r.mode),
            m3u_url: r.m3u_url,
            xmltv_url: r.xmltv_url,
            xtream_server: r.xtream_server,
            xtream_user: r.xtream_user,
            has_password: r.xtream_pass.is_some_and(|p| !p.is_empty()),
            last_refresh: r.last_refresh,
            last_error: r.last_error,
            channel_count,
            programme_count,
        },
    })
}

async fn get_settings(State(s): State<AppState>, AdminUser(_): AdminUser) -> ApiResult<Settings> {
    Ok(Json(settings(&s).await?))
}

#[derive(Deserialize)]
struct NewSettings {
    mode: String,
    m3u_url: Option<String>,
    xmltv_url: Option<String>,
    xtream_server: Option<String>,
    xtream_user: Option<String>,
    /// Left out or empty: keep the saved password.
    xtream_pass: Option<String>,
}

fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Saves the provider and loads channels and guide in the background.
async fn put_settings(
    State(s): State<AppState>,
    AdminUser(_): AdminUser,
    Json(b): Json<NewSettings>,
) -> ApiResult<Settings> {
    let mode = match b.mode.as_str() {
        "m3u" | "xtream" => b.mode.clone(),
        _ => return Err(ApiError::BadRequest("mode must be m3u or xtream".into())),
    };
    let (m3u, xmltv, server, user) = (
        clean(b.m3u_url),
        clean(b.xmltv_url),
        clean(b.xtream_server),
        clean(b.xtream_user),
    );
    if mode == "m3u" && m3u.is_none() {
        return Err(ApiError::BadRequest("add the playlist (M3U) link".into()));
    }
    if mode == "xtream" && (server.is_none() || user.is_none()) {
        return Err(ApiError::BadRequest(
            "add the Xtream server and username".into(),
        ));
    }
    let pass = b.xtream_pass.filter(|p| !p.is_empty());
    sqlx::query(
        "INSERT INTO iptv_source (id, mode, m3u_url, xmltv_url, xtream_server, xtream_user, xtream_pass, updated_at) \
         VALUES (1, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET mode = excluded.mode, m3u_url = excluded.m3u_url, \
         xmltv_url = excluded.xmltv_url, xtream_server = excluded.xtream_server, xtream_user = excluded.xtream_user, \
         xtream_pass = COALESCE(excluded.xtream_pass, iptv_source.xtream_pass), updated_at = excluded.updated_at, last_error = NULL",
    )
    .bind(&mode)
    .bind(m3u)
    .bind(xmltv)
    .bind(server)
    .bind(user)
    .bind(pass)
    .bind(now())
    .execute(&s.db)
    .await?;
    tracing::info!("live TV source saved ({mode})");
    let bg = s.clone();
    tokio::spawn(async move {
        if let Err(e) = iptv::refresh(&bg).await {
            tracing::warn!("live TV refresh: {e:#}");
        }
    });
    Ok(Json(settings(&s).await?))
}

async fn delete_settings(
    State(s): State<AppState>,
    AdminUser(_): AdminUser,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM iptv_source")
        .execute(&s.db)
        .await?;
    sqlx::query("DELETE FROM programmes").execute(&s.db).await?;
    sqlx::query("DELETE FROM channels").execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh(State(s): State<AppState>, AdminUser(_): AdminUser) -> ApiResult<Settings> {
    if let Err(e) = iptv::refresh(&s).await {
        tracing::warn!("live TV refresh: {e:#}");
    }
    Ok(Json(settings(&s).await?))
}

#[derive(Serialize, Clone, sqlx::FromRow)]
pub struct Prog {
    #[serde(skip)]
    pub epg_id: String,
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub descr: Option<String>,
    pub category: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Channel {
    pub id: i64,
    pub number: i64,
    pub name: String,
    pub group_name: Option<String>,
    pub logo: Option<String>,
    #[serde(skip)]
    pub epg_id: Option<String>,
    pub favourite: bool,
    pub country: Option<String>,
    #[sqlx(skip)]
    pub country_name: String,
    /// PPV or event channel: shown on its own tab.
    pub ppv: bool,
    #[sqlx(skip)]
    pub now: Option<Prog>,
    #[sqlx(skip)]
    pub next: Option<Prog>,
}

#[derive(Serialize)]
struct Country {
    code: String,
    name: String,
    flag: String,
    count: i64,
    shown: bool,
}

#[derive(Serialize)]
struct ChannelList {
    configured: bool,
    /// Every country found, with how many channels, and whether this
    /// person has chosen to see it.
    countries: Vec<Country>,
    /// True when the person picked countries (so not everything shows).
    filtered: bool,
    groups: Vec<String>,
    channels: Vec<Channel>,
}

/// The countries a person sees. Nobody has chosen yet: the server's
/// default (TV_DEFAULT_COUNTRIES, Sweden unless set). "*" = all. Empty
/// result = all.
async fn chosen_countries(s: &AppState, user: i64) -> Result<Vec<String>, sqlx::Error> {
    let rows: Vec<String> =
        sqlx::query_as::<_, (String,)>("SELECT country FROM tv_countries WHERE user_id = ?")
            .bind(user)
            .fetch_all(&s.db)
            .await?
            .into_iter()
            .map(|r| r.0)
            .collect();
    if rows.iter().any(|c| c == "*") {
        return Ok(Vec::new());
    }
    if rows.is_empty() {
        let default = std::env::var("TV_DEFAULT_COUNTRIES").unwrap_or_else(|_| "SE".into());
        return Ok(default
            .split([',', ' '])
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty() && c != "*" && c != "ALL")
            .collect());
    }
    Ok(rows)
}

/// Sort key: by country name (Other last), then group, then number.
fn sort_key(c: &Channel) -> (bool, String, String, i64) {
    let code = c.country.as_deref().unwrap_or(crate::countries::OTHER);
    (
        code == crate::countries::OTHER,
        c.country_name.clone(),
        c.group_name.clone().unwrap_or_default().to_lowercase(),
        c.number,
    )
}

/// This person's channels: only the countries they picked, sorted by country.
async fn channel_rows(s: &AppState, user: i64) -> Result<Vec<Channel>, sqlx::Error> {
    iptv::backfill_countries(&s.db).await?;
    let chosen = chosen_countries(s, user).await?;
    let mut list = sqlx::query_as::<_, Channel>(
        "SELECT c.id, c.number, c.name, c.group_name, c.logo, c.epg_id, c.country, COALESCE(c.ppv, 0) AS ppv, \
         EXISTS(SELECT 1 FROM channel_favourites f WHERE f.channel_id = c.id AND f.user_id = ?) AS favourite \
         FROM channels c WHERE c.missing = 0",
    )
    .bind(user)
    .fetch_all(&s.db)
    .await?;
    if !chosen.is_empty() {
        list.retain(|c| {
            c.favourite
                || chosen
                    .iter()
                    .any(|k| Some(k.as_str()) == c.country.as_deref())
        });
    }
    for c in &mut list {
        c.country_name =
            crate::countries::name(c.country.as_deref().unwrap_or(crate::countries::OTHER));
    }
    list.sort_by_key(sort_key);
    Ok(list)
}

async fn country_counts(s: &AppState, chosen: &[String]) -> Result<Vec<Country>, sqlx::Error> {
    let rows: Vec<(Option<String>, i64)> =
        sqlx::query_as("SELECT country, COUNT(*) FROM channels WHERE missing = 0 GROUP BY country")
            .fetch_all(&s.db)
            .await?;
    let mut out: Vec<Country> = rows
        .into_iter()
        .map(|(code, count)| {
            let code = code.unwrap_or_else(|| crate::countries::OTHER.into());
            Country {
                name: crate::countries::name(&code),
                flag: crate::countries::flag(&code),
                shown: chosen.is_empty() || chosen.contains(&code),
                code,
                count,
            }
        })
        .collect();
    out.sort_by_key(|c| (c.code == crate::countries::OTHER, c.name.clone()));
    Ok(out)
}

#[derive(Deserialize)]
struct CountryChoice {
    /// Country codes to show; empty = all.
    shown: Vec<String>,
}

async fn set_countries(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Json(b): Json<CountryChoice>,
) -> Result<StatusCode, ApiError> {
    let mut tx = s.db.begin().await?;
    sqlx::query("DELETE FROM tv_countries WHERE user_id = ?")
        .bind(me.id)
        .execute(&mut *tx)
        .await?;
    // Empty = all countries, saved as "*" so the default no longer applies.
    let shown = if b.shown.is_empty() {
        vec!["*".to_string()]
    } else {
        b.shown.clone()
    };
    for c in shown.iter().take(300) {
        sqlx::query("INSERT OR IGNORE INTO tv_countries (user_id, country) VALUES (?, ?)")
            .bind(me.id)
            .bind(c)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// All channels with what is on now and next.
async fn channels(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
) -> ApiResult<ChannelList> {
    let configured = iptv::source(&s.db).await?.is_some();
    let mut list = channel_rows(&s, me.id).await?;
    let chosen = chosen_countries(&s, me.id).await?;
    let countries = country_counts(&s, &chosen).await?;
    let t = unix_now();
    // Now and next for every channel in one query: programmes that end
    // after now, the first two per channel.
    let progs: Vec<Prog> = sqlx::query_as(
        "SELECT epg_id, start, stop, title, subtitle, descr, category FROM programmes WHERE stop > ? AND start < ? ORDER BY epg_id, start",
    )
    .bind(t)
    .bind(t + 12 * 3600)
    .fetch_all(&s.db)
    .await?;
    let mut by: std::collections::HashMap<&str, Vec<&Prog>> = std::collections::HashMap::new();
    for p in &progs {
        by.entry(p.epg_id.as_str()).or_default().push(p);
    }
    for c in &mut list {
        if let Some(ps) = c.epg_id.as_deref().and_then(|e| by.get(e)) {
            let mut it = ps.iter();
            if let Some(first) = it.next() {
                if first.start <= t {
                    c.now = Some((*first).clone());
                    c.next = it.next().map(|p| (*p).clone());
                } else {
                    c.next = Some((*first).clone());
                }
            }
        }
    }
    let mut groups: Vec<String> = Vec::new();
    for c in &list {
        if let Some(g) = &c.group_name {
            if !groups.contains(g) {
                groups.push(g.clone());
            }
        }
    }
    Ok(Json(ChannelList {
        configured,
        countries,
        filtered: !chosen.is_empty(),
        groups,
        channels: list,
    }))
}

#[derive(Deserialize)]
struct GuideQuery {
    /// Unix seconds; default: the start of the current half hour.
    from: Option<i64>,
    hours: Option<i64>,
}

#[derive(Serialize)]
struct GuideRow {
    channel_id: i64,
    programmes: Vec<Prog>,
}

#[derive(Serialize)]
struct Guide {
    from: i64,
    to: i64,
    rows: Vec<GuideRow>,
}

/// The guide grid: every channel's programmes in a window.
async fn guide(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Query(q): Query<GuideQuery>,
) -> ApiResult<Guide> {
    let t = unix_now();
    let from = q.from.unwrap_or(t - t.rem_euclid(1800));
    let to = from + q.hours.unwrap_or(6).clamp(1, 48) * 3600;
    let list = channel_rows(&s, me.id).await?;
    let progs: Vec<Prog> = sqlx::query_as(
        "SELECT epg_id, start, stop, title, subtitle, descr, category FROM programmes WHERE stop > ? AND start < ? ORDER BY epg_id, start",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&s.db)
    .await?;
    let mut by: std::collections::HashMap<String, Vec<Prog>> = std::collections::HashMap::new();
    for p in progs {
        by.entry(p.epg_id.clone()).or_default().push(p);
    }
    let rows = list
        .into_iter()
        .map(|c| GuideRow {
            channel_id: c.id,
            programmes: c
                .epg_id
                .as_ref()
                .and_then(|e| by.get(e))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    Ok(Json(Guide { from, to, rows }))
}

#[derive(Deserialize)]
struct Fav {
    favourite: bool,
}

async fn favourite(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Path(id): Path<i64>,
    Json(b): Json<Fav>,
) -> Result<StatusCode, ApiError> {
    if b.favourite {
        sqlx::query("INSERT OR IGNORE INTO channel_favourites (user_id, channel_id) VALUES (?, ?)")
            .bind(me.id)
            .bind(id)
            .execute(&s.db)
            .await?;
    } else {
        sqlx::query("DELETE FROM channel_favourites WHERE user_id = ? AND channel_id = ?")
            .bind(me.id)
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Plays a channel. MPEG-TS streams are relayed through the server, so
/// the apps never see the provider login. HLS playlists (.m3u8) refer to
/// their own segments, so those are handed over with a redirect.
async fn stream(
    State(s): State<AppState>,
    CurrentUser(..): CurrentUser,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let (url,): (String,) =
        sqlx::query_as("SELECT stream_url FROM channels WHERE id = ? AND missing = 0")
            .bind(id)
            .fetch_optional(&s.db)
            .await?
            .ok_or(ApiError::NotFound)?;
    if url.contains(".m3u8") {
        return Ok(Redirect::temporary(&url).into_response());
    }
    let res = iptv::http()
        .get(&url)
        .send()
        .await
        .map_err(|e| ApiError::Other(anyhow::anyhow!("channel: {e}")))?;
    let status = res.status();
    if !status.is_success() {
        tracing::warn!("channel {id}: provider answered {status}");
        return Err(ApiError::BadRequest(format!(
            "the provider answered {status} for this channel"
        )));
    }
    let ct = res
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or(HeaderValue::from_static("video/mp2t"));
    if ct.to_str().is_ok_and(|c| c.contains("mpegurl")) {
        return Ok(Redirect::temporary(res.url().as_str()).into_response());
    }
    let mut resp = Response::new(Body::from_stream(res.bytes_stream()));
    resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}
