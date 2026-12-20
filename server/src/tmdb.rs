//! Posters and details from The Movie Database (TMDB).

use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::Path;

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
            .user_agent("Palantiri/0.1")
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

    pub async fn details(&self, id: i64) -> Result<MovieDetails> {
        Ok(self
            .get(format!("{}/movie/{id}", self.api))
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
