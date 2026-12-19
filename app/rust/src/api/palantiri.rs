//! What the Flutter app can call. Each call takes the server address and
//! the sign-in token, so the Dart side keeps the session.

use palantiri_core as core;

pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub setup_needed: bool,
}

pub struct UserInfo {
    pub id: i32,
    pub name: String,
    pub is_admin: bool,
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
}

pub struct Shelf {
    pub id: String,
    pub title: String,
    pub films: Vec<Film>,
}

pub struct HomeView {
    pub spotlight: Vec<Film>,
    pub continue_watching: Vec<Film>,
    pub recently_added: Vec<Film>,
    pub shelves: Vec<Shelf>,
    pub film_count: i32,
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
    UserInfo { id: u.id as i32, name: u.name, is_admin: u.is_admin }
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
    }
}

pub async fn server_info(base_url: String) -> anyhow::Result<ServerInfo> {
    let i = client(&base_url, None).info().await.map_err(err)?;
    Ok(ServerInfo { name: i.name, version: i.version, setup_needed: i.setup_needed })
}

/// Signs in, or on a brand-new server creates the Keeper account.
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
    Ok(SignedIn { token: s.token, user: user(s.user) })
}

pub async fn sign_out(base_url: String, token: String) -> anyhow::Result<()> {
    client(&base_url, Some(token)).logout().await.map_err(err)
}

pub async fn whoami(base_url: String, token: String) -> anyhow::Result<UserInfo> {
    Ok(user(client(&base_url, Some(token)).me().await.map_err(err)?))
}

pub async fn home(base_url: String, token: String) -> anyhow::Result<HomeView> {
    let c = client(&base_url, Some(token));
    let h = c.home().await.map_err(err)?;
    let list = |v: Vec<core::Movie>| v.into_iter().map(|m| film(&c, m)).collect::<Vec<_>>();
    Ok(HomeView {
        spotlight: list(h.spotlight),
        continue_watching: list(h.continue_watching),
        recently_added: list(h.recently_added),
        shelves: h
            .shelves
            .into_iter()
            .map(|s| Shelf { id: s.id, title: s.title, films: list(s.films) })
            .collect(),
        film_count: h.film_count as i32,
    })
}

pub async fn films(base_url: String, token: String, sort: String) -> anyhow::Result<Vec<Film>> {
    let c = client(&base_url, Some(token));
    Ok(c.movies(&sort).await.map_err(err)?.into_iter().map(|m| film(&c, m)).collect())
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
    client(&base_url, Some(token)).save_progress(id as i64, position_secs, duration_secs).await.map_err(err)
}

pub async fn set_watched(base_url: String, token: String, id: i32, watched: bool) -> anyhow::Result<()> {
    client(&base_url, Some(token)).set_watched(id as i64, watched).await.map_err(err)
}

#[flutter_rust_bridge::frb(sync)]
pub fn stream_url(base_url: String, token: String, id: i32) -> String {
    client(&base_url, Some(token)).stream_url(id as i64)
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}
