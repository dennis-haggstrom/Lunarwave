//! Palantíri core: the shared Rust code the apps use to talk to a
//! Palantíri server. The Flutter apps call it through flutter_rust_bridge.

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("could not reach the server: {0}")]
    Network(String),
    #[error("sign in first")]
    Unauthorized,
    #[error("{0}")]
    Server(String),
}

impl From<reqwest::Error> for CoreError {
    fn from(e: reqwest::Error) -> Self {
        CoreError::Network(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub setup_needed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub is_admin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub token: String,
    pub user: User,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Movie {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub runtime_min: Option<i64>,
    pub rating: Option<f64>,
    pub genres: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub added_at: String,
    pub size_bytes: i64,
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub watched: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shelf {
    pub id: String,
    pub title: String,
    pub films: Vec<Movie>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Home {
    #[serde(default)]
    pub spotlight: Vec<Movie>,
    pub continue_watching: Vec<Movie>,
    pub recently_added: Vec<Movie>,
    #[serde(default)]
    pub shelves: Vec<Shelf>,
    #[serde(default)]
    pub film_count: i64,
}

/// A connection to one Palantíri server.
#[derive(Clone)]
pub struct Client {
    base: String,
    token: Option<String>,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

impl Client {
    pub fn new(base_url: &str) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Palantiri-App/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("http client");
        Self { base: base_url.trim_end_matches('/').to_string(), token: None, http }
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let r = self.http.request(method, format!("{}{path}", self.base));
        match &self.token {
            Some(t) => r.bearer_auth(t),
            None => r,
        }
    }

    async fn check(res: reqwest::Response) -> Result<reqwest::Response> {
        let status = res.status();
        if status.is_success() {
            return Ok(res);
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(CoreError::Unauthorized);
        }
        let msg = res
            .json::<ErrorBody>()
            .await
            .map(|b| b.error)
            .unwrap_or_else(|_| format!("server answered {status}"));
        Err(CoreError::Server(msg))
    }

    async fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T> {
        let res = self.req(reqwest::Method::GET, path).send().await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn info(&self) -> Result<ServerInfo> {
        self.get("/api/health").await
    }

    async fn sign_in_at(&mut self, path: &str, name: &str, password: &str, device: &str) -> Result<Session> {
        let res = self
            .req(reqwest::Method::POST, path)
            .json(&serde_json::json!({ "name": name, "password": password, "device": device }))
            .send()
            .await?;
        let session: Session = Self::check(res).await?.json().await?;
        self.token = Some(session.token.clone());
        Ok(session)
    }

    pub async fn login(&mut self, name: &str, password: &str, device: &str) -> Result<Session> {
        self.sign_in_at("/api/auth/login", name, password, device).await
    }

    /// First run: creates the Keeper account.
    pub async fn setup(&mut self, name: &str, password: &str, device: &str) -> Result<Session> {
        self.sign_in_at("/api/setup", name, password, device).await
    }

    pub async fn logout(&mut self) -> Result<()> {
        let res = self.req(reqwest::Method::POST, "/api/auth/logout").send().await?;
        Self::check(res).await?;
        self.token = None;
        Ok(())
    }

    pub async fn me(&self) -> Result<User> {
        self.get("/api/me").await
    }

    pub async fn home(&self) -> Result<Home> {
        self.get("/api/home").await
    }

    pub async fn movies(&self, sort: &str) -> Result<Vec<Movie>> {
        self.get(&format!("/api/movies?sort={sort}")).await
    }

    pub async fn movie(&self, id: i64) -> Result<Movie> {
        self.get(&format!("/api/movies/{id}")).await
    }

    pub async fn save_progress(&self, id: i64, position_secs: f64, duration_secs: Option<f64>) -> Result<()> {
        let res = self
            .req(reqwest::Method::PUT, &format!("/api/movies/{id}/progress"))
            .json(&serde_json::json!({ "position_secs": position_secs, "duration_secs": duration_secs }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn set_watched(&self, id: i64, watched: bool) -> Result<()> {
        let res = self
            .req(reqwest::Method::POST, &format!("/api/movies/{id}/watched"))
            .json(&serde_json::json!({ "watched": watched }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    /// A link mpv can open directly (the token rides in the query).
    pub fn stream_url(&self, id: i64) -> String {
        format!("{}/api/movies/{id}/stream?token={}", self.base, self.token.as_deref().unwrap_or_default())
    }

    /// Full address of a poster or backdrop path from the server.
    pub fn image_url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}
