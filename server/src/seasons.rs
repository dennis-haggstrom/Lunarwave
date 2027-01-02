//! Which seasons a show has, and which of them can still be asked for.
//! A request may name its seasons; without any, it is for all of them.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::AppState;

#[derive(Serialize, Debug)]
pub struct Season {
    pub number: i64,
    /// How many episodes it has, when Sonarr or TMDB knows.
    pub episodes: Option<i64>,
    /// How many of them are in the library (or being checked).
    pub here: i64,
    /// "here" (all of it), "asked" (on its way or followed) or "open".
    pub state: &'static str,
}

#[derive(Serialize)]
pub struct Seasons {
    pub tmdb_id: i64,
    pub seasons: Vec<Season>,
}

/// "1,3" to [1, 3].
pub fn parse(list: &str) -> Vec<i64> {
    list.split(',').filter_map(|n| n.trim().parse().ok()).collect()
}

pub fn join(list: &[i64]) -> String {
    let set: BTreeSet<i64> = list.iter().copied().collect();
    set.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// How many episodes of these seasons can be watched now.
pub async fn visible(s: &AppState, tmdb_id: i64, seasons: &[i64]) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(DISTINCT e.season * 10000 + e.episode) FROM episodes e JOIN shows sh ON sh.id = e.show_id \
         WHERE sh.tmdb_id = ? AND sh.missing = 0 AND e.missing = 0 AND e.id NOT IN (SELECT id FROM hidden_episodes) \
         AND instr(',' || ? || ',', ',' || e.season || ',') > 0",
    )
    .bind(tmdb_id)
    .bind(join(seasons))
    .fetch_one(&s.db)
    .await
}

/// The show's seasons (specials left out). Sonarr's numbers count when it
/// answers, since it does the fetching; TMDB's otherwise.
pub async fn list(s: &AppState, tmdb_id: i64) -> Result<Vec<Season>, sqlx::Error> {
    let here: BTreeMap<i64, i64> = sqlx::query_as::<_, (i64, i64)>(
        "SELECT e.season, COUNT(DISTINCT e.episode) FROM episodes e JOIN shows sh ON sh.id = e.show_id \
         WHERE sh.tmdb_id = ? AND sh.missing = 0 AND e.missing = 0 AND e.season > 0 GROUP BY e.season",
    )
    .bind(tmdb_id)
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .collect();
    let request: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT status, seasons FROM requests WHERE kind = 'show' AND tmdb_id = ?")
            .bind(tmdb_id)
            .fetch_optional(&s.db)
            .await?;
    let waiting = request.filter(|r| r.0 == "requested" || r.0 == "sent").map(|r| r.1.map(|l| parse(&l)));

    let mut counts: BTreeMap<i64, Option<i64>> = BTreeMap::new();
    let mut followed: BTreeSet<i64> = BTreeSet::new();
    if let Some(tmdb) = &s.tmdb {
        match tmdb.json(&format!("tv/{tmdb_id}")).await {
            Ok(v) => {
                for season in v["seasons"].as_array().into_iter().flatten() {
                    if let Some(n) = season["season_number"].as_i64() {
                        counts.insert(n, season["episode_count"].as_i64().filter(|c| *c > 0));
                    }
                }
            }
            Err(e) => tracing::warn!("seasons of {tmdb_id}: {e:#}"),
        }
        if crate::media_arr::shows_active(s).await {
            if let Some(theirs) = crate::media_arr::seasons_info(s, tmdb_id).await {
                counts = theirs
                    .iter()
                    .map(|t| (t.number, t.episodes.filter(|c| *c > 0).or_else(|| counts.get(&t.number).copied().flatten())))
                    .collect();
                followed = theirs.iter().filter(|t| t.monitored).map(|t| t.number).collect();
            }
        } else if let Some(sonarr) = &s.sonarr {
            let asked = async {
                match tmdb.tvdb_id(tmdb_id).await? {
                    Some(tvdb) => sonarr.seasons(tvdb).await,
                    None => Ok(Vec::new()),
                }
            };
            match tokio::time::timeout(std::time::Duration::from_secs(8), asked).await {
                Ok(Ok(theirs)) if !theirs.is_empty() => {
                    counts = theirs
                        .iter()
                        .map(|t| (t.number, t.episodes.filter(|c| *c > 0).or_else(|| counts.get(&t.number).copied().flatten())))
                        .collect();
                    followed = theirs.iter().filter(|t| t.monitored).map(|t| t.number).collect();
                }
                Ok(Ok(_)) => {}
                Ok(Err(e)) => tracing::warn!("seasons of {tmdb_id}: {e:#}"),
                Err(_) => tracing::warn!("seasons of {tmdb_id}: Sonarr took too long"),
            }
        }
    }
    for n in here.keys() {
        counts.entry(*n).or_insert(None);
    }
    Ok(counts
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(number, episodes)| {
            let have = here.get(&number).copied().unwrap_or(0);
            let asked = followed.contains(&number)
                || waiting.as_ref().is_some_and(|w| w.as_ref().is_none_or(|l| l.contains(&number)));
            let state = if episodes.is_some_and(|all| have >= all) {
                "here"
            } else if asked {
                "asked"
            } else {
                "open"
            };
            Season { number, episodes, here: have, state }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn season_lists_are_kept_in_order() {
        assert_eq!(super::join(&[3, 1, 3]), "1,3");
        assert_eq!(super::parse("1,3"), [1, 3]);
        assert!(super::parse("").is_empty());
    }
}
