use argon2::Argon2;
use argon2::password_hash::{
    PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
};
use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, Uri};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use crate::AppState;
use crate::error::ApiError;

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("hash: {e}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        })
        .unwrap_or(false)
}

/// Checks a password off the async threads (Argon2 takes a while, and other
/// requests, streams included, must not wait for it).
pub async fn check_password(password: &str, hash: &str) -> bool {
    let (p, h) = (password.to_owned(), hash.to_owned());
    tokio::task::spawn_blocking(move || verify_password(&p, &h)).await.unwrap_or(false)
}

pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub is_admin: bool,
    /// What they may use (the Admin always has everything).
    pub can_films: bool,
    pub can_shows: bool,
    pub can_livetv: bool,
    /// Subtitles in this language start on by default ("sv", "en", …).
    pub sub_lang: Option<String>,
    /// The language they read ("en", "sv"), once known.
    pub lang: Option<String>,
    /// How subtitles look for them: "size,colour,behind".
    pub sub_look: Option<String>,
}

/// The columns a `User` is read from, for `SELECT … FROM users`.
pub const USER_COLS: &str = "id, name, is_admin, \
    (is_admin OR can_films) AS can_films, (is_admin OR can_shows) AS can_shows, (is_admin OR can_livetv) AS can_livetv, sub_lang, lang, sub_look";

pub async fn user_by_id(db: &SqlitePool, id: i64) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(&format!("SELECT {USER_COLS} FROM users WHERE id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await
}

/// A sign-in nobody used for this long stops working.
pub const UNUSED_DAYS: i64 = 90;

/// How a sign-in is kept in the database: only its hash, so a copy of the
/// database (a backup) signs nobody in.
pub fn stored(token: &str) -> String {
    format!("h:{}", hex::encode(Sha256::digest(token.as_bytes())))
}

/// Sign-ins from before [stored] become hashes. The devices keep the token
/// they have, so they stay signed in.
pub async fn scramble_sign_ins(db: &SqlitePool) -> Result<(), sqlx::Error> {
    let old: Vec<(String,)> = sqlx::query_as("SELECT token FROM sessions WHERE token NOT LIKE 'h:%'").fetch_all(db).await?;
    if old.is_empty() {
        return Ok(());
    }
    let mut tx = db.begin().await?;
    for (t,) in &old {
        sqlx::query("UPDATE sessions SET token = ? WHERE token = ?").bind(stored(t)).bind(t).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    // Also out of the file's unused parts.
    for q in ["VACUUM", "PRAGMA wal_checkpoint(TRUNCATE)"] {
        if let Err(e) = sqlx::query(q).execute(db).await {
            tracing::warn!("tidying the database: {e}");
        }
    }
    tracing::info!("{} sign-ins are now kept scrambled", old.len());
    Ok(())
}

fn unused_since() -> String {
    (time::OffsetDateTime::now_utc() - time::Duration::days(UNUSED_DAYS))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// Forgets sign-ins that have run out. Returns how many.
pub async fn drop_unused(db: &SqlitePool) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query("DELETE FROM sessions WHERE COALESCE(last_seen, created_at) < ?")
        .bind(unused_since())
        .execute(db)
        .await?
        .rows_affected())
}

/// Who a token belongs to, and what their sign-in may do right now.
#[derive(Clone, sqlx::FromRow)]
pub struct SignedIn {
    #[sqlx(flatten)]
    pub user: User,
    /// Someone else took over this device: their PIN is needed first.
    pub locked: bool,
    /// Kids profile: nothing rated above this age (or not rated).
    pub max_age: Option<i64>,
    /// The sign-in as the database keeps it ([stored]).
    pub kept: String,
    /// An Admin looking as this person (look.rs), not the person.
    #[sqlx(skip)]
    pub looking: bool,
}

/// A sign-in the access check already looked up for this very request, with
/// the token it belongs to.
#[derive(Clone)]
pub struct Known(pub String, pub SignedIn);

pub async fn user_for_token(db: &SqlitePool, token: &str) -> Result<Option<SignedIn>, sqlx::Error> {
    user_for_stored(db, stored(token)).await
}

async fn user_for_stored(db: &SqlitePool, kept: String) -> Result<Option<SignedIn>, sqlx::Error> {
    if let Some(id) = crate::look::whose(db, &kept).await? {
        let x = sqlx::query_as::<_, SignedIn>(&format!(
            "SELECT {USER_COLS}, max_age, 0 AS locked, ? AS kept FROM users WHERE id = ? AND NOT is_admin"
        ))
        .bind(kept)
        .bind(id)
        .fetch_optional(db)
        .await?;
        return Ok(x.map(|x| SignedIn { looking: true, ..x }));
    }
    sqlx::query_as::<_, SignedIn>(&format!(
        "SELECT {USER_COLS}, max_age, (x.locked AND pin_hash IS NOT NULL) AS locked, x.token AS kept FROM users \
         JOIN (SELECT token, user_id, locked FROM sessions WHERE token = ? AND COALESCE(last_seen, created_at) >= ?) x ON x.user_id = users.id"
    ))
    .bind(kept)
    .bind(unused_since())
    .fetch_optional(db)
    .await
}

// ---------- keys for links ----------

/// How long a key for links works. The apps and pages fetch a new one well
/// before that; long enough for a film paused overnight.
pub const LINK_HOURS: i64 = 24;

/// Films, channels, subtitles and pictures: what players open by address.
pub fn plays(path: &str) -> bool {
    let p: Vec<&str> = path.trim_matches('/').split('/').collect();
    match p.as_slice() {
        ["api", "movies" | "episodes", _, "stream" | "small" | "convert" | "preview" | "recap"] => true,
        ["api", "movies" | "episodes", _, "subtitles" | "picture-sub", _] => true,
        ["api", "thumbs", _, _, _] | ["api", "eye-sound"] => true,
        ["api", "livetv", "channels", _, "stream" | "archive"] => true,
        _ => false,
    }
}

/// What a web page opens by address besides that: live updates, pictures in
/// bug reports, and the apps to download.
fn page_opens(path: &str) -> bool {
    let p: Vec<&str> = path.trim_matches('/').split('/').collect();
    matches!(
        p.as_slice(),
        ["api", "admin", "events"] | ["api", "bugs", _, "pictures", _] | ["api", "app", "download", _]
    )
}

/// The server's own secret that keys for links are made with. It is kept
/// next to the database, not in it, so a backup makes no keys.
pub async fn link_secret(data_dir: &std::path::Path) -> anyhow::Result<Vec<u8>> {
    let file = data_dir.join("link.key");
    if let Ok(k) = tokio::fs::read(&file).await {
        if k.len() >= 32 {
            return Ok(k);
        }
    }
    let mut k = vec![0u8; 32];
    rand::thread_rng().fill_bytes(&mut k);
    tokio::fs::write(&file, &k).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).await;
    }
    Ok(k)
}

fn link_mac(secret: &[u8], body: &str) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(secret).expect("any length works");
    m.update(body.as_bytes());
    m
}

/// A key to put in an address instead of the sign-in itself: it opens films
/// and channels ([plays]; for a web page also [page_opens]), changes nothing,
/// and stops after [LINK_HOURS] or when the sign-in it came from ends.
pub fn link_key(secret: &[u8], public_id: &str, page: bool) -> String {
    let until = time::OffsetDateTime::now_utc().unix_timestamp() + LINK_HOURS * 3600;
    link_key_until(secret, public_id, page, until)
}

pub(crate) fn link_key_until(secret: &[u8], public_id: &str, page: bool, until: i64) -> String {
    let body = format!("{}.{public_id}.{until}", if page { "page" } else { "play" });
    let mac = hex::encode(link_mac(secret, &body).finalize().into_bytes());
    format!("{body}.{mac}")
}

/// The sign-in (its public id) a key for links stands for, if it is ours,
/// hasn't run out and is meant for this path. None: not such a key.
fn link_for(secret: &[u8], key: &str, method: &Method, path: &str) -> Option<Result<String, ()>> {
    let page = match key.split_once('.')?.0 {
        "page" => true,
        "play" => false,
        _ => return None,
    };
    let check = || {
        let (body, mac) = key.rsplit_once('.')?;
        link_mac(secret, body).verify_slice(&hex::decode(mac).ok()?).ok()?;
        let mut parts = body.split('.').skip(1);
        let id = parts.next()?;
        let until: i64 = parts.next()?.parse().ok()?;
        let fits = plays(path) || (page && page_opens(path));
        let look = method == Method::GET || method == Method::HEAD;
        (fits && look && until > time::OffsetDateTime::now_utc().unix_timestamp()).then(|| id.to_string())
    };
    Some(check().ok_or(()))
}

/// Who a request's token belongs to: a sign-in, or a key for links made
/// from one.
pub async fn who(s: &AppState, token: &str, method: &Method, path: &str) -> Result<Option<SignedIn>, sqlx::Error> {
    match link_for(&s.link_secret, token, method, path) {
        None => user_for_token(&s.db, token).await,
        Some(Err(())) => Ok(None),
        Some(Ok(id)) => {
            let kept: Option<String> = match crate::look::by_public_id(&id) {
                Some(k) => Some(k),
                None => sqlx::query_scalar("SELECT token FROM sessions WHERE public_id = ?").bind(id).fetch_optional(&s.db).await?,
            };
            match kept {
                Some(k) => user_for_stored(&s.db, k).await,
                None => Ok(None),
            }
        }
    }
}

// ---------- the read-only key ----------

/// LUNARWAVE_READONLY_TOKEN, at least 24 characters: sees what the Admin
/// sees, but only looks (GET) and never plays.
pub fn is_read_only(token: &str) -> bool {
    crate::config::own("READONLY_TOKEN").is_some_and(|ro| {
        let ro = ro.trim();
        ro.len() >= 24 && same(ro.as_bytes(), token.as_bytes())
    })
}

/// What the read-only key may open: health, activity, errors, lists. Not
/// films and channels, not the address Radarr and Sonarr report to, and
/// nothing that hands out keys or takes orders meant for a player.
fn read_only_may(method: &Method, path: &str) -> bool {
    // Written with %-signs: not a way around this list.
    method == Method::GET
        && !path.contains('%')
        && !plays(path)
        && !path.starts_with("/api/admin/hooks")
        && !path.starts_with("/api/me/links")
        && !path.starts_with("/api/remote/players/")
}

/// The token a request carries: `Authorization: Bearer …`, or `?token=…` so
/// video players can open stream links directly.
pub fn token_of(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| !t.is_empty())
        .or_else(|| uri.query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token="))))
        .map(str::to_owned)
}

/// What a sign-in waiting for its PIN can still do: be unlocked, be signed
/// out, and let someone without a PIN take over ("Who's watching?").
fn works_locked(path: &str) -> bool {
    matches!(
        path,
        "/api/me/pin" | "/api/me/pin/check" | "/api/me/lock" | "/api/auth/logout" | "/api/auth/switch" | "/api/profiles" | "/api/avatars"
    )
}

/// The signed-in user, and their sign-in as the database keeps it
/// ([stored]).
pub struct CurrentUser(pub User, pub String);

impl<S> FromRequestParts<S> for CurrentUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        let token = token_of(&parts.headers, &parts.uri).ok_or(ApiError::Unauthorized)?;
        let path = parts.uri.path();
        if is_read_only(&token) {
            if !read_only_may(&parts.method, path) {
                return Err(ApiError::Forbidden);
            }
            let user = sqlx::query_as::<_, User>(&format!(
                "SELECT {USER_COLS} FROM users WHERE is_admin = 1 ORDER BY id LIMIT 1"
            ))
            .fetch_optional(&state.db)
            .await?
            .ok_or(ApiError::Unauthorized)?;
            return Ok(CurrentUser(user, stored(&token)));
        }
        let signed_in = match parts.extensions.get::<Known>() {
            Some(k) if k.0 == token => Some(k.1.clone()),
            _ => who(&state, &token, &parts.method, path).await?,
        };
        match signed_in {
            Some(x) if x.locked && !works_locked(path) => Err(ApiError::Locked),
            Some(x) if x.looking => {
                if crate::look::may(&parts.method, path) {
                    Ok(CurrentUser(x.user, x.kept))
                } else {
                    Err(ApiError::OnlyLooking)
                }
            }
            Some(x) => {
                crate::safety::seen(&state.db, &x.kept, crate::safety::address(parts));
                Ok(CurrentUser(x.user, x.kept))
            }
            None => Err(ApiError::Unauthorized),
        }
    }
}

pub struct AdminUser(pub User);

impl<S> FromRequestParts<S> for AdminUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let CurrentUser(user, _) = CurrentUser::from_request_parts(parts, state).await?;
        if user.is_admin {
            Ok(AdminUser(user))
        } else {
            Err(ApiError::Forbidden)
        }
    }
}

/// Compares without stopping at the first difference.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_read_only_key_opens() {
        let get = |p: &str| read_only_may(&Method::GET, p);
        for p in ["/api/health", "/api/admin/activity", "/api/admin/overview", "/api/admin/arr/radarr/queue", "/api/bugs", "/api/bugs/3/pictures/1", "/api/movies/1", "/api/alerts", "/api/livetv/settings"] {
            assert!(get(p), "{p}");
        }
        for p in ["/api/movies/1/stream", "/api/movies/1/small", "/api/episodes/1/convert", "/api/livetv/channels/1/stream", "/api/livetv/channels/1/archive",
            "/api/admin/hooks", "/api/me/links", "/api/remote/players/tv/commands", "/api/movies/%31/stream"] {
            assert!(!get(p), "{p}");
        }
        assert!(!read_only_may(&Method::POST, "/api/bugs"));
        assert!(!read_only_may(&Method::HEAD, "/api/movies/1"));
    }
}
