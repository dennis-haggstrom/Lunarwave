//! Lunarwave core: the shared Rust code the apps use to talk to a
//! Lunarwave server. The Flutter apps call it through flutter_rust_bridge.

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// Already in words a person understands.
    #[error("{0}")]
    Network(String),
    #[error("sign in first")]
    Unauthorized,
    #[error("{0}")]
    Server(String),
}

impl From<reqwest::Error> for CoreError {
    fn from(e: reqwest::Error) -> Self {
        CoreError::Network(
            if e.is_timeout() {
                "the server took too long to answer. Try again in a moment"
            } else if e.is_decode() {
                UNREADABLE
            } else {
                "could not reach the server. Check your connection and that the server is on, then try again"
            }
            .into(),
        )
    }
}

/// An answer that isn't what this version expects.
fn unreadable(_: serde_json::Error) -> CoreError {
    CoreError::Network(UNREADABLE.into())
}

const UNREADABLE: &str = "the server's answer can't be read. Update the app and the server, then try again";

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

/// A family member as the Admin sees them.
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
    /// Pictures (Blu-ray, DVD), not text: a converted stream shows them when
    /// asked to draw this one in (`&burn=`).
    #[serde(default)]
    pub burn: Option<i32>,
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

/// A connection to one Lunarwave server.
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
    /// The seasons picked, as "1,3". None: all of it.
    #[serde(default)]
    pub seasons: Option<String>,
}

/// One season of a show that can be picked in a request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SeasonChoice {
    pub number: i64,
    pub episodes: Option<i64>,
    /// How many episodes are in the library.
    pub here: i64,
    /// "here", "asked" or "open".
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShowSeasons {
    pub tmdb_id: i64,
    pub seasons: Vec<SeasonChoice>,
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

/// One provider group, as the Admin sees it in the group editor.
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

/// Long lists as the server last sent them: whose, their fingerprint, and
/// the list itself.
type List = (String, String, std::sync::Arc<[u8]>);
static LISTS: std::sync::Mutex<std::collections::VecDeque<List>> = std::sync::Mutex::new(std::collections::VecDeque::new());

fn is_list(path: &str) -> bool {
    ["/api/movies", "/api/shows", "/api/collections", "/api/livetv/channels", "/api/discover"].contains(&path.split('?').next().unwrap_or(path))
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

/// An address in the house (or on Tailscale, which encrypts by itself),
/// where plain http is fine. The app has the same list in session.dart.
fn at_home(u: &reqwest::Url) -> bool {
    use std::net::IpAddr;
    let host = u.host_str().unwrap_or_default().trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase();
    match host.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(a)) => {
            let o = a.octets();
            a.is_private() || a.is_loopback() || a.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        Ok(IpAddr::V6(a)) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => {
            !host.contains('.')
                || [".local", ".lan", ".home", ".internal", ".home.arpa", ".ts.net"].iter().any(|e| host.ends_with(e))
        }
    }
}

/// Never sent on from https to plain http outside the home.
fn redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|a| {
        if a.previous().len() > 5 {
            a.error("too many redirects")
        } else if a.url().scheme() == "http" && !at_home(a.url()) {
            a.error("the server points to an unencrypted address")
        } else {
            a.follow()
        }
    })
}

/// A key for links (see [Client::link_key]), by server and sign-in.
#[derive(Clone)]
struct LinkKey {
    key: Option<String>,
    got: std::time::SystemTime,
    seconds: u64,
    /// When the server was last asked.
    asked: std::time::SystemTime,
}

type LinkKeys = std::collections::HashMap<(String, String), LinkKey>;
static LINK_KEYS: std::sync::LazyLock<std::sync::Mutex<LinkKeys>> = std::sync::LazyLock::new(Default::default);

/// Seconds since then by the clock on the wall, which also runs while the
/// device sleeps. A clock that was put back counts as very long ago.
fn since(t: std::time::SystemTime) -> u64 {
    t.elapsed().map(|d| d.as_secs()).unwrap_or(u64::MAX)
}

impl LinkKey {
    /// Good for at least two more hours of opening links.
    fn usable(&self) -> Option<&str> {
        self.key.as_deref().filter(|_| since(self.got).saturating_add(2 * 3600) < self.seconds)
    }
}

/// Turns "https://media.palantíri.se/" into "https://media.xn--palantri-h2a.se",
/// so names with å, ä, ö or í work everywhere, including in the video player.
///
/// Outside the home the sign-in never travels unencrypted: http becomes
/// https there.
fn clean_base(base_url: &str) -> String {
    let raw = base_url.trim().trim_end_matches('/');
    reqwest::Url::parse(raw)
        .map(|mut u| {
            if u.scheme() == "http" && !at_home(&u) {
                let _ = u.set_scheme("https");
            }
            u
        })
        .map(|u| u.as_str().trim_end_matches('/').to_string())
        .unwrap_or_else(|_| raw.to_string())
}

/// For what the server fetches from elsewhere first (channels and guide).
const LONG: std::time::Duration = std::time::Duration::from_secs(600);

impl Client {
    pub fn new(base_url: &str) -> Self {
        // One for the whole app: its open connections are used again, so a
        // page doesn't shake hands with the server for every call.
        static HTTP: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
            let secs = std::time::Duration::from_secs;
            reqwest::Client::builder()
                .user_agent(concat!("Lunarwave-App/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(secs(10))
                // A connection that died without a word must not leave a page
                // loading for ever.
                .timeout(secs(60))
                .pool_idle_timeout(secs(20))
                .redirect(redirects())
                .build()
                .expect("http client")
        });
        Self {
            base: clean_base(base_url),
            token: None,
            http: HTTP.clone(),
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
            .unwrap_or_else(|_| match status.as_u16() {
                502..=504 => "the server isn't answering right now. It may be restarting: try again in a minute".into(),
                n => format!("something went wrong on the server (error {n}). Try again in a moment"),
            });
        Err(CoreError::Server(msg))
    }

    /// What goes into the address of a film, channel or picture: a key the
    /// server made for that, which only plays and only for a day. Until the
    /// first one is here (or with an older server) the sign-in itself.
    pub fn link_key(&self) -> String {
        let Some(token) = &self.token else { return String::new() };
        LINK_KEYS
            .lock()
            .unwrap()
            .get(&(self.base.clone(), token.clone()))
            .and_then(|k| k.usable().map(str::to_owned))
            .unwrap_or_else(|| token.clone())
    }

    /// Fetches a new key when there is none or it is getting old. Runs next
    /// to the ordinary calls, so there is one by the time something plays.
    async fn renew_link_key(&self) {
        #[derive(Deserialize)]
        struct Answer {
            key: String,
            seconds: u64,
        }
        let Some(token) = &self.token else { return };
        let id = (self.base.clone(), token.clone());
        let now = std::time::SystemTime::now();
        {
            let mut all = LINK_KEYS.lock().unwrap();
            if let Some(k) = all.get_mut(&id) {
                let fresh = k.usable().is_some() && since(k.got) < k.seconds / 4;
                // seconds 0: this server has no such keys. Ask again later.
                let wait = if k.seconds == 0 { 600 } else { 10 };
                if fresh || since(k.asked) < wait {
                    return;
                }
                k.asked = now;
            } else {
                all.retain(|_, k| since(k.got) < 7 * 86_400);
                all.insert(id.clone(), LinkKey { key: None, got: now, seconds: 1, asked: now });
            }
        }
        let ask = self.req(reqwest::Method::GET, "/api/me/links").timeout(std::time::Duration::from_secs(8)).send();
        let Ok(res) = ask.await else { return };
        let missing = res.status() == reqwest::StatusCode::NOT_FOUND;
        let answer = if res.status().is_success() { res.json::<Answer>().await.ok() } else { None };
        if let Some(k) = LINK_KEYS.lock().unwrap().get_mut(&id) {
            if let Some(a) = answer {
                *k = LinkKey { key: Some(a.key), got: now, seconds: a.seconds, asked: now };
            } else if missing {
                *k = LinkKey { key: None, got: now, seconds: 0, asked: now };
            }
        }
    }

    async fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T> {
        // A long list this app already has is only sent when it changed.
        let list = self.token.as_ref().filter(|_| is_list(path)).map(|t| format!("{} {t} {path}", self.base));
        let had = list.as_ref().and_then(|k| LISTS.lock().unwrap().iter().find(|l| &l.0 == k).cloned());
        let mut ask = self.req(reqwest::Method::GET, path);
        if let Some(l) = &had {
            ask = ask.header(reqwest::header::IF_NONE_MATCH, &l.1);
        }
        let ask = ask.send();
        let res = if self.token.is_some() {
            // Together, so it takes no longer. With a key that still works,
            // nobody waits for the next one.
            let has = self.link_key() != self.token.as_deref().unwrap_or_default();
            if has {
                let me = self.clone();
                tokio::spawn(async move { me.renew_link_key().await });
                ask.await?
            } else {
                let renew = tokio::time::timeout(std::time::Duration::from_secs(3), self.renew_link_key());
                tokio::join!(ask, renew).0?
            }
        } else {
            ask.await?
        };
        if let (reqwest::StatusCode::NOT_MODIFIED, Some(l)) = (res.status(), &had) {
            return serde_json::from_slice(&l.2).map_err(unreadable);
        }
        let res = Self::check(res).await?;
        let tag = res.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let (Some(key), Some(tag)) = (list, tag) else {
            return Ok(res.json().await?);
        };
        let bytes = res.bytes().await?.to_vec();
        let out = serde_json::from_slice(&bytes).map_err(unreadable)?;
        let mut lists = LISTS.lock().unwrap();
        lists.retain(|l| l.0 != key);
        if bytes.len() < 2 << 20 {
            lists.push_back((key, tag, bytes.into()));
        }
        // The few last used; a phone has better use for its memory.
        while lists.len() > 6 {
            lists.pop_front();
        }
        Ok(out)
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

    /// The Admin's device signs in as someone else in the family.
    pub async fn switch_person(&self, user_id: i64, device: &str) -> Result<Session> {
        let res = self
            .req(reqwest::Method::POST, "/api/auth/switch")
            .json(&serde_json::json!({ "user_id": user_id, "device": device }))
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    /// Tells the server about a crash or error in the app (shown to the Admin).
    pub async fn report_problem(&self, reason: &str, device: &str, build: Option<i64>, details: &str) -> Result<()> {
        let res = self
            .req(reqwest::Method::POST, "/api/app/problem")
            .json(&serde_json::json!({ "reason": reason, "device": device, "build": build, "details": details }))
            .send()
            .await?;
        Self::check(res).await?;
        Ok(())
    }

    /// First run: creates the Admin account.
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
        self.get(&format!("/api/{}/{id}/subtitles?pictures=true", kind.path()))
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
            self.link_key()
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
        let t = self.link_key();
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

    /// A link mpv can open directly (the key rides in the query).
    pub fn stream_url(&self, id: i64) -> String {
        format!(
            "{}/api/movies/{id}/stream?token={}",
            self.base,
            self.link_key()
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
    /// The seasons of a show, by its TMDB number or its id in the library.
    pub async fn show_seasons(&self, tmdb_id: Option<i64>, show_id: Option<i64>) -> Result<ShowSeasons> {
        let which = match tmdb_id {
            Some(id) => format!("tmdb_id={id}"),
            None => format!("show_id={}", show_id.unwrap_or_default()),
        };
        self.get(&format!("/api/requests/seasons?{which}")).await
    }

    /// `seasons`: only those of a show. None: all of it.
    pub async fn request(&self, kind: &str, tmdb_id: i64, seasons: Option<&[i64]>) -> Result<MediaRequest> {
        let res = self
            .req(reqwest::Method::POST, "/api/requests")
            .json(&serde_json::json!({ "kind": kind, "tmdb_id": tmdb_id, "seasons": seasons }))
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
            self.link_key()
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
            self.link_key()
        )
    }

    pub async fn livetv_settings(&self) -> Result<LiveTvSettings> {
        self.get("/api/livetv/settings").await
    }

    /// Saves the IPTV provider. An empty password keeps the saved one.
    pub async fn save_livetv_settings(&self, body: &serde_json::Value) -> Result<LiveTvSettings> {
        let res = self
            .req(reqwest::Method::PUT, "/api/livetv/settings")
            .timeout(LONG)
            .json(body)
            .send()
            .await?;
        Ok(Self::check(res).await?.json().await?)
    }

    pub async fn refresh_livetv(&self) -> Result<LiveTvSettings> {
        let res = self
            .req(reqwest::Method::POST, "/api/livetv/refresh")
            .timeout(LONG)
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
            self.link_key()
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
            super::clean_base("http://192.168.1.10:8420"),
            "http://192.168.1.10:8420"
        );
    }

    #[test]
    fn plain_http_only_at_home() {
        for u in [
            "http://10.0.0.2:8420", "http://172.20.1.1", "http://tower:8420", "http://nas.local", "http://100.70.1.2:8420", "http://[fd00::1]:8420",
            "http://box.tail1.ts.net", "http://127.0.0.1:1",
        ] {
            assert_eq!(super::clean_base(u), u);
        }
        assert_eq!(super::clean_base("http://81.2.3.4:8420"), "https://81.2.3.4:8420");
        assert_eq!(super::clean_base("http://100.200.1.2:8420"), "https://100.200.1.2:8420");
        assert_eq!(super::clean_base("http://media.palantíri.se"), "https://media.xn--palantri-h2a.se");
        assert_eq!(super::clean_base("http://172.40.1.1"), "https://172.40.1.1");
    }

    /// A tiny server: answers each path with a status and a body, and
    /// remembers what was asked.
    fn serve(answer: fn(&str) -> (u16, String)) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut b = [0u8; 4096];
                let n = s.read(&mut b).unwrap_or(0);
                let path = String::from_utf8_lossy(&b[..n]).split(' ').nth(1).unwrap_or("").to_string();
                let (st, body) = answer(&path);
                log.lock().unwrap().push(path);
                let _ = write!(s, "HTTP/1.1 {st} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        (base, asked)
    }

    #[tokio::test]
    async fn links_carry_a_key_not_the_sign_in() {
        let (base, asked) = serve(|p| match p {
            "/api/me/links" => (200, r#"{"key":"play.x.1.y","seconds":86400}"#.into()),
            _ => (200, "[]".into()),
        });
        let c = super::Client::new(&base).with_token("SIGNIN");
        assert!(c.stream_url(1).ends_with("token=SIGNIN"));
        c.shows("title").await.unwrap();
        for u in [c.stream_url(1), c.channel_url(2), c.archive_url(2, 1, 2), c.play_url(super::Kind::Movie, 1, Some(720), 0.0, None), c.subtitle_url(super::Kind::Movie, 1, 0), c.thumb_sheet_url(super::Kind::Movie, 1, 0)] {
            assert!(u.contains("token=play.x.1.y") && !u.contains("SIGNIN"), "{u}");
        }
        // Asked for once, by whichever copy of the client.
        super::Client::new(&base).with_token("SIGNIN").shows("title").await.unwrap();
        assert_eq!(asked.lock().unwrap().iter().filter(|p| *p == "/api/me/links").count(), 1);
        // Someone else on this device doesn't get it.
        assert!(super::Client::new(&base).with_token("OTHER").stream_url(1).ends_with("token=OTHER"));
    }

    #[tokio::test]
    async fn an_older_server_still_plays() {
        let (base, asked) = serve(|p| if p == "/api/me/links" { (404, "{}".into()) } else { (200, "[]".into()) });
        let c = super::Client::new(&base).with_token("SIGNIN");
        c.shows("title").await.unwrap();
        c.shows("title").await.unwrap();
        assert!(c.stream_url(1).ends_with("token=SIGNIN"));
        assert_eq!(asked.lock().unwrap().iter().filter(|p| *p == "/api/me/links").count(), 1);
    }

    #[tokio::test]
    async fn a_list_that_is_the_same_is_not_sent_again() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = sent.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut b = [0u8; 4096];
                let n = s.read(&mut b).unwrap_or(0);
                let ask = String::from_utf8_lossy(&b[..n]).to_lowercase();
                let (st, body) = if !ask.starts_with("get /api/shows") {
                    (404, "{}")
                } else if ask.contains("if-none-match: w/\"one\"") {
                    (304, "")
                } else {
                    (200, "[]")
                };
                if ask.starts_with("get /api/shows") {
                    log.lock().unwrap().push(st);
                }
                let len = if st == 304 { String::new() } else { format!("content-length: {}\r\n", body.len()) };
                let _ = write!(s, "HTTP/1.1 {st} X\r\netag: W/\"one\"\r\n{len}connection: close\r\n\r\n{body}");
            }
        });
        let c = super::Client::new(&base).with_token("A");
        for _ in 0..3 {
            assert!(c.shows("title").await.unwrap().is_empty());
        }
        // Someone else on this device starts from nothing.
        super::Client::new(&base).with_token("B").shows("title").await.unwrap();
        assert_eq!(*sent.lock().unwrap(), [200, 304, 304, 200]);
    }
}
