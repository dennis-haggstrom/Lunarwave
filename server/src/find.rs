//! Search everywhere in your own library: films, shows, episodes, and the
//! people in them. Accents and case don't matter ("amelie" finds Amélie).
//! Only what this person may see (Films/Shows access, age limit).

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::api::{Movie, MOVIE_SELECT};
use crate::api_shows::{Episode, Show, EPISODE_SELECT, SHOW_SELECT};
use crate::auth::CurrentUser;
use crate::details::{cast_of, Person};
use crate::error::ApiError;
use crate::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/find", get(find))
}

#[derive(Deserialize)]
struct FindQuery {
    q: String,
}

#[derive(Serialize, Default)]
struct Found {
    films: Vec<Movie>,
    shows: Vec<Show>,
    episodes: Vec<Episode>,
    people: Vec<FoundPerson>,
}

#[derive(Serialize)]
struct FoundPerson {
    name: String,
    photo_url: Option<String>,
    films: Vec<i64>,
    shows: Vec<i64>,
}

/// Lower case without accents, for matching.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'ē' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            'ñ' => 'n',
            'ç' => 'c',
            'æ' => 'a',
            c => c,
        })
        .collect()
}

/// Every word of the query is in the text (in any order); a match at the
/// start of the text or of a word ranks higher.
fn rank(text: &str, words: &[String]) -> Option<u32> {
    let t = fold(text);
    if !words.iter().all(|w| t.contains(w.as_str())) {
        return None;
    }
    let first = &words[0];
    Some(if t.starts_with(first.as_str()) {
        0
    } else if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(first.as_str())) {
        1
    } else {
        2
    })
}

/// The best rank of a film's titles: the one shown, the original one and
/// the Swedish one, each with the year.
fn rank_any(title: &str, others: Option<&str>, year: Option<i64>, words: &[String]) -> Option<u32> {
    let year = year.map(|y| y.to_string()).unwrap_or_default();
    std::iter::once(title)
        .chain(others.into_iter().flat_map(|o| o.split(" · ")))
        .filter_map(|t| rank(&format!("{t} {year}"), words))
        .min()
}

async fn find(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Query(q): Query<FindQuery>,
) -> Result<Json<Found>, ApiError> {
    let words: Vec<String> = fold(q.q.trim()).split_whitespace().map(str::to_string).collect();
    if words.is_empty() {
        return Ok(Json(Found::default()));
    }
    let mut out = Found::default();
    let films_ok = user.is_admin || user.can_films;
    let shows_ok = user.is_admin || user.can_shows;
    if films_ok {
        let all = sqlx::query_as::<_, Movie>(MOVIE_SELECT).bind(user.id).fetch_all(&s.db).await?;
        let mut hits: Vec<(u32, Movie)> = all
            .into_iter()
            .filter_map(|m| rank_any(&m.title, m.other_titles.as_deref(), m.year, &words).map(|r| (r, m)))
            .collect();
        hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.title.cmp(&b.1.title)));
        out.films = hits.into_iter().take(30).map(|x| crate::api::finish(x.1)).collect();
    }
    if shows_ok {
        let all = sqlx::query_as::<_, Show>(SHOW_SELECT).bind(user.id).fetch_all(&s.db).await?;
        let mut hits: Vec<(u32, Show)> = all.into_iter().filter_map(|x| rank_any(&x.title, x.other_titles.as_deref(), x.year, &words).map(|r| (r, x))).collect();
        hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.title.cmp(&b.1.title)));
        out.shows = hits.into_iter().take(20).map(|x| crate::api_shows::show_urls(x.1)).collect();
        // Episodes by their own title (not the show's: that's the show).
        let eps = sqlx::query_as::<_, Episode>(&format!("{EPISODE_SELECT} AND e.title IS NOT NULL"))
            .bind(user.id)
            .fetch_all(&s.db)
            .await?;
        let mut hits: Vec<(u32, Episode)> = eps
            .into_iter()
            .filter_map(|e| rank(e.title.as_deref().unwrap_or(""), &words).map(|r| (r, e)))
            .collect();
        hits.sort_by(|a, b| a.0.cmp(&b.0));
        out.episodes = hits.into_iter().take(20).map(|x| crate::api_shows::episode_urls(x.1)).collect();
    }
    // People: from the cast lists of what this person may see.
    let mut people: Vec<(u32, FoundPerson)> = Vec::new();
    let mut add = |p: Person, film: Option<i64>, show: Option<i64>| {
        let Some(r) = rank(&p.name, &words) else { return };
        let found = match people.iter_mut().find(|x| x.1.name == p.name) {
            Some(x) => &mut x.1,
            None => {
                people.push((r, FoundPerson { name: p.name.clone(), photo_url: p.photo_url.clone(), films: vec![], shows: vec![] }));
                &mut people.last_mut().unwrap().1
            }
        };
        if found.photo_url.is_none() {
            found.photo_url = p.photo_url;
        }
        found.films.extend(film);
        found.shows.extend(show);
    };
    if films_ok {
        let rows: Vec<(i64, Option<String>)> = sqlx::query_as(&format!(
            "SELECT m.id, (SELECT cast_json FROM movies WHERE id = m.id) FROM ({MOVIE_SELECT}) m"
        ))
        .bind(user.id)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
        for (id, cast) in rows {
            for p in cast_of(cast.as_deref()) {
                add(p, Some(id), None);
            }
        }
    }
    if shows_ok {
        let rows: Vec<(i64, Option<String>)> = sqlx::query_as(&format!(
            "SELECT x.id, (SELECT cast_json FROM shows WHERE id = x.id) FROM ({SHOW_SELECT}) x"
        ))
        .bind(user.id)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
        for (id, cast) in rows {
            for p in cast_of(cast.as_deref()) {
                add(p, None, Some(id));
            }
        }
    }
    people.sort_by(|a, b| a.0.cmp(&b.0).then((b.1.films.len() + b.1.shows.len()).cmp(&(a.1.films.len() + a.1.shows.len()))));
    out.people = people.into_iter().take(10).map(|x| x.1).collect();
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    #[test]
    fn folding_and_rank() {
        assert_eq!(super::fold("Amélie Ångström"), "amelie angstrom");
        let w = vec!["ring".to_string()];
        assert_eq!(super::rank("The Lord of the Rings", &w), Some(1));
        assert_eq!(super::rank("Ringu", &w), Some(0));
        assert_eq!(super::rank("Alien", &w), None);
        let w = vec!["sagan".to_string(), "ring".to_string()];
        let other = Some("Le Seigneur · Sagan om ringen");
        assert_eq!(super::rank_any("The Fellowship of the Ring", other, Some(2001), &w), Some(0));
        assert_eq!(super::rank_any("The Fellowship of the Ring", None, Some(2001), &w), None);
    }
}
