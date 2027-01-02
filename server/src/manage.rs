//! The Manage page: every film and show Radarr and Sonarr have with where it
//! is on its way, the downloads that are stuck and what to do about them, and
//! the choices per title (quality, follow, seasons).
//!
//! Searching and downloading stay with Radarr and Sonarr; this only reads
//! what they say and passes the Admin's choices on. Everything that changes
//! something is a POST, which the read-only key can't send.

use std::collections::{HashMap, HashSet};
use std::path::Path as FsPath;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::arr::{ArrClient, LeftBehind, grabbed_for, import_files};
use crate::arr_view::clean;
use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::processing::{Library, local_path};
use crate::{AppState, activity};

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/manage", get(overview))
        .route("/api/admin/manage/stuck", post(fix))
        .route("/api/admin/manage/{which}/{id}", get(detail).post(change))
}

/// How many files that never arrived are asked about at once.
const MOST_STUCK: usize = 30;
/// How far back a converted file that never arrived is still shown.
const DAYS: u32 = 30;

#[derive(Serialize, Debug, Clone)]
struct Title {
    /// "radarr" or "sonarr", and its own number there.
    arr: &'static str,
    id: i64,
    title: String,
    year: Option<i64>,
    /// stuck, downloading, converting, waiting, checking, searching,
    /// unreleased, done or off.
    state: &'static str,
    /// Downloaded, 0 to 1.
    progress: Option<f64>,
    /// When it comes out, or the next episode does.
    date: Option<String>,
    /// Episodes that are here, and that have aired.
    have: Option<i64>,
    aired: Option<i64>,
    monitored: bool,
    quality: Option<String>,
    requested_by: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
struct Stuck {
    /// Says which one an order is about.
    key: String,
    arr: &'static str,
    title_id: Option<i64>,
    title: Option<String>,
    file: String,
    reason: String,
    can: Vec<&'static str>,
    #[serde(skip)]
    what: What,
}

#[derive(Debug, Clone)]
enum What {
    /// A converted file that never arrived: as Radarr/Sonarr see it, and here.
    File { path: String, local: String },
    /// A line in their queue.
    Queue { line: i64, download: Option<String>, output: Option<String> },
    /// A conversion that failed.
    Job { job: i64, local: String },
}

#[derive(Serialize)]
struct Warning {
    arr: &'static str,
    text: String,
}

#[derive(Serialize)]
struct Overview {
    radarr: bool,
    sonarr: bool,
    titles: Vec<Title>,
    stuck: Vec<Stuck>,
    warnings: Vec<Warning>,
    /// Radarr or Sonarr that didn't answer.
    errors: Vec<String>,
}

fn name_of(arr: &str) -> &'static str {
    if arr == "radarr" { "Radarr" } else { "Sonarr" }
}

fn client<'a>(s: &'a AppState, which: &str) -> Result<(&'a ArrClient, &'static str), ApiError> {
    let (arr, key) = match which {
        "radarr" => (&s.radarr, "radarr"),
        "sonarr" => (&s.sonarr, "sonarr"),
        _ => return Err(ApiError::NotFound),
    };
    arr.as_ref().map(|a| (a, key)).ok_or_else(|| ApiError::BadRequest(if key == "radarr" { "Radarr is not set up" } else { "Sonarr is not set up" }.into()))
}

/// What Radarr/Sonarr said no to, without anything that opens something.
fn said(arr: &ArrClient, which: &str, e: anyhow::Error) -> ApiError {
    let mut why = json!(format!("{e:#}"));
    clean(&mut why, arr.key());
    let why = why.as_str().unwrap_or_default();
    ApiError::BadRequest(if which == "radarr" { format!("Radarr didn't answer: {why}") } else { format!("Sonarr didn't answer: {why}") })
}

/// Everything one of the two says that the page needs.
struct Answers {
    all: Value,
    queue: Value,
    grabs: Value,
    health: Value,
    profiles: Value,
}

async fn ask(arr: &ArrClient, films: bool) -> anyhow::Result<Answers> {
    let list = if films { "movie" } else { "series" };
    let unknown = if films { "includeUnknownMovieItems" } else { "includeUnknownSeriesItems" };
    let page = [("page", "1".to_string()), ("pageSize", "500".to_string()), (unknown, "true".to_string())];
    let (all, queue, grabs, health, profiles) = tokio::try_join!(
        arr.get(list, &[]),
        arr.get("queue", &page),
        arr.grabs(),
        arr.get("health", &[]),
        arr.get("qualityprofile", &[]),
    )?;
    Ok(Answers { all, queue, grabs, health, profiles })
}

fn lines(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().or_else(|| v["records"].as_array()).into_iter().flatten()
}

/// A line in the queue that won't get further by itself.
fn is_problem(r: &Value) -> bool {
    let is = |k: &str, any: &[&str]| r[k].as_str().is_some_and(|v| any.iter().any(|a| v.eq_ignore_ascii_case(a)));
    is("trackedDownloadStatus", &["warning", "error"]) || is("status", &["warning", "failed"])
}

fn queue_reason(r: &Value) -> String {
    let mut out: Vec<&str> = r["statusMessages"].as_array().into_iter().flatten().flat_map(|m| m["messages"].as_array().into_iter().flatten()).filter_map(Value::as_str).collect();
    out.extend(r["errorMessage"].as_str().filter(|t| !t.is_empty()));
    out.sort_unstable();
    out.dedup();
    if out.is_empty() { "the download has a problem".into() } else { out.join("; ") }
}

fn file_name(path: &str) -> String {
    FsPath::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// The libraries that hand their files on to this one.
fn its_libraries<'a>(libs: &'a [Library], arr: &str) -> Vec<&'a Library> {
    libs.iter().filter(|l| l.enabled && l.arr.as_deref() == Some(arr)).collect()
}

/// Where Radarr/Sonarr see a file that is at `local` here.
fn their_path(libs: &[&Library], local: &str) -> Option<String> {
    libs.iter().find_map(|l| Some(FsPath::new(l.arr_path.as_deref()?).join(FsPath::new(local).strip_prefix(&l.path).ok()?).to_string_lossy().into_owned()))
}

/// Why Radarr/Sonarr haven't taken a file, in their own words.
async fn why_left(arr: &ArrClient, path: &str) -> String {
    let found = match arr.get("manualimport", &[("folder", path.to_string()), ("filterExistingFiles", "false".into())]).await {
        Ok(f) => f,
        Err(e) => return format!("{e:#}"),
    };
    let Some(file) = lines(&found).find(|f| f["path"].as_str() == Some(path)).or_else(|| lines(&found).next()) else {
        return "it can't see this file".into();
    };
    let why: Vec<&str> = file["rejections"].as_array().into_iter().flatten().filter_map(|r| r["reason"].as_str()).collect();
    if why.is_empty() { "it hasn't imported the file yet".into() } else { why.join("; ") }
}

/// The downloads of one of the two that are stuck.
async fn stuck_of(s: &AppState, arr: &ArrClient, which: &'static str, libs: &[Library], answers: &Answers) -> Vec<Stuck> {
    let films = which == "radarr";
    let id_field = if films { "movieId" } else { "seriesId" };
    let libs = its_libraries(libs, which);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for r in lines(&answers.queue).filter(|r| is_problem(r)) {
        let Some(line) = r["id"].as_i64() else { continue };
        let download = r["downloadId"].as_str().map(str::to_string);
        // A season in one download has a line for every episode.
        if !seen.insert(download.clone().unwrap_or_else(|| line.to_string())) {
            continue;
        }
        let output = r["outputPath"].as_str().map(str::to_string);
        let finished = r["status"].as_str().is_some_and(|v| v.eq_ignore_ascii_case("completed"));
        let can = if finished && output.is_some() { vec!["retry", "pick", "remove"] } else { vec!["remove"] };
        out.push(Stuck {
            key: format!("{which}:queue:{line}"),
            arr: which,
            title_id: r[id_field].as_i64(),
            title: None,
            file: r["title"].as_str().unwrap_or("?").to_string(),
            reason: queue_reason(r),
            can,
            what: What::Queue { line, download, output },
        });
    }

    let mut left = crate::processing::left_behind(&s.db, &libs, which, DAYS).await;
    left.truncate(MOST_STUCK);
    let reasons = join_all(left.iter().map(|p| why_left(arr, p))).await;
    for (path, reason) in left.into_iter().zip(reasons) {
        let Some(local) = libs.iter().find_map(|l| local_path(l, &path)) else { continue };
        out.push(Stuck {
            key: format!("{which}:file:{path}"),
            arr: which,
            title_id: grabbed_for(&answers.grabs, films, &path).map(|g| g.0),
            title: None,
            file: file_name(&path),
            reason,
            can: vec!["retry", "pick", "remove"],
            what: What::File { path, local },
        });
    }

    // The newest try for each file, when it failed.
    let failed: Vec<(i64, String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT id, path, note, library_id FROM jobs j WHERE status = 'failed' AND id = (SELECT MAX(id) FROM jobs WHERE path = j.path) ORDER BY id DESC LIMIT 200",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    for (job, local, note, lib) in failed {
        if !libs.iter().any(|l| Some(l.id) == lib) || !tokio::fs::try_exists(&local).await.unwrap_or(false) {
            continue;
        }
        let path = their_path(&libs, &local).unwrap_or_else(|| local.clone());
        out.push(Stuck {
            key: format!("{which}:job:{job}"),
            arr: which,
            title_id: grabbed_for(&answers.grabs, films, &path).map(|g| g.0),
            title: None,
            file: file_name(&local),
            reason: note.unwrap_or_else(|| "couldn't be converted".into()),
            can: vec!["retry", "remove"],
            what: What::Job { job, local },
        });
    }
    out
}

/// The earliest day still to come that a film can be had, or else when it is
/// in cinemas.
fn coming(m: &Value, now: &str) -> Option<String> {
    let day = |k: &str| m[k].as_str().filter(|d| !d.is_empty()).map(str::to_string);
    [day("digitalRelease"), day("physicalRelease")].into_iter().flatten().filter(|d| d.as_str() > now).min().or_else(|| day("inCinemas"))
}

/// What the converter and the library know about the titles of one of them.
#[derive(Default)]
struct Here {
    /// Radarr's/Sonarr's number of titles with a file being converted, or
    /// waiting for it.
    converting: HashSet<i64>,
    waiting: HashSet<i64>,
    stuck: HashSet<i64>,
    /// TMDB numbers of what is still having sound and subtitles checked.
    checking: HashSet<i64>,
}

fn title_of(m: &Value, which: &'static str, here: &Here, downloading: &HashMap<i64, (f64, f64)>, now: &str) -> Option<Title> {
    let id = m["id"].as_i64()?;
    let films = which == "radarr";
    let monitored = m["monitored"].as_bool() == Some(true);
    let stats = &m["statistics"];
    let (have, aired) = if films { (None, None) } else { (stats["episodeFileCount"].as_i64(), stats["episodeCount"].as_i64()) };
    let progress = downloading.get(&id).map(|(size, left)| if *size > 0.0 { (1.0 - left / size).clamp(0.0, 1.0) } else { 0.0 });
    let mut date = None;
    let state = if here.stuck.contains(&id) {
        "stuck"
    } else if progress.is_some() {
        "downloading"
    } else if here.converting.contains(&id) {
        "converting"
    } else if here.waiting.contains(&id) {
        "waiting"
    } else if m["tmdbId"].as_i64().is_some_and(|t| here.checking.contains(&t)) {
        "checking"
    } else if films {
        if m["hasFile"].as_bool() == Some(true) {
            "done"
        } else if !monitored {
            "off"
        } else if m["isAvailable"].as_bool() == Some(false) {
            date = coming(m, now);
            "unreleased"
        } else {
            "searching"
        }
    } else {
        let (have, aired) = (have.unwrap_or(0), aired.unwrap_or(0));
        date = m["nextAiring"].as_str().map(str::to_string);
        if monitored && aired > have {
            "searching"
        } else if have > 0 {
            "done"
        } else if !monitored {
            "off"
        } else {
            "unreleased"
        }
    };
    Some(Title {
        arr: which,
        id,
        title: m["title"].as_str()?.to_string(),
        year: m["year"].as_i64().filter(|y| *y > 0),
        state,
        progress,
        date,
        have,
        aired,
        monitored,
        quality: None,
        requested_by: None,
    })
}

/// What is the most urgent comes first.
fn rank(state: &str) -> usize {
    ["stuck", "downloading", "converting", "waiting", "checking", "searching", "unreleased", "done", "off"].iter().position(|s| *s == state).unwrap_or(9)
}

async fn gather(s: &AppState, which: &'static str, arr: &ArrClient, libs: &[Library]) -> anyhow::Result<(Vec<Title>, Vec<Stuck>, Vec<Warning>)> {
    let films = which == "radarr";
    let answers = ask(arr, films).await?;
    let mut stuck = stuck_of(s, arr, which, libs, &answers).await;

    let mut here = Here { stuck: stuck.iter().filter_map(|x| x.title_id).collect(), ..Default::default() };
    let theirs = its_libraries(libs, which);
    let jobs: Vec<(String, String, Option<i64>)> = sqlx::query_as("SELECT path, status, library_id FROM jobs WHERE status IN ('queued', 'running')").fetch_all(&s.db).await?;
    for (local, status, lib) in jobs {
        if !theirs.iter().any(|l| Some(l.id) == lib) {
            continue;
        }
        let path = their_path(&theirs, &local).unwrap_or(local);
        if let Some((id, _)) = grabbed_for(&answers.grabs, films, &path) {
            if status == "running" { here.converting.insert(id) } else { here.waiting.insert(id) };
        }
    }
    let table = if films { ("movies", "hidden_movies") } else { ("shows", "hidden_shows") };
    here.checking = sqlx::query_scalar::<_, i64>(&format!("SELECT tmdb_id FROM {} WHERE tmdb_id IS NOT NULL AND id IN (SELECT id FROM {})", table.0, table.1))
        .fetch_all(&s.db)
        .await?
        .into_iter()
        .collect();

    let id_field = if films { "movieId" } else { "seriesId" };
    let mut downloading: HashMap<i64, (f64, f64)> = HashMap::new();
    for r in lines(&answers.queue).filter(|r| !is_problem(r)) {
        let Some(id) = r[id_field].as_i64() else { continue };
        let sum = downloading.entry(id).or_default();
        sum.0 += r["size"].as_f64().unwrap_or(0.0);
        sum.1 += r["sizeleft"].as_f64().unwrap_or(0.0);
    }

    let kind = if films { "movie" } else { "show" };
    let asked: HashMap<i64, String> = sqlx::query_as::<_, (i64, String)>("SELECT r.tmdb_id, u.name FROM requests r JOIN users u ON u.id = r.user_id WHERE r.kind = ?")
        .bind(kind)
        .fetch_all(&s.db)
        .await?
        .into_iter()
        .collect();
    let profiles: HashMap<i64, String> = lines(&answers.profiles).filter_map(|p| Some((p["id"].as_i64()?, p["name"].as_str()?.to_string()))).collect();
    let now = crate::now();
    let titles: Vec<Title> = lines(&answers.all)
        .filter_map(|m| {
            let mut t = title_of(m, which, &here, &downloading, &now)?;
            t.quality = m["qualityProfileId"].as_i64().and_then(|p| profiles.get(&p).cloned());
            t.requested_by = m["tmdbId"].as_i64().and_then(|i| asked.get(&i).cloned());
            Some(t)
        })
        .collect();

    let names: HashMap<i64, &str> = titles.iter().map(|t| (t.id, t.title.as_str())).collect();
    for x in &mut stuck {
        x.title = x.title_id.and_then(|i| names.get(&i).map(|n| n.to_string()));
        let mut why = json!({ "reason": x.reason });
        clean(&mut why, arr.key());
        x.reason = why["reason"].as_str().unwrap_or_default().to_string();
    }
    let warnings = lines(&answers.health)
        .filter_map(|h| {
            let mut m = json!({ "message": h["message"].as_str()? });
            clean(&mut m, arr.key());
            Some(Warning { arr: name_of(which), text: m["message"].as_str()?.to_string() })
        })
        .collect();
    Ok((titles, stuck, warnings))
}

async fn overview(State(s): State<AppState>, AdminUser(_): AdminUser) -> ApiResult<Overview> {
    let libs = crate::processing::libraries(&s.db).await?;
    let one = async |which: &'static str, arr: Option<&ArrClient>| match arr {
        Some(arr) => Some(gather(&s, which, arr, &libs).await.map_err(|e| said(arr, which, e))),
        None => None,
    };
    let (films, shows) = tokio::join!(one("radarr", s.radarr.as_ref()), one("sonarr", s.sonarr.as_ref()));
    let mut out = Overview { radarr: films.is_some(), sonarr: shows.is_some(), titles: Vec::new(), stuck: Vec::new(), warnings: Vec::new(), errors: Vec::new() };
    for found in [films, shows].into_iter().flatten() {
        match found {
            Ok((titles, stuck, warnings)) => {
                out.titles.extend(titles);
                out.stuck.extend(stuck);
                out.warnings.extend(warnings);
            }
            Err(ApiError::BadRequest(why)) => out.errors.push(why),
            Err(e) => return Err(e),
        }
    }
    out.titles.sort_by_cached_key(|t| (rank(t.state), t.title.to_lowercase()));
    Ok(Json(out))
}

// ---------- one title ----------

#[derive(Serialize)]
struct Season {
    number: i64,
    monitored: bool,
    have: i64,
    episodes: i64,
}

#[derive(Serialize)]
struct Episode {
    id: i64,
    season: i64,
    number: i64,
    title: String,
}

#[derive(Serialize)]
struct Detail {
    title: String,
    monitored: bool,
    quality: Option<i64>,
    profiles: Vec<Value>,
    seasons: Vec<Season>,
    /// To pick the right one for a stuck file.
    episodes: Vec<Episode>,
}

async fn detail(State(s): State<AppState>, AdminUser(_): AdminUser, Path((which, id)): Path<(String, i64)>) -> ApiResult<Detail> {
    let (arr, which) = client(&s, &which)?;
    let films = which == "radarr";
    let path = format!("{}/{id}", if films { "movie" } else { "series" });
    let (m, profiles) = tokio::try_join!(arr.get(&path, &[]), arr.get("qualityprofile", &[])).map_err(|e| said(arr, which, e))?;
    let episodes = if films { Value::Null } else { arr.get("episode", &[("seriesId", id.to_string())]).await.map_err(|e| said(arr, which, e))? };
    Ok(Json(Detail {
        title: m["title"].as_str().unwrap_or_default().to_string(),
        monitored: m["monitored"].as_bool() == Some(true),
        quality: m["qualityProfileId"].as_i64(),
        profiles: lines(&profiles).map(|p| json!({ "id": p["id"], "name": p["name"] })).collect(),
        seasons: m["seasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| {
                Some(Season {
                    number: x["seasonNumber"].as_i64()?,
                    monitored: x["monitored"].as_bool() == Some(true),
                    have: x["statistics"]["episodeFileCount"].as_i64().unwrap_or(0),
                    episodes: x["statistics"]["totalEpisodeCount"].as_i64().unwrap_or(0),
                })
            })
            .collect(),
        episodes: lines(&episodes)
            .filter_map(|e| Some(Episode { id: e["id"].as_i64()?, season: e["seasonNumber"].as_i64()?, number: e["episodeNumber"].as_i64()?, title: e["title"].as_str().unwrap_or_default().to_string() }))
            .collect(),
    }))
}

#[derive(Deserialize)]
struct Change {
    quality: Option<i64>,
    monitored: Option<bool>,
    /// A show's seasons to follow; the others are left alone by Sonarr.
    seasons: Option<Vec<i64>>,
    /// Look for it again now.
    #[serde(default)]
    search: bool,
}

/// `series` with the new choices, and the seasons that were turned on.
fn choose(m: &Value, c: &Change) -> (Value, Vec<i64>) {
    let mut new = m.clone();
    let mut turned_on = Vec::new();
    if let Some(q) = c.quality {
        new["qualityProfileId"] = json!(q);
    }
    if let Some(on) = c.monitored {
        new["monitored"] = json!(on);
    }
    if let Some(list) = new["seasons"].as_array_mut() {
        if let Some(picked) = &c.seasons {
            for x in list.iter_mut() {
                let Some(n) = x["seasonNumber"].as_i64() else { continue };
                let on = picked.contains(&n);
                if on && x["monitored"].as_bool() != Some(true) {
                    turned_on.push(n);
                }
                x["monitored"] = json!(on);
            }
        } else if c.monitored == Some(true) && !list.iter().any(|x| x["monitored"].as_bool() == Some(true)) {
            // Followed with no season on would fetch nothing.
            for x in list.iter_mut() {
                x["monitored"] = json!(x["seasonNumber"].as_i64() != Some(0));
            }
        }
    }
    (new, turned_on)
}

async fn change(State(s): State<AppState>, AdminUser(_): AdminUser, Path((which, id)): Path<(String, i64)>, Json(c): Json<Change>) -> Result<StatusCode, ApiError> {
    let (arr, which) = client(&s, &which)?;
    let films = which == "radarr";
    let path = format!("{}/{id}", if films { "movie" } else { "series" });
    let old = arr.get(&path, &[]).await.map_err(|e| said(arr, which, e))?;
    let (new, turned_on) = choose(&old, &c);
    if new != old {
        arr.put(&path, &new).await.map_err(|e| said(arr, which, e))?;
        activity::log(&s.db, "request", format!("Changed what {} fetches of {}.", name_of(which), old["title"].as_str().unwrap_or("?"))).await;
    }
    let mut orders = Vec::new();
    if c.search {
        orders.push(if films { json!({ "name": "MoviesSearch", "movieIds": [id] }) } else { json!({ "name": "SeriesSearch", "seriesId": id }) });
    } else if new["monitored"].as_bool() == Some(true) {
        orders.extend(turned_on.into_iter().map(|n| json!({ "name": "SeasonSearch", "seriesId": id, "seasonNumber": n })));
    }
    for o in orders {
        arr.post("command", &o).await.map_err(|e| said(arr, which, e))?;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------- stuck downloads ----------

#[derive(Deserialize)]
struct Order {
    key: String,
    /// retry, pick or remove.
    action: String,
    /// For pick: Radarr's or Sonarr's number, and a show's episodes.
    title_id: Option<i64>,
    #[serde(default)]
    episodes: Vec<i64>,
    /// With remove, a download in the queue: fetch another release.
    #[serde(default)]
    another: bool,
}

/// The files there, with the title the Admin picked. Their own doubts about
/// them are overruled: that is what picking is for.
fn picked(found: &Value, films: bool, title: i64, episodes: &[i64], download: Option<&str>) -> Option<Vec<Value>> {
    let videos: Vec<&Value> = lines(found).filter(|f| f["path"].as_str().is_some_and(|p| crate::names::is_video(FsPath::new(p)) && !p.to_lowercase().contains("sample"))).collect();
    // Which episodes are in which of several files is anyone's guess.
    if videos.len() != 1 {
        return None;
    }
    let mut file = videos[0].clone();
    file["rejections"] = json!([]);
    if films {
        file["movie"] = json!({ "id": title });
    } else {
        file["series"] = json!({ "id": title });
        file["episodes"] = episodes.iter().map(|e| json!({ "id": e })).collect();
    }
    import_files(&json!([file]), films, download)
}

async fn fix(State(s): State<AppState>, AdminUser(_): AdminUser, Json(order): Json<Order>) -> Result<StatusCode, ApiError> {
    let which = order.key.split(':').next().unwrap_or_default().to_string();
    let (arr, which) = client(&s, &which)?;
    let films = which == "radarr";
    let libs = crate::processing::libraries(&s.db).await?;
    // Only what is on the list now can be ordered: no paths of one's own.
    let answers = ask(arr, films).await.map_err(|e| said(arr, which, e))?;
    let item = stuck_of(&s, arr, which, &libs, &answers)
        .await
        .into_iter()
        .find(|x| x.key == order.key)
        .ok_or_else(|| ApiError::BadRequest("that is not stuck any more".into()))?;
    let action = order.action.as_str();
    if !item.can.contains(&action) {
        return Err(ApiError::BadRequest("that can't be done with this one".into()));
    }
    let arrs = |e: anyhow::Error| said(arr, which, e);
    let theirs = its_libraries(&libs, which);
    // A download that is still to be converted stays until it is.
    if let What::Queue { output: Some(output), .. } = &item.what {
        if action != "remove" {
            if let Some(local) = theirs.iter().find_map(|l| local_path(l, output)) {
                if awaits_converting(&s, &local).await? {
                    return Err(ApiError::BadRequest("it is still waiting to be converted".into()));
                }
            }
        }
    }
    let file = item.file.clone();
    match (action, &item.what) {
        ("retry", What::Job { job, local }) => {
            let (flow, lib, what): (Option<i64>, Option<i64>, String) = sqlx::query_as("SELECT flow_id, library_id, action FROM jobs WHERE id = ?").bind(job).fetch_one(&s.db).await?;
            sqlx::query("DELETE FROM processed WHERE path = ?").bind(local).execute(&s.db).await?;
            crate::processing::queue(&s.db, lib, flow, &what, local).await?;
            s.processing.wake.notify_one();
        }
        ("retry", What::File { path, .. }) => {
            match arr.held_file(films, path).await.map_err(arrs)? {
                LeftBehind::Held(h) | LeftBehind::Newest(h) => arr.import_held(&h).await.map_err(arrs)?,
                _ => arr.import_path(films, path).await.map_err(arrs)?,
            }
            crate::processing::ask_again(|p| p == path);
        }
        ("retry", What::Queue { output: Some(output), .. }) => arr.import_path(films, output).await.map_err(arrs)?,
        ("pick", what) => {
            let title = order.title_id.ok_or_else(|| ApiError::BadRequest("pick which title it is".into()))?;
            if !films && order.episodes.is_empty() {
                return Err(ApiError::BadRequest("pick which episode it is".into()));
            }
            let (ask, download) = match what {
                What::File { path, .. } => (("folder", path.clone()), None),
                What::Queue { download: Some(d), .. } => (("downloadId", d.clone()), Some(d.as_str())),
                What::Queue { output: Some(o), .. } => (("folder", o.clone()), None),
                _ => return Err(ApiError::BadRequest("that can't be done with this one".into())),
            };
            let found = arr.get("manualimport", &[ask, ("filterExistingFiles", "false".into())]).await.map_err(arrs)?;
            let files = picked(&found, films, title, &order.episodes, download)
                .ok_or_else(|| ApiError::BadRequest(format!("there is more than one video in it, or none, so pick it in {}", name_of(which))))?;
            arr.import_picked(files).await.map_err(arrs)?;
        }
        ("remove", What::Queue { line, .. }) => {
            let query = [("removeFromClient", "true".to_string()), ("blocklist", order.another.to_string()), ("skipRedownload", (!order.another).to_string())];
            arr.delete(&format!("queue/{line}"), &query).await.map_err(arrs)?;
        }
        ("remove", What::File { local, .. } | What::Job { local, .. }) => {
            // Only a file inside a download folder.
            let at = FsPath::new(local);
            if !theirs.iter().any(|l| at.starts_with(&l.path) && at != FsPath::new(&l.path)) || !at.is_file() {
                return Err(ApiError::BadRequest("that file is not there any more".into()));
            }
            crate::processing::discard(&s, at).await?;
        }
        _ => return Err(ApiError::BadRequest("that can't be done with this one".into())),
    }
    let done = match action {
        "retry" => format!("Asked to try {file} again."),
        "pick" => format!("Told {} which title {file} is.", name_of(which)),
        _ => format!("Removed the stuck download {file}."),
    };
    activity::log(&s.db, "convert", done).await;
    let rescan = s.rescan.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        rescan.notify_one();
    });
    Ok(StatusCode::NO_CONTENT)
}

/// A file or folder with something in it that the converter has yet to do.
async fn awaits_converting(s: &AppState, local: &str) -> Result<bool, ApiError> {
    let jobs: Vec<String> = sqlx::query_scalar("SELECT path FROM jobs WHERE status IN ('queued', 'running')").fetch_all(&s.db).await?;
    if jobs.iter().any(|p| FsPath::new(p).starts_with(local)) {
        return Ok(true);
    }
    Ok(FsPath::new(local).is_file() && crate::processing::is_waiting(s, local).await?)
}

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;
