//! Extras from TMDB, fetched in the background: which collection a film
//! belongs to (The Lord of the Rings…), a trailer, and the age rating
//! (Swedish first, then US/German/British), used by kids profiles.

use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;

use crate::{AppState, now};

#[derive(Debug, Deserialize, Default)]
pub struct MovieExtras {
    pub belongs_to_collection: Option<Collection>,
    #[serde(default)]
    pub videos: Videos,
    #[serde(default)]
    pub release_dates: ReleaseDates,
}

#[derive(Debug, Deserialize)]
pub struct Collection {
    pub id: i64,
    pub name: String,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Videos {
    #[serde(default)]
    pub results: Vec<Video>,
}

#[derive(Debug, Deserialize)]
pub struct Video {
    pub key: String,
    pub site: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub official: bool,
    #[serde(default)]
    pub iso_639_1: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ReleaseDates {
    #[serde(default)]
    pub results: Vec<CountryRelease>,
}

#[derive(Debug, Deserialize)]
pub struct CountryRelease {
    pub iso_3166_1: String,
    #[serde(default)]
    pub release_dates: Vec<Release>,
}

#[derive(Debug, Deserialize)]
pub struct Release {
    #[serde(default)]
    pub certification: String,
}

#[derive(Debug, Deserialize, Default)]
pub struct ShowExtras {
    #[serde(default)]
    pub videos: Videos,
    #[serde(default)]
    pub content_ratings: ContentRatings,
}

#[derive(Debug, Deserialize, Default)]
pub struct ContentRatings {
    #[serde(default)]
    pub results: Vec<ContentRating>,
}

#[derive(Debug, Deserialize)]
pub struct ContentRating {
    pub iso_3166_1: String,
    #[serde(default)]
    pub rating: String,
}

const COUNTRIES: [&str; 4] = ["SE", "US", "DE", "GB"];

/// The age a rating means, for the countries we look at.
pub fn age_of(country: &str, rating: &str) -> Option<i64> {
    let r = rating.trim().to_ascii_uppercase();
    if r.is_empty() || r == "NR" || r == "UNRATED" {
        return None;
    }
    match country {
        "SE" => match r.as_str() {
            "BTL" | "ALL" => Some(0),
            _ => r.trim_end_matches('+').parse().ok(),
        },
        "DE" => r.parse().ok(),
        "GB" => match r.as_str() {
            "U" => Some(0),
            "PG" => Some(8),
            "12A" | "12" => Some(12),
            "15" => Some(15),
            "18" | "R18" => Some(18),
            _ => None,
        },
        _ => match r.as_str() {
            "G" | "TV-Y" | "TV-G" => Some(0),
            "TV-Y7" | "TV-Y7-FV" => Some(7),
            "PG" | "TV-PG" => Some(10),
            "PG-13" => Some(13),
            "TV-14" => Some(14),
            "R" | "TV-MA" => Some(17),
            "NC-17" => Some(18),
            _ => None,
        },
    }
}

/// (certification shown, age) from per-country ratings, Sweden first.
pub fn pick_rating(by_country: &[(String, String)]) -> Option<(String, i64)> {
    for c in COUNTRIES {
        for (country, rating) in by_country.iter().filter(|(k, _)| k == c) {
            if let Some(age) = age_of(c, rating) {
                let shown = if c == "SE" {
                    format!("{rating} (SE)")
                } else {
                    format!("{rating} ({c})")
                };
                return Some((shown, age));
            }
            let _ = country;
        }
    }
    None
}

/// The best trailer: official YouTube trailers first, English first.
pub fn pick_trailer(v: &Videos) -> Option<String> {
    let mut list: Vec<&Video> = v
        .results
        .iter()
        .filter(|x| {
            x.site.eq_ignore_ascii_case("youtube") && (x.kind == "Trailer" || x.kind == "Teaser")
        })
        .collect();
    list.sort_by_key(|x| {
        (
            x.kind != "Trailer",
            !x.official,
            x.iso_639_1.as_deref() != Some("en"),
        )
    });
    list.first().map(|x| x.key.clone())
}

async fn movie_pass(s: &AppState, tmdb: &crate::tmdb::Tmdb) -> Result<usize> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT id, tmdb_id FROM movies WHERE missing = 0 AND tmdb_id IS NOT NULL \
         AND (extras_at IS NULL OR extras_at < strftime('%Y-%m-%dT%H:%M:%S', 'now', '-30 days')) LIMIT 150",
    )
    .fetch_all(&s.db)
    .await?;
    let images = s.config.data_dir.join("images");
    let mut done = 0;
    for (id, tmdb_id) in rows {
        let x: MovieExtras = match tmdb.movie_extras(tmdb_id).await {
            Ok(x) => x,
            Err(e) => {
                tracing::debug!("extras for film {tmdb_id}: {e:#}");
                continue;
            }
        };
        let ratings: Vec<(String, String)> = x
            .release_dates
            .results
            .iter()
            .flat_map(|c| {
                c.release_dates
                    .iter()
                    .map(|r| (c.iso_3166_1.clone(), r.certification.clone()))
            })
            .collect();
        let rating = pick_rating(&ratings);
        let (mut cposter, mut cbackdrop) = (None, None);
        if let Some(c) = &x.belongs_to_collection {
            if let Some(p) = &c.poster_path {
                cposter = tmdb.cache_image(p, "w500", &images).await.ok();
            }
            if let Some(p) = &c.backdrop_path {
                cbackdrop = tmdb.cache_image(p, "w1280", &images).await.ok();
            }
        }
        sqlx::query(
            "UPDATE movies SET collection_id = ?, collection_name = ?, collection_poster = ?, collection_backdrop = ?, \
             trailer = ?, certification = ?, age = ?, extras_at = ? WHERE id = ?",
        )
        .bind(x.belongs_to_collection.as_ref().map(|c| c.id))
        .bind(x.belongs_to_collection.as_ref().map(|c| c.name.clone()))
        .bind(cposter)
        .bind(cbackdrop)
        .bind(pick_trailer(&x.videos))
        .bind(rating.as_ref().map(|r| r.0.clone()))
        .bind(rating.as_ref().map(|r| r.1))
        .bind(now())
        .bind(id)
        .execute(&s.db)
        .await?;
        done += 1;
    }
    Ok(done)
}

async fn show_pass(s: &AppState, tmdb: &crate::tmdb::Tmdb) -> Result<usize> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT id, tmdb_id FROM shows WHERE missing = 0 AND tmdb_id IS NOT NULL \
         AND (extras_at IS NULL OR extras_at < strftime('%Y-%m-%dT%H:%M:%S', 'now', '-30 days')) LIMIT 100",
    )
    .fetch_all(&s.db)
    .await?;
    let mut done = 0;
    for (id, tmdb_id) in rows {
        let x: ShowExtras = match tmdb.show_extras(tmdb_id).await {
            Ok(x) => x,
            Err(_) => continue,
        };
        let ratings: Vec<(String, String)> = x
            .content_ratings
            .results
            .iter()
            .map(|c| (c.iso_3166_1.clone(), c.rating.clone()))
            .collect();
        let rating = pick_rating(&ratings);
        sqlx::query(
            "UPDATE shows SET trailer = ?, certification = ?, age = ?, extras_at = ? WHERE id = ?",
        )
        .bind(pick_trailer(&x.videos))
        .bind(rating.as_ref().map(|r| r.0.clone()))
        .bind(rating.as_ref().map(|r| r.1))
        .bind(now())
        .bind(id)
        .execute(&s.db)
        .await?;
        done += 1;
    }
    Ok(done)
}

pub async fn run_forever(s: AppState) {
    tokio::time::sleep(Duration::from_secs(90)).await;
    loop {
        if let Some(tmdb) = s.tmdb.clone() {
            // Keep going while there is a backlog, then rest.
            loop {
                let m = movie_pass(&s, &tmdb).await.unwrap_or(0);
                let sh = show_pass(&s, &tmdb).await.unwrap_or(0);
                if m + sh > 0 {
                    tracing::info!("extras: {m} films, {sh} shows");
                }
                if m < 150 && sh < 100 {
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(3 * 3600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages() {
        assert_eq!(age_of("SE", "Btl"), Some(0));
        assert_eq!(age_of("SE", "11"), Some(11));
        assert_eq!(age_of("US", "PG-13"), Some(13));
        assert_eq!(age_of("US", "TV-MA"), Some(17));
        assert_eq!(age_of("GB", "12A"), Some(12));
        assert_eq!(age_of("US", ""), None);
        let r = pick_rating(&[("US".into(), "R".into()), ("SE".into(), "15".into())]);
        assert_eq!(r, Some(("15 (SE)".into(), 15)));
        let r = pick_rating(&[("SE".into(), "".into()), ("US".into(), "PG".into())]);
        assert_eq!(r, Some(("PG (US)".into(), 10)));
    }

    #[test]
    fn trailer_pick() {
        let v: Videos = serde_json::from_str(
            r#"{"results":[{"key":"t","site":"YouTube","type":"Teaser","official":true,"iso_639_1":"en"},
                          {"key":"a","site":"YouTube","type":"Trailer","official":false,"iso_639_1":"en"},
                          {"key":"b","site":"YouTube","type":"Trailer","official":true,"iso_639_1":"en"}]}"#,
        )
        .unwrap();
        assert_eq!(pick_trailer(&v).as_deref(), Some("b"));
    }
}
