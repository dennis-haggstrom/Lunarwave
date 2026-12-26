//! Family accounts: the Admin adds and looks after people, everyone can
//! change their own password, and a TV can be signed in with a short code
//! typed on a phone or computer that is already signed in.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{patch, post, put};
use axum::{Json, Router};
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api::{check_password, new_session};
use crate::auth::{self, AdminUser, CurrentUser, User};
use crate::error::ApiError;

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/people", axum::routing::get(list_people))
        .route("/api/users/{id}", patch(change_user).delete(remove_user))
        .route("/api/users/{id}/age", put(set_age))
        .route("/api/me/password", put(change_my_password))
        .route("/api/me/subtitles", put(change_my_subtitles))
        .route("/api/auth/code", post(start_code))
        .route("/api/auth/code/poll", post(poll_code))
        .route("/api/auth/code/approve", post(approve_code))
}

// ---------- people (Admin) ----------

#[derive(Serialize, sqlx::FromRow)]
struct Person {
    id: i64,
    name: String,
    is_admin: bool,
    can_films: bool,
    can_shows: bool,
    can_livetv: bool,
    sub_lang: Option<String>,
    /// Kids profile: only films and shows rated up to this age.
    max_age: Option<i64>,
    created_at: String,
    /// Devices signed in now.
    devices: i64,
    two_step: bool,
    /// What they last watched (film or episode), if anything.
    last_watched: Option<String>,
    last_watched_at: Option<String>,
}

async fn list_people(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<Person>> {
    Ok(Json(
        sqlx::query_as::<_, Person>(
            "WITH watched AS (
                SELECT p.user_id AS uid, m.title AS title, p.updated_at AS at
                  FROM progress p JOIN movies m ON m.id = p.movie_id
                UNION ALL
                SELECT e.user_id, s.title || ' · S' || ep.season || 'E' || ep.episode, e.updated_at
                  FROM episode_progress e
                  JOIN episodes ep ON ep.id = e.episode_id
                  JOIN shows s ON s.id = ep.show_id
             )
             SELECT u.id, u.name, u.is_admin, u.can_films, u.can_shows, u.can_livetv, u.sub_lang, u.max_age, u.created_at,
                (SELECT COUNT(*) FROM sessions x WHERE x.user_id = u.id) AS devices,
                u.totp_key IS NOT NULL AS two_step,
                (SELECT title FROM watched WHERE uid = u.id ORDER BY at DESC LIMIT 1) AS last_watched,
                (SELECT MAX(at) FROM watched WHERE uid = u.id) AS last_watched_at
             FROM users u
             ORDER BY u.is_admin DESC, u.name",
        )
        .fetch_all(&s.db)
        .await?,
    ))
}

#[derive(Deserialize)]
struct UserChange {
    name: Option<String>,
    password: Option<String>,
    is_admin: Option<bool>,
    can_films: Option<bool>,
    can_shows: Option<bool>,
    can_livetv: Option<bool>,
    /// A language code, or "" for subtitles off.
    sub_lang: Option<String>,
}

/// "" (or "off") means no subtitles by default; anything else must look
/// like a language code.
pub(crate) fn clean_sub_lang(v: &str) -> Result<Option<String>, ApiError> {
    let v = v.trim().to_ascii_lowercase();
    if v.is_empty() || v == "off" {
        return Ok(None);
    }
    if v.len() > 8 || !v.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
        return Err(ApiError::BadRequest("that isn't a language".into()));
    }
    Ok(Some(v))
}

async fn set_sub_lang(s: &AppState, id: i64, v: &str) -> Result<(), ApiError> {
    sqlx::query("UPDATE users SET sub_lang = ? WHERE id = ?")
        .bind(clean_sub_lang(v)?)
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(())
}

async fn admin_count(s: &AppState) -> Result<i64, ApiError> {
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users WHERE is_admin = 1")
        .fetch_one(&s.db)
        .await?;
    Ok(n)
}

async fn find_user(s: &AppState, id: i64) -> Result<User, ApiError> {
    auth::user_by_id(&s.db, id).await?.ok_or(ApiError::NotFound)
}

async fn change_user(
    State(s): State<AppState>,
    _: AdminUser,
    CurrentUser(_, token): CurrentUser,
    Path(id): Path<i64>,
    Json(c): Json<UserChange>,
) -> ApiResult<User> {
    let mut user = find_user(&s, id).await?;
    if let Some(name) = c.name.as_deref().map(str::trim).filter(|n| *n != user.name) {
        if name.is_empty() {
            return Err(ApiError::BadRequest("a name is needed".into()));
        }
        let r = sqlx::query("UPDATE users SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(&s.db)
            .await;
        match r {
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                return Err(ApiError::BadRequest("that name is taken".into()));
            }
            r => {
                r?;
            }
        }
        user.name = name.to_string();
    }
    if let Some(admin) = c.is_admin.filter(|a| *a != user.is_admin) {
        if !admin && admin_count(&s).await? <= 1 {
            return Err(ApiError::BadRequest("someone has to stay Admin".into()));
        }
        sqlx::query("UPDATE users SET is_admin = ? WHERE id = ?")
            .bind(admin)
            .bind(id)
            .execute(&s.db)
            .await?;
        user.is_admin = admin;
    }
    for (col, v) in [
        ("can_films", c.can_films),
        ("can_shows", c.can_shows),
        ("can_livetv", c.can_livetv),
    ] {
        if let Some(v) = v {
            sqlx::query(&format!("UPDATE users SET {col} = ? WHERE id = ?"))
                .bind(v)
                .bind(id)
                .execute(&s.db)
                .await?;
        }
    }
    if let Some(lang) = c.sub_lang.as_deref() {
        set_sub_lang(&s, id, lang).await?;
    }
    if let Some(pw) = c.password.as_deref() {
        check_password(pw)?;
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(auth::hash_password(pw)?)
            .bind(id)
            .execute(&s.db)
            .await?;
        // A new password signs the person out everywhere (but not this
        // device, when the Admin is changing their own).
        sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token != ?")
            .bind(id)
            .bind(token)
            .execute(&s.db)
            .await?;
    }
    let _ = &mut user;
    Ok(Json(find_user(&s, id).await?))
}

#[derive(Deserialize)]
struct AgeLimit {
    /// None = no limit.
    max_age: Option<i64>,
}

/// Kids profile: films and shows rated above this age (or not rated at
/// all) are hidden from this person.
async fn set_age(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(a): Json<AgeLimit>,
) -> Result<StatusCode, ApiError> {
    if a.max_age.is_some_and(|v| !(0..=18).contains(&v)) {
        return Err(ApiError::BadRequest("the age limit must be 0 to 18".into()));
    }
    find_user(&s, id).await?;
    sqlx::query("UPDATE users SET max_age = ? WHERE id = ?")
        .bind(a.max_age)
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_user(
    State(s): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if id == me.id {
        return Err(ApiError::BadRequest("you can't remove yourself".into()));
    }
    let user = find_user(&s, id).await?;
    if user.is_admin && admin_count(&s).await? <= 1 {
        return Err(ApiError::BadRequest("someone has to stay Admin".into()));
    }
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MySubtitles {
    sub_lang: Option<String>,
    /// "size,colour,behind", e.g. "large,yellow,shade".
    look: Option<String>,
}

/// The ordinary look is kept as nothing.
fn clean_look(v: &str) -> Result<Option<String>, ApiError> {
    let known = |i: usize, all: &[&str]| v.split(',').nth(i).is_some_and(|x| all.contains(&x));
    let fine = v.split(',').count() == 3
        && known(0, &["small", "normal", "large", "huge"])
        && known(1, &["white", "yellow", "grey"])
        && known(2, &["none", "shade", "box"]);
    if !fine {
        return Err(ApiError::BadRequest("subtitles can't look like that".into()));
    }
    Ok((v != "normal,white,none").then(|| v.to_string()))
}

/// Everyone can choose their own subtitle language, and how subtitles look.
async fn change_my_subtitles(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Json(c): Json<MySubtitles>,
) -> ApiResult<User> {
    if let Some(look) = c.look.as_deref() {
        sqlx::query("UPDATE users SET sub_look = ? WHERE id = ?")
            .bind(clean_look(look)?)
            .bind(me.id)
            .execute(&s.db)
            .await?;
    }
    if let Some(lang) = c.sub_lang.as_deref() {
        set_sub_lang(&s, me.id, lang).await?;
    }
    Ok(Json(find_user(&s, me.id).await?))
}

#[derive(Deserialize)]
struct PasswordChange {
    current: String,
    new: String,
}

async fn change_my_password(
    State(s): State<AppState>,
    CurrentUser(me, token): CurrentUser,
    Json(c): Json<PasswordChange>,
) -> Result<StatusCode, ApiError> {
    // With the same limit on guesses as everywhere else.
    crate::safety::own_password(&s, &me, &c.current).await.map_err(|e| match e {
        ApiError::BadRequest(_) => ApiError::BadRequest("your current password is wrong".into()),
        e => e,
    })?;
    check_password(&c.new)?;
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(auth::hash_password(&c.new)?)
        .bind(me.id)
        .execute(&s.db)
        .await?;
    // Sign out every other device.
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token != ?")
        .bind(me.id)
        .bind(token)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- sign in a TV with a code ----------

const CODE_LIFE: Duration = Duration::from_secs(10 * 60);
/// No 0/O, 1/I/L: easy to read off a TV across the room.
const CODE_CHARS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

struct Pending {
    code: String,
    device: Option<String>,
    made: Instant,
    approved_by: Option<User>,
    /// Who asked for it, so one address can't use up all the codes.
    from: Option<std::net::IpAddr>,
}

static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn tidy(map: &mut HashMap<String, Pending>) {
    map.retain(|_, p| p.made.elapsed() < CODE_LIFE);
}

fn normalise(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

#[derive(Deserialize)]
struct CodeStart {
    device: Option<String>,
}

#[derive(Serialize)]
struct CodeStarted {
    /// Shown on the TV, e.g. "K7QM-3X".
    code: String,
    /// Kept by the TV to ask whether the code has been approved.
    secret: String,
    expires_in: u64,
}

async fn start_code(crate::safety::From(from): crate::safety::From, Json(c): Json<CodeStart>) -> ApiResult<CodeStarted> {
    let mut map = PENDING.lock().unwrap();
    tidy(&mut map);
    if map.len() > 200 || map.values().filter(|p| p.from == from).count() >= 20 {
        return Err(ApiError::BadRequest(
            "too many codes waiting, try again soon".into(),
        ));
    }
    let code = loop {
        let mut rng = rand::thread_rng();
        let c: String = (0..6)
            .map(|_| CODE_CHARS[rng.gen_range(0..CODE_CHARS.len())] as char)
            .collect();
        if !map.values().any(|p| p.code == c) {
            break c;
        }
    };
    let secret = auth::new_token();
    map.insert(
        secret.clone(),
        Pending {
            code: code.clone(),
            device: c.device.map(|d| crate::safety::clean_device(&d)),
            made: Instant::now(),
            approved_by: None,
            from,
        },
    );
    Ok(Json(CodeStarted {
        code: format!("{}-{}", &code[..3], &code[3..]),
        secret,
        expires_in: CODE_LIFE.as_secs(),
    }))
}

#[derive(Deserialize)]
struct CodePoll {
    secret: String,
}

async fn poll_code(
    State(s): State<AppState>,
    crate::safety::From(from): crate::safety::From,
    Json(c): Json<CodePoll>,
) -> Result<Response, ApiError> {
    let ready = {
        let mut map = PENDING.lock().unwrap();
        tidy(&mut map);
        match map.get(&c.secret) {
            None => return Err(ApiError::NotFound),
            Some(p) if p.approved_by.is_none() => None,
            Some(_) => map.remove(&c.secret),
        }
    };
    match ready {
        None => Ok(StatusCode::ACCEPTED.into_response()),
        Some(p) => {
            let user = p.approved_by.expect("approved");
            crate::safety::tell_sign_in(&s, &user, p.device.as_deref(), from).await?;
            Ok(new_session(&s, user, p.device).await?.into_response())
        }
    }
}

#[derive(Deserialize)]
struct CodeApprove {
    code: String,
}

#[derive(Serialize)]
struct Approved {
    device: Option<String>,
}

async fn approve_code(
    CurrentUser(me, _): CurrentUser,
    Json(c): Json<CodeApprove>,
) -> ApiResult<Approved> {
    let want = normalise(&c.code);
    let mut map = PENDING.lock().unwrap();
    tidy(&mut map);
    match map
        .values_mut()
        .find(|p| p.code == want && p.approved_by.is_none())
    {
        Some(p) => {
            p.approved_by = Some(me);
            Ok(Json(Approved {
                device: p.device.clone(),
            }))
        }
        None => Err(ApiError::BadRequest(
            "that code isn't waiting, check the TV and try again".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_normalise() {
        assert_eq!(super::normalise("k7q-m3x"), "K7QM3X");
        assert_eq!(super::normalise(" K7Q M3X "), "K7QM3X");
    }
}
