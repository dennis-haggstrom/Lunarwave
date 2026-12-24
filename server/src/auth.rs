use argon2::Argon2;
use argon2::password_hash::{
    PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
};
use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Uri};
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
    /// What they may use (the Keeper always has everything).
    pub can_films: bool,
    pub can_shows: bool,
    pub can_livetv: bool,
    /// Subtitles in this language start on by default ("sv", "en", …).
    pub sub_lang: Option<String>,
}

/// The columns a `User` is read from, for `SELECT … FROM users`.
pub const USER_COLS: &str = "id, name, is_admin, \
    (is_admin OR can_films) AS can_films, (is_admin OR can_shows) AS can_shows, (is_admin OR can_livetv) AS can_livetv, sub_lang";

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
#[derive(sqlx::FromRow)]
pub struct SignedIn {
    #[sqlx(flatten)]
    pub user: User,
    /// Someone else took over this device: their PIN is needed first.
    pub locked: bool,
    /// Kids profile: nothing rated above this age (or not rated).
    pub max_age: Option<i64>,
}

pub async fn user_for_token(db: &SqlitePool, token: &str) -> Result<Option<SignedIn>, sqlx::Error> {
    sqlx::query_as::<_, SignedIn>(&format!(
        "SELECT {USER_COLS}, max_age, (x.locked AND pin_hash IS NOT NULL) AS locked FROM users \
         JOIN (SELECT user_id, locked FROM sessions WHERE token = ? AND COALESCE(last_seen, created_at) >= ?) x ON x.user_id = users.id"
    ))
    .bind(stored(token))
    .bind(unused_since())
    .fetch_optional(db)
    .await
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
        // A read-only key (PALANTIRI_READONLY_TOKEN, at least 24 characters):
        // sees what the Keeper sees, but can only look (GET), never change.
        if let Ok(ro) = std::env::var("PALANTIRI_READONLY_TOKEN") {
            let ro = ro.trim();
            if ro.len() >= 24 && same(ro.as_bytes(), token.as_bytes()) {
                if parts.method != axum::http::Method::GET {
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
        }
        match user_for_token(&state.db, &token).await? {
            Some(x) if x.locked && !works_locked(parts.uri.path()) => Err(ApiError::Locked),
            Some(x) => {
                let kept = stored(&token);
                crate::safety::seen(&state.db, &kept, crate::safety::address(parts));
                Ok(CurrentUser(x.user, kept))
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
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
