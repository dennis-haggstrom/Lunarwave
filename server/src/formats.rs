//! Which films and shows have Dolby Vision and Atmos, for the filter in
//! Films and Shows. The files are looked into one at a time in the
//! background, once each, and again when another file has come.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/library/formats", get(formats))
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
pub(crate) async fn waiting_ids(db: &sqlx::SqlitePool) -> Vec<(String, i64)> {
    waiting(db).await.unwrap().into_iter().map(|w| (w.0, w.1)).collect()
}
