//! Which films and shows have Dolby Vision and Atmos, for the filter in
//! Films and Shows. The files are looked into one at a time in the
//! background, once each, and again when another file has come.

use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library/formats", get(formats))
        .route("/api/shows/{id}/seasons/{season}/badges", get(season_badges))
}

/// The Dolby badges of a season (the same three as a film's): those every
/// episode has, and for each episode those only some of them have.
#[derive(Serialize, Default, Debug, PartialEq)]
struct SeasonBadges {
    all: Vec<String>,
    episodes: BTreeMap<i64, Vec<String>>,
}

fn sort_out(each: Vec<(i64, Vec<String>)>) -> SeasonBadges {
    let Some((_, first)) = each.first() else { return SeasonBadges::default() };
    let all: Vec<String> = first.iter().filter(|b| each.iter().all(|(_, of)| of.contains(b))).cloned().collect();
    let episodes = each
        .into_iter()
        .map(|(id, of)| (id, of.into_iter().filter(|b| !all.contains(b)).collect::<Vec<_>>()))
        .filter(|(_, of)| !of.is_empty())
        .collect();
    SeasonBadges { all, episodes }
}

async fn season_badges(State(s): State<AppState>, _: CurrentUser, Path((id, season)): Path<(i64, i64)>) -> Result<Json<SeasonBadges>, ApiError> {
    use futures_util::StreamExt;
    let files: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM episodes WHERE show_id = ? AND season = ? AND missing = 0 ORDER BY episode, id")
        .bind(id)
        .bind(season)
        .fetch_all(&s.db)
        .await?;
    // A few at a time: they are often on a disk that has to look for them.
    let each: Vec<_> = futures_util::stream::iter(files)
        .map(|(id, path)| async move {
            let v = crate::media::video_info(&path).await;
            // (One that can't be read now says nothing about the others.)
            v.codec.is_some().then_some((id, v.badges))
        })
        .buffered(4)
        .filter_map(std::future::ready)
        .collect()
        .await;
    Ok(Json(sort_out(each)))
}

#[derive(Serialize, Default, Debug, PartialEq)]
struct Kind {
    vision: Vec<i64>,
    atmos: Vec<i64>,
}

#[derive(Serialize, Default, Debug, PartialEq)]
struct Formats {
    films: Kind,
    shows: Kind,
}

async fn formats(State(s): State<AppState>, CurrentUser(user, _): CurrentUser) -> Result<Json<Formats>, ApiError> {
    let rows: Vec<(String, i64, bool, bool)> =
        sqlx::query_as("SELECT kind, item_id, vision, atmos FROM file_formats WHERE vision OR atmos ORDER BY item_id").fetch_all(&s.db).await?;
    let mut out = Formats::default();
    for (kind, id, vision, atmos) in rows {
        let (may, to) = if kind == "movie" { (user.can_films, &mut out.films) } else { (user.can_shows, &mut out.shows) };
        if !may {
            continue;
        }
        if vision {
            to.vision.push(id);
        }
        if atmos {
            to.atmos.push(id);
        }
    }
    Ok(Json(out))
}

/// Files not looked into yet, or changed since: (kind, id, path, source).
async fn waiting(db: &sqlx::SqlitePool) -> Result<Vec<(String, i64, String, String)>, sqlx::Error> {
    sqlx::query_as(
        "WITH files AS ( \
           SELECT 'movie' AS kind, id, path, size_bytes FROM movies WHERE missing = 0 \
           UNION ALL \
           SELECT 'show', e.show_id, e.path, e.size_bytes FROM episodes e WHERE e.id = \
             (SELECT x.id FROM episodes x WHERE x.show_id = e.show_id AND x.missing = 0 ORDER BY x.added_at DESC, x.id DESC LIMIT 1)) \
         SELECT f.kind, f.id, f.path, f.size_bytes || ' ' || f.path FROM files f \
         LEFT JOIN file_formats k ON k.kind = f.kind AND k.item_id = f.id \
         WHERE k.source IS NULL OR k.source != f.size_bytes || ' ' || f.path",
    )
    .fetch_all(db)
    .await
}

pub async fn run_forever(s: AppState) {
    // After the start's own work.
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;
    loop {
        match waiting(&s.db).await {
            Ok(list) => {
                for (kind, id, path, source) in list {
                    // Nobody who watches should notice.
                    while crate::media::playing_now() {
                        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                    }
                    let v = crate::media::video_info(&path).await;
                    // (Not readable now: again the next time round.)
                    if v.codec.is_some() {
                        let has = |b: &str| v.badges.iter().any(|x| x == b);
                        let done = sqlx::query("INSERT OR REPLACE INTO file_formats (kind, item_id, source, vision, atmos) VALUES (?, ?, ?, ?, ?)")
                            .bind(&kind)
                            .bind(id)
                            .bind(&source)
                            .bind(has("Dolby Vision"))
                            .bind(has("Dolby Atmos"))
                            .execute(&s.db)
                            .await;
                        if let Err(e) = done {
                            tracing::warn!("formats: {e}");
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                let _ = sqlx::query(
                    "DELETE FROM file_formats WHERE (kind = 'movie' AND item_id NOT IN (SELECT id FROM movies)) OR (kind = 'show' AND item_id NOT IN (SELECT id FROM shows))",
                )
                .execute(&s.db)
                .await;
            }
            Err(e) => tracing::warn!("formats: {e}"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(15 * 60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_season_tells_what_all_have_and_what_only_some_have() {
        let of = |b: &[&str]| b.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let r = sort_out(vec![(1, of(&["Dolby Vision", "Dolby Digital Plus"])), (2, of(&["Dolby Digital Plus"]))]);
        assert_eq!(r.all, ["Dolby Digital Plus"]);
        assert_eq!(r.episodes, BTreeMap::from([(1, of(&["Dolby Vision"]))]));
        let r = sort_out(vec![(1, of(&["Dolby Vision"])), (2, vec![])]);
        assert!(r.all.is_empty());
        assert_eq!(r.episodes.len(), 1);
        assert_eq!(sort_out(vec![]), SeasonBadges::default());
    }
}

#[cfg(test)]
pub(crate) async fn waiting_ids(db: &sqlx::SqlitePool) -> Vec<(String, i64)> {
    waiting(db).await.unwrap().into_iter().map(|w| (w.0, w.1)).collect()
}
