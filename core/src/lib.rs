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
    #[serde(default)]
    pub can_request_movies: bool,
    #[serde(default)]
    pub can_request_shows: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub is_admin: bool,
    #[serde(default = "yes")]
    pub can_films: bool,
    #[serde(default = "yes")]
    pub can_shows: bool,
    #[serde(default = "yes")]
    pub can_livetv: bool,
    /// Subtitles in this language start on ("sv", "en", …); None = off.
    #[serde(default)]
    pub sub_lang: Option<String>,
}

fn yes() -> bool {
    true
}

/// What a person may use.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Access {
    pub can_films: bool,
    pub can_shows: bool,
    pub can_livetv: bool,
}

/// A family member as the Keeper sees them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Person {
    pub id: i64,
    pub name: String,
    pub is_admin: bool,
    #[serde(default = "yes")]
    pub can_films: bool,
    #[serde(default = "yes")]
    pub can_shows: bool,
    #[serde(default = "yes")]
    pub can_livetv: bool,
    #[serde(default)]
    pub sub_lang: Option<String>,
    /// Kids profile: only films and shows rated up to this age.
    #[serde(default)]
    pub max_age: Option<i64>,
    pub created_at: String,
    pub devices: i64,
    pub last_watched: Option<String>,
    pub last_watched_at: Option<String>,
}

/// A sign-in code shown on a TV.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignInCode {
    pub code: String,
    pub secret: String,
    pub expires_in: u64,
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
    #[serde(default)]
    pub collection_id: Option<i64>,
    #[serde(default)]
    pub collection_name: Option<String>,
    /// YouTube key of the trailer.
    #[serde(default)]
    pub trailer: Option<String>,
    #[serde(default)]
    pub certification: Option<String>,
    #[serde(default)]
    pub logo_url: Option<String>,
}

/// A film series (two or more films).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Collection {
    pub id: i64,
    pub name: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub film_count: i64,
    pub watched_count: i64,
    #[serde(default)]
    pub films: Vec<Movie>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Show {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub genres: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub added_at: String,
    pub episode_count: i64,
    pub watched_count: i64,
    pub season_count: i64,
    #[serde(default)]
    pub trailer: Option<String>,
    #[serde(default)]
    pub certification: Option<String>,
    #[serde(default)]
    pub logo_url: Option<String>,
}

/// Someone in the cast.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CastPerson {
    pub name: String,
    #[serde(default)]
    pub character: Option<String>,
    #[serde(default)]
    pub photo_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub start: f64,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MovieMore {
    #[serde(default)]
    pub cast: Vec<CastPerson>,
    #[serde(default)]
    pub similar: Vec<Movie>,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryFound {
    #[serde(default)]
    pub films: Vec<Movie>,
    #[serde(default)]
    pub shows: Vec<Show>,
    #[serde(default)]
    pub episodes: Vec<Episode>,
    #[serde(default)]
    pub people: Vec<FoundPerson>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoundPerson {
    pub name: String,
    #[serde(default)]
    pub photo_url: Option<String>,
    #[serde(default)]
    pub films: Vec<i64>,
    #[serde(default)]
    pub shows: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShowMore {
    #[serde(default)]
    pub cast: Vec<CastPerson>,
    #[serde(default)]
    pub similar: Vec<Show>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Episode {
    pub id: i64,
    pub show_id: i64,
    pub show_title: String,
    pub season: i64,
    pub episode: i64,
    pub title: Option<String>,
    pub overview: Option<String>,
    pub still_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub runtime_min: Option<i64>,
    pub air_date: Option<String>,
    pub added_at: String,
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub watched: Option<bool>,
    /// Where the intro and the end credits are (older servers: absent).
    #[serde(default)]
    pub intro_start: Option<f64>,
    #[serde(default)]
    pub intro_end: Option<f64>,
    #[serde(default)]
    pub credits_start: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Season {
    pub season: i64,
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShowPage {
    pub show: Show,
    pub seasons: Vec<Season>,
    pub next_up: Option<Episode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodePage {
    pub episode: Episode,
    pub next: Option<Episode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subtitle {
    pub index: i64,
    pub language: Option<String>,
    pub forced: bool,
    pub format: String,
    /// Inside the video file (served as WebVTT for converted streams).
    #[serde(default)]
    pub embedded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioStream {
    pub index: u32,
    pub codec: Option<String>,
    pub channels: Option<u32>,
    pub language: Option<String>,
    pub title: Option<String>,
}

/// Films or episodes: the two kinds of things that play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Movie,
    Episode,
}

/// Timeline pictures: one every `interval` seconds, in sheets of
/// cols × rows pictures of width × height.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Thumbs {
    pub ready: bool,
    #[serde(default)]
    pub interval: f64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub cols: u32,
    #[serde(default)]
    pub rows: u32,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub sheets: u32,
}

impl Kind {
    fn one(self) -> &'static str {
        match self {
            Kind::Movie => "movie",
            Kind::Episode => "episode",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Kind::Movie => "movies",
            Kind::Episode => "episodes",
        }
    }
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
    #[serde(default)]
    pub next_up: Vec<Episode>,
    #[serde(default)]
    pub new_shows: Vec<Show>,
    #[serde(default)]
    pub show_count: i64,
    #[serde(default)]
    pub collections: Vec<Collection>,
}

/// A connection to one Palantíri server.
/// A film or show from TMDB, for search and discover.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Found {
    /// "movie" or "show".
    pub kind: String,
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub library_id: Option<i64>,
    pub request_id: Option<i64>,
    pub request_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Discover {
    pub trending: Vec<Found>,
    pub popular_movies: Vec<Found>,
    pub popular_shows: Vec<Found>,
    pub upcoming: Vec<Found>,
    pub can_request_movies: bool,
    pub can_request_shows: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MediaRequest {
    pub id: i64,
    pub kind: String,
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    /// requested, sent, available or failed.
    pub status: String,
    pub error: Option<String>,
    pub requested_by: String,
    pub mine: bool,
    pub created_at: String,
    pub available_at: Option<String>,
    pub library_id: Option<i64>,
}

/// What is on a channel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Programme {
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub descr: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Channel {
    pub id: i64,
    pub number: i64,
    pub name: String,
    pub group_name: Option<String>,
    pub logo: Option<String>,
    pub favourite: bool,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub country_name: String,
    #[serde(default)]
    pub ppv: bool,
    /// A channel package such as "TV4 Play", shown as its own tab.
    #[serde(default)]
    pub package: Option<String>,
    /// Days back that can be watched again (catch-up); 0 = none.
    #[serde(default)]
    pub archive_days: i64,
    pub now: Option<Programme>,
    pub next: Option<Programme>,
}

/// One provider group, as the Keeper sees it in the group editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TvGroup {
    pub name: String,
    pub count: i64,
    pub detected_country: String,
    pub country: Option<String>,
    pub detected_ppv: bool,
    pub ppv: Option<bool>,
    pub hidden: bool,
    pub samples: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CountryName {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TvGroups {
    pub groups: Vec<TvGroup>,
    pub countries: Vec<CountryName>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TvCountry {
    pub code: String,
    pub name: String,
    pub flag: String,
    pub count: i64,
    pub shown: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelList {
    pub configured: bool,
    #[serde(default)]
    pub countries: Vec<TvCountry>,
    #[serde(default)]
    pub filtered: bool,
    pub groups: Vec<String>,
    pub channels: Vec<Channel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuideRow {
    pub channel_id: i64,
    pub programmes: Vec<Programme>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Guide {
    pub from: i64,
    pub to: i64,
    pub rows: Vec<GuideRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LiveTvSettings {
    pub configured: bool,
    pub mode: Option<String>,
    pub m3u_url: Option<String>,
    pub xmltv_url: Option<String>,
    pub xtream_server: Option<String>,
    pub xtream_user: Option<String>,
    pub has_password: bool,
    pub last_refresh: Option<String>,
    pub last_error: Option<String>,
    pub channel_count: i64,
    pub programme_count: i64,
}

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

/// Turns "https://media.palantíri.se/" into "https://media.xn--palantri-h2a.se",
/// so names with å, ä, ö or í work everywhere, including in the video player.
fn clean_base(base_url: &str) -> String {
    let raw = base_url.trim().trim_end_matches('/');
    reqwest::Url::parse(raw)
        .map(|u| u.as_str().trim_end_matches('/').to_string())
        .unwrap_or_else(|_| raw.to_string())
}

impl Client {
    pub fn new(base_url: &str) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Palantiri-App/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("http client");
        Self {
            base: clean_base(base_url),
            token: None,
            http,
        }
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

    async fn sign_in_at(
        &mut self,
        path: &str,
        name: &str,
        password: &str,
        device: &str,
    ) -> Result<Session> {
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
        self.sign_in_at("/api/auth/login", name, password, device)
            .await
    }

    /// The Keeper's device signs in as someone else in the family.
    pub async fn switch_person(&self, user_id: i64, device: &str) -> Result<Session> {
        let res = self
            .req(reqwest::Method::POST, "/api/auth/switch")
            .json(&serde_json::json!({ "user_id": user_id, "device": device }))
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    /// Tells the server about a crash or error in the app (shown to the Keeper).
    pub async fn report_problem(&self, reason: &str, device: &str, build: Option<i64>, details: &str) -> Result<()> {
        let res = self
            .req(reqwest::Method::POST, "/api/app/problem")
            .json(&serde_json::json!({ "reason": reason, "device": device, "build": build, "details": details }))
            .send()
            .await?;
        Self::check(res).await?;
        Ok(())
    }

    /// First run: creates the Keeper account.
    pub async fn setup(&mut self, name: &str, password: &str, device: &str) -> Result<Session> {
        self.sign_in_at("/api/setup", name, password, device).await
    }

    /// Asks for a code to show on a TV.
    pub async fn start_code(&self, device: &str) -> Result<SignInCode> {
        let res = self
            .http
            .post(format!("{}/api/auth/code", self.base))
            .json(&serde_json::json!({ "device": device }))
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    /// Has someone typed the code in yet? Some(session) once they have;
    /// Err(NotFound-ish) once the code has run out.
    pub async fn poll_code(&mut self, secret: &str) -> Result<Option<Session>> {
        let res = self
            .http
            .post(format!("{}/api/auth/code/poll", self.base))
            .json(&serde_json::json!({ "secret": secret }))
            .send()
            .await?;
        if res.status() == reqwest::StatusCode::ACCEPTED {
            return Ok(None);
        }
        let session: Session = Self::check(res).await?.json().await?;
        self.token = Some(session.token.clone());
        Ok(Some(session))
    }

    /// Signs a TV in as me: the code it shows. Returns the TV's name.
    pub async fn approve_code(&self, code: &str) -> Result<Option<String>> {
        let res = self
            .req(reqwest::Method::POST, "/api/auth/code/approve")
            .json(&serde_json::json!({ "code": code }))
            .send()
            .await?;
        let v: serde_json::Value = Self::check(res).await?.json().await?;
        Ok(v["device"].as_str().map(str::to_owned))
    }

    pub async fn change_password(&self, current: &str, new: &str) -> Result<()> {
        let res = self
            .req(reqwest::Method::PUT, "/api/me/password")
            .json(&serde_json::json!({ "current": current, "new": new }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    /// Your own subtitle language; "" turns subtitles off by default.
    pub async fn set_my_sub_lang(&self, sub_lang: &str) -> Result<User> {
        let res = self
            .req(reqwest::Method::PUT, "/api/me/subtitles")
            .json(&serde_json::json!({ "sub_lang": sub_lang }))
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn people(&self) -> Result<Vec<Person>> {
        self.get("/api/people").await
    }

    pub async fn add_person(
        &self,
        name: &str,
        password: &str,
        is_admin: bool,
        access: Access,
        sub_lang: Option<&str>,
    ) -> Result<User> {
        let res = self
            .req(reqwest::Method::POST, "/api/users")
            .json(&serde_json::json!({ "name": name, "password": password, "is_admin": is_admin,
                "can_films": access.can_films, "can_shows": access.can_shows, "can_livetv": access.can_livetv,
                "sub_lang": sub_lang }))
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn change_person(
        &self,
        id: i64,
        name: Option<&str>,
        password: Option<&str>,
        is_admin: Option<bool>,
        access: Option<Access>,
        sub_lang: Option<&str>,
    ) -> Result<User> {
        let mut body = serde_json::json!({ "name": name, "password": password, "is_admin": is_admin,
            "sub_lang": sub_lang });
        if let Some(a) = access {
            body["can_films"] = a.can_films.into();
            body["can_shows"] = a.can_shows.into();
            body["can_livetv"] = a.can_livetv.into();
        }
        let res = self
            .req(reqwest::Method::PATCH, &format!("/api/users/{id}"))
            .json(&body)
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    /// None = no age limit.
    pub async fn set_person_age(&self, id: i64, max_age: Option<i64>) -> Result<()> {
        let res = self
            .req(reqwest::Method::PUT, &format!("/api/users/{id}/age"))
            .json(&serde_json::json!({ "max_age": max_age }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn remove_person(&self, id: i64) -> Result<()> {
        let res = self
            .req(reqwest::Method::DELETE, &format!("/api/users/{id}"))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn logout(&mut self) -> Result<()> {
        let res = self
            .req(reqwest::Method::POST, "/api/auth/logout")
            .send()
            .await?;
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

    /// Search your own library (films, shows, episodes, people).
    pub async fn find(&self, q: &str) -> Result<LibraryFound> {
        let url = reqwest::Url::parse_with_params(&format!("{}/api/find", self.base), &[("q", q)])
            .map_err(|e| CoreError::Server(e.to_string()))?;
        self.get(&format!("/api/find?{}", url.query().unwrap_or_default())).await
    }

    pub async fn movie_more(&self, id: i64) -> Result<MovieMore> {
        self.get(&format!("/api/movies/{id}/more")).await
    }

    pub async fn show_more(&self, id: i64) -> Result<ShowMore> {
        self.get(&format!("/api/shows/{id}/more")).await
    }

    /// kind: "movies" or "episodes".
    pub async fn chapters(&self, kind: &str, id: i64) -> Result<Vec<Chapter>> {
        self.get(&format!("/api/{kind}/{id}/chapters")).await
    }

    pub async fn movies(&self, sort: &str) -> Result<Vec<Movie>> {
        self.get(&format!("/api/movies?sort={sort}")).await
    }

    pub async fn movie(&self, id: i64) -> Result<Movie> {
        self.get(&format!("/api/movies/{id}")).await
    }

    pub async fn collections(&self) -> Result<Vec<Collection>> {
        self.get("/api/collections").await
    }

    pub async fn collection(&self, id: i64) -> Result<Collection> {
        self.get(&format!("/api/collections/{id}")).await
    }

    pub async fn shows(&self, sort: &str) -> Result<Vec<Show>> {
        self.get(&format!("/api/shows?sort={sort}")).await
    }

    pub async fn show(&self, id: i64) -> Result<ShowPage> {
        self.get(&format!("/api/shows/{id}")).await
    }

    pub async fn episode(&self, id: i64) -> Result<EpisodePage> {
        self.get(&format!("/api/episodes/{id}")).await
    }

    pub async fn subtitles(&self, kind: Kind, id: i64) -> Result<Vec<Subtitle>> {
        self.get(&format!("/api/{}/{id}/subtitles", kind.path()))
            .await
    }

    pub async fn audio_streams(&self, kind: Kind, id: i64) -> Result<Vec<AudioStream>> {
        self.get(&format!("/api/{}/{id}/audio", kind.path())).await
    }

    pub fn subtitle_url(&self, kind: Kind, id: i64, index: i64) -> String {
        format!(
            "{}/api/{}/{id}/subtitles/{index}?token={}",
            self.base,
            kind.path(),
            self.token.as_deref().unwrap_or_default()
        )
    }

    /// The file as it is (`height` None), or converted to H.264 at that height.
    pub fn play_url(
        &self,
        kind: Kind,
        id: i64,
        height: Option<u32>,
        start_secs: f64,
        audio: Option<u32>,
    ) -> String {
        let t = self.token.as_deref().unwrap_or_default();
        match height {
            None => format!("{}/api/{}/{id}/stream?token={t}", self.base, kind.path()),
            Some(h) => {
                let mut u = format!(
                    "{}/api/{}/{id}/convert?token={t}&height={h}&start={start_secs:.1}",
                    self.base,
                    kind.path()
                );
                if let Some(a) = audio {
                    u.push_str(&format!("&audio={a}"));
                }
                u
            }
        }
    }

    pub async fn save_progress_for(
        &self,
        kind: Kind,
        id: i64,
        position_secs: f64,
        duration_secs: Option<f64>,
    ) -> Result<()> {
        let res = self
            .req(reqwest::Method::PUT, &format!("/api/{}/{id}/progress", kind.path()))
            .json(&serde_json::json!({ "position_secs": position_secs, "duration_secs": duration_secs }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn set_watched_for(&self, kind: Kind, id: i64, watched: bool) -> Result<()> {
        let res = self
            .req(
                reqwest::Method::POST,
                &format!("/api/{}/{id}/watched", kind.path()),
            )
            .json(&serde_json::json!({ "watched": watched }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn set_show_watched(&self, id: i64, watched: bool) -> Result<()> {
        let res = self
            .req(reqwest::Method::POST, &format!("/api/shows/{id}/watched"))
            .json(&serde_json::json!({ "watched": watched }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn save_progress(
        &self,
        id: i64,
        position_secs: f64,
        duration_secs: Option<f64>,
    ) -> Result<()> {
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
        format!(
            "{}/api/movies/{id}/stream?token={}",
            self.base,
            self.token.as_deref().unwrap_or_default()
        )
    }

    pub async fn discover(&self) -> Result<Discover> {
        self.get("/api/discover").await
    }

    /// One page of a Discover row (trending, popular_movies, upcoming…).
    pub async fn discover_row(&self, name: &str, page: u32) -> Result<Vec<Found>> {
        let res = self
            .req(reqwest::Method::GET, "/api/discover/row")
            .query(&[("name", name.to_string()), ("page", page.to_string())])
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn search(&self, query: &str) -> Result<Vec<Found>> {
        let res = self
            .req(reqwest::Method::GET, "/api/search")
            .query(&[("q", query)])
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn requests(&self) -> Result<Vec<MediaRequest>> {
        self.get("/api/requests").await
    }

    /// Asks for a film ("movie") or show ("show"); the server sends it
    /// on to Radarr or Sonarr.
    pub async fn request(&self, kind: &str, tmdb_id: i64) -> Result<MediaRequest> {
        let res = self
            .req(reqwest::Method::POST, "/api/requests")
            .json(&serde_json::json!({ "kind": kind, "tmdb_id": tmdb_id }))
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn remove_request(&self, id: i64) -> Result<()> {
        let res = self
            .req(reqwest::Method::DELETE, &format!("/api/requests/{id}"))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn retry_request(&self, id: i64) -> Result<MediaRequest> {
        let res = self
            .req(reqwest::Method::POST, &format!("/api/requests/{id}/retry"))
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    /// My requests that have arrived and that I have not seen yet.
    pub async fn arrived(&self) -> Result<Vec<MediaRequest>> {
        self.get("/api/requests/arrived").await
    }

    pub async fn mark_request_seen(&self, id: i64) -> Result<()> {
        let res = self
            .req(reqwest::Method::POST, &format!("/api/requests/{id}/seen"))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn channels(&self) -> Result<ChannelList> {
        self.get("/api/livetv/channels").await
    }

    pub async fn guide(&self, from: Option<i64>, hours: i64) -> Result<Guide> {
        let mut q = vec![("hours", hours.to_string())];
        if let Some(f) = from {
            q.push(("from", f.to_string()));
        }
        let res = self
            .req(reqwest::Method::GET, "/api/livetv/guide")
            .query(&q)
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn set_favourite(&self, channel: i64, favourite: bool) -> Result<()> {
        let res = self
            .req(
                reqwest::Method::POST,
                &format!("/api/livetv/channels/{channel}/favourite"),
            )
            .json(&serde_json::json!({ "favourite": favourite }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    /// Which countries' channels to show; empty shows all.
    pub async fn set_tv_countries(&self, shown: &[String]) -> Result<()> {
        let res = self
            .req(reqwest::Method::PUT, "/api/livetv/countries")
            .json(&serde_json::json!({ "shown": shown }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    pub async fn tv_groups(&self) -> Result<TvGroups> {
        let res = self
            .req(reqwest::Method::GET, "/api/livetv/groups")
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn set_tv_group(
        &self,
        name: &str,
        country: Option<&str>,
        ppv: Option<bool>,
        hidden: bool,
    ) -> Result<()> {
        let res = self
            .req(reqwest::Method::PUT, "/api/livetv/groups")
            .json(&serde_json::json!({ "name": name, "country": country, "ppv": ppv, "hidden": hidden }))
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    /// Catch-up: the channel as it was from `start` to `stop` (unix seconds).
    pub fn archive_url(&self, channel: i64, start: i64, stop: i64) -> String {
        format!(
            "{}/api/livetv/channels/{channel}/archive?start={start}&stop={stop}&token={}",
            self.base,
            self.token.as_deref().unwrap_or_default()
        )
    }

    pub async fn channel_programmes(&self, channel: i64) -> Result<Vec<Programme>> {
        self.get(&format!("/api/livetv/channels/{channel}/programmes"))
            .await
    }

    pub fn channel_url(&self, channel: i64) -> String {
        format!(
            "{}/api/livetv/channels/{channel}/stream?token={}",
            self.base,
            self.token.as_deref().unwrap_or_default()
        )
    }

    pub async fn livetv_settings(&self) -> Result<LiveTvSettings> {
        self.get("/api/livetv/settings").await
    }

    /// Saves the IPTV provider. An empty password keeps the saved one.
    pub async fn save_livetv_settings(&self, body: &serde_json::Value) -> Result<LiveTvSettings> {
        let res = self
            .req(reqwest::Method::PUT, "/api/livetv/settings")
            .json(body)
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn refresh_livetv(&self) -> Result<LiveTvSettings> {
        let res = self
            .req(reqwest::Method::POST, "/api/livetv/refresh")
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn remove_livetv(&self) -> Result<()> {
        let res = self
            .req(reqwest::Method::DELETE, "/api/livetv/settings")
            .send()
            .await?;
        Self::check(res).await.map(|_| ())
    }

    /// Full address of a poster or backdrop path from the server.
    pub async fn thumbs(&self, kind: Kind, id: i64) -> Result<Thumbs> {
        self.get(&format!("/api/thumbs/{}/{id}", kind.one())).await
    }

    /// Sheet `n` (from 0) of the timeline pictures.
    pub fn thumb_sheet_url(&self, kind: Kind, id: i64, n: u32) -> String {
        format!(
            "{}/api/thumbs/{}/{id}/{n}?token={}",
            self.base,
            kind.one(),
            self.token.as_deref().unwrap_or_default()
        )
    }

    pub fn image_url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

#[cfg(test)]
mod base_tests {
    #[test]
    fn web_names_become_punycode() {
        assert_eq!(
            super::clean_base("https://media.palantíri.se/"),
            "https://media.xn--palantri-h2a.se"
        );
        assert_eq!(
            super::clean_base("http://192.168.68.57:8420"),
            "http://192.168.68.57:8420"
        );
    }
}
