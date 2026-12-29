//! Live TV for the apps: channels, now and next, the guide, favourites,
//! and the stream itself, relayed so the provider login stays here.

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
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
        .route("/api/livetv/groups", get(list_groups).put(set_group))
        .route("/api/livetv/channels/{id}/favourite", post(favourite))
        .route("/api/livetv/channels/{id}/stream", get(stream))
        .route("/api/livetv/channels/{id}/archive", get(archive))
        .route("/api/livetv/channels/{id}/picture", get(channel_picture))
        .route(
            "/api/livetv/channels/{id}/programmes",
            get(channel_programmes),
        )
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

async fn get_settings(
    State(s): State<AppState>,
    AdminUser(_): AdminUser,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
) -> ApiResult<Settings> {
    let mut x = settings(&s).await?;
    // The provider's links and name are a login in themselves: the
    // read-only key only learns whether they are filled in.
    if crate::auth::token_of(&headers, &uri).is_some_and(|t| crate::auth::is_read_only(&t)) {
        for v in [&mut x.m3u_url, &mut x.xmltv_url, &mut x.xtream_server, &mut x.xtream_user] {
            if v.is_some() {
                *v = Some("(hidden)".into());
            }
        }
    }
    Ok(Json(x))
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
    /// Days back that can be watched again (catch-up); 0 = none.
    pub archive_days: i64,
    pub country: Option<String>,
    #[sqlx(skip)]
    pub country_name: String,
    /// PPV or event channel: shown on its own tab.
    pub ppv: bool,
    /// A package with its own tab, like "TV4 Play".
    #[sqlx(skip)]
    pub package: Option<String>,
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

#[derive(sqlx::FromRow, Clone)]
struct Override {
    group_name: String,
    country: Option<String>,
    ppv: Option<bool>,
    hidden: bool,
}

async fn overrides(
    s: &AppState,
) -> Result<std::collections::HashMap<String, Override>, sqlx::Error> {
    Ok(sqlx::query_as::<_, Override>(
        "SELECT group_name, country, ppv, hidden FROM tv_group_overrides",
    )
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .map(|o| (o.group_name.clone(), o))
    .collect())
}

/// Every channel, with the Admin's group corrections applied and hidden
/// groups left out. Not yet filtered by country.
async fn all_channels(s: &AppState, user: i64) -> Result<Vec<Channel>, sqlx::Error> {
    iptv::backfill_countries(&s.db).await?;
    let ov = overrides(s).await?;
    let mut list = sqlx::query_as::<_, Channel>(
        "SELECT c.id, c.number, c.name, c.group_name, c.logo, c.epg_id, c.country, COALESCE(c.ppv, 0) AS ppv, c.archive_days, \
         EXISTS(SELECT 1 FROM channel_favourites f WHERE f.channel_id = c.id AND f.user_id = ?) AS favourite \
         FROM channels c WHERE c.missing = 0",
    )
    .bind(user)
    .fetch_all(&s.db)
    .await?;
    list.retain(|c| {
        !c.group_name
            .as_ref()
            .and_then(|g| ov.get(g))
            .is_some_and(|o| o.hidden)
    });
    for c in &mut list {
        if let Some(o) = c.group_name.as_ref().and_then(|g| ov.get(g)) {
            if let Some(country) = &o.country {
                c.country = Some(country.clone());
            }
            if let Some(ppv) = o.ppv {
                c.ppv = ppv;
            }
        }
        c.package = crate::countries::package(c.group_name.as_deref(), &c.name).map(str::to_owned);
        c.country_name =
            crate::countries::name(c.country.as_deref().unwrap_or(crate::countries::OTHER));
        // The country has its own place in the apps.
        c.name = crate::countries::without_prefix(&c.name).to_owned();
    }
    Ok(list)
}

/// Every channel this person may see, whatever countries they picked.
async fn allowed_channels(s: &AppState, user: i64) -> Result<Vec<Channel>, sqlx::Error> {
    let mut list = all_channels(s, user).await?;
    if let Some(max) = crate::kids::limit(s, user).await? {
        list.retain(|c| crate::kids::channel_fits(c.group_name.as_deref(), &c.name, max));
    }
    Ok(list)
}

/// Only the countries they picked (favourites always), sorted by country.
fn picked(mut list: Vec<Channel>, chosen: &[String]) -> Vec<Channel> {
    if !chosen.is_empty() {
        list.retain(|c| {
            c.favourite
                || chosen
                    .iter()
                    .any(|k| Some(k.as_str()) == c.country.as_deref())
        });
    }
    list.sort_by_cached_key(sort_key);
    list
}

fn country_counts(list: &[Channel], chosen: &[String]) -> Vec<Country> {
    let mut counts: std::collections::HashMap<&str, i64> = std::collections::HashMap::new();
    for c in list {
        *counts.entry(c.country.as_deref().unwrap_or(crate::countries::OTHER)).or_insert(0) += 1;
    }
    let mut out: Vec<Country> = counts
        .into_iter()
        .map(|(code, count)| Country {
            name: crate::countries::name(code),
            flag: crate::countries::flag(code),
            shown: chosen.is_empty() || chosen.iter().any(|c| c == code),
            code: code.to_string(),
            count,
        })
        .collect();
    out.sort_by_cached_key(|c| (c.code == crate::countries::OTHER, c.name.clone()));
    out
}

/// What is on for these channels between two times, by guide id; only the
/// first [each] of every channel. Goes by channel, so the size of the rest
/// of the guide doesn't matter.
async fn programmes_of(
    s: &AppState,
    list: &[Channel],
    from: i64,
    to: i64,
    each: i64,
) -> Result<std::collections::HashMap<String, Vec<Prog>>, sqlx::Error> {
    let ids: std::collections::BTreeSet<&str> = list.iter().filter_map(|c| c.epg_id.as_deref()).collect();
    // No programme lasts more than three days, so older ones needn't be read.
    let progs: Vec<Prog> = sqlx::query_as(
        "SELECT p.epg_id, p.start, p.stop, p.title, p.subtitle, p.descr, p.category FROM json_each(?) j \
         JOIN programmes p ON p.rowid IN (SELECT x.rowid FROM programmes x WHERE x.epg_id = j.value \
           AND x.start > ? AND x.start < ? AND x.stop > ? ORDER BY x.start LIMIT ?) ORDER BY p.epg_id, p.start",
    )
    .bind(serde_json::to_string(&ids).unwrap_or_default())
    .bind(from - 3 * 24 * 3600)
    .bind(to)
    .bind(from)
    .bind(each)
    .fetch_all(&s.db)
    .await?;
    let mut by: std::collections::HashMap<String, Vec<Prog>> = std::collections::HashMap::new();
    for p in progs {
        match by.get_mut(&p.epg_id) {
            Some(v) => v.push(p),
            None => {
                by.insert(p.epg_id.clone(), vec![p]);
            }
        }
    }
    Ok(by)
}

#[derive(Serialize)]
struct GroupInfo {
    name: String,
    count: i64,
    /// What the server worked out, and the Admin's choice (null = auto).
    detected_country: String,
    country: Option<String>,
    detected_ppv: bool,
    ppv: Option<bool>,
    hidden: bool,
    samples: Vec<String>,
}

#[derive(Serialize)]
struct CountryName {
    code: String,
    name: String,
}

#[derive(Serialize)]
struct Groups {
    groups: Vec<GroupInfo>,
    countries: Vec<CountryName>,
}

/// For the Admin: every provider group, what it was sorted as, and any correction.
async fn list_groups(State(s): State<AppState>, AdminUser(_): AdminUser) -> ApiResult<Groups> {
    let ov = overrides(&s).await?;
    let rows: Vec<(Option<String>, String)> = sqlx::query_as(
        "SELECT group_name, name FROM channels WHERE missing = 0 ORDER BY number, name",
    )
    .fetch_all(&s.db)
    .await?;
    let mut order: Vec<String> = Vec::new();
    let mut by: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for (g, n) in rows {
        let g = g.unwrap_or_default();
        if !by.contains_key(&g) {
            order.push(g.clone());
        }
        by.entry(g).or_default().push(n);
    }
    let mut groups: Vec<GroupInfo> = order
        .into_iter()
        .map(|g| {
            let names = &by[&g];
            // Group-level guess: the group name, else the most common channel guess.
            let detected = {
                let mut tally: std::collections::HashMap<&str, usize> =
                    std::collections::HashMap::new();
                for n in names {
                    *tally
                        .entry(crate::countries::detect(Some(&g), n))
                        .or_insert(0) += 1;
                }
                tally
                    .into_iter()
                    .max_by_key(|(_, k)| *k)
                    .map(|(c, _)| c.to_string())
                    .unwrap_or_default()
            };
            let detected_ppv = names
                .iter()
                .filter(|n| crate::countries::is_ppv(Some(&g), n))
                .count()
                * 2
                > names.len();
            let o = ov.get(&g);
            GroupInfo {
                count: names.len() as i64,
                detected_country: detected,
                country: o.and_then(|o| o.country.clone()),
                detected_ppv,
                ppv: o.and_then(|o| o.ppv),
                hidden: o.is_some_and(|o| o.hidden),
                samples: names.iter().take(4).cloned().collect(),
                name: g,
            }
        })
        .collect();
    groups.sort_by_key(|g| {
        let c = g
            .country
            .clone()
            .unwrap_or_else(|| g.detected_country.clone());
        (
            c == crate::countries::OTHER,
            crate::countries::name(&c),
            g.name.to_lowercase(),
        )
    });
    let countries = crate::countries::all()
        .into_iter()
        .map(|(c, n)| CountryName {
            code: c.into(),
            name: n.into(),
        })
        .collect();
    Ok(Json(Groups { groups, countries }))
}

#[derive(Deserialize)]
struct GroupChange {
    name: String,
    /// Null = work it out again.
    country: Option<String>,
    ppv: Option<bool>,
    #[serde(default)]
    hidden: bool,
}

async fn set_group(
    State(s): State<AppState>,
    AdminUser(_): AdminUser,
    Json(b): Json<GroupChange>,
) -> Result<StatusCode, ApiError> {
    if b.country.is_none() && b.ppv.is_none() && !b.hidden {
        sqlx::query("DELETE FROM tv_group_overrides WHERE group_name = ?")
            .bind(&b.name)
            .execute(&s.db)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO tv_group_overrides (group_name, country, ppv, hidden) VALUES (?, ?, ?, ?) \
             ON CONFLICT(group_name) DO UPDATE SET country = excluded.country, ppv = excluded.ppv, hidden = excluded.hidden",
        )
        .bind(&b.name)
        .bind(&b.country)
        .bind(b.ppv)
        .bind(b.hidden)
        .execute(&s.db)
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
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
    let chosen = chosen_countries(&s, me.id).await?;
    let all = allowed_channels(&s, me.id).await?;
    let countries = country_counts(&all, &chosen);
    let mut list = picked(all, &chosen);
    let t = unix_now();
    let by = programmes_of(&s, &list, t, t + 12 * 3600, 2).await?;
    for c in &mut list {
        if let Some(ps) = c.epg_id.as_deref().and_then(|e| by.get(e)) {
            let mut it = ps.iter();
            if let Some(first) = it.next() {
                if first.start <= t {
                    c.now = Some(first.clone());
                    c.next = it.next().cloned();
                } else {
                    c.next = Some(first.clone());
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
    let chosen = chosen_countries(&s, me.id).await?;
    let list = picked(allowed_channels(&s, me.id).await?, &chosen);
    let by = programmes_of(&s, &list, from, to, 1000).await?;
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

#[derive(Deserialize)]
struct StreamQuery {
    /// "mp4": for TV web pages (the Samsung app), whose <video> plays MP4
    /// but not a raw MPEG-TS channel.
    format: Option<String>,
}

/// Plays a channel through the server, so the apps never see the provider
/// login: MPEG-TS streams are passed on as they are, and HLS playlists
/// (.m3u8) are read here and sent as one MPEG-TS stream.
async fn stream(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<StreamQuery>,
) -> Result<Response, ApiError> {
    let (url,): (String,) =
        sqlx::query_as("SELECT stream_url FROM channels WHERE id = ? AND missing = 0")
            .bind(id)
            .fetch_optional(&s.db)
            .await?
            .ok_or(ApiError::NotFound)?;
    if q.format.as_deref() == Some("mp4") {
        return remux(me.id, id, &url, Container::Mp4).await;
    }
    if url.contains(".m3u8") {
        return remux(me.id, id, &url, Container::Ts).await;
    }
    relay(me.id, id, &url).await
}

#[derive(Clone, Copy, PartialEq)]
enum Container {
    /// Fragmented MP4 for TV web pages: the picture as it comes (channels
    /// are H.264), the sound as AAC (some send MP2 or AC-3, which a TV page
    /// can't play).
    Mp4,
    /// MPEG-TS, picture and sound as they come.
    Ts,
}

/// The channel through ffmpeg, without converting the picture. ffmpeg stops
/// when the app hangs up. Only an address on the web is opened, also when a
/// playlist points elsewhere.
async fn remux(me: i64, id: i64, url: &str, to: Container) -> Result<Response, ApiError> {
    use futures_util::StreamExt;
    use std::process::Stdio;
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(ApiError::BadRequest("this channel's address can't be played".into()));
    }
    let slot = crate::limits::CHANNELS.take(me, "channels").await?;
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-fflags", "+genpts"])
        .args(["-protocol_whitelist", "http,https,tcp,tls,crypto,data", "-user_agent", &iptv::user_agent(), "-i", url]);
    match to {
        Container::Mp4 => cmd
            .args(["-map", "0:v:0?", "-map", "0:a:0?", "-c:v", "copy", "-c:a", "aac", "-ac", "2", "-b:a", "192k"])
            .args(["-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"]),
        // Nothing mapped: a playlist with several qualities gives its best.
        Container::Ts => cmd.args(["-sn", "-dn", "-c", "copy", "-f", "mpegts", "pipe:1"]),
    };
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| ApiError::Other(anyhow::anyhow!("channel {id}: could not start ffmpeg: {e}")))?;
    let out = child.stdout.take().ok_or_else(|| ApiError::Other(anyhow::anyhow!("no ffmpeg output")))?;
    let mut out = tokio_util::io::ReaderStream::new(out);
    // A channel that doesn't answer is an error, not an empty film.
    let first = match tokio::time::timeout(std::time::Duration::from_secs(25), out.next()).await {
        Ok(Some(Ok(first))) => first,
        _ => return Err(ApiError::BadRequest("the provider doesn't answer for this channel".into())),
    };
    let rest = futures_util::stream::unfold((out, child, slot), |(mut r, c, slot)| async move {
        r.next().await.map(|chunk| (chunk, (r, c, slot)))
    });
    let body = futures_util::stream::once(async move { Ok(first) }).chain(rest);
    let mut resp = Response::new(Body::from_stream(body));
    let kind = if to == Container::Mp4 { "video/mp4" } else { "video/mp2t" };
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

/// Passes the provider's stream on to the app.
async fn relay(me: i64, id: i64, url: &str) -> Result<Response, ApiError> {
    let res = iptv::http()
        .get(url)
        .send()
        .await
        .map_err(|e| ApiError::Other(anyhow::anyhow!("channel: {}", e.without_url())))?;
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
        // A playlist after all. Hang up first: some providers allow only
        // one connection.
        let url = res.url().to_string();
        drop(res);
        return remux(me, id, &url, Container::Ts).await;
    }
    // Always a video type, so the stream is never held back to be
    // compressed (some providers say text/plain or nothing useful).
    let ct = if ct.to_str().is_ok_and(|c| c.starts_with("video/") || c.starts_with("audio/")) {
        ct
    } else {
        HeaderValue::from_static("video/mp2t")
    };
    let mut resp = Response::new(Body::from_stream(res.bytes_stream()));
    resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

#[derive(Deserialize)]
struct ArchiveQuery {
    /// Unix seconds.
    start: i64,
    stop: i64,
}

/// Catch-up: the channel as it was from `start` to `stop` (an Xtream
/// provider keeps the last days of channels that have it).
async fn archive(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<ArchiveQuery>,
) -> Result<Response, ApiError> {
    let (url, days): (String, i64) = sqlx::query_as(
        "SELECT stream_url, archive_days FROM channels WHERE id = ? AND missing = 0",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let now = unix_now();
    if days <= 0 || q.start < now - days * 86400 || q.start >= now || q.stop <= q.start {
        return Err(ApiError::BadRequest(
            "that part of the channel can't be watched again".into(),
        ));
    }
    let src = iptv::source(&s.db)
        .await?
        .filter(|s| s.mode == "xtream")
        .ok_or_else(|| ApiError::BadRequest("catch-up needs an Xtream login".into()))?;
    let stream = iptv::stream_id(&url).ok_or(ApiError::NotFound)?;
    let offset: i64 =
        sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = 'xtream_offset'")
            .fetch_optional(&s.db)
            .await?
            .and_then(|r| r.0.parse().ok())
            .unwrap_or(0);
    // Whole minutes; a little extra at the end in case the programme runs over.
    let start = q.start - q.start.rem_euclid(60);
    let mins = ((q.stop.min(now) - start + 59) / 60 + 5).clamp(1, 600);
    let link =
        iptv::xtream_timeshift(&src, stream, start, mins, offset).map_err(ApiError::Other)?;
    relay(me.id, id, &link).await
}

#[derive(Deserialize)]
struct ProgQuery {
    from: Option<i64>,
    to: Option<i64>,
}

#[derive(Serialize)]
struct Picture {
    picture: Option<String>,
}

/// The picture of what a channel shows now, if the guide has one.
async fn channel_picture(State(s): State<AppState>, CurrentUser(..): CurrentUser, Path(id): Path<i64>) -> ApiResult<Picture> {
    let t = unix_now();
    let row: Option<(Option<String>,)> = sqlx::query_as(
        "SELECT p.picture FROM channels c JOIN programmes p ON p.epg_id = c.epg_id \
         WHERE c.id = ? AND c.missing = 0 AND p.start <= ? AND p.stop > ? ORDER BY p.start DESC LIMIT 1",
    )
    .bind(id)
    .bind(t)
    .bind(t)
    .fetch_optional(&s.db)
    .await?;
    Ok(Json(Picture { picture: row.and_then(|r| r.0) }))
}

/// One channel's programmes (by default its whole catch-up window up to
/// now plus the next six hours).
async fn channel_programmes(
    State(s): State<AppState>,
    CurrentUser(..): CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<ProgQuery>,
) -> ApiResult<Vec<Prog>> {
    let (epg, days): (Option<String>, i64) =
        sqlx::query_as("SELECT epg_id, archive_days FROM channels WHERE id = ? AND missing = 0")
            .bind(id)
            .fetch_optional(&s.db)
            .await?
            .ok_or(ApiError::NotFound)?;
    let Some(epg) = epg else {
        return Ok(Json(vec![]));
    };
    let now = unix_now();
    let from = q.from.unwrap_or(now - days.clamp(0, 7) * 86400 - 3 * 3600);
    let to = q.to.unwrap_or(now + 6 * 3600);
    Ok(Json(
        sqlx::query_as(
            "SELECT epg_id, start, stop, title, subtitle, descr, category FROM programmes WHERE epg_id = ? AND stop > ? AND start < ? ORDER BY start",
        )
        .bind(epg)
        .bind(from)
        .bind(to)
        .fetch_all(&s.db)
        .await?,
    ))
}
