//! "See it as …": a Keeper looks at the server the way someone in the family
//! sees it, before handing over the tablet. It only looks: nothing they do
//! is saved, and it ends by itself. Kept in memory, so it never shows up as
//! a signed-in device and is gone after a restart.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::routing::{delete, post};
use axum::{Json, Router};
use serde::Serialize;
use sqlx::SqlitePool;

use crate::AppState;
use crate::auth::{self, AdminUser, CurrentUser, User};
use crate::error::ApiError;

/// How long a look lasts.
const LASTS: Duration = Duration::from_secs(60 * 60);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/people/{id}/preview", post(start))
        .route("/api/me/preview", delete(stop))
}

#[derive(Clone)]
struct Look {
    user_id: i64,
    /// The Keeper's own sign-in ([auth::stored]): the look ends with it.
    keeper: String,
    /// For keys in addresses, like a sign-in's public_id.
    public_id: String,
    until: Instant,
}

/// By the token as [auth::stored] keeps it.
static LOOKS: LazyLock<Mutex<HashMap<String, Look>>> = LazyLock::new(Default::default);

fn all() -> std::sync::MutexGuard<'static, HashMap<String, Look>> {
    let mut m = LOOKS.lock().unwrap();
    m.retain(|_, l| l.until > Instant::now());
    m
}

/// Whose eyes this is, if it is a look and its Keeper may still have it.
pub(crate) async fn whose(db: &SqlitePool, kept: &str) -> Result<Option<i64>, sqlx::Error> {
    let Some(l) = all().get(kept).cloned() else { return Ok(None) };
    let still: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sessions x JOIN users u ON u.id = x.user_id \
         WHERE x.token = ? AND u.is_admin AND NOT (x.locked AND u.pin_hash IS NOT NULL))",
    )
    .bind(&l.keeper)
    .fetch_one(db)
    .await?;
    if !still {
        all().remove(kept);
        return Ok(None);
    }
    Ok(Some(l.user_id))
}

pub(crate) fn public_id(kept: &str) -> Option<String> {
    all().get(kept).map(|l| l.public_id.clone())
}

pub(crate) fn by_public_id(id: &str) -> Option<String> {
    all().iter().find(|(_, l)| l.public_id == id).map(|(k, _)| k.clone())
}

/// Looking and playing, but nothing that changes something or takes orders
/// meant for a player.
pub(crate) fn may(method: &Method, path: &str) -> bool {
    ((method == Method::GET || method == Method::HEAD) && !path.starts_with("/api/remote/players/"))
        || (method == Method::DELETE && path == "/api/me/preview")
}

#[derive(Serialize)]
struct Started {
    token: String,
    seconds: u64,
    user: User,
    /// They have an age limit.
    kid: bool,
}

async fn start(
    State(s): State<AppState>,
    AdminUser(me): AdminUser,
    CurrentUser(_, keeper): CurrentUser,
    Path(id): Path<i64>,
) -> Result<Json<Started>, ApiError> {
    let user = auth::user_by_id(&s.db, id).await?.ok_or(ApiError::NotFound)?;
    if user.is_admin {
        return Err(ApiError::BadRequest("a Keeper sees everything, so there is nothing to preview".into()));
    }
    let kid: bool = sqlx::query_scalar("SELECT max_age IS NOT NULL FROM users WHERE id = ?").bind(id).fetch_one(&s.db).await?;
    let token = auth::new_token();
    all().insert(
        auth::stored(&token),
        Look { user_id: id, keeper, public_id: auth::new_token()[..24].to_string(), until: Instant::now() + LASTS },
    );
    crate::activity::log(&s.db, "signin", format!("{} looked at Palantíri as {}.", me.name, user.name)).await;
    Ok(Json(Started { token, seconds: LASTS.as_secs(), user, kid }))
}

async fn stop(CurrentUser(_, kept): CurrentUser) -> StatusCode {
    all().remove(&kept);
    StatusCode::NO_CONTENT
}
