use argon2::Argon2;
use argon2::password_hash::{
    PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng,
};
use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use rand::RngCore;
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

pub async fn user_for_token(db: &SqlitePool, token: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(&format!(
        "SELECT {USER_COLS} FROM users WHERE id = (SELECT user_id FROM sessions WHERE token = ?)"
    ))
    .bind(token)
    .fetch_optional(db)
    .await
}

/// The signed-in user. The token comes from `Authorization: Bearer …`,
/// or from `?token=…` so video players can open stream links directly.
pub struct CurrentUser(pub User, pub String);

impl<S> FromRequestParts<S> for CurrentUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::to_owned);
        let query = parts.uri.query().and_then(|q| {
            q.split('&')
                .find_map(|kv| kv.strip_prefix("token="))
                .map(str::to_owned)
        });
        let token = header.or(query).ok_or(ApiError::Unauthorized)?;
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
                return Ok(CurrentUser(user, token));
            }
        }
        match user_for_token(&state.db, &token).await? {
            Some(user) => {
                crate::safety::seen(&state.db, &token, crate::safety::address(parts));
                Ok(CurrentUser(user, token))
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
