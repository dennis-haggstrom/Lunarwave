//! What the Flutter app can call. Each call takes the server address and
//! the sign-in token, so the Dart side keeps the session.

use palantiri_core as core;

pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub setup_needed: bool,
    pub can_request_movies: bool,
    pub can_request_shows: bool,
}

pub struct ProgrammeInfo {
    /// Unix seconds.
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub descr: Option<String>,
    pub category: Option<String>,
}

pub struct ChannelInfo {
    pub id: i32,
    pub number: i32,
    pub name: String,
    pub group: Option<String>,
    pub logo: Option<String>,
    pub favourite: bool,
    /// Country code (SE, GB…, a region, or OTHER) and its name.
    pub country: String,
    pub country_name: String,
    /// PPV or event channel.
    pub ppv: bool,
    /// A channel package with its own tab, such as "TV4 Play".
    pub package: Option<String>,
    /// Days back that can be watched again (catch-up); 0 = none.
    pub archive_days: i32,
    pub now: Option<ProgrammeInfo>,
    pub next: Option<ProgrammeInfo>,
}

/// A provider group in the Admin's group editor.
pub struct TvGroupInfo {
    pub name: String,
    pub count: i32,
    pub detected_country: String,
    /// The Admin's choice; None = worked out automatically.
    pub country: Option<String>,
    pub detected_ppv: bool,
    pub ppv: Option<bool>,
    pub hidden: bool,
    pub samples: Vec<String>,
}

pub struct CountryNameInfo {
    pub code: String,
    pub name: String,
}

pub struct TvGroupsView {
    pub groups: Vec<TvGroupInfo>,
    pub countries: Vec<CountryNameInfo>,
}

pub struct TvCountryInfo {
    pub code: String,
    pub name: String,
    pub flag: String,
    pub count: i32,
    pub shown: bool,
}

pub struct ChannelListView {
    pub configured: bool,
    pub countries: Vec<TvCountryInfo>,
    /// True when this person picked countries.
    pub filtered: bool,
    pub groups: Vec<String>,
    pub channels: Vec<ChannelInfo>,
}

pub struct GuideRowView {
    pub channel_id: i32,
    pub programmes: Vec<ProgrammeInfo>,
}

pub struct GuideView {
    pub from: i64,
    pub to: i64,
    pub rows: Vec<GuideRowView>,
}

pub struct LiveTvSettingsView {
    pub configured: bool,
    /// m3u or xtream.
    pub mode: Option<String>,
    pub m3u_url: Option<String>,
    pub xmltv_url: Option<String>,
    pub xtream_server: Option<String>,
    pub xtream_user: Option<String>,
    pub has_password: bool,
    pub last_refresh: Option<String>,
    pub last_error: Option<String>,
    pub channel_count: i32,
    pub programme_count: i32,
}

/// A film or show from TMDB search or discover.
pub struct FoundItem {
    pub is_show: bool,
    pub tmdb_id: i32,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    /// Film or show id when it is already in the library.
    pub library_id: Option<i32>,
    pub request_id: Option<i32>,
    pub request_status: Option<String>,
}

pub struct DiscoverView {
    pub trending: Vec<FoundItem>,
    pub popular_movies: Vec<FoundItem>,
    pub popular_shows: Vec<FoundItem>,
    pub upcoming: Vec<FoundItem>,
    pub can_request_movies: bool,
    pub can_request_shows: bool,
}

pub struct RequestInfo {
    pub id: i32,
    pub is_show: bool,
    pub tmdb_id: i32,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    /// requested, sent, available or failed.
    pub status: String,
    pub error: Option<String>,
    pub requested_by: String,
    pub mine: bool,
    pub created_at: String,
    pub library_id: Option<i32>,
    /// The seasons picked, as "1,3". None: all of it.
    pub seasons: Option<String>,
}

pub struct SeasonChoice {
    pub number: i32,
    pub episodes: Option<i32>,
    pub here: i32,
    /// "here", "asked" or "open".
    pub state: String,
}

pub struct ShowSeasonsView {
    pub tmdb_id: i32,
    pub seasons: Vec<SeasonChoice>,
}

pub struct UserInfo {
    pub id: i32,
    pub name: String,
    pub is_admin: bool,
    pub can_films: bool,
    pub can_shows: bool,
    pub can_livetv: bool,
    /// Subtitles in this language start on ("sv", "en", …); None = off.
    pub sub_lang: Option<String>,
}

pub struct SignedIn {
    pub token: String,
    pub user: UserInfo,
}

pub struct Film {
    pub id: i32,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub runtime_min: Option<i32>,
    pub rating: Option<f64>,
    pub genres: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub watched: bool,
    /// Size of the file, for downloads.
    pub size_bytes: i64,
    pub collection_id: Option<i32>,
    pub collection_name: Option<String>,
    /// YouTube key of the trailer.
    pub trailer: Option<String>,
    /// Age rating, e.g. "11" or "PG-13".
    pub certification: Option<String>,
    /// The title as art (transparent picture), when TMDB has one.
    pub logo_url: Option<String>,
}

/// A film series (two or more films).
pub struct CollectionInfo {
    pub id: i32,
    pub name: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub film_count: i32,
    pub watched_count: i32,
    /// Filled in only by `collection`.
    pub films: Vec<Film>,
}

pub struct Shelf {
    pub id: String,
    pub title: String,
    pub films: Vec<Film>,
}

pub enum MediaKind {
    Movie,
    Episode,
}

impl MediaKind {
    fn core(&self) -> core::Kind {
        match self {
            MediaKind::Movie => core::Kind::Movie,
            MediaKind::Episode => core::Kind::Episode,
        }
    }
}

pub struct ShowInfo {
    pub id: i32,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub genres: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub episode_count: i32,
    pub watched_count: i32,
    pub season_count: i32,
    pub trailer: Option<String>,
    pub certification: Option<String>,
    pub logo_url: Option<String>,
}

pub struct EpisodeInfo {
    pub id: i32,
    pub show_id: i32,
    pub show_title: String,
    pub season: i32,
    pub episode: i32,
    pub title: Option<String>,
    pub overview: Option<String>,
    pub still_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub runtime_min: Option<i32>,
    pub air_date: Option<String>,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub watched: bool,
    /// Seconds into the episode, when the server has found them.
    pub intro_start: Option<f64>,
    pub intro_end: Option<f64>,
    pub credits_start: Option<f64>,
}

pub struct SeasonInfo {
    pub season: i32,
    pub episodes: Vec<EpisodeInfo>,
}

pub struct ShowPageView {
    pub show: ShowInfo,
    pub seasons: Vec<SeasonInfo>,
    pub next_up: Option<EpisodeInfo>,
}

pub struct EpisodePageView {
    pub episode: EpisodeInfo,
    pub next: Option<EpisodeInfo>,
}

pub struct SubtitleInfo {
    pub index: i32,
    pub language: Option<String>,
    pub forced: bool,
    pub format: String,
    pub url: String,
    /// Inside the video file; only needed when the stream is converted.
    pub embedded: bool,
    /// Pictures, not text: a converted stream draws them in (`&burn=`).
    pub burn: Option<i32>,
}

pub struct AudioInfo {
    pub index: u32,
    pub codec: Option<String>,
    pub channels: Option<u32>,
    pub language: Option<String>,
    pub title: Option<String>,
}

pub struct HomeView {
    pub next_up: Vec<EpisodeInfo>,
    pub new_shows: Vec<ShowInfo>,
    pub show_count: i32,
    pub spotlight: Vec<Film>,
    pub continue_watching: Vec<Film>,
    pub recently_added: Vec<Film>,
    pub shelves: Vec<Shelf>,
    pub film_count: i32,
    pub collections: Vec<CollectionInfo>,
}

fn client(base_url: &str, token: Option<String>) -> core::Client {
    let c = core::Client::new(base_url);
    match token {
        Some(t) => c.with_token(t),
        None => c,
    }
}

fn err(e: core::CoreError) -> anyhow::Error {
    anyhow::anyhow!(e.to_string())
}

fn user(u: core::User) -> UserInfo {
    UserInfo {
        id: u.id as i32,
        name: u.name,
        is_admin: u.is_admin,
        can_films: u.can_films,
        can_shows: u.can_shows,
        can_livetv: u.can_livetv,
        sub_lang: u.sub_lang,
    }
}

fn show_info(c: &core::Client, s: core::Show) -> ShowInfo {
    ShowInfo {
        id: s.id as i32,
        title: s.title,
        year: s.year.map(|y| y as i32),
        overview: s.overview,
        rating: s.rating,
        genres: s.genres,
        poster_url: s.poster_url.map(|p| c.image_url(&p)),
        backdrop_url: s.backdrop_url.map(|p| c.image_url(&p)),
        episode_count: s.episode_count as i32,
        watched_count: s.watched_count as i32,
        season_count: s.season_count as i32,
        trailer: s.trailer,
        certification: s.certification,
        logo_url: s.logo_url.map(|p| c.image_url(&p)),
    }
}

fn episode_info(c: &core::Client, e: core::Episode) -> EpisodeInfo {
    EpisodeInfo {
        id: e.id as i32,
        show_id: e.show_id as i32,
        show_title: e.show_title,
        season: e.season as i32,
        episode: e.episode as i32,
        title: e.title,
        overview: e.overview,
        still_url: e.still_url.map(|p| c.image_url(&p)),
        backdrop_url: e.backdrop_url.map(|p| c.image_url(&p)),
        runtime_min: e.runtime_min.map(|r| r as i32),
        air_date: e.air_date,
        position_secs: e.position_secs.unwrap_or(0.0),
        duration_secs: e.duration_secs,
        watched: e.watched.unwrap_or(false),
        intro_start: e.intro_start,
        intro_end: e.intro_end,
        credits_start: e.credits_start,
    }
}

fn found(c: &core::Client, f: core::Found) -> FoundItem {
    FoundItem {
        is_show: f.kind == "show",
        tmdb_id: f.tmdb_id as i32,
        title: f.title,
        year: f.year,
        overview: f.overview,
        rating: f.rating,
        poster_url: f.poster_url.map(|p| c.image_url(&p)),
        backdrop_url: f.backdrop_url.map(|p| c.image_url(&p)),
        library_id: f.library_id.map(|i| i as i32),
        request_id: f.request_id.map(|i| i as i32),
        request_status: f.request_status,
    }
}

fn programme(p: core::Programme) -> ProgrammeInfo {
    ProgrammeInfo {
        start: p.start,
        stop: p.stop,
        title: p.title,
        subtitle: p.subtitle,
        descr: p.descr,
        category: p.category,
    }
}

fn tv_settings(s: core::LiveTvSettings) -> LiveTvSettingsView {
    LiveTvSettingsView {
        configured: s.configured,
        mode: s.mode,
        m3u_url: s.m3u_url,
        xmltv_url: s.xmltv_url,
        xtream_server: s.xtream_server,
        xtream_user: s.xtream_user,
        has_password: s.has_password,
        last_refresh: s.last_refresh,
        last_error: s.last_error,
        channel_count: s.channel_count as i32,
        programme_count: s.programme_count as i32,
    }
}

fn request_info(c: &core::Client, r: core::MediaRequest) -> RequestInfo {
    RequestInfo {
        id: r.id as i32,
        is_show: r.kind == "show",
        tmdb_id: r.tmdb_id as i32,
        title: r.title,
        year: r.year.map(|y| y as i32),
        overview: r.overview,
        poster_url: r.poster_url.map(|p| c.image_url(&p)),
        backdrop_url: r.backdrop_url.map(|p| c.image_url(&p)),
        status: r.status,
        error: r.error,
        requested_by: r.requested_by,
        mine: r.mine,
        created_at: r.created_at,
        library_id: r.library_id.map(|i| i as i32),
        seasons: r.seasons,
    }
}

fn film(c: &core::Client, m: core::Movie) -> Film {
    Film {
        id: m.id as i32,
        title: m.title,
        year: m.year.map(|y| y as i32),
        overview: m.overview,
        tagline: m.tagline,
        runtime_min: m.runtime_min.map(|r| r as i32),
        rating: m.rating,
        genres: m.genres,
        poster_url: m.poster_url.map(|p| c.image_url(&p)),
        backdrop_url: m.backdrop_url.map(|p| c.image_url(&p)),
        position_secs: m.position_secs.unwrap_or(0.0),
        duration_secs: m.duration_secs,
        watched: m.watched.unwrap_or(false),
        size_bytes: m.size_bytes,
        collection_id: m.collection_id.map(|i| i as i32),
        collection_name: m.collection_name,
        trailer: m.trailer,
        certification: m.certification,
        logo_url: m.logo_url.map(|p| c.image_url(&p)),
    }
}

fn collection_info(c: &core::Client, k: core::Collection) -> CollectionInfo {
    CollectionInfo {
        id: k.id as i32,
        name: k.name,
        poster_url: k.poster_url.map(|p| c.image_url(&p)),
        backdrop_url: k.backdrop_url.map(|p| c.image_url(&p)),
        film_count: k.film_count as i32,
        watched_count: k.watched_count as i32,
        films: k.films.into_iter().map(|m| film(c, m)).collect(),
    }
}

pub async fn collections(base_url: String, token: String) -> anyhow::Result<Vec<CollectionInfo>> {
    let c = client(&base_url, Some(token));
    let list = c.collections().await.map_err(err)?;
    Ok(list.into_iter().map(|k| collection_info(&c, k)).collect())
}

pub async fn collection(base_url: String, token: String, id: i32) -> anyhow::Result<CollectionInfo> {
    let c = client(&base_url, Some(token));
    let k = c.collection(id as i64).await.map_err(err)?;
    Ok(collection_info(&c, k))
}

pub async fn server_info(base_url: String) -> anyhow::Result<ServerInfo> {
    let i = client(&base_url, None).info().await.map_err(err)?;
    Ok(ServerInfo {
        name: i.name,
        version: i.version,
        setup_needed: i.setup_needed,
        can_request_movies: i.can_request_movies,
        can_request_shows: i.can_request_shows,
    })
}

/// Signs in, or on a brand-new server creates the Admin account.
pub async fn sign_in(
    base_url: String,
    name: String,
    password: String,
    device: String,
    first_run: bool,
) -> anyhow::Result<SignedIn> {
    let mut c = client(&base_url, None);
    let s = if first_run {
        c.setup(&name, &password, &device).await
    } else {
        c.login(&name, &password, &device).await
    }
    .map_err(err)?;
    Ok(SignedIn {
        token: s.token,
        user: user(s.user),
    })
}

pub struct SignInCodeView {
    /// Shown on the TV, e.g. "K7Q-M3X".
    pub code: String,
    pub secret: String,
    pub expires_in: i32,
}

/// A TV asks for a code to show.
pub async fn start_sign_in_code(
    base_url: String,
    device: String,
) -> anyhow::Result<SignInCodeView> {
    let c = client(&base_url, None)
        .start_code(&device)
        .await
        .map_err(err)?;
    Ok(SignInCodeView {
        code: c.code,
        secret: c.secret,
        expires_in: c.expires_in as i32,
    })
}

/// None while nobody has typed the code in yet.
pub async fn poll_sign_in_code(
    base_url: String,
    secret: String,
) -> anyhow::Result<Option<SignedIn>> {
    let mut c = client(&base_url, None);
    Ok(c.poll_code(&secret).await.map_err(err)?.map(|s| SignedIn {
        token: s.token,
        user: user(s.user),
    }))
}

/// Signs a TV in as me. Returns the TV's name, if it gave one.
pub async fn approve_sign_in_code(
    base_url: String,
    token: String,
    code: String,
) -> anyhow::Result<Option<String>> {
    client(&base_url, Some(token))
        .approve_code(&code)
        .await
        .map_err(err)
}

pub async fn change_my_password(
    base_url: String,
    token: String,
    current: String,
    new_password: String,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .change_password(&current, &new_password)
        .await
        .map_err(err)
}

/// Your own subtitle language; "" turns subtitles off by default.
pub async fn set_my_sub_lang(
    base_url: String,
    token: String,
    sub_lang: String,
) -> anyhow::Result<UserInfo> {
    Ok(user(
        client(&base_url, Some(token))
            .set_my_sub_lang(&sub_lang)
            .await
            .map_err(err)?,
    ))
}

pub struct PersonInfo {
    pub id: i32,
    pub name: String,
    pub is_admin: bool,
    pub can_films: bool,
    pub can_shows: bool,
    pub can_livetv: bool,
    pub sub_lang: Option<String>,
    /// Kids profile: only films and shows rated up to this age.
    pub max_age: Option<i32>,
    pub devices: i32,
    pub last_watched: Option<String>,
    /// RFC 3339 time.
    pub last_watched_at: Option<String>,
}

pub async fn people(base_url: String, token: String) -> anyhow::Result<Vec<PersonInfo>> {
    let list = client(&base_url, Some(token)).people().await.map_err(err)?;
    Ok(list
        .into_iter()
        .map(|p| PersonInfo {
            id: p.id as i32,
            name: p.name,
            is_admin: p.is_admin,
            can_films: p.can_films,
            can_shows: p.can_shows,
            can_livetv: p.can_livetv,
            sub_lang: p.sub_lang,
            max_age: p.max_age.map(|a| a as i32),
            devices: p.devices as i32,
            last_watched: p.last_watched,
            last_watched_at: p.last_watched_at,
        })
        .collect())
}

#[allow(clippy::too_many_arguments)]
pub async fn add_person(
    base_url: String,
    token: String,
    name: String,
    password: String,
    is_admin: bool,
    can_films: bool,
    can_shows: bool,
    can_livetv: bool,
    sub_lang: Option<String>,
) -> anyhow::Result<UserInfo> {
    let access = core::Access {
        can_films,
        can_shows,
        can_livetv,
    };
    Ok(user(
        client(&base_url, Some(token))
            .add_person(&name, &password, is_admin, access, sub_lang.as_deref())
            .await
            .map_err(err)?,
    ))
}

/// The three access switches go together: all of them, or none.
#[allow(clippy::too_many_arguments)]
pub async fn change_person(
    base_url: String,
    token: String,
    id: i32,
    name: Option<String>,
    password: Option<String>,
    is_admin: Option<bool>,
    can_films: Option<bool>,
    can_shows: Option<bool>,
    can_livetv: Option<bool>,
    // "" turns subtitles off by default.
    sub_lang: Option<String>,
) -> anyhow::Result<UserInfo> {
    let access = match (can_films, can_shows, can_livetv) {
        (Some(a), Some(b), Some(c)) => Some(core::Access {
            can_films: a,
            can_shows: b,
            can_livetv: c,
        }),
        _ => None,
    };
    Ok(user(
        client(&base_url, Some(token))
            .change_person(
                id as i64,
                name.as_deref(),
                password.as_deref(),
                is_admin,
                access,
                sub_lang.as_deref(),
            )
            .await
            .map_err(err)?,
    ))
}

/// None = no age limit.
pub async fn set_person_age(base_url: String, token: String, id: i32, max_age: Option<i32>) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .set_person_age(id as i64, max_age.map(|a| a as i64))
        .await
        .map_err(err)
}

pub async fn remove_person(base_url: String, token: String, id: i32) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .remove_person(id as i64)
        .await
        .map_err(err)
}

pub async fn sign_out(base_url: String, token: String) -> anyhow::Result<()> {
    client(&base_url, Some(token)).logout().await.map_err(err)
}

pub async fn whoami(base_url: String, token: String) -> anyhow::Result<UserInfo> {
    Ok(user(
        client(&base_url, Some(token)).me().await.map_err(err)?,
    ))
}

// ---- A saved copy of Home, Films and Shows, so the app opens at once
// (and still opens when the server can't be reached).

static CACHE_DIR: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// Where the saved copies go (the app's support folder). Without it nothing
/// is saved.
#[flutter_rust_bridge::frb(sync)]
pub fn set_cache_dir(dir: String) {
    let p = std::path::PathBuf::from(dir).join("saved");
    let _ = std::fs::create_dir_all(&p);
    *CACHE_DIR.lock().unwrap() = Some(p);
}

fn cache_file(base_url: &str, token: &str, what: &str) -> Option<std::path::PathBuf> {
    let dir = CACHE_DIR.lock().unwrap().clone()?;
    // FNV-1a: the same name on every build (std's hasher may change).
    let mut h: u64 = 0xcbf29ce484222325;
    for b in base_url.bytes().chain([0]).chain(token.bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let mut what_s = String::new();
    for ch in what.chars() {
        what_s.push(if ch.is_ascii_alphanumeric() { ch } else { '_' });
    }
    Some(dir.join(format!("{h:016x}-{what_s}.json")))
}

fn save_copy<T: serde::Serialize>(base_url: &str, token: &str, what: &str, v: &T) {
    let Some(path) = cache_file(base_url, token, what) else { return };
    let Ok(bytes) = serde_json::to_vec(v) else { return };
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn saved_copy<T: serde::de::DeserializeOwned>(base_url: &str, token: &str, what: &str) -> Option<T> {
    let path = cache_file(base_url, token, what)?;
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Forget every saved copy (signing out).
#[flutter_rust_bridge::frb(sync)]
pub fn clear_saved() {
    if let Some(dir) = CACHE_DIR.lock().unwrap().clone() {
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
    }
}

fn home_view(c: &core::Client, h: core::Home) -> HomeView {
    let list = |v: Vec<core::Movie>| v.into_iter().map(|m| film(c, m)).collect::<Vec<_>>();
    HomeView {
        next_up: h.next_up.into_iter().map(|e| episode_info(c, e)).collect(),
        new_shows: h.new_shows.into_iter().map(|s| show_info(c, s)).collect(),
        show_count: h.show_count as i32,
        spotlight: list(h.spotlight),
        continue_watching: list(h.continue_watching),
        recently_added: list(h.recently_added),
        shelves: h
            .shelves
            .into_iter()
            .map(|s| Shelf {
                id: s.id,
                title: s.title,
                films: list(s.films),
            })
            .collect(),
        film_count: h.film_count as i32,
        collections: h.collections.into_iter().map(|k| collection_info(c, k)).collect(),
    }
}

pub async fn home(base_url: String, token: String) -> anyhow::Result<HomeView> {
    let c = client(&base_url, Some(token.clone()));
    let h = c.home().await.map_err(err)?;
    save_copy(&base_url, &token, "home", &h);
    Ok(home_view(&c, h))
}

/// The Home saved last time, if any.
pub async fn saved_home(base_url: String, token: String) -> Option<HomeView> {
    let h: core::Home = saved_copy(&base_url, &token, "home")?;
    Some(home_view(&client(&base_url, Some(token)), h))
}

/// All films in this order as saved last time, if any.
pub async fn saved_films(base_url: String, token: String, sort: String) -> Option<Vec<Film>> {
    let v: Vec<core::Movie> = saved_copy(&base_url, &token, &format!("films-{sort}"))?;
    let c = client(&base_url, Some(token));
    Some(v.into_iter().map(|m| film(&c, m)).collect())
}

/// All shows in this order as saved last time, if any.
pub async fn saved_shows(base_url: String, token: String, sort: String) -> Option<Vec<ShowInfo>> {
    let v: Vec<core::Show> = saved_copy(&base_url, &token, &format!("shows-{sort}"))?;
    let c = client(&base_url, Some(token));
    Some(v.into_iter().map(|s| show_info(&c, s)).collect())
}

pub async fn films(base_url: String, token: String, sort: String) -> anyhow::Result<Vec<Film>> {
    let c = client(&base_url, Some(token.clone()));
    let v = c.movies(&sort).await.map_err(err)?;
    save_copy(&base_url, &token, &format!("films-{sort}"), &v);
    Ok(v.into_iter()
        .map(|m| film(&c, m))
        .collect())
}

pub async fn film_details(base_url: String, token: String, id: i32) -> anyhow::Result<Film> {
    let c = client(&base_url, Some(token));
    let m = c.movie(id as i64).await.map_err(err)?;
    Ok(film(&c, m))
}

pub async fn save_progress(
    base_url: String,
    token: String,
    id: i32,
    position_secs: f64,
    duration_secs: Option<f64>,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .save_progress(id as i64, position_secs, duration_secs)
        .await
        .map_err(err)
}

pub async fn set_watched(
    base_url: String,
    token: String,
    id: i32,
    watched: bool,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .set_watched(id as i64, watched)
        .await
        .map_err(err)
}

pub async fn shows(base_url: String, token: String, sort: String) -> anyhow::Result<Vec<ShowInfo>> {
    let c = client(&base_url, Some(token.clone()));
    let v = c.shows(&sort).await.map_err(err)?;
    save_copy(&base_url, &token, &format!("shows-{sort}"), &v);
    Ok(v.into_iter()
        .map(|s| show_info(&c, s))
        .collect())
}

pub async fn show_page(base_url: String, token: String, id: i32) -> anyhow::Result<ShowPageView> {
    let c = client(&base_url, Some(token));
    let p = c.show(id as i64).await.map_err(err)?;
    Ok(ShowPageView {
        show: show_info(&c, p.show),
        seasons: p
            .seasons
            .into_iter()
            .map(|s| SeasonInfo {
                season: s.season as i32,
                episodes: s
                    .episodes
                    .into_iter()
                    .map(|e| episode_info(&c, e))
                    .collect(),
            })
            .collect(),
        next_up: p.next_up.map(|e| episode_info(&c, e)),
    })
}

pub async fn episode_page(
    base_url: String,
    token: String,
    id: i32,
) -> anyhow::Result<EpisodePageView> {
    let c = client(&base_url, Some(token));
    let p = c.episode(id as i64).await.map_err(err)?;
    Ok(EpisodePageView {
        episode: episode_info(&c, p.episode),
        next: p.next.map(|e| episode_info(&c, e)),
    })
}

pub async fn subtitles(
    base_url: String,
    token: String,
    kind: MediaKind,
    id: i32,
) -> anyhow::Result<Vec<SubtitleInfo>> {
    let c = client(&base_url, Some(token));
    Ok(c.subtitles(kind.core(), id as i64)
        .await
        .map_err(err)?
        .into_iter()
        .map(|s| SubtitleInfo {
            index: s.index as i32,
            url: c.subtitle_url(kind.core(), id as i64, s.index),
            language: s.language,
            forced: s.forced,
            format: s.format,
            embedded: s.embedded,
            burn: s.burn,
        })
        .collect())
}

pub async fn audio_streams(
    base_url: String,
    token: String,
    kind: MediaKind,
    id: i32,
) -> anyhow::Result<Vec<AudioInfo>> {
    let c = client(&base_url, Some(token));
    Ok(c.audio_streams(kind.core(), id as i64)
        .await
        .map_err(err)?
        .into_iter()
        .map(|a| AudioInfo {
            index: a.index,
            codec: a.codec,
            channels: a.channels,
            language: a.language,
            title: a.title,
        })
        .collect())
}

/// Where the player should open: the file itself, or a converted stream
/// at `height` (for devices without an AV1 decoder).
#[flutter_rust_bridge::frb(sync)]
pub fn play_url(
    base_url: String,
    token: String,
    kind: MediaKind,
    id: i32,
    height: Option<u32>,
    start_secs: f64,
    audio: Option<u32>,
) -> String {
    client(&base_url, Some(token)).play_url(kind.core(), id as i64, height, start_secs, audio)
}

pub async fn save_progress_for(
    base_url: String,
    token: String,
    kind: MediaKind,
    id: i32,
    position_secs: f64,
    duration_secs: Option<f64>,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .save_progress_for(kind.core(), id as i64, position_secs, duration_secs)
        .await
        .map_err(err)
}

pub async fn set_watched_for(
    base_url: String,
    token: String,
    kind: MediaKind,
    id: i32,
    watched: bool,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .set_watched_for(kind.core(), id as i64, watched)
        .await
        .map_err(err)
}

pub async fn set_show_watched(
    base_url: String,
    token: String,
    id: i32,
    watched: bool,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .set_show_watched(id as i64, watched)
        .await
        .map_err(err)
}

#[flutter_rust_bridge::frb(sync)]
pub fn stream_url(base_url: String, token: String, id: i32) -> String {
    client(&base_url, Some(token)).stream_url(id as i64)
}

pub async fn discover(base_url: String, token: String) -> anyhow::Result<DiscoverView> {
    let c = client(&base_url, Some(token));
    let d = c.discover().await.map_err(err)?;
    let list = |v: Vec<core::Found>| v.into_iter().map(|f| found(&c, f)).collect::<Vec<_>>();
    Ok(DiscoverView {
        trending: list(d.trending),
        popular_movies: list(d.popular_movies),
        popular_shows: list(d.popular_shows),
        upcoming: list(d.upcoming),
        can_request_movies: d.can_request_movies,
        can_request_shows: d.can_request_shows,
    })
}

/// One page (20) of a Discover row: trending, popular_movies,
/// popular_shows, upcoming, now_playing, top_movies, top_shows, on_the_air.
pub async fn discover_row(
    base_url: String,
    token: String,
    name: String,
    page: u32,
) -> anyhow::Result<Vec<FoundItem>> {
    let c = client(&base_url, Some(token));
    Ok(c.discover_row(&name, page)
        .await
        .map_err(err)?
        .into_iter()
        .map(|f| found(&c, f))
        .collect())
}

pub async fn search(
    base_url: String,
    token: String,
    query: String,
) -> anyhow::Result<Vec<FoundItem>> {
    let c = client(&base_url, Some(token));
    Ok(c.search(&query)
        .await
        .map_err(err)?
        .into_iter()
        .map(|f| found(&c, f))
        .collect())
}

pub async fn requests(base_url: String, token: String) -> anyhow::Result<Vec<RequestInfo>> {
    let c = client(&base_url, Some(token));
    Ok(c.requests()
        .await
        .map_err(err)?
        .into_iter()
        .map(|r| request_info(&c, r))
        .collect())
}

pub async fn make_request(
    base_url: String,
    token: String,
    is_show: bool,
    tmdb_id: i32,
    seasons: Option<Vec<i32>>,
) -> anyhow::Result<RequestInfo> {
    let c = client(&base_url, Some(token));
    let seasons: Option<Vec<i64>> = seasons.map(|l| l.into_iter().map(i64::from).collect());
    let r = c
        .request(if is_show { "show" } else { "movie" }, tmdb_id as i64, seasons.as_deref())
        .await
        .map_err(err)?;
    Ok(request_info(&c, r))
}

pub async fn show_seasons(
    base_url: String,
    token: String,
    tmdb_id: Option<i32>,
    show_id: Option<i32>,
) -> anyhow::Result<ShowSeasonsView> {
    let r = client(&base_url, Some(token))
        .show_seasons(tmdb_id.map(i64::from), show_id.map(i64::from))
        .await
        .map_err(err)?;
    Ok(ShowSeasonsView {
        tmdb_id: r.tmdb_id as i32,
        seasons: r
            .seasons
            .into_iter()
            .map(|s| SeasonChoice {
                number: s.number as i32,
                episodes: s.episodes.map(|n| n as i32),
                here: s.here as i32,
                state: s.state,
            })
            .collect(),
    })
}

pub async fn remove_request(base_url: String, token: String, id: i32) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .remove_request(id as i64)
        .await
        .map_err(err)
}

pub async fn retry_request(
    base_url: String,
    token: String,
    id: i32,
) -> anyhow::Result<RequestInfo> {
    let c = client(&base_url, Some(token));
    let r = c.retry_request(id as i64).await.map_err(err)?;
    Ok(request_info(&c, r))
}

pub async fn arrived_requests(base_url: String, token: String) -> anyhow::Result<Vec<RequestInfo>> {
    let c = client(&base_url, Some(token));
    Ok(c.arrived()
        .await
        .map_err(err)?
        .into_iter()
        .map(|r| request_info(&c, r))
        .collect())
}

pub async fn mark_request_seen(base_url: String, token: String, id: i32) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .mark_request_seen(id as i64)
        .await
        .map_err(err)
}

pub async fn channels(base_url: String, token: String) -> anyhow::Result<ChannelListView> {
    let l = client(&base_url, Some(token))
        .channels()
        .await
        .map_err(err)?;
    Ok(ChannelListView {
        configured: l.configured,
        countries: l
            .countries
            .into_iter()
            .map(|c| TvCountryInfo {
                code: c.code,
                name: c.name,
                flag: c.flag,
                count: c.count as i32,
                shown: c.shown,
            })
            .collect(),
        filtered: l.filtered,
        groups: l.groups,
        channels: l
            .channels
            .into_iter()
            .map(|c| ChannelInfo {
                id: c.id as i32,
                number: c.number as i32,
                name: c.name,
                group: c.group_name,
                logo: c.logo.filter(|l| !l.is_empty()),
                favourite: c.favourite,
                country: c.country.unwrap_or_else(|| "OTHER".into()),
                country_name: c.country_name,
                ppv: c.ppv,
                package: c.package,
                archive_days: c.archive_days as i32,
                now: c.now.map(programme),
                next: c.next.map(programme),
            })
            .collect(),
    })
}

pub async fn guide(
    base_url: String,
    token: String,
    from: Option<i64>,
    hours: i64,
) -> anyhow::Result<GuideView> {
    let g = client(&base_url, Some(token))
        .guide(from, hours)
        .await
        .map_err(err)?;
    Ok(GuideView {
        from: g.from,
        to: g.to,
        rows: g
            .rows
            .into_iter()
            .map(|r| GuideRowView {
                channel_id: r.channel_id as i32,
                programmes: r.programmes.into_iter().map(programme).collect(),
            })
            .collect(),
    })
}

pub async fn set_favourite(
    base_url: String,
    token: String,
    channel: i32,
    favourite: bool,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .set_favourite(channel as i64, favourite)
        .await
        .map_err(err)
}

pub async fn set_tv_countries(
    base_url: String,
    token: String,
    shown: Vec<String>,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .set_tv_countries(&shown)
        .await
        .map_err(err)
}

pub async fn tv_groups(base_url: String, token: String) -> anyhow::Result<TvGroupsView> {
    let g = client(&base_url, Some(token))
        .tv_groups()
        .await
        .map_err(err)?;
    Ok(TvGroupsView {
        groups: g
            .groups
            .into_iter()
            .map(|g| TvGroupInfo {
                name: g.name,
                count: g.count as i32,
                detected_country: g.detected_country,
                country: g.country,
                detected_ppv: g.detected_ppv,
                ppv: g.ppv,
                hidden: g.hidden,
                samples: g.samples,
            })
            .collect(),
        countries: g
            .countries
            .into_iter()
            .map(|c| CountryNameInfo {
                code: c.code,
                name: c.name,
            })
            .collect(),
    })
}

pub async fn set_tv_group(
    base_url: String,
    token: String,
    name: String,
    country: Option<String>,
    ppv: Option<bool>,
    hidden: bool,
) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .set_tv_group(&name, country.as_deref(), ppv, hidden)
        .await
        .map_err(err)
}

#[flutter_rust_bridge::frb(sync)]
pub fn channel_url(base_url: String, token: String, channel: i32) -> String {
    client(&base_url, Some(token)).channel_url(channel as i64)
}

pub async fn livetv_settings(
    base_url: String,
    token: String,
) -> anyhow::Result<LiveTvSettingsView> {
    Ok(tv_settings(
        client(&base_url, Some(token))
            .livetv_settings()
            .await
            .map_err(err)?,
    ))
}

#[allow(clippy::too_many_arguments)]
pub async fn save_livetv_settings(
    base_url: String,
    token: String,
    mode: String,
    m3u_url: Option<String>,
    xmltv_url: Option<String>,
    xtream_server: Option<String>,
    xtream_user: Option<String>,
    xtream_pass: Option<String>,
) -> anyhow::Result<LiveTvSettingsView> {
    let body = serde_json::json!({
        "mode": mode, "m3u_url": m3u_url, "xmltv_url": xmltv_url,
        "xtream_server": xtream_server, "xtream_user": xtream_user, "xtream_pass": xtream_pass,
    });
    Ok(tv_settings(
        client(&base_url, Some(token))
            .save_livetv_settings(&body)
            .await
            .map_err(err)?,
    ))
}

pub async fn refresh_livetv(base_url: String, token: String) -> anyhow::Result<LiveTvSettingsView> {
    Ok(tv_settings(
        client(&base_url, Some(token))
            .refresh_livetv()
            .await
            .map_err(err)?,
    ))
}

pub async fn remove_livetv(base_url: String, token: String) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .remove_livetv()
        .await
        .map_err(err)
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    // Every "can't reach the server" would otherwise record where in the
    // code it happened. That is slow, and on Linux it crashed the app: it
    // mixes Flutter's own copy of the unwinder with the system's.
    std::env::set_var("RUST_LIB_BACKTRACE", "0");
    #[cfg(target_os = "linux")]
    std::env::set_var("RUST_BACKTRACE", "0");
    flutter_rust_bridge::setup_default_user_utils();
}

/// Timeline pictures for the seek bar: one every `interval` seconds,
/// `cols` × `rows` to a sheet. Not `ready` yet: the server makes them now.
pub struct ThumbsInfo {
    pub ready: bool,
    pub interval: f64,
    pub width: u32,
    pub height: u32,
    pub cols: u32,
    pub rows: u32,
    pub count: u32,
    pub sheet_urls: Vec<String>,
}

pub async fn thumbs(base_url: String, token: String, kind: MediaKind, id: i32) -> anyhow::Result<ThumbsInfo> {
    let c = client(&base_url, Some(token));
    let k = kind.core();
    let t = c.thumbs(k, id as i64).await.map_err(err)?;
    Ok(ThumbsInfo {
        ready: t.ready,
        interval: t.interval,
        width: t.width,
        height: t.height,
        cols: t.cols,
        rows: t.rows,
        count: t.count,
        sheet_urls: (0..t.sheets).map(|n| c.thumb_sheet_url(k, id as i64, n)).collect(),
    })
}

/// The server's address as the app talks to it (https added, name in punycode).
#[flutter_rust_bridge::frb(sync)]
pub fn server_base(base_url: String) -> String {
    client(&base_url, None).image_url("")
}

/// Catch-up: the channel as it was from `start` to `stop` (unix seconds).
#[flutter_rust_bridge::frb(sync)]
pub fn archive_url(base_url: String, token: String, channel: i32, start: i64, stop: i64) -> String {
    client(&base_url, Some(token)).archive_url(channel as i64, start, stop)
}

/// One channel's programmes: its catch-up days and the next hours.
pub async fn channel_programmes(base_url: String, token: String, channel: i32) -> anyhow::Result<Vec<ProgrammeInfo>> {
    Ok(client(&base_url, Some(token))
        .channel_programmes(channel as i64)
        .await
        .map_err(err)?
        .into_iter()
        .map(programme)
        .collect())
}

// ---- film and show pages: cast, more like this, chapters ----

pub struct CastInfo {
    pub name: String,
    pub character: Option<String>,
    pub photo_url: Option<String>,
}

pub struct ChapterInfo {
    /// Seconds from the start.
    pub start: f64,
    pub title: Option<String>,
}

pub struct FilmMoreView {
    pub cast: Vec<CastInfo>,
    /// From your own library, most alike first.
    pub similar: Vec<Film>,
    pub chapters: Vec<ChapterInfo>,
}

pub struct ShowMoreView {
    pub cast: Vec<CastInfo>,
    pub similar: Vec<ShowInfo>,
}

fn person(c: &core::Client, p: core::CastPerson) -> CastInfo {
    CastInfo {
        name: p.name,
        character: p.character,
        photo_url: p.photo_url.map(|u| c.image_url(&u)),
    }
}

fn chapter(x: core::Chapter) -> ChapterInfo {
    ChapterInfo { start: x.start, title: x.title }
}

pub async fn film_more(base_url: String, token: String, id: i32) -> anyhow::Result<FilmMoreView> {
    let c = client(&base_url, Some(token));
    let m = c.movie_more(id as i64).await.map_err(err)?;
    Ok(FilmMoreView {
        cast: m.cast.into_iter().map(|p| person(&c, p)).collect(),
        similar: m.similar.into_iter().map(|f| film(&c, f)).collect(),
        chapters: m.chapters.into_iter().map(chapter).collect(),
    })
}

pub async fn show_more(base_url: String, token: String, id: i32) -> anyhow::Result<ShowMoreView> {
    let c = client(&base_url, Some(token));
    let m = c.show_more(id as i64).await.map_err(err)?;
    Ok(ShowMoreView {
        cast: m.cast.into_iter().map(|p| person(&c, p)).collect(),
        similar: m.similar.into_iter().map(|s| show_info(&c, s)).collect(),
    })
}

/// Chapters of a film or an episode (for the player's seek bar).
pub async fn chapters(base_url: String, token: String, kind: MediaKind, id: i32) -> anyhow::Result<Vec<ChapterInfo>> {
    let c = client(&base_url, Some(token));
    let k = match kind {
        MediaKind::Movie => "movies",
        MediaKind::Episode => "episodes",
    };
    Ok(c.chapters(k, id as i64).await.map_err(err)?.into_iter().map(chapter).collect())
}

// ---- search everywhere ----

pub struct FoundPersonInfo {
    pub name: String,
    pub photo_url: Option<String>,
    pub film_ids: Vec<i32>,
    pub show_ids: Vec<i32>,
}

pub struct FindView {
    pub films: Vec<Film>,
    pub shows: Vec<ShowInfo>,
    pub episodes: Vec<EpisodeInfo>,
    pub people: Vec<FoundPersonInfo>,
}

pub async fn find(base_url: String, token: String, query: String) -> anyhow::Result<FindView> {
    let c = client(&base_url, Some(token));
    let f = c.find(&query).await.map_err(err)?;
    Ok(FindView {
        films: f.films.into_iter().map(|m| film(&c, m)).collect(),
        shows: f.shows.into_iter().map(|s| show_info(&c, s)).collect(),
        episodes: f.episodes.into_iter().map(|e| episode_info(&c, e)).collect(),
        people: f
            .people
            .into_iter()
            .map(|p| FoundPersonInfo {
                name: p.name,
                photo_url: p.photo_url.map(|u| c.image_url(&u)),
                film_ids: p.films.into_iter().map(|i| i as i32).collect(),
                show_ids: p.shows.into_iter().map(|i| i as i32).collect(),
            })
            .collect(),
    })
}

/// "Who's watching?": an Admin's device becomes someone else (no password).
pub async fn switch_person(base_url: String, token: String, user_id: i32, device: String) -> anyhow::Result<SignedIn> {
    let s = client(&base_url, Some(token))
        .switch_person(user_id as i64, &device)
        .await
        .map_err(err)?;
    Ok(SignedIn {
        token: s.token,
        user: user(s.user),
    })
}

/// Tells the server about a crash or error in the app.
pub async fn report_problem(base_url: String, token: String, reason: String, device: String, build: Option<i32>, details: String) -> anyhow::Result<()> {
    client(&base_url, Some(token))
        .report_problem(&reason, &device, build.map(|b| b as i64), &details)
        .await
        .map_err(err)
}
