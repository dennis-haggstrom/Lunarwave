//! Extras from TMDB, fetched in the background: which collection a film
//! belongs to (The Lord of the Rings…), a trailer, and the age rating
//! (Swedish first, then US/German/British), used by kids profiles.

use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;

use crate::{AppState, now};

#[derive(Debug, Deserialize, Default)]
pub struct MovieExtras {
    pub backdrop_path: Option<String>,
    pub belongs_to_collection: Option<Collection>,
    #[serde(default)]
    pub videos: Videos,
    #[serde(default)]
    pub release_dates: ReleaseDates,
    #[serde(default)]
    pub credits: Credits,
    #[serde(default)]
    pub images: Images,
    pub title: Option<String>,
    pub original_title: Option<String>,
    #[serde(default)]
    pub translations: Translations,
}

#[derive(Debug, Deserialize, Default)]
pub struct Translations {
    #[serde(default)]
    pub translations: Vec<Translation>,
}

#[derive(Debug, Deserialize)]
pub struct Translation {
    pub iso_639_1: String,
    #[serde(default)]
    pub data: TranslatedTitle,
}

/// Films say `title`, shows `name`; empty when it is the same.
#[derive(Debug, Deserialize, Default)]
pub struct TranslatedTitle {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

/// The original and Swedish titles, where they aren't the one shown, so
/// that searching for "Sagan om ringen" finds the film.
fn other_titles(shown: Option<&str>, original: Option<&str>, t: &Translations) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    let swedish = t.translations.iter().filter(|x| x.iso_639_1 == "sv").filter_map(|x| x.data.title.as_deref().or(x.data.name.as_deref()));
    for o in original.into_iter().chain(swedish).map(str::trim) {
        if !o.is_empty() && Some(o) != shown && !out.contains(&o) {
            out.push(o);
        }
    }
    (!out.is_empty()).then(|| out.join(" · "))
}

#[derive(Debug, Deserialize, Default)]
pub struct Credits {
    #[serde(default)]
    pub cast: Vec<CastMember>,
}

#[derive(Debug, Deserialize)]
pub struct CastMember {
    pub name: String,
    #[serde(default)]
    pub character: Option<String>,
    /// TV (aggregate credits): the parts they played.
    #[serde(default)]
    pub roles: Vec<Role>,
    pub profile_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Role {
    #[serde(default)]
    pub character: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Images {
    #[serde(default)]
    pub logos: Vec<Logo>,
    #[serde(default)]
    pub backdrops: Vec<Backdrop>,
}

#[derive(Debug, Deserialize)]
pub struct Backdrop {
    pub file_path: String,
    #[serde(default)]
    pub iso_639_1: Option<String>,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub vote_average: f64,
    #[serde(default)]
    pub vote_count: i64,
}

#[derive(Debug, Deserialize)]
pub struct Logo {
    pub file_path: String,
    #[serde(default)]
    pub iso_639_1: Option<String>,
    #[serde(default)]
    pub vote_average: f64,
}

/// Bump to fetch every film and show's extras again (new things to fetch).
const PASS: i64 = 5; // 3: title art must be see-through, 4: bigger backdrops, 5: other titles

/// Saves the best title art that is see-through. Some on TMDB are JPEGs
/// with a solid black background, which look like a black box on the page;
/// then the next best one is tried, and with none the title shows as text.
async fn save_logo(tmdb: &crate::tmdb::Tmdb, logos: &[Logo], images: &std::path::Path) -> Option<String> {
    for p in logo_order(logos).into_iter().take(4) {
        if p.ends_with(".svg") {
            continue;
        }
        if let Ok(saved) = tmdb.cache_image(p, "original", images).await {
            if crate::sized::has_alpha(&images.join(&saved)).await {
                return Some(saved);
            }
        }
    }
    None
}

/// Some films' own backdrop at TMDB is only 1280 wide, which is soft on a big
/// screen. Then the best liked one without words that is big enough.
fn bigger_backdrop<'a>(own: Option<&str>, all: &'a [Backdrop]) -> Option<&'a str> {
    let now = all.iter().find(|b| Some(b.file_path.as_str()) == own)?;
    if now.width >= 1920 {
        return None;
    }
    all.iter()
        .filter(|b| b.width >= 1920 && b.iso_639_1.is_none())
        .max_by(|a, b| (a.vote_count > 0).cmp(&(b.vote_count > 0)).then(a.vote_average.total_cmp(&b.vote_average)).then(a.width.cmp(&b.width)))
        .map(|b| b.file_path.as_str())
}

async fn save_backdrop(tmdb: &crate::tmdb::Tmdb, own: Option<&str>, x: &Images, images: &std::path::Path) -> Option<String> {
    tmdb.cache_image(bigger_backdrop(own, &x.backdrops)?, "w1280", images).await.ok()
}

/// Title art from best to worst: English, else Swedish, else one without
/// words; best voted first; PNGs before others.
fn logo_order(logos: &[Logo]) -> Vec<&str> {
    let rank = |l: &Logo| match l.iso_639_1.as_deref() {
        Some("en") => 0,
        Some("sv") => 1,
        None => 2,
        _ => 3,
    };
    let mut v: Vec<&Logo> = logos.iter().filter(|l| rank(l) < 3).collect();
    v.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then((!a.file_path.ends_with(".png")).cmp(&!b.file_path.ends_with(".png")))
            .then(b.vote_average.total_cmp(&a.vote_average))
    });
    v.into_iter().map(|l| l.file_path.as_str()).collect()
}

/// The English title art (else Swedish, else one without words), best voted.
#[allow(dead_code)]
pub fn pick_logo(logos: &[Logo]) -> Option<&str> {
    let rank = |l: &Logo| match l.iso_639_1.as_deref() {
        Some("en") => 0,
        Some("sv") => 1,
        None => 2,
        _ => 3,
    };
    logos
        .iter()
        .filter(|l| rank(l) < 3)
        .min_by(|a, b| rank(a).cmp(&rank(b)).then(b.vote_average.total_cmp(&a.vote_average)))
        .map(|l| l.file_path.as_str())
}

/// The first 15 people of the cast as JSON, their photos saved locally.
async fn cast_json(tmdb: &crate::tmdb::Tmdb, cast: &[CastMember], images: &std::path::Path) -> Option<String> {
    let mut out = Vec::new();
    for c in cast.iter().take(15) {
        let photo = match &c.profile_path {
            Some(p) => tmdb.cache_image(p, "w185", images).await.ok(),
            None => None,
        };
        let character = c
            .character
            .clone()
            .or_else(|| c.roles.first().and_then(|r| r.character.clone()))
            .filter(|x| !x.is_empty());
        out.push(serde_json::json!({ "name": c.name, "character": character, "photo": photo }));
    }
    (!out.is_empty()).then(|| serde_json::Value::Array(out).to_string())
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
    pub name: Option<String>,
    pub original_name: Option<String>,
    #[serde(default)]
    pub translations: Translations,
    pub backdrop_path: Option<String>,
    #[serde(default)]
    pub aggregate_credits: Credits,
    #[serde(default)]
    pub images: Images,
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
         AND (extras_at IS NULL OR extras_v < ? OR extras_at < strftime('%Y-%m-%dT%H:%M:%S', 'now', '-30 days')) LIMIT 150",
    )
    .bind(PASS)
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
        let logo = save_logo(tmdb, &x.images.logos, &images).await;
        let backdrop = save_backdrop(tmdb, x.backdrop_path.as_deref(), &x.images, &images).await;
        let cast = cast_json(tmdb, &x.credits.cast, &images).await;
        sqlx::query(
            "UPDATE movies SET collection_id = ?, collection_name = ?, collection_poster = ?, collection_backdrop = ?, \
             trailer = ?, certification = ?, age = ?, extras_at = ?, logo = ?, cast_json = ?, extras_v = ?, backdrop = COALESCE(?, backdrop), other_titles = ? WHERE id = ?",
        )
        .bind(x.belongs_to_collection.as_ref().map(|c| c.id))
        .bind(x.belongs_to_collection.as_ref().map(|c| c.name.clone()))
        .bind(cposter)
        .bind(cbackdrop)
        .bind(pick_trailer(&x.videos))
        .bind(rating.as_ref().map(|r| r.0.clone()))
        .bind(rating.as_ref().map(|r| r.1))
        .bind(now())
        .bind(logo)
        .bind(cast)
        .bind(PASS)
        .bind(backdrop)
        .bind(other_titles(x.title.as_deref(), x.original_title.as_deref(), &x.translations))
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
         AND (extras_at IS NULL OR extras_v < ? OR extras_at < strftime('%Y-%m-%dT%H:%M:%S', 'now', '-30 days')) LIMIT 100",
    )
    .bind(PASS)
    .fetch_all(&s.db)
    .await?;
    let images = s.config.data_dir.join("images");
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
        let logo = save_logo(tmdb, &x.images.logos, &images).await;
        let backdrop = save_backdrop(tmdb, x.backdrop_path.as_deref(), &x.images, &images).await;
        let cast = cast_json(tmdb, &x.aggregate_credits.cast, &images).await;
        sqlx::query(
            "UPDATE shows SET trailer = ?, certification = ?, age = ?, extras_at = ?, logo = ?, cast_json = ?, extras_v = ?, backdrop = COALESCE(?, backdrop), other_titles = ? WHERE id = ?",
        )
        .bind(pick_trailer(&x.videos))
        .bind(rating.as_ref().map(|r| r.0.clone()))
        .bind(rating.as_ref().map(|r| r.1))
        .bind(now())
        .bind(logo)
        .bind(cast)
        .bind(PASS)
        .bind(backdrop)
        .bind(other_titles(x.name.as_deref(), x.original_name.as_deref(), &x.translations))
        .bind(id)
        .execute(&s.db)
        .await?;
        done += 1;
    }
    Ok(done)
}

/// Something new was matched: fetch its cast, art and age rating now.
pub static MATCHED: tokio::sync::Notify = tokio::sync::Notify::const_new();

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
        let _ = tokio::time::timeout(Duration::from_secs(3 * 3600), MATCHED.notified()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_backdrops_are_swapped() {
        let b = |f: &str, width: i64, lang: Option<&str>, votes: f64| super::Backdrop {
            file_path: f.into(), iso_639_1: lang.map(str::to_string), width, vote_average: votes, vote_count: 1,
        };
        let all = [b("/own", 1280, None, 6.0), b("/words", 3840, Some("en"), 9.0), b("/good", 1920, None, 5.5), b("/worse", 3840, None, 5.0)];
        assert_eq!(super::bigger_backdrop(Some("/own"), &all), Some("/good"));
        assert_eq!(super::bigger_backdrop(Some("/worse"), &all), None);
        assert_eq!(super::bigger_backdrop(None, &all), None);
        assert_eq!(super::bigger_backdrop(Some("/own"), &all[..2]), None);
    }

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
