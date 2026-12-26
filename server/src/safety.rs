//! Safer sign-in: two-step sign-in for Admins (a code from an
//! authenticator app, with one-time recovery codes for a lost phone), a
//! brake on guessing, and the list of signed-in devices.
//!
//! Ways back in without the phone, so nobody is locked out: a recovery
//! code, "Sign in with a code" approved on a device that is still signed
//! in, another Admin turning it off under People, or
//! `palantiri-server two-step-off <name>` in the container's console.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts, Path, Query, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use hmac::{Hmac, Mac};
use rand::{Rng, RngCore};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use crate::auth::{self, AdminUser, CurrentUser, User};
use crate::error::ApiError;
use crate::{AppState, Config, activity, now};

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/me/two-step", get(status))
        .route("/api/me/two-step/start", post(start))
        .route("/api/me/two-step/confirm", post(confirm))
        .route("/api/me/two-step/codes", post(new_codes))
        .route("/api/me/two-step/off", post(turn_off))
        .route("/api/users/{id}/two-step", delete(turn_off_for))
        .route("/api/devices", get(devices))
        .route("/api/devices/this", put(name_this))
        .route("/api/devices/sign-out-others", post(sign_out_others))
        .route("/api/devices/{id}", put(name_device).delete(sign_out_device))
}

// ---------- who is asking ----------

/// The address a request came from. Behind the reverse proxy that is the
/// last X-Forwarded-For entry (the one the proxy itself added; earlier
/// ones can be made up), and only a proxy at home is believed.
pub fn address(parts: &Parts) -> Option<IpAddr> {
    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_canonical())?;
    if !at_home(peer) {
        return Some(peer);
    }
    let sent = parts
        .headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .and_then(|v| v.trim().parse::<IpAddr>().ok());
    Some(sent.map(|a| a.to_canonical()).unwrap_or(peer))
}

fn at_home(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// [address] as a handler argument.
pub struct From(pub Option<IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for From {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(From(address(parts)))
    }
}

// ---------- a brake on guessing ----------

/// Tries per key in a sliding window. A try is counted before it is
/// checked and given back when it was right, so firing many at once
/// doesn't get around it.
struct Brake {
    max: usize,
    window: Duration,
    tries: Mutex<HashMap<String, Vec<Instant>>>,
}

impl Brake {
    fn new(max: usize, minutes: u64) -> Self {
        Self { max, window: Duration::from_secs(minutes * 60), tries: Mutex::default() }
    }

    /// Counts a try. Err: too many already, how long to wait.
    fn take(&self, key: &str) -> Result<(), Duration> {
        let mut map = self.tries.lock().unwrap();
        if map.len() > 2000 {
            map.retain(|_, v| v.last().is_some_and(|t| t.elapsed() < self.window));
        }
        let v = map.entry(key.to_string()).or_default();
        v.retain(|t| t.elapsed() < self.window);
        if v.len() >= self.max {
            return Err(self.window.saturating_sub(v[0].elapsed()));
        }
        v.push(Instant::now());
        Ok(())
    }

    fn give_back(&self, key: &str) {
        if let Some(v) = self.tries.lock().unwrap().get_mut(key) {
            v.pop();
        }
    }

    fn full(&self, key: &str) -> bool {
        self.tries.lock().unwrap().get(key).is_some_and(|v| v.len() >= self.max)
    }
}

/// Wrong passwords, per address: never per person, or anyone could keep
/// the Admin out by typing wrong passwords for them.
static PASSWORDS: LazyLock<Brake> = LazyLock::new(|| Brake::new(20, 10));
/// Wrong authenticator codes, per person (their password was right).
/// Recovery codes are long enough not to need it, so they always work.
static CODES: LazyLock<Brake> = LazyLock::new(|| Brake::new(6, 15));

/// Wrong PINs, per person. (Signing in with the password always works.)
static PINS: LazyLock<Brake> = LazyLock::new(|| Brake::new(6, 15));

/// New requests, per person and day (not for Admins).
static REQUESTS: LazyLock<Brake> = LazyLock::new(|| Brake::new(25, 24 * 60));

pub(crate) fn may_request(user_id: i64) -> Result<(), ApiError> {
    REQUESTS.take(&user_id.to_string()).map_err(|_| {
        ApiError::BadRequest(format!("that was {} requests in a day, which is the most. Try again tomorrow", REQUESTS.max))
    })
}

/// Checks someone's PIN, with a brake: four digits are quickly guessed.
pub(crate) async fn right_pin(s: &AppState, u: &User, pin: &str, hash: &str) -> Result<bool, ApiError> {
    let key = u.id.to_string();
    PINS.take(&key).map_err(|d| ApiError::TooMany(minutes(d)))?;
    if auth::check_password(pin, hash).await {
        PINS.give_back(&key);
        return Ok(true);
    }
    if PINS.full(&key) {
        activity::alert(&s.db, "signin", format!("Six wrong PINs for {}. The PIN can be tried again in 15 minutes.", u.name)).await;
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    Ok(false)
}

fn place(from: Option<IpAddr>) -> String {
    from.map(|a| a.to_string()).unwrap_or_else(|| "unknown".into())
}

fn minutes(d: Duration) -> String {
    let m = d.as_secs().div_ceil(60).max(1);
    if m == 1 { "a minute".into() } else { format!("{m} minutes") }
}

/// A hash to compare with when the name doesn't exist.
pub(crate) fn nobodys_password() -> &'static str {
    static HASH: LazyLock<String> = LazyLock::new(|| auth::hash_password(&auth::new_token()).unwrap_or_default());
    &HASH
}

pub(crate) fn may_try_password(from: Option<IpAddr>) -> Result<(), ApiError> {
    PASSWORDS.take(&place(from)).map_err(|d| ApiError::TooMany(minutes(d)))
}

pub(crate) fn right_password(from: Option<IpAddr>) {
    PASSWORDS.give_back(&place(from));
}

pub(crate) async fn wrong_password(s: &AppState, from: Option<IpAddr>) {
    if PASSWORDS.full(&place(from)) {
        activity::alert(&s.db, "signin", format!("Too many wrong passwords from {}. That address has to wait ten minutes.", place(from))).await;
    }
}

// ---------- codes (TOTP, RFC 6238) ----------

const STEP: i64 = 30;
const B32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
/// No 0/O, 1/I/L: written down on paper and typed back.
const CODE_CHARS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const RECOVERY_CODES: usize = 10;

fn new_key() -> String {
    // 160 bits make exactly 32 letters.
    let mut k = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut k);
    k.chunks(5)
        .flat_map(|c| {
            let n = c.iter().fold(0u64, |a, b| a << 8 | *b as u64);
            (0..8).rev().map(move |i| B32[(n >> (i * 5) & 31) as usize] as char)
        })
        .collect()
}

fn key_bytes(key: &str) -> Vec<u8> {
    let (mut acc, mut bits, mut out) = (0u32, 0, Vec::new());
    for c in key.bytes() {
        let Some(v) = B32.iter().position(|x| *x == c) else { continue };
        acc = acc << 5 | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn totp(key: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("any key length");
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let o = (h[19] & 15) as usize;
    let n = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]);
    format!("{:06}", n % 1_000_000)
}

fn step_now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp() / STEP
}

/// The time step (within `slack` steps of now) that `code` belongs to.
fn matching_step(key: &str, code: &str, slack: i64) -> Option<i64> {
    let k = key_bytes(key);
    let t = step_now();
    // Nearest first.
    (0..=slack).flat_map(|d| [t - d, t + d]).find(|s| totp(&k, *s) == code)
}

fn tidy(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

fn hash_code(code: &str) -> String {
    hex::encode(Sha256::digest(tidy(code).as_bytes()))
}

/// Is this the person's code right now? Uses it up. `key` is theirs.
async fn use_code(s: &AppState, user: &User, key: &str, code: &str) -> Result<(), ApiError> {
    let code = tidy(code);
    if code.len() == 6 && code.bytes().all(|c| c.is_ascii_digit()) {
        let id = user.id.to_string();
        if let Err(wait) = CODES.take(&id) {
            return Err(ApiError::NeedCode(format!(
                "too many wrong codes, wait {} or use a recovery code",
                minutes(wait)
            )));
        }
        if let Some(step) = matching_step(key, &code, 1) {
            // Only once, also when two requests race with the same code.
            let fresh = sqlx::query("UPDATE users SET totp_last = ? WHERE id = ? AND totp_last < ?")
                .bind(step)
                .bind(user.id)
                .bind(step)
                .execute(&s.db)
                .await?
                .rows_affected();
            CODES.give_back(&id);
            if fresh == 1 {
                return Ok(());
            }
            return Err(ApiError::NeedCode("that code was already used, wait for the next one".into()));
        }
        if CODES.full(&id) {
            activity::alert(&s.db, "signin", format!("Six wrong sign-in codes for {}, whose password was right. If that wasn't you, change your password.", user.name)).await;
        }
    } else {
        let used = sqlx::query("UPDATE recovery_codes SET used_at = ? WHERE user_id = ? AND hash = ? AND used_at IS NULL")
            .bind(now())
            .bind(user.id)
            .bind(hash_code(&code))
            .execute(&s.db)
            .await?
            .rows_affected();
        if used == 1 {
            let left = codes_left(&s.db, user.id).await?;
            activity::alert(&s.db, "signin", format!("{} used a recovery code. {left} left.", user.name)).await;
            return Ok(());
        }
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    Err(ApiError::NeedCode("that code isn't right".into()))
}

/// After the right password: passes at once without two-step sign-in,
/// otherwise wants a code. (Apps from before this show the text as it is.)
pub(crate) async fn second_step(s: &AppState, user: &User, code: Option<&str>) -> Result<(), ApiError> {
    let Some(key) = key_of(&s.db, user.id).await? else { return Ok(()) };
    match code.map(str::trim).filter(|c| !c.is_empty()) {
        None => Err(ApiError::NeedCode(
            "this account needs a code from your authenticator app. Update the app, or use \"Sign in with a code\"".into(),
        )),
        Some(c) => use_code(s, user, &key, c).await,
    }
}

async fn key_of(db: &SqlitePool, id: i64) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT totp_key FROM users WHERE id = ?").bind(id).fetch_one(db).await
}

async fn codes_left(db: &SqlitePool, id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM recovery_codes WHERE user_id = ? AND used_at IS NULL").bind(id).fetch_one(db).await
}

// ---------- turning it on and off ----------

#[derive(Serialize)]
struct Status {
    on: bool,
    /// Admins can turn it on.
    can_turn_on: bool,
    codes_left: i64,
}

async fn status(State(s): State<AppState>, CurrentUser(u, _): CurrentUser) -> ApiResult<Status> {
    Ok(Json(Status {
        on: key_of(&s.db, u.id).await?.is_some(),
        can_turn_on: u.is_admin,
        codes_left: codes_left(&s.db, u.id).await?,
    }))
}

/// Your own password again, before anything here changes: a borrowed or
/// stolen signed-in device isn't enough.
pub(crate) async fn own_password(s: &AppState, u: &User, password: &str) -> Result<(), ApiError> {
    let key = format!("password {}", u.id);
    CODES.take(&key).map_err(|d| ApiError::TooMany(minutes(d)))?;
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(u.id).fetch_one(&s.db).await?;
    if auth::check_password(password, &hash).await {
        CODES.give_back(&key);
        return Ok(());
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    Err(ApiError::BadRequest("your password is wrong".into()))
}

#[derive(Deserialize)]
struct Start {
    password: String,
}

#[derive(Serialize)]
struct Started {
    /// For typing in by hand, in groups of four.
    key: String,
    uri: String,
    /// The QR code, row by row: '1' is dark.
    qr: Vec<String>,
}

async fn start(State(s): State<AppState>, AdminUser(u): AdminUser, Json(b): Json<Start>) -> ApiResult<Started> {
    if key_of(&s.db, u.id).await?.is_some() {
        return Err(ApiError::BadRequest("two-step sign-in is already on. To move to a new phone, turn it off first".into()));
    }
    own_password(&s, &u, &b.password).await?;
    let key = new_key();
    sqlx::query("UPDATE users SET totp_pending = ? WHERE id = ?").bind(&key).bind(u.id).execute(&s.db).await?;
    let name: String = u
        .name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    let uri = format!("otpauth://totp/Lunarwave:{name}?secret={key}&issuer=Lunarwave");
    let qr = qrcodegen::QrCode::encode_text(&uri, qrcodegen::QrCodeEcc::Medium).map_err(|e| anyhow::anyhow!("qr: {e}"))?;
    Ok(Json(Started {
        key: key.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect::<Vec<_>>().join(" "),
        uri,
        qr: (0..qr.size()).map(|y| (0..qr.size()).map(|x| if qr.get_module(x, y) { '1' } else { '0' }).collect()).collect(),
    }))
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

#[derive(Serialize)]
struct Recovery {
    /// Shown this once; only their hashes are kept.
    recovery_codes: Vec<String>,
}

async fn fresh_codes(tx: &mut sqlx::SqliteConnection, user_id: i64) -> Result<Json<Recovery>, ApiError> {
    let codes: Vec<String> = {
        let mut rng = rand::thread_rng();
        (0..RECOVERY_CODES)
            .map(|_| {
                let c: String = (0..10).map(|_| CODE_CHARS[rng.gen_range(0..CODE_CHARS.len())] as char).collect();
                format!("{}-{}", &c[..5], &c[5..])
            })
            .collect()
    };
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    for c in &codes {
        sqlx::query("INSERT INTO recovery_codes (user_id, hash) VALUES (?, ?)")
            .bind(user_id)
            .bind(hash_code(c))
            .execute(&mut *tx)
            .await?;
    }
    Ok(Json(Recovery { recovery_codes: codes }))
}

/// The first code from the authenticator app proves it is set up right;
/// only then is two-step sign-in on.
async fn confirm(State(s): State<AppState>, AdminUser(u): AdminUser, Json(b): Json<Code>) -> ApiResult<Recovery> {
    let pending: Option<String> = sqlx::query_scalar("SELECT totp_pending FROM users WHERE id = ?").bind(u.id).fetch_one(&s.db).await?;
    let Some(key) = pending else {
        return Err(ApiError::BadRequest("start again: scan a new code first".into()));
    };
    let code = tidy(&b.code);
    let Some(step) = matching_step(&key, &code, 1) else {
        // A clock that is off is the usual reason; say so before it is on.
        if let Some(far) = matching_step(&key, &code, 20) {
            let off = ((far - step_now()).abs() * STEP + 59) / 60;
            return Err(ApiError::BadRequest(format!(
                "the clocks of your phone and your server are about {off} minutes apart. Set both to automatic time and try again"
            )));
        }
        return Err(ApiError::BadRequest("that code isn't right. Type the newest one the app shows".into()));
    };
    let mut tx = s.db.begin().await?;
    let done = sqlx::query("UPDATE users SET totp_key = totp_pending, totp_pending = NULL, totp_last = ? WHERE id = ? AND totp_pending = ? AND totp_key IS NULL")
        .bind(step)
        .bind(u.id)
        .bind(&key)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() != 1 {
        return Err(ApiError::BadRequest("start again: scan a new code first".into()));
    }
    let codes = fresh_codes(&mut tx, u.id).await?;
    tx.commit().await?;
    activity::alert(&s.db, "signin", format!("{} turned on two-step sign-in.", u.name)).await;
    Ok(codes)
}

/// New recovery codes; the old ones stop working.
async fn new_codes(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Json(b): Json<Code>) -> ApiResult<Recovery> {
    let key = key_of(&s.db, u.id).await?.ok_or_else(|| ApiError::BadRequest("two-step sign-in is off".into()))?;
    use_code(&s, &u, &key, &b.code).await?;
    let mut tx = s.db.begin().await?;
    let codes = fresh_codes(&mut tx, u.id).await?;
    tx.commit().await?;
    activity::alert(&s.db, "signin", format!("{} made new recovery codes.", u.name)).await;
    Ok(codes)
}

#[derive(Deserialize)]
struct Off {
    password: String,
    code: String,
}

async fn turn_off(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Json(b): Json<Off>) -> Result<StatusCode, ApiError> {
    let Some(key) = key_of(&s.db, u.id).await? else { return Ok(StatusCode::NO_CONTENT) };
    own_password(&s, &u, &b.password).await?;
    use_code(&s, &u, &key, &b.code).await?;
    clear(&s.db, u.id).await?;
    activity::alert(&s.db, "signin", format!("{} turned off two-step sign-in.", u.name)).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Another Admin helps someone who lost their phone and codes.
async fn turn_off_for(State(s): State<AppState>, AdminUser(me): AdminUser, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    if id == me.id {
        return Err(ApiError::BadRequest("turn off your own under Settings, with a code".into()));
    }
    let u = auth::user_by_id(&s.db, id).await?.ok_or(ApiError::NotFound)?;
    if key_of(&s.db, id).await?.is_some() {
        clear(&s.db, id).await?;
        activity::alert(&s.db, "signin", format!("{} turned off two-step sign-in for {}.", me.name, u.name)).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn clear(db: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query("UPDATE users SET totp_key = NULL, totp_pending = NULL WHERE id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?").bind(id).execute(&mut *tx).await?;
    tx.commit().await
}

/// `palantiri-server two-step-off <name>`: works while the server runs.
/// Returns what to print.
pub async fn turn_off_from_console(config: &Config, name: Option<&str>) -> anyhow::Result<String> {
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(config.data_dir.join("palantiri.db"))
        .busy_timeout(Duration::from_secs(30))
        .foreign_keys(true);
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(opts).await?;
    let on: Vec<(i64, String)> = sqlx::query_as("SELECT id, name FROM users WHERE totp_key IS NOT NULL ORDER BY name").fetch_all(&db).await?;
    let names = on.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join(", ");
    let Some(name) = name else {
        return Ok(if on.is_empty() {
            "Nobody has two-step sign-in on.".into()
        } else {
            format!("Two-step sign-in is on for: {names}\nTurn it off with: palantiri-server two-step-off \"<name>\"")
        });
    };
    let found: Option<(i64, String)> = sqlx::query_as("SELECT id, name FROM users WHERE name = ? AND totp_key IS NOT NULL").bind(name.trim()).fetch_optional(&db).await?;
    let Some((id, name)) = found else {
        return Ok(format!("Two-step sign-in is not on for \"{name}\". It is on for: {}", if names.is_empty() { "nobody" } else { &names }));
    };
    clear(&db, id).await?;
    activity::alert(&db, "signin", format!("Two-step sign-in for {name} was turned off from the server's console.")).await;
    db.close().await;
    Ok(format!("Two-step sign-in is off for {name}. Sign in with the name and password, then turn it on again under Settings."))
}

// ---------- signed-in devices ----------

/// Device names come from the devices: short, on one line.
pub(crate) fn clean_device(d: &str) -> String {
    d.trim().chars().filter(|c| !c.is_control()).take(60).collect()
}

/// Where a sign-in came from, roughly: phones and home connections change
/// address all the time within the same network.
fn area(from: Option<IpAddr>) -> String {
    match from {
        None => "unknown".into(),
        Some(ip) if at_home(ip) => "home".into(),
        Some(IpAddr::V4(a)) => {
            let [x, y, z, _] = a.octets();
            format!("{x}.{y}.{z}")
        }
        Some(IpAddr::V6(a)) => {
            let g = a.segments();
            format!("{:x}:{:x}:{:x}", g[0], g[1], g[2])
        }
    }
}

/// Writes down that this person signed in with this device from here.
/// Returns whether that is new.
pub(crate) async fn remember_device(db: &SqlitePool, user_id: i64, device: Option<&str>, from: Option<IpAddr>) -> Result<bool, sqlx::Error> {
    let device = clean_device(device.unwrap_or_default());
    let new = sqlx::query("INSERT OR IGNORE INTO known_devices (user_id, device, place, first_at) VALUES (?, ?, ?, ?)")
        .bind(user_id)
        .bind(&device)
        .bind(area(from))
        .bind(now())
        .execute(db)
        .await?
        .rows_affected()
        > 0;
    Ok(new)
}

/// A line under Activity for every sign-in. From a device or place this
/// person hasn't signed in with before, the Admin's phone hears about it.
pub(crate) async fn tell_sign_in(s: &AppState, user: &User, device: Option<&str>, from: Option<IpAddr>) -> Result<(), sqlx::Error> {
    let name = clean_device(device.unwrap_or_default());
    let name = if name.is_empty() { "a device".to_string() } else { name };
    if !remember_device(&s.db, user.id, device, from).await? {
        activity::log(&s.db, "signin", format!("{} signed in on {name}.", user.name)).await;
        return Ok(());
    }
    let from = match from {
        Some(ip) if at_home(ip) => "at home".to_string(),
        Some(ip) => format!("from {ip}"),
        None => "from an unknown address".to_string(),
    };
    activity::alert(
        &s.db,
        "signin",
        format!(
            "New sign-in: {} on {name}, {from}. Not one of you? Sign it out under Settings, Signed-in devices, and change {}'s password.",
            user.name, user.name
        ),
    )
    .await;
    Ok(())
}

/// Remembers when and from where a device was last here, written down at
/// most every five minutes.
pub(crate) fn seen(db: &SqlitePool, token: &str, from: Option<IpAddr>) {
    static SEEN: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
    const EVERY: Duration = Duration::from_secs(5 * 60);
    {
        let mut map = SEEN.lock().unwrap();
        if map.get(token).is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        if map.len() > 500 {
            map.retain(|_, t| t.elapsed() < EVERY);
        }
        map.insert(token.to_string(), Instant::now());
    }
    let (db, token) = (db.clone(), token.to_string());
    tokio::spawn(async move {
        let r = sqlx::query("UPDATE sessions SET last_seen = ?, last_ip = COALESCE(?, last_ip) WHERE token = ?")
            .bind(now())
            .bind(from.map(|a| a.to_string()))
            .bind(token)
            .execute(&db)
            .await;
        if let Err(e) = r {
            tracing::warn!("device last seen: {e}");
        }
    });
}

#[derive(Serialize, sqlx::FromRow)]
struct DeviceRow {
    id: String,
    device: Option<String>,
    user_id: i64,
    person: String,
    created_at: String,
    /// None: not since the server started keeping track.
    last_seen: Option<String>,
    last_ip: Option<String>,
    /// The last address was on the home network.
    #[sqlx(skip)]
    home: bool,
    /// The one asking.
    current: bool,
}

#[derive(Deserialize)]
struct Whose {
    /// Admins: everyone's devices.
    #[serde(default)]
    everyone: bool,
}

async fn devices(State(s): State<AppState>, CurrentUser(u, token): CurrentUser, Query(q): Query<Whose>) -> ApiResult<Vec<DeviceRow>> {
    let mut rows = sqlx::query_as::<_, DeviceRow>(
        "SELECT x.public_id AS id, x.device, x.user_id, u.name AS person, x.created_at, x.last_seen, x.last_ip, x.token = ? AS current \
         FROM sessions x JOIN users u ON u.id = x.user_id WHERE x.user_id = ? OR ? \
         ORDER BY current DESC, COALESCE(x.last_seen, x.created_at) DESC",
    )
    .bind(token)
    .bind(u.id)
    .bind(q.everyone && u.is_admin)
    .fetch_all(&s.db)
    .await?;
    for r in &mut rows {
        r.home = r.last_ip.as_deref().and_then(|a| a.parse().ok()).is_some_and(at_home);
    }
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

/// The app tells its device's name (sign-ins from before had only
/// "android" or "windows").
async fn name_this(State(s): State<AppState>, CurrentUser(_, token): CurrentUser, Json(n): Json<Name>) -> Result<StatusCode, ApiError> {
    let name = clean_device(&n.name);
    if !name.is_empty() {
        // The same device under its new name: its next sign-in isn't news.
        sqlx::query(
            "INSERT OR IGNORE INTO known_devices (user_id, device, place, first_at) \
             SELECT k.user_id, ?, k.place, k.first_at FROM known_devices k JOIN sessions x ON x.user_id = k.user_id AND x.device = k.device WHERE x.token = ?",
        )
        .bind(&name)
        .bind(&token)
        .execute(&s.db)
        .await?;
        sqlx::query("UPDATE sessions SET device = ? WHERE token = ?").bind(name).bind(token).execute(&s.db).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// A name someone chose for one of their devices ("Kitchen TV"); an Admin
/// for anyone's.
async fn name_device(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<String>, Json(n): Json<Name>) -> Result<StatusCode, ApiError> {
    let name = clean_device(&n.name);
    if name.is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    let done = sqlx::query("UPDATE sessions SET device = ? WHERE public_id = ? AND (user_id = ? OR ?)")
        .bind(name)
        .bind(&id)
        .bind(u.id)
        .bind(u.is_admin)
        .execute(&s.db)
        .await?;
    if done.rows_affected() == 0 { Err(ApiError::NotFound) } else { Ok(StatusCode::NO_CONTENT) }
}

/// Your own devices; an Admin anyone's.
async fn sign_out_device(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let gone: Option<(Option<String>, i64)> =
        sqlx::query_as("DELETE FROM sessions WHERE public_id = ? AND (user_id = ? OR ?) RETURNING device, user_id")
            .bind(&id)
            .bind(u.id)
            .bind(u.is_admin)
            .fetch_optional(&s.db)
            .await?;
    let (device, owner) = gone.ok_or(ApiError::NotFound)?;
    let whose = match auth::user_by_id(&s.db, owner).await? {
        Some(o) if o.id != u.id => format!(" ({})", o.name),
        _ => String::new(),
    };
    activity::log(&s.db, "signin", format!("{} signed out {}{whose}.", u.name, device.as_deref().unwrap_or("a device"))).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct SignedOut {
    count: u64,
}

async fn sign_out_others(State(s): State<AppState>, CurrentUser(u, token): CurrentUser) -> ApiResult<SignedOut> {
    let count = sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token != ?").bind(u.id).bind(token).execute(&s.db).await?.rows_affected();
    activity::log(&s.db, "signin", format!("{} signed out {count} other device{}.", u.name, if count == 1 { "" } else { "s" })).await;
    Ok(Json(SignedOut { count }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    #[test]
    fn rfc6238_codes() {
        let k = b"12345678901234567890";
        assert_eq!(totp(k, 59 / 30), "287082");
        assert_eq!(totp(k, 1111111109 / 30), "081804");
        assert_eq!(totp(k, 20000000000 / 30), "353130");
        assert_eq!(key_bytes("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"), k);
        assert_eq!(key_bytes(&new_key()).len(), 20);
    }

    #[test]
    fn forwarded_addresses() {
        let get = |peer: &str, fwd: Option<&str>| {
            let mut r = Request::builder().uri("/");
            if let Some(f) = fwd {
                r = r.header("x-forwarded-for", f);
            }
            let mut p = r.body(()).unwrap().into_parts().0;
            p.extensions.insert(ConnectInfo(SocketAddr::new(peer.parse().unwrap(), 1)));
            address(&p).unwrap().to_string()
        };
        assert_eq!(get("172.17.0.1", Some("6.6.6.6, 81.2.3.4")), "81.2.3.4");
        assert_eq!(get("192.168.1.20", None), "192.168.1.20");
        // Straight from the internet: what it claims doesn't count.
        assert_eq!(get("81.2.3.4", Some("192.168.1.20")), "81.2.3.4");
        assert_eq!(get("::ffff:192.168.1.20", None), "192.168.1.20");
    }

    #[test]
    fn brake_counts_and_gives_back() {
        let b = Brake::new(2, 1);
        for _ in 0..5 {
            b.take("a").unwrap();
            b.give_back("a");
        }
        b.take("a").unwrap();
        b.take("a").unwrap();
        assert!(b.take("a").is_err());
        assert!(b.take("b").is_ok());
    }

    struct T {
        app: Router,
        s: AppState,
        _dir: tempfile::TempDir,
    }

    impl T {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut c = Config::from_env();
            c.data_dir = dir.path().into();
            c.admin_user = Some("Dennis".into());
            c.admin_password = Some("ring".into());
            let s = AppState::new(c).await.unwrap();
            T { app: crate::api::router(s.clone()), s, _dir: dir }
        }

        /// From an address of its own, so tests don't share the brake.
        async fn call(&self, method: &str, path: &str, token: &str, body: Value) -> (u16, Value) {
            let ip: IpAddr = [10, 9, (self.s.config.data_dir.as_os_str().len() % 250) as u8, 7].into();
            let r = Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .extension(ConnectInfo(SocketAddr::new(ip, 1)))
                .body(if body.is_null() { Body::empty() } else { Body::from(body.to_string()) })
                .unwrap();
            let r = self.app.clone().oneshot(r).await.unwrap();
            let st = r.status().as_u16();
            let b = r.into_body().collect().await.unwrap().to_bytes();
            (st, serde_json::from_slice(&b).unwrap_or(Value::Null))
        }

        async fn login(&self, name: &str, pw: &str, code: Option<&str>) -> (u16, Value) {
            self.call("POST", "/api/auth/login", "", json!({"name": name, "password": pw, "device": "Test", "code": code})).await
        }

        /// Turns it on; returns the key and the recovery codes.
        async fn turn_on(&self, token: &str) -> (Vec<u8>, Vec<String>) {
            let (st, r) = self.call("POST", "/api/me/two-step/start", token, json!({"password": "ring"})).await;
            assert_eq!(st, 200, "{r}");
            let key = key_bytes(r["key"].as_str().unwrap());
            let (st, _) = self.call("POST", "/api/me/two-step/confirm", token, json!({"code": "12345x"})).await;
            assert_eq!(st, 400);
            // The step before, so tests can use the current one afterwards.
            let (st, r) = self.call("POST", "/api/me/two-step/confirm", token, json!({"code": totp(&key, step_now() - 1)})).await;
            assert_eq!(st, 200, "{r}");
            (key, serde_json::from_value(r["recovery_codes"].clone()).unwrap())
        }
    }

    /// User ids start at 1 in every test server, and the brake on codes is
    /// shared: tests that type codes take turns.
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn two_step_sign_in_and_lost_phone() {
        let _turn = TURN.lock().await;
        let t = T::new().await;
        let (_, r) = t.login("Dennis", "ring", None).await;
        let first = r["token"].as_str().unwrap().to_string();
        assert_eq!(t.call("POST", "/api/me/two-step/start", &first, json!({"password": "no"})).await.0, 400);
        let (key, codes) = t.turn_on(&first).await;
        assert_eq!(codes.len(), 10);

        // Password alone no longer does it, and a wrong password says nothing about codes.
        let (st, r) = t.login("Dennis", "ring", None).await;
        assert_eq!((st, &r["two_step"]), (400, &json!(true)));
        assert!(r["token"].is_null());
        let (_, r) = t.login("Dennis", "wrong", None).await;
        assert!(r["two_step"].is_null());

        // The device that was signed in stays signed in.
        assert_eq!(t.call("GET", "/api/me", &first, Value::Null).await.0, 200);

        // A right code works once.
        let code = totp(&key, step_now());
        assert_eq!(t.login("Dennis", "ring", Some(&code)).await.0, 200);
        assert_eq!(t.login("Dennis", "ring", Some(&code)).await.0, 400);

        // Six wrong codes: even a right one has to wait, a recovery code doesn't.
        for _ in 0..6 {
            assert_eq!(t.login("Dennis", "ring", Some("000000")).await.0, 400);
        }
        let (_, r) = t.login("Dennis", "ring", Some(&totp(&key, step_now() + 1))).await;
        assert!(r["error"].as_str().unwrap().contains("recovery code"), "{r}");
        let typed = codes[0].to_lowercase().replace('-', " ");
        let (st, r) = t.login("Dennis", "ring", Some(&typed)).await;
        assert_eq!(st, 200, "{r}");
        assert_eq!(t.login("Dennis", "ring", Some(&codes[0])).await.0, 400);
        let tok = r["token"].as_str().unwrap().to_string();
        assert_eq!(t.call("GET", "/api/me/two-step", &tok, Value::Null).await.1["codes_left"], 9);

        // Off needs the password and a code; then the password is enough.
        let off = |p: &str, c: &str| json!({"password": p, "code": c});
        assert_eq!(t.call("POST", "/api/me/two-step/off", &tok, off("no", &codes[1])).await.0, 400);
        assert_eq!(t.call("POST", "/api/me/two-step/off", &tok, off("ring", "ABCDE-FGHJK")).await.0, 400);
        assert_eq!(t.call("POST", "/api/me/two-step/off", &tok, off("ring", &codes[1])).await.0, 204);
        assert_eq!(t.login("Dennis", "ring", None).await.0, 200);
        CODES.tries.lock().unwrap().clear();
    }

    #[tokio::test]
    async fn console_and_other_keeper_turn_it_off() {
        let _turn = TURN.lock().await;
        let t = T::new().await;
        let tok = t.login("Dennis", "ring", None).await.1["token"].as_str().unwrap().to_string();
        t.turn_on(&tok).await;
        let out = turn_off_from_console(&t.s.config, None).await.unwrap();
        assert!(out.contains("Dennis"), "{out}");
        turn_off_from_console(&t.s.config, Some("dennis")).await.unwrap();
        assert_eq!(t.login("Dennis", "ring", None).await.0, 200);

        t.turn_on(&tok).await;
        t.call("POST", "/api/users", &tok, json!({"name": "Arwen", "password": "evenstar undomiel", "is_admin": true})).await;
        t.call("POST", "/api/users", &tok, json!({"name": "Pippin", "password": "fool of a took", "is_admin": false})).await;
        let kid = t.login("Pippin", "fool of a took", None).await.1["token"].as_str().unwrap().to_string();
        assert_eq!(t.call("DELETE", "/api/users/1/two-step", &kid, Value::Null).await.0, 403);
        assert_eq!(t.call("DELETE", "/api/users/1/two-step", &tok, Value::Null).await.0, 400);
        let other = t.login("Arwen", "evenstar undomiel", None).await.1["token"].as_str().unwrap().to_string();
        assert_eq!(t.call("DELETE", "/api/users/1/two-step", &other, Value::Null).await.0, 204);
        assert_eq!(t.login("Dennis", "ring", None).await.0, 200);
    }

    #[tokio::test]
    async fn devices_list_and_sign_out() {
        let t = T::new().await;
        let tok = t.login("Dennis", "ring", None).await.1["token"].as_str().unwrap().to_string();
        let second = t.login("Dennis", "ring", None).await.1["token"].as_str().unwrap().to_string();
        t.call("POST", "/api/users", &tok, json!({"name": "Pippin", "password": "fool of a took", "is_admin": false})).await;
        let kid = t.login("Pippin", "fool of a took", None).await.1["token"].as_str().unwrap().to_string();
        t.call("PUT", "/api/devices/this", &tok, json!({"name": "Pixel\n 11 Pro"})).await;

        let (_, mine) = t.call("GET", "/api/devices", &tok, Value::Null).await;
        assert_eq!(mine.as_array().unwrap().len(), 2);
        assert_eq!((&mine[0]["current"], &mine[0]["device"]), (&json!(true), &json!("Pixel 11 Pro")));
        // Sign-in tokens never leave the server in the list.
        assert!(!mine.to_string().contains(&tok) && !mine.to_string().contains(&second));

        // Someone else sees and signs out only their own.
        let (_, theirs) = t.call("GET", "/api/devices?everyone=true", &kid, Value::Null).await;
        assert_eq!(theirs.as_array().unwrap().len(), 1);
        let id = mine[1]["id"].as_str().unwrap();
        assert_eq!(t.call("DELETE", &format!("/api/devices/{id}"), &kid, Value::Null).await.0, 404);
        assert_eq!(t.call("DELETE", &format!("/api/devices/{id}"), &tok, Value::Null).await.0, 204);
        assert_eq!(t.call("GET", "/api/me", &second, Value::Null).await.0, 401);

        // The Admin sees everyone's and can sign them out.
        let (_, all) = t.call("GET", "/api/devices?everyone=true", &tok, Value::Null).await;
        assert_eq!(all.as_array().unwrap().len(), 2);
        let id = theirs[0]["id"].as_str().unwrap();
        assert_eq!(t.call("DELETE", &format!("/api/devices/{id}"), &tok, Value::Null).await.0, 204);
        assert_eq!(t.call("GET", "/api/me", &kid, Value::Null).await.0, 401);

        t.login("Dennis", "ring", None).await;
        assert_eq!(t.call("POST", "/api/devices/sign-out-others", &tok, Value::Null).await.1["count"], 1);
        assert_eq!(t.call("GET", "/api/me", &tok, Value::Null).await.0, 200);
    }

    async fn token(t: &T, name: &str, pw: &str) -> String {
        t.login(name, pw, None).await.1["token"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn kids_get_nothing_above_their_age() {
        let t = T::new().await;
        let tok = token(&t, "Dennis", "ring").await;
        t.call("POST", "/api/users", &tok, json!({"name": "Pippin", "password": "fool of a took"})).await;
        assert_eq!(t.call("PUT", "/api/users/2/age", &tok, json!({"max_age": 7})).await.0, 204);
        let kid = token(&t, "Pippin", "fool of a took").await;
        let file = t.s.config.data_dir.join("film.mkv");
        std::fs::write(&file, "not really a film").unwrap();
        let f = file.to_string_lossy().to_string();
        for (id, age) in [(1, Some(15)), (2, Some(7)), (3, None)] {
            sqlx::query("INSERT INTO movies (id, path, title, added_at, size_bytes, age) VALUES (?, ? || ?, 'Film', '2026', 1, ?)")
                .bind(id).bind(&f).bind(id).bind(age).execute(&t.s.db).await.unwrap();
            sqlx::query("INSERT INTO shows (id, path, title, added_at, age) VALUES (?, ? || ?, 'Show', '2026', ?)")
                .bind(id).bind(&f).bind(id).bind(age).execute(&t.s.db).await.unwrap();
            sqlx::query("INSERT INTO episodes (id, show_id, path, season, episode, added_at, size_bytes) VALUES (?, ?, ? || ?, 1, 1, '2026', 1)")
                .bind(id).bind(id).bind(&f).bind(id).execute(&t.s.db).await.unwrap();
            std::fs::write(format!("{f}{id}"), "not really a film").unwrap();
        }
        for id in [1, 3] {
            for p in ["movies/ID", "movies/ID/stream", "movies/ID/small", "movies/ID/convert", "movies/ID/subtitles", "movies/ID/audio", "movies/ID/video",
                "movies/ID/keyframes", "movies/ID/preview", "movies/ID/chapters", "movies/ID/more", "shows/ID", "shows/ID/more",
                "episodes/ID", "episodes/ID/small", "episodes/ID/stream", "episodes/ID/subtitles", "episodes/ID/recap", "thumbs/movie/ID", "thumbs/movie/ID/0", "thumbs/episode/ID"] {
                let p = format!("/api/{}", p.replace("ID", &id.to_string()));
                assert_eq!(t.call("GET", &p, &kid, Value::Null).await.0, 404, "{p}");
                // Written another way, or with the sign-in in the address.
                let odd = p.replace(&format!("/{id}"), &format!("/%3{id}"));
                assert_eq!(t.call("GET", &odd, &kid, Value::Null).await.0, 404, "{odd}");
                assert_eq!(t.call("GET", &format!("{p}?token={kid}"), "", Value::Null).await.0, 404, "{p}?token");
            }
        }
        for p in ["movies/2/stream", "episodes/2/stream", "thumbs/movie/2", "episodes/new", "movies"] {
            assert_eq!(t.call("GET", &format!("/api/{p}"), &kid, Value::Null).await.0, 200, "{p}");
        }
        // Grown-ups are not affected.
        assert_eq!(t.call("GET", "/api/movies/1/stream", &tok, Value::Null).await.0, 200);
    }

    #[tokio::test]
    async fn pin_locks_a_shared_device() {
        let _turn = TURN.lock().await;
        let t = T::new().await;
        let tok = token(&t, "Dennis", "ring").await;
        t.call("POST", "/api/users", &tok, json!({"name": "Pippin", "password": "fool of a took"})).await;
        t.call("POST", "/api/users", &tok, json!({"name": "Arwen", "password": "evenstar undomiel", "is_admin": true})).await;

        // Without a PIN there is nothing to lock with.
        assert_eq!(t.call("POST", "/api/me/lock", &tok, Value::Null).await.0, 204);
        assert_eq!(t.call("GET", "/api/me", &tok, Value::Null).await.0, 200);

        assert_eq!(t.call("PUT", "/api/me/pin", &tok, json!({"pin": "2580"})).await.0, 204);
        // Changing it or taking it away needs the old one, or the password.
        assert_eq!(t.call("PUT", "/api/me/pin", &tok, json!({"pin": null})).await.0, 400);
        assert_eq!(t.call("PUT", "/api/me/pin", &tok, json!({"pin": "1111", "current": "1234"})).await.0, 400);
        assert_eq!(t.call("PUT", "/api/me/pin", &tok, json!({"pin": "1379", "current": "2580"})).await.0, 204);
        assert_eq!(t.call("PUT", "/api/me/pin", &tok, json!({"pin": "2580", "current": "ring"})).await.0, 204);

        // Someone else takes over the TV: the Admin's sign-in locks behind them.
        let (st, r) = t.call("POST", "/api/auth/switch", &tok, json!({"user_id": 2})).await;
        assert_eq!(st, 200);
        let kid = r["token"].as_str().unwrap();
        assert_eq!(t.call("GET", "/api/me", kid, Value::Null).await.0, 200);
        for p in ["/api/me", "/api/people", "/api/home", "/api/devices", "/api/movies/1/stream", "/api/livetv/settings"] {
            assert_eq!(t.call("GET", p, &tok, Value::Null).await.0, 423, "{p}");
        }
        assert_eq!(t.call("PUT", "/api/me/pin", &tok, json!({"pin": null})).await.0, 400);
        // The faces still show, and people without a PIN can be picked, but
        // not another Admin.
        assert_eq!(t.call("GET", "/api/profiles", &tok, Value::Null).await.1.as_array().unwrap().len(), 3);
        assert_eq!(t.call("POST", "/api/auth/switch", &tok, json!({"user_id": 2})).await.0, 200);
        assert_eq!(t.call("POST", "/api/auth/switch", &tok, json!({"user_id": 3})).await.0, 423);
        // Nor a fresh sign-in as the Admin: that one waits for the PIN too.
        let (_, r) = t.call("POST", "/api/auth/switch", &tok, json!({"user_id": 1})).await;
        assert_eq!(t.call("GET", "/api/me", r["token"].as_str().unwrap(), Value::Null).await.0, 423);

        assert_eq!(t.call("POST", "/api/me/pin/check", &tok, json!({"pin": "0000"})).await.0, 400);
        assert_eq!(t.call("POST", "/api/me/pin/check", &tok, json!({"pin": "2580"})).await.0, 204);
        assert_eq!(t.call("GET", "/api/me", &tok, Value::Null).await.0, 200);

        // Guessing stops after six.
        t.call("POST", "/api/me/lock", &tok, Value::Null).await;
        let mut last = 0;
        for _ in 0..7 {
            last = t.call("POST", "/api/me/pin/check", &tok, json!({"pin": "0000"})).await.0;
        }
        assert_eq!(last, 429);
        assert_eq!(t.call("POST", "/api/me/pin/check", &tok, json!({"pin": "2580"})).await.0, 429);
        // The password still signs in.
        let new = token(&t, "Dennis", "ring").await;
        assert_eq!(t.call("GET", "/api/me", &new, Value::Null).await.0, 200);
        PINS.tries.lock().unwrap().clear();
        CODES.tries.lock().unwrap().clear();
    }

    #[tokio::test]
    async fn sign_ins_are_hashed_and_run_out() {
        let t = T::new().await;
        let tok = token(&t, "Dennis", "ring").await;
        let kept = auth::stored(&tok);
        let n = async |sql: &str| -> i64 { sqlx::query_scalar(sql).fetch_one(&t.s.db).await.unwrap() };
        assert_eq!(n(&format!("SELECT COUNT(*) FROM sessions WHERE token = '{kept}'")).await, 1);
        // What the database holds signs nobody in.
        assert_eq!(t.call("GET", "/api/me", &kept, Value::Null).await.0, 401);

        // From before: kept as it was. The device stays signed in.
        let old = auth::new_token();
        sqlx::query("INSERT INTO sessions (token, user_id, device, created_at) VALUES (?, 1, 'TV', ?)").bind(&old).bind(now()).execute(&t.s.db).await.unwrap();
        auth::scramble_sign_ins(&t.s.db).await.unwrap();
        auth::scramble_sign_ins(&t.s.db).await.unwrap();
        assert_eq!(t.call("GET", "/api/me", &old, Value::Null).await.0, 200);
        assert_eq!(n("SELECT COUNT(*) FROM sessions WHERE token NOT LIKE 'h:%'").await, 0);

        // Unused for longer than allowed. (Let "last seen" be written first.)
        tokio::time::sleep(Duration::from_millis(300)).await;
        sqlx::query("UPDATE sessions SET last_seen = '2026-01-01T00:00:00Z' WHERE token = ?").bind(auth::stored(&old)).execute(&t.s.db).await.unwrap();
        assert_eq!(t.call("GET", "/api/me", &old, Value::Null).await.0, 401);
        assert_eq!(auth::drop_unused(&t.s.db).await.unwrap(), 1);
        assert_eq!(t.call("GET", "/api/me", &tok, Value::Null).await.0, 200);

        // Signing out and changing the password find the right rows.
        let other = token(&t, "Dennis", "ring").await;
        assert_eq!(t.call("PUT", "/api/me/password", &tok, json!({"current": "ring", "new": "short"})).await.0, 400);
        assert_eq!(t.call("PATCH", "/api/users/1", &tok, json!({"password": "one ring to rule"})).await.0, 200);
        assert_eq!(t.call("GET", "/api/me", &other, Value::Null).await.0, 401);
        assert_eq!(t.call("POST", "/api/auth/logout", &tok, Value::Null).await.0, 204);
        assert_eq!(t.call("GET", "/api/me", &tok, Value::Null).await.0, 401);
    }

    #[tokio::test]
    async fn devices_get_names() {
        let t = T::new().await;
        let (tok, kid) = with_kid(&t, 7).await;
        let list = async |k: &str| t.call("GET", "/api/devices", k, Value::Null).await.1;
        let mine = list(&tok).await[0]["id"].as_str().unwrap().to_string();
        let theirs = list(&kid).await[0]["id"].as_str().unwrap().to_string();
        assert_eq!(t.call("PUT", "/api/devices/this", &kid, json!({"name": "Pippin's tablet"})).await.0, 204);
        assert_eq!(list(&kid).await[0]["device"], "Pippin's tablet");
        // Known by the new name too, so no alert the next time.
        let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM known_devices WHERE user_id = 2 AND device = 'Pippin''s tablet'").fetch_one(&t.s.db).await.unwrap();
        assert_eq!(known, 1);
        // Your own; an Admin anyone's.
        assert_eq!(t.call("PUT", &format!("/api/devices/{mine}"), &kid, json!({"name": "Mine now"})).await.0, 404);
        assert_eq!(t.call("PUT", &format!("/api/devices/{theirs}"), &kid, json!({"name": " "})).await.0, 400);
        assert_eq!(t.call("PUT", &format!("/api/devices/{theirs}"), &tok, json!({"name": "Kitchen"})).await.0, 204);
        assert_eq!(list(&kid).await[0]["device"], "Kitchen");
    }

    #[tokio::test]
    async fn a_keeper_looks_as_someone_else() {
        let t = T::new().await;
        let (tok, kid) = with_kid(&t, 7).await;
        let file = t.s.config.data_dir.join("film.mkv").to_string_lossy().to_string();
        for (id, age) in [(1, 18), (2, 0)] {
            std::fs::write(format!("{file}{id}"), "not really a film").unwrap();
            sqlx::query("INSERT INTO movies (id, path, title, age, size_bytes, added_at) VALUES (?, ?, 'A', ?, 17, '2026-01-01T00:00:00Z')")
                .bind(id).bind(format!("{file}{id}")).bind(age).execute(&t.s.db).await.unwrap();
        }
        let ask = async |m: &str, p: &str, k: &str, b: Value| t.call(m, p, k, b).await;
        assert_eq!(ask("POST", "/api/people/2/preview", &kid, Value::Null).await.0, 403);
        assert_eq!(ask("POST", "/api/people/1/preview", &tok, Value::Null).await.0, 400);
        let (st, r) = ask("POST", "/api/people/2/preview", &tok, Value::Null).await;
        assert_eq!(st, 200, "{r}");
        assert_eq!(r["kid"], true);
        let look = r["token"].as_str().unwrap().to_string();

        // The same as the child, films and pictures by link too.
        assert_eq!(ask("GET", "/api/me", &look, Value::Null).await.1["name"], "Pippin");
        assert_eq!(ask("GET", "/api/movies", &look, Value::Null).await.1, ask("GET", "/api/movies", &kid, Value::Null).await.1);
        let key = ask("GET", "/api/me/links", &look, Value::Null).await.1["key"].as_str().unwrap().to_string();
        assert_eq!(ask("GET", &format!("/api/movies/2/stream?token={key}"), "", Value::Null).await.0, 200);
        assert_eq!(ask("GET", &format!("/api/movies/1/stream?token={key}"), "", Value::Null).await.0, 404);
        assert_eq!(ask("GET", "/api/people", &look, Value::Null).await.0, 403);

        // Nothing changes, and it is no signed-in device.
        for (m, p, b) in [
            ("PUT", "/api/movies/2/progress", json!({"position_secs": 5.0})),
            ("PUT", "/api/me/pin", json!({"pin": "1234"})),
            ("POST", "/api/auth/code/approve", json!({"code": "ABC"})),
            ("POST", "/api/auth/logout", Value::Null),
            ("GET", "/api/remote/players/x/commands", Value::Null),
        ] {
            assert_eq!(ask(m, p, &look, b).await.0, 403, "{m} {p}");
        }
        assert_eq!(ask("GET", "/api/devices", &kid, Value::Null).await.1.as_array().unwrap().len(), 1);

        // Until it is stopped, or the Admin signs out.
        assert_eq!(ask("DELETE", "/api/me/preview", &look, Value::Null).await.0, 204);
        assert_eq!(ask("GET", "/api/me", &look, Value::Null).await.0, 401);
        assert_eq!(ask("GET", &format!("/api/movies/2/stream?token={key}"), "", Value::Null).await.0, 401);
        let look = ask("POST", "/api/people/2/preview", &tok, Value::Null).await.1["token"].as_str().unwrap().to_string();
        assert_eq!(ask("GET", "/api/me", &look, Value::Null).await.0, 200);
        assert_eq!(ask("POST", "/api/auth/logout", &tok, Value::Null).await.0, 204);
        assert_eq!(ask("GET", "/api/me", &look, Value::Null).await.0, 401);
    }

    async fn with_kid(t: &T, age: i64) -> (String, String) {
        let tok = token(t, "Dennis", "ring").await;
        t.call("POST", "/api/users", &tok, json!({"name": "Pippin", "password": "fool of a took"})).await;
        t.call("PUT", "/api/users/2/age", &tok, json!({"max_age": age})).await;
        (tok, token(t, "Pippin", "fool of a took").await)
    }

    #[tokio::test]
    async fn keys_for_links() {
        let t = T::new().await;
        let (tok, kid) = with_kid(&t, 7).await;
        let file = t.s.config.data_dir.join("film.mkv").to_string_lossy().to_string();
        std::fs::write(&file, "not really a film").unwrap();
        for (id, age) in [(1, 15), (2, 0)] {
            sqlx::query("INSERT INTO movies (id, path, title, added_at, size_bytes, age) VALUES (?, ?, 'Film', '2026', 1, ?)")
                .bind(id).bind(if id == 1 { file.clone() } else { format!("{file}2") }).bind(age).execute(&t.s.db).await.unwrap();
        }
        std::fs::write(format!("{file}2"), "not really a film").unwrap();
        let get = async |p: &str, k: &str| t.call("GET", &format!("{p}?token={k}"), "", Value::Null).await.0;
        let key = async |tok: &str, q: &str| {
            let (st, r) = t.call("GET", &format!("/api/me/links{q}"), tok, Value::Null).await;
            assert_eq!(st, 200, "{r}");
            r["key"].as_str().unwrap().to_string()
        };

        let play = key(&tok, "").await;
        assert!(!play.contains(&tok));
        assert_eq!(get("/api/movies/1/stream", &play).await, 200);
        // It plays and nothing else, whichever way it is sent.
        for p in ["/api/me", "/api/people", "/api/movies/1", "/api/me/links", "/api/admin/events", "/api/devices", "/api/livetv/settings"] {
            assert_eq!(get(p, &play).await, 401, "{p}");
            assert_eq!(t.call("GET", p, &play, Value::Null).await.0, 401, "{p}");
        }
        assert_eq!(t.call("POST", "/api/movies/1/stream", &play, Value::Null).await.0, 405);
        assert_eq!(t.call("PUT", "/api/eye-sound", &play, Value::Null).await.0, 401);

        // A web page's key opens a little more.
        let page = key(&tok, "?for=page").await;
        assert_eq!(get("/api/movies/1/stream", &page).await, 200);
        assert_eq!(get("/api/bugs/1/pictures/1", &page).await, 404);
        assert_eq!(get("/api/bugs/1/pictures/1", &play).await, 401);
        assert_eq!(get("/api/me", &page).await, 401);

        // Made up, changed or run out.
        let id: String = sqlx::query_scalar("SELECT public_id FROM sessions WHERE token = ?").bind(auth::stored(&tok)).fetch_one(&t.s.db).await.unwrap();
        let (body, _) = play.rsplit_once('.').unwrap();
        for bad in [format!("{body}.{}", "0".repeat(64)), body.to_string(), play.replacen("play", "page", 1), format!("play.{id}"), "play.".into()] {
            assert_eq!(get("/api/movies/1/stream", &bad).await, 401, "{bad}");
        }
        let late = auth::link_key_until(&t.s.link_secret, &id, false, time::OffsetDateTime::now_utc().unix_timestamp() - 1);
        assert_eq!(get("/api/movies/1/stream", &late).await, 401);

        // The age limit holds for these too.
        let kids = key(&kid, "").await;
        assert_eq!(get("/api/movies/1/stream", &kids).await, 404);
        assert_eq!(get("/api/movies/2/stream", &kids).await, 200);

        // It ends with the sign-in it came from.
        assert_eq!(t.call("POST", "/api/auth/logout", &tok, Value::Null).await.0, 204);
        assert_eq!(get("/api/movies/1/stream", &play).await, 401);
    }

    #[tokio::test]
    async fn live_tv_for_kids() {
        let t = T::new().await;
        let (tok, kid) = with_kid(&t, 7).await;
        for (id, group, name) in [(1, "SE | Barn", "SVT Barn"), (2, "SE | Film", "Action"), (3, "SE | XXX", "Late")] {
            sqlx::query("INSERT INTO channels (id, key, number, name, group_name, stream_url, country, ppv) VALUES (?, ?, ?, ?, ?, 'file:///nowhere.m3u8', 'SE', 0)")
                .bind(id).bind(name).bind(id).bind(name).bind(group).execute(&t.s.db).await.unwrap();
        }
        let ids = async |tok: &str| -> Vec<i64> {
            let (_, r) = t.call("GET", "/api/livetv/channels", tok, Value::Null).await;
            r["channels"].as_array().unwrap_or_else(|| panic!("{r}")).iter().map(|c| c["id"].as_i64().unwrap()).collect()
        };
        assert_eq!(ids(&kid).await, [1]);
        assert_eq!(ids(&tok).await.len(), 3);
        let (_, g) = t.call("GET", "/api/livetv/guide", &kid, Value::Null).await;
        assert_eq!(g["rows"].as_array().unwrap().len(), 1);
        assert_eq!(t.call("GET", "/api/livetv/channels/2/stream", &kid, Value::Null).await.0, 404);
        assert_eq!(t.call("GET", "/api/livetv/channels/2/programmes", &kid, Value::Null).await.0, 404);
        assert_eq!(t.call("GET", "/api/livetv/channels/1/programmes", &kid, Value::Null).await.0, 200);
        assert_eq!(t.call("GET", "/api/livetv/channels/3/programmes", &tok, Value::Null).await.0, 200);
    }

    #[tokio::test]
    async fn new_devices_are_told_once() {
        let t = T::new().await;
        let alerts = async || -> Vec<String> {
            sqlx::query_scalar("SELECT text FROM activity WHERE level = 'alert' ORDER BY id").fetch_all(&t.s.db).await.unwrap()
        };
        let tok = token(&t, "Dennis", "ring").await;
        assert_eq!(alerts().await.len(), 1);
        assert!(alerts().await[0].starts_with("New sign-in: Dennis on Test, at home."), "{:?}", alerts().await);
        // Out and in again on the same device: not news.
        t.call("POST", "/api/auth/logout", &tok, Value::Null).await;
        let tok = token(&t, "Dennis", "ring").await;
        assert_eq!(alerts().await.len(), 1);
        let from = |ip: &str| Some(ip.parse::<IpAddr>().unwrap());
        let me = auth::user_by_id(&t.s.db, 1).await.unwrap().unwrap();
        // The same name from somewhere else is; that place again isn't.
        tell_sign_in(&t.s, &me, Some("Test"), from("81.2.3.4")).await.unwrap();
        tell_sign_in(&t.s, &me, Some("Test"), from("81.2.3.99")).await.unwrap();
        assert_eq!(alerts().await.len(), 2);
        assert!(alerts().await[1].contains("from 81.2.3.4"));
        // Switching person on a signed-in TV says nothing.
        t.call("POST", "/api/users", &tok, json!({"name": "Pippin", "password": "fool of a took"})).await;
        assert_eq!(t.call("POST", "/api/auth/switch", &tok, json!({"user_id": 2, "device": "TV"})).await.0, 200);
        assert_eq!(alerts().await.len(), 2);
    }

    #[tokio::test]
    async fn a_few_watch_parties_each() {
        let t = T::new().await;
        let tok = token(&t, "Dennis", "ring").await;
        let room = json!({"kind": "movie", "id": 1, "pos": 0.0, "playing": false, "client": "a"});
        let mut codes = Vec::new();
        for _ in 0..6 {
            let (st, r) = t.call("POST", "/api/together", &tok, room.clone()).await;
            assert_eq!(st, 200, "{r}");
            codes.push(r["code"].as_str().unwrap().to_string());
        }
        assert_eq!(t.call("GET", &format!("/api/together/{}", codes[0]), &tok, Value::Null).await.0, 404);
        assert_eq!(t.call("GET", &format!("/api/together/{}", codes[5]), &tok, Value::Null).await.0, 200);
    }

    #[test]
    fn requests_a_day() {
        for _ in 0..25 {
            may_request(-7).unwrap();
        }
        assert!(may_request(-7).is_err());
        assert!(may_request(-8).is_ok());
    }

    /// Status and headers of an answer.
    async fn head(t: &T, method: &str, path: &str) -> (u16, axum::http::HeaderMap) {
        let r = Request::builder().method(method).uri(path).header("origin", "https://elsewhere.example").header("x-forwarded-proto", "https");
        let r = t.app.clone().oneshot(r.body(Body::empty()).unwrap()).await.unwrap();
        (r.status().as_u16(), r.headers().clone())
    }

    #[tokio::test]
    async fn strangers_see_no_pictures_or_version() {
        let t = T::new().await;
        let tok = token(&t, "Dennis", "ring").await;
        let (_, h) = t.call("GET", "/api/health", "", Value::Null).await;
        assert_eq!(h, json!({"name": "Lunarwave", "version": "", "setup_needed": false}));
        let (_, h) = t.call("GET", "/api/health", &tok, Value::Null).await;
        assert!(h["film_count"] == 0 && h["converter"].is_string() && h["version"] != "", "{h}");

        let dir = t.s.config.images_dir();
        std::fs::write(dir.join("w342-a b.jpg"), "picture").unwrap();
        let good = crate::sized::url("w342-a%20b.jpg").replace(&crate::sized::seal("w342-a%20b.jpg"), &crate::sized::seal("w342-a b.jpg"));
        assert_eq!(head(&t, "GET", &good).await.0, 200);
        let other = crate::sized::url("w342-other.jpg").replace("other.jpg", "a%20b.jpg");
        for bad in ["/images/w342-a%20b.jpg", "/images/w342-a%20b.jpg?w=32", "/images/", "/images", &other, "/images/s/x/%", "/images/s//w342-a%20b.jpg", "/images/s/x/%E9%2%C3"] {
            assert_eq!(head(&t, "GET", bad).await.0, 404, "{bad}");
        }
        assert_eq!(head(&t, "GET", "/api/tmdb/image/w342/a.jpg").await.0, 404);
        assert_eq!(head(&t, "GET", "/api/tmdb/image/abc/w342/a.jpg").await.0, 404);
    }

    #[tokio::test]
    async fn other_websites_are_kept_out() {
        let t = T::new().await;
        for p in ["/", "/tv", "/api/health", "/api/me", "/api/people"] {
            let (_, h) = head(&t, "GET", p).await;
            assert!(h.get("access-control-allow-origin").is_none(), "{p}");
            assert_eq!(h["x-content-type-options"], "nosniff");
            assert_eq!(h["referrer-policy"], "no-referrer");
            assert!(h.contains_key("strict-transport-security"));
            assert_eq!(h.contains_key("content-security-policy"), !p.starts_with("/api"), "{p}");
        }
        let (_, h) = head(&t, "OPTIONS", "/api/people").await;
        assert!(h.get("access-control-allow-origin").is_none());
        // Google Cast reads films and subtitles from its own page.
        let (st, h) = head(&t, "OPTIONS", "/api/movies/1/subtitles/0").await;
        assert_eq!((st, &h["access-control-allow-origin"]), (204, &axum::http::HeaderValue::from_static("*")));
        assert_eq!(head(&t, "GET", "/api/movies/1/convert").await.1["access-control-allow-origin"], "*");
        // The Samsung app checks the address from its own page.
        assert_eq!(head(&t, "GET", "/tv/ping").await.1["access-control-allow-origin"], "*");
    }

    /// A wrong password takes as long for a name that doesn't exist.
    #[tokio::test]
    async fn names_are_not_given_away() {
        let t = T::new().await;
        let mut took = [Duration::ZERO; 2];
        for _ in 0..3 {
            for (i, name) in ["Dennis", "Nobody"].into_iter().enumerate() {
                let at = Instant::now();
                assert_eq!(t.login(name, "wrong", None).await.0, 400);
                took[i] += at.elapsed();
            }
        }
        let (a, b) = (took[0].as_secs_f64(), took[1].as_secs_f64());
        assert!(a.min(b) > a.max(b) * 0.4, "{a} {b}");
    }
}
