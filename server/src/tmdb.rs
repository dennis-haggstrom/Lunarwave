//! Posters and details from The Movie Database (TMDB).

use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long a list from TMDB counts as new, and how long it is still used
/// when TMDB doesn't answer.
const LIST_FRESH: Duration = Duration::from_secs(3600);
const LIST_KEPT: Duration = Duration::from_secs(24 * 3600);
static LISTS: LazyLock<Mutex<HashMap<String, (Instant, Vec<Found>)>>> = LazyLock::new(Default::default);

#[derive(Clone)]
pub struct Tmdb {
    http: reqwest::Client,
    api: String,
    images: String,
    key: String,
}

#[derive(Debug, Deserialize)]
struct SearchResults {
    results: Vec<SearchHit>,
}

#[derive(Debug, Deserialize)]
struct SearchHit {
    id: i64,
}

#[derive(Debug, Deserialize)]
pub struct MovieDetails {
    pub id: i64,
    pub title: String,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub release_date: Option<String>,
    pub runtime: Option<i64>,
    pub vote_average: Option<f64>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    #[serde(default)]
    pub genres: Vec<Genre>,
}

#[derive(Debug, Deserialize)]
pub struct Genre {
    pub name: String,
}

impl MovieDetails {
    pub fn year(&self) -> Option<i32> {
        self.release_date.as_deref()?.get(..4)?.parse().ok()
    }
}

impl Tmdb {
    pub fn new(key: String, api: String, images: String) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("Lunarwave/0.1")
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .expect("http client");
        Self {
            http,
            api,
            images,
            key,
        }
    }

    fn get(&self, url: String) -> reqwest::RequestBuilder {
        // A v4 read access token is a long JWT; a v3 key is 32 hex characters.
        if self.key.len() > 40 {
            self.http.get(url).bearer_auth(&self.key)
        } else {
            self.http.get(url).query(&[("api_key", &self.key)])
        }
    }

    /// Anything else TMDB knows, as it says it.
    pub async fn json(&self, path: &str) -> Result<serde_json::Value> {
        Ok(self.get(format!("{}/{path}", self.api)).send().await?.error_for_status()?.json().await?)
    }

    pub async fn find_movie(&self, title: &str, year: Option<i32>) -> Result<Option<i64>> {
        let mut req = self
            .get(format!("{}/search/movie", self.api))
            .query(&[("query", title), ("include_adult", "false")]);
        if let Some(y) = year {
            req = req.query(&[("year", y.to_string())]);
        }
        let res: SearchResults = req.send().await?.error_for_status()?.json().await?;
        if let Some(hit) = res.results.first() {
            return Ok(Some(hit.id));
        }
        // Folder years are sometimes off by one: retry without the year.
        if year.is_some() {
            return Box::pin(self.find_movie(title, None)).await;
        }
        Ok(None)
    }

    /// The film ("movie") or show ("tv") with that number at IMDb.
    pub async fn find_imdb(&self, imdb: &str, kind: &str) -> Result<Option<i64>> {
        let v: serde_json::Value = self
            .get(format!("{}/find/{imdb}", self.api))
            .query(&[("external_source", "imdb_id")])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(v[format!("{kind}_results")][0]["id"].as_i64())
    }

    pub async fn details(&self, id: i64) -> Result<MovieDetails> {
        Ok(self
            .get(format!("{}/movie/{id}", self.api))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    /// Collection, videos and age ratings of a film (extras.rs).
    pub async fn movie_extras(&self, id: i64) -> Result<crate::extras::MovieExtras> {
        Ok(self
            .get(format!("{}/movie/{id}", self.api))
            .query(&[
                ("append_to_response", "videos,release_dates,credits,images,translations"),
                ("include_image_language", "en,sv,null"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    /// (country, rating) of a film, for the age limit in Discover.
    pub async fn movie_ratings(&self, id: i64) -> Result<Vec<(String, String)>> {
        let r: crate::extras::ReleaseDates =
            self.get(format!("{}/movie/{id}/release_dates", self.api)).send().await?.error_for_status()?.json().await?;
        Ok(r.results
            .into_iter()
            .flat_map(|c| c.release_dates.into_iter().map(move |r| (c.iso_3166_1.clone(), r.certification)))
            .collect())
    }

    /// The same for a show.
    pub async fn show_ratings(&self, id: i64) -> Result<Vec<(String, String)>> {
        let r: crate::extras::ContentRatings =
            self.get(format!("{}/tv/{id}/content_ratings", self.api)).send().await?.error_for_status()?.json().await?;
        Ok(r.results.into_iter().map(|c| (c.iso_3166_1, c.rating)).collect())
    }

    pub async fn show_extras(&self, id: i64) -> Result<crate::extras::ShowExtras> {
        Ok(self
            .get(format!("{}/tv/{id}", self.api))
            .query(&[
                ("append_to_response", "videos,content_ratings,aggregate_credits,images,translations"),
                ("include_image_language", "en,sv,null"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    /// Downloads an image once into `dir` and returns its file name.
    pub async fn cache_image(&self, path: &str, size: &str, dir: &Path) -> Result<String> {
        let name = format!("{size}-{}", path.trim_start_matches('/'));
        let target = dir.join(&name);
        if !target.exists() {
            let bytes = self
                .http
                .get(format!("{}/{size}{path}", self.images))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            tokio::fs::create_dir_all(dir).await?;
            let tmp = dir.join(format!(".{name}.part"));
            tokio::fs::write(&tmp, &bytes)
                .await
                .context("write image")?;
            tokio::fs::rename(&tmp, &target).await?;
        }
        Ok(name)
    }
}

#[derive(Debug, Deserialize)]
pub struct ShowDetails {
    pub id: i64,
    pub name: String,
    pub overview: Option<String>,
    pub first_air_date: Option<String>,
    pub vote_average: Option<f64>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    #[serde(default)]
    pub genres: Vec<Genre>,
}

impl ShowDetails {
    pub fn year(&self) -> Option<i32> {
        self.first_air_date.as_deref()?.get(..4)?.parse().ok()
    }
}

#[derive(Debug, Deserialize)]
pub struct SeasonDetails {
    #[serde(default)]
    pub episodes: Vec<EpisodeDetails>,
}

#[derive(Debug, Deserialize)]
pub struct EpisodeDetails {
    pub episode_number: i32,
    pub name: Option<String>,
    pub overview: Option<String>,
    pub still_path: Option<String>,
    pub runtime: Option<i64>,
    pub air_date: Option<String>,
}

impl Tmdb {
    pub async fn find_show(&self, title: &str, year: Option<i32>) -> Result<Option<i64>> {
        let mut req = self
            .get(format!("{}/search/tv", self.api))
            .query(&[("query", title)]);
        if let Some(y) = year {
            req = req.query(&[("first_air_date_year", y.to_string())]);
        }
        let res: SearchResults = req.send().await?.error_for_status()?.json().await?;
        if let Some(hit) = res.results.first() {
            return Ok(Some(hit.id));
        }
        if year.is_some() {
            return Box::pin(self.find_show(title, None)).await;
        }
        Ok(None)
    }

    pub async fn show(&self, id: i64) -> Result<ShowDetails> {
        Ok(self
            .get(format!("{}/tv/{id}", self.api))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    pub async fn season(&self, id: i64, season: i32) -> Result<SeasonDetails> {
        Ok(self
            .get(format!("{}/tv/{id}/season/{season}", self.api))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
}

/// A film or show from TMDB search or discover lists, for requests.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Found {
    /// "movie" or "show".
    pub kind: &'static str,
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
}

impl Found {
    /// Reads one result; `kind` is used when the result does not say
    /// (movie and tv lists), and people are skipped.
    fn from_json(v: &serde_json::Value, kind: Option<&'static str>) -> Option<Self> {
        let kind = match v["media_type"].as_str() {
            Some("movie") => "movie",
            Some("tv") => "show",
            Some(_) => return None,
            None => kind?,
        };
        let (title, date) = if kind == "movie" {
            (v["title"].as_str()?, v["release_date"].as_str())
        } else {
            (v["name"].as_str()?, v["first_air_date"].as_str())
        };
        Some(Self {
            kind,
            tmdb_id: v["id"].as_i64()?,
            title: title.to_string(),
            year: date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok()),
            overview: v["overview"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            rating: v["vote_average"].as_f64().filter(|r| *r > 0.0),
            poster_path: v["poster_path"].as_str().map(str::to_owned),
            backdrop_path: v["backdrop_path"].as_str().map(str::to_owned),
        })
    }
}

impl Tmdb {
    async fn list(
        &self,
        path: &str,
        query: &[(&str, &str)],
        kind: Option<&'static str>,
    ) -> Result<Vec<Found>> {
        // Discover asks for the same few lists on every visit, by everyone.
        let key = format!("{} {path} {query:?}", self.api);
        let had = LISTS.lock().unwrap().get(&key).cloned();
        if let Some((at, found)) = &had {
            if at.elapsed() < LIST_FRESH {
                return Ok(found.clone());
            }
        }
        match self.ask_list(path, query, kind).await {
            Ok(found) => {
                let mut all = LISTS.lock().unwrap();
                if all.len() >= 500 {
                    all.retain(|_, (at, _)| at.elapsed() < LIST_FRESH);
                }
                if all.len() < 500 {
                    all.insert(key, (Instant::now(), found.clone()));
                }
                Ok(found)
            }
            // TMDB is down: what it said earlier today is better than nothing.
            Err(e) => match had {
                Some((at, found)) if at.elapsed() < LIST_KEPT => {
                    tracing::warn!("TMDB: {e:#}; showing the list from before");
                    Ok(found)
                }
                _ => Err(e),
            },
        }
    }

    async fn ask_list(
        &self,
        path: &str,
        query: &[(&str, &str)],
        kind: Option<&'static str>,
    ) -> Result<Vec<Found>> {
        let v: serde_json::Value = self
            .get(format!("{}/{path}", self.api))
            .query(query)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(v["results"]
            .as_array()
            .map(|a| a.iter().filter_map(|r| Found::from_json(r, kind)).collect())
            .unwrap_or_default())
    }

    /// Films and shows matching the words, most popular first.
    pub async fn search(&self, query: &str) -> Result<Vec<Found>> {
        self.list(
            "search/multi",
            &[("query", query), ("include_adult", "false")],
            None,
        )
        .await
    }

    /// One page (20 titles) of a Discover row.
    pub async fn row(&self, name: &str, page: u32) -> Result<Vec<Found>> {
        let page = page.clamp(1, 50).to_string();
        let today = chrono_today();
        let (path, kind): (&str, Option<&'static str>) = match name {
            "trending" => ("trending/all/week", None),
            "popular_movies" => ("movie/popular", Some("movie")),
            "popular_shows" => ("tv/popular", Some("show")),
            "now_playing" => ("movie/now_playing", Some("movie")),
            "top_movies" => ("movie/top_rated", Some("movie")),
            "top_shows" => ("tv/top_rated", Some("show")),
            "on_the_air" => ("tv/on_the_air", Some("show")),
            // Films not out yet, soonest first (TMDB's own "upcoming" mixes
            // in films already released).
            "upcoming" => {
                return self
                    .list(
                        "discover/movie",
                        &[
                            ("primary_release_date.gte", today.as_str()),
                            ("sort_by", "popularity.desc"),
                            ("include_adult", "false"),
                            ("page", page.as_str()),
                        ],
                        Some("movie"),
                    )
                    .await;
            }
            _ => anyhow::bail!("no such row"),
        };
        self.list(path, &[("page", page.as_str())], kind).await
    }

    /// The Discover rows of a kids profile, from TMDB's films and shows for
    /// children and families: the ordinary rows would be nearly empty once
    /// the age limit has gone over them. None: no such row for them.
    pub async fn kids_row(&self, name: &str, page: u32) -> Result<Vec<Found>> {
        let page = page.clamp(1, 50).to_string();
        let today = chrono_today();
        // 10751 family, 10762 kids, 16 animation (TMDB's genre numbers).
        let (path, kind, more): (&str, &'static str, Vec<(&str, &str)>) = match name {
            "trending" | "now_playing" | "popular_movies" => ("discover/movie", "movie", vec![("sort_by", "popularity.desc")]),
            "top_movies" => ("discover/movie", "movie", vec![("sort_by", "vote_average.desc"), ("vote_count.gte", "500")]),
            "upcoming" => {
                ("discover/movie", "movie", vec![("sort_by", "popularity.desc"), ("primary_release_date.gte", today.as_str())])
            }
            "popular_shows" | "on_the_air" => ("discover/tv", "show", vec![("sort_by", "popularity.desc")]),
            "top_shows" => ("discover/tv", "show", vec![("sort_by", "vote_average.desc"), ("vote_count.gte", "100")]),
            _ => anyhow::bail!("no such row"),
        };
        let genres = if kind == "movie" { "10751" } else { "10762|10751" };
        let mut q = vec![("with_genres", genres), ("include_adult", "false"), ("page", page.as_str())];
        q.extend(more);
        self.list(path, &q, Some(kind)).await
    }

    /// Trending this week, films and shows mixed.
    pub async fn trending(&self) -> Result<Vec<Found>> {
        self.list("trending/all/week", &[], None).await
    }

    pub async fn popular_movies(&self) -> Result<Vec<Found>> {
        self.list("movie/popular", &[], Some("movie")).await
    }

    pub async fn popular_shows(&self) -> Result<Vec<Found>> {
        self.list("tv/popular", &[], Some("show")).await
    }

    pub async fn upcoming_movies(&self) -> Result<Vec<Found>> {
        self.list("movie/upcoming", &[], Some("movie")).await
    }

    /// One film or show, for a request.
    pub async fn found(&self, kind: &str, id: i64) -> Result<Found> {
        let path = if kind == "movie" {
            format!("movie/{id}")
        } else {
            format!("tv/{id}")
        };
        let v: serde_json::Value = self
            .get(format!("{}/{path}", self.api))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Found::from_json(&v, Some(if kind == "movie" { "movie" } else { "show" }))
            .context("TMDB returned no title")
    }

    /// The TVDB id of a show, which Sonarr uses.
    pub async fn tvdb_id(&self, show_id: i64) -> Result<Option<i64>> {
        let v: serde_json::Value = self
            .get(format!("{}/tv/{show_id}/external_ids", self.api))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(v["tvdb_id"].as_i64())
    }

    /// Downloads a poster or backdrop for search results into the cache.
    pub async fn cache_found_image(&self, size: &str, file: &str, dir: &Path) -> Result<String> {
        self.cache_image(&format!("/{file}"), size, dir).await
    }
}

#[cfg(test)]
mod tests {
    use super::Found;
    use serde_json::json;

    #[test]
    fn reads_search_results() {
        let movie = json!({"media_type":"movie","id":1,"title":"A","release_date":"2024-05-01","vote_average":7.5});
        let show = json!({"media_type":"tv","id":2,"name":"B","first_air_date":"2019-01-01","overview":""});
        let person = json!({"media_type":"person","id":3,"name":"C"});
        let m = Found::from_json(&movie, None).unwrap();
        assert_eq!((m.kind, m.year, m.rating), ("movie", Some(2024), Some(7.5)));
        let s = Found::from_json(&show, None).unwrap();
        assert_eq!((s.kind, s.title.as_str(), s.overview), ("show", "B", None));
        assert!(Found::from_json(&person, None).is_none());
        let plain = json!({"id":4,"name":"D"});
        assert_eq!(Found::from_json(&plain, Some("show")).unwrap().kind, "show");
    }
}

/// Today as YYYY-MM-DD.
fn chrono_today() -> String {
    crate::day::today().to_string()
}

#[cfg(test)]
mod today_tests {
    #[test]
    fn today_looks_like_a_date() {
        let t = super::chrono_today();
        assert_eq!(t.len(), 10);
        assert!(t.starts_with("20"));
        assert_eq!(&t[4..5], "-");
    }
}
