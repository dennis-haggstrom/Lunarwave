//! When things come out: the dates of what was asked for ("not out yet,
//! digital release 14 March") and a calendar of coming episodes and films.
//! Dates come from TMDB and are kept for half a day.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;
use crate::tmdb::Tmdb;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/calendar", get(calendar)).route("/api/release", get(one))
}

/// How far ahead the calendar looks, and how long something stays in it.
const AHEAD: i64 = 120;
const BEHIND: i64 = 2;

/// The days (YYYY-MM-DD) something comes out.
#[derive(Clone, Default, Serialize)]
pub struct Dates {
    /// Films: in cinemas, and to buy or stream at home. That last one is when
    /// there is something to download.
    pub cinema: Option<String>,
    pub digital: Option<String>,
    /// Shows: the very first episode.
    pub starts: Option<String>,
    #[serde(skip)]
    pub episodes: Vec<Airs>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Airs {
    season: i64,
    episode: i64,
    title: Option<String>,
    date: String,
}

/// The countries whose dates count: here, and where releases come from.
/// Without any of them, the first anywhere.
const NEAR: [&str; 9] = ["SE", "US", "GB", "DE", "DK", "NO", "FI", "FR", "CA"];

fn film_dates(v: &Value) -> Dates {
    // TMDB's kinds: 2 and 3 in cinemas, 4 digital, 5 on disc, 6 on TV.
    let first = |kinds: &[i64]| {
        let all: Vec<(&str, &str)> = v["results"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|c| {
                let country = c["iso_3166_1"].as_str().unwrap_or("");
                c["release_dates"].as_array().into_iter().flatten().map(move |r| (country, r))
            })
            .filter(|(_, r)| r["type"].as_i64().is_some_and(|t| kinds.contains(&t)))
            .filter_map(|(c, r)| Some((c, r["release_date"].as_str()?.get(..10)?)))
            .collect();
        all.iter()
            .filter(|(c, _)| NEAR.contains(c))
            .map(|x| x.1)
            .min()
            .or_else(|| all.iter().map(|x| x.1).min())
            .map(str::to_owned)
    };
    // In cinemas here, when that is known; else anywhere near.
    let here = v["results"].as_array().into_iter().flatten().find(|c| c["iso_3166_1"] == "SE").and_then(|c| {
        c["release_dates"]
            .as_array()?
            .iter()
            .filter(|r| r["type"].as_i64().is_some_and(|t| t == 2 || t == 3))
            .filter_map(|r| r["release_date"].as_str()?.get(..10))
            .min()
            .map(str::to_owned)
    });
    Dates { cinema: here.or_else(|| first(&[2, 3])), digital: first(&[4, 5, 6]), ..Dates::default() }
}

fn show_dates(show: &Value, season: Option<&Value>) -> Dates {
    let date = |v: &Value| v.as_str().filter(|d| d.len() == 10).map(str::to_owned);
    let one = |e: &Value| {
        Some(Airs {
            season: e["season_number"].as_i64()?,
            episode: e["episode_number"].as_i64()?,
            title: e["name"].as_str().filter(|t| !t.is_empty() && !t.starts_with("Episode ")).map(str::to_owned),
            date: date(&e["air_date"])?,
        })
    };
    let mut episodes: Vec<Airs> = season.into_iter().flat_map(|s| s["episodes"].as_array().into_iter().flatten()).filter_map(one).collect();
    if let Some(next) = one(&show["next_episode_to_air"]) {
        if !episodes.iter().any(|e| (e.season, e.episode) == (next.season, next.episode)) {
            episodes.push(next);
        }
    }
    Dates { starts: date(&show["first_air_date"]), episodes, ..Dates::default() }
}

/// The dates of one film or show. None: TMDB doesn't answer.
async fn dates(tmdb: &Tmdb, kind: &str, id: i64) -> Option<Arc<Dates>> {
    static KEPT: LazyLock<Mutex<HashMap<(bool, i64), (Instant, Arc<Dates>)>>> = LazyLock::new(Default::default);
    const FRESH: Duration = Duration::from_secs(12 * 3600);
    let film = kind == "movie";
    let had = KEPT.lock().unwrap().get(&(film, id)).cloned();
    if let Some((at, d)) = &had {
        if at.elapsed() < FRESH {
            return Some(d.clone());
        }
    }
    let ask = async {
        if film {
            return anyhow::Ok(film_dates(&tmdb.json(&format!("movie/{id}/release_dates")).await?));
        }
        let show = tmdb.json(&format!("tv/{id}")).await?;
        // The rest of the season that is running or coming.
        let season = match show["next_episode_to_air"]["season_number"].as_i64() {
            Some(n) => tmdb.json(&format!("tv/{id}/season/{n}")).await.ok(),
            None => None,
        };
        Ok(show_dates(&show, season.as_ref()))
    };
    match ask.await {
        Ok(d) => {
            let d = Arc::new(d);
            let mut k = KEPT.lock().unwrap();
            k.retain(|_, (at, _)| at.elapsed() < FRESH * 4);
            k.insert((film, id), (Instant::now(), d.clone()));
            Some(d)
        }
        Err(e) => {
            tracing::debug!("release dates of {kind} {id}: {e:#}");
            had.map(|x| x.1)
        }
    }
}

/// The dates of many at once, a few questions at a time. What doesn't come
/// within some seconds is left out; it is there the next time.
pub async fn dates_of(s: &AppState, wanted: Vec<(String, i64)>) -> HashMap<(String, i64), Arc<Dates>> {
    let Some(tmdb) = s.tmdb.clone() else { return HashMap::new() };
    let few = Arc::new(tokio::sync::Semaphore::new(8));
    let mut set = tokio::task::JoinSet::new();
    for (kind, id) in wanted {
        let (tmdb, few) = (tmdb.clone(), few.clone());
        set.spawn(async move {
            let _turn = few.acquire().await;
            let d = dates(&tmdb, &kind, id).await?;
            Some(((kind, id), d))
        });
    }
    let mut out = HashMap::new();
    let until = tokio::time::Instant::now() + Duration::from_secs(8);
    while let Ok(Some(r)) = tokio::time::timeout_at(until, set.join_next()).await {
        out.extend(r.ok().flatten());
    }
    // (The rest goes on, so that the next one who asks has them.)
    set.detach_all();
    out
}

#[derive(Deserialize)]
struct Which {
    kind: String,
    tmdb_id: i64,
}

/// One film or show from Discover, before anybody asks for it.
async fn one(State(s): State<AppState>, _: CurrentUser, Query(q): Query<Which>) -> Result<Json<Dates>, ApiError> {
    let kind = if q.kind == "movie" { "movie" } else { "show" }.to_string();
    let all = dates_of(&s, vec![(kind, q.tmdb_id)]).await;
    Ok(Json(all.into_values().next().map(|d| (*d).clone()).unwrap_or_default()))
}

#[derive(Serialize)]
struct Entry {
    date: String,
    /// "episode", "digital" (a film to watch at home) or "cinema".
    what: &'static str,
    title: String,
    /// Episodes: which ones. Several on one day (a whole season at once) are
    /// one entry, `episode` to `last`.
    season: Option<i64>,
    episode: Option<i64>,
    last: Option<i64>,
    episode_title: Option<String>,
    poster_url: Option<String>,
    /// The show, when it is in the library.
    show_id: Option<i64>,
    /// Somebody asked for it; else it is a show this person follows.
    requested: bool,
}

#[derive(Serialize)]
struct Requested {
    kind: String,
    tmdb_id: i64,
    #[serde(flatten)]
    dates: Dates,
}

#[derive(Serialize)]
struct Calendar {
    today: String,
    entries: Vec<Entry>,
    /// The dates of everything asked for that isn't here yet.
    requests: Vec<Requested>,
}

/// What is coming in the next months: episodes of the shows this person
/// follows, and what was asked for.
async fn calendar(State(s): State<AppState>, CurrentUser(me, _): CurrentUser) -> Result<Json<Calendar>, ApiError> {
    let shows: Vec<(i64, i64, String, Option<String>)> = sqlx::query_as(
        "SELECT s.id, s.tmdb_id, s.title, s.poster FROM follows f JOIN shows s ON s.id = f.show_id \
         JOIN users u ON u.id = f.user_id \
         WHERE f.user_id = ? AND s.missing = 0 AND s.tmdb_id IS NOT NULL \
         AND (u.max_age IS NULL OR (s.age IS NOT NULL AND s.age <= u.max_age))",
    )
    .bind(me.id)
    .fetch_all(&s.db)
    .await?;
    let asked = crate::api_requests::open_for(&s, me.id).await?;
    let mut wanted: Vec<(String, i64)> = shows.iter().map(|x| ("show".to_string(), x.1)).collect();
    wanted.extend(asked.iter().map(|r| (r.kind.clone(), r.tmdb_id)));
    wanted.sort();
    wanted.dedup();
    let known = dates_of(&s, wanted).await;

    let today = crate::day::today();
    let from = (today - time::Duration::days(BEHIND)).to_string();
    let to = (today + time::Duration::days(AHEAD)).to_string();
    let soon = |d: &str| d >= from.as_str() && d <= to.as_str();
    let mut entries = Vec::new();
    let mut had = std::collections::HashSet::new();
    let mut episodes = |tmdb_id: i64, title: &str, poster: Option<String>, show_id: Option<i64>, requested: bool, out: &mut Vec<Entry>| {
        let Some(d) = known.get(&("show".to_string(), tmdb_id)) else { return };
        if !had.insert(tmdb_id) {
            return;
        }
        for g in by_day(&d.episodes) {
            if soon(&g[0].date) {
                let last = &g[g.len() - 1];
                out.push(Entry {
                    date: g[0].date.clone(),
                    what: "episode",
                    title: title.to_string(),
                    season: Some(g[0].season),
                    episode: Some(g[0].episode),
                    last: (g.len() > 1).then_some(last.episode),
                    episode_title: if g.len() == 1 { g[0].title.clone() } else { None },
                    poster_url: poster.clone(),
                    show_id,
                    requested,
                });
            }
        }
    };
    for (id, tmdb_id, title, poster) in &shows {
        episodes(*tmdb_id, title, poster.as_ref().map(|p| crate::sized::url(p)), Some(*id), false, &mut entries);
    }
    let mut requests = Vec::new();
    for r in asked {
        if r.kind == "show" {
            episodes(r.tmdb_id, &r.title, r.poster_url.clone(), r.library_id, true, &mut entries);
        }
        let Some(d) = known.get(&(r.kind.clone(), r.tmdb_id)) else { continue };
        for (what, date) in [("cinema", &d.cinema), ("digital", &d.digital)] {
            if let Some(date) = date.as_ref().filter(|d| soon(d)) {
                entries.push(Entry {
                    date: date.clone(),
                    what,
                    title: r.title.clone(),
                    season: None,
                    episode: None,
                    last: None,
                    episode_title: None,
                    poster_url: r.poster_url.clone(),
                    show_id: None,
                    requested: true,
                });
            }
        }
        requests.push(Requested { kind: r.kind, tmdb_id: r.tmdb_id, dates: (**d).clone() });
    }
    entries.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.title.cmp(&b.title)));
    Ok(Json(Calendar { today: today.to_string(), entries, requests }))
}

/// Episodes in order, those of one season that come the same day together.
fn by_day(all: &[Airs]) -> Vec<Vec<&Airs>> {
    let mut sorted: Vec<&Airs> = all.iter().collect();
    sorted.sort_by_key(|e| (e.season, e.episode));
    let mut out: Vec<Vec<&Airs>> = Vec::new();
    for e in sorted {
        match out.last_mut() {
            Some(g) if g[0].date == e.date && g[0].season == e.season => g.push(e),
            _ => out.push(vec![e]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn film_dates_prefer_countries_near() {
        let v = json!({ "results": [
            { "iso_3166_1": "IN", "release_dates": [{ "type": 4, "release_date": "2027-01-01T00:00:00.000Z" }] },
            { "iso_3166_1": "US", "release_dates": [{ "type": 3, "release_date": "2027-02-10T00:00:00.000Z" }, { "type": 4, "release_date": "2027-03-14T00:00:00.000Z" }] },
            { "iso_3166_1": "SE", "release_dates": [{ "type": 3, "release_date": "2027-02-12T00:00:00.000Z" }] },
        ] });
        let d = film_dates(&v);
        assert_eq!((d.cinema.as_deref(), d.digital.as_deref()), (Some("2027-02-12"), Some("2027-03-14")));
        let d = film_dates(&json!({ "results": [] }));
        assert!(d.cinema.is_none() && d.digital.is_none());
    }

    #[test]
    fn a_whole_season_on_one_day_is_one_entry() {
        let e = |n: i64, d: &str| json!({ "season_number": 2, "episode_number": n, "name": format!("Episode {n}"), "air_date": d });
        let show = json!({ "first_air_date": "2025-01-01", "next_episode_to_air": e(1, "2027-01-08") });
        let season = json!({ "episodes": [e(1, "2027-01-08"), e(2, "2027-01-08"), e(3, "2027-01-15"), { "season_number": 2, "episode_number": 4, "air_date": null }] });
        let d = show_dates(&show, Some(&season));
        assert_eq!(d.episodes.len(), 3);
        assert_eq!(d.episodes[0].title, None);
        let g = by_day(&d.episodes);
        assert_eq!(g.iter().map(|x| x.len()).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(show_dates(&show, None).episodes.len(), 1);
    }
}
