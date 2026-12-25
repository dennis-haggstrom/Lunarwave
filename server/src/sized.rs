//! Pictures in the size a screen needs. `/images/<name>?w=360` gives the
//! picture at most 360 pixels wide as WebP (JPEG if this ffmpeg has no WebP
//! encoder), made once with ffmpeg and kept in `images/sized/`. Without `w`
//! the original is served. `w=32` is the tiny copy the apps blur
//! while the real one loads.
//!
//! The address holds a seal (`/images/s/<seal>/<name>`) that only this server
//! can make, so strangers can't look through the library's posters by
//! guessing names. It sits in the path because the apps add `?w=` themselves,
//! and never changes for a picture, so devices can keep it.

use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::AppState;

static SECRET: OnceLock<Vec<u8>> = OnceLock::new();

/// Called once at start with the server's own secret (auth::link_secret).
pub fn set_secret(secret: &[u8]) {
    let _ = SECRET.set(secret.to_vec());
}

/// The seal of a picture's name.
pub fn seal(name: &str) -> String {
    use hmac::Mac;
    let key = SECRET.get().map(Vec::as_slice).unwrap_or_default();
    let mut m = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).expect("any length works");
    m.update(b"picture:");
    m.update(name.as_bytes());
    hex::encode(&m.finalize().into_bytes()[..12])
}

/// The address the apps get for a picture in the images folder.
pub fn url(name: &str) -> String {
    format!("/images/s/{}/{name}", seal(name))
}

/// The sizes made. A wish is rounded up to the next one, so a handful of
/// copies cover every screen.
const WIDTHS: [u32; 13] = [32, 160, 240, 300, 360, 480, 600, 720, 960, 1280, 1920, 2560, 3840];

pub fn bucket(w: u32) -> u32 {
    WIDTHS.iter().copied().find(|&b| b >= w).unwrap_or(3840)
}

fn wanted_width(query: Option<&str>) -> Option<u32> {
    query?
        .split('&')
        .find_map(|kv| kv.strip_prefix("w="))
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&w| w > 0)
}

/// A name inside the images folder (no `..`, no root).
fn safe_name(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if name.is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(p.to_path_buf())
}

pub async fn sized_images(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if !path.starts_with("/images") {
        return next.run(req).await;
    }
    let sealed = path.strip_prefix("/images/s/").and_then(|r| r.split_once('/'));
    let Some((name, plain)) = sealed.and_then(|(s, n)| {
        let name = percent_decode(n);
        crate::auth::same(s.as_bytes(), seal(&name).as_bytes()).then(|| (name, format!("/images/{n}")))
    }) else {
        return crate::error::ApiError::NotFound.into_response();
    };
    let width = wanted_width(req.uri().query());
    // Without the seal, for the plain file.
    let Ok(uri) = plain.parse() else { return crate::error::ApiError::NotFound.into_response() };
    *req.uri_mut() = uri;
    let Some(w) = width else { return next.run(req).await };
    let Some(rel) = safe_name(&name) else {
        return next.run(req).await;
    };
    let w = bucket(w);
    let images = state.config.images_dir();
    let rel = bigger_source(&state, &images, rel, w).await;
    match make(&images, &rel, w).await {
        Some((bytes, kind)) => (
            [
                (header::CONTENT_TYPE, kind),
                // Names change when the picture does, so keep it a while.
                (header::CACHE_CONTROL, "public, max-age=2592000"),
            ],
            bytes,
        )
            .into_response(),
        None => next.run(req).await,
    }
}

/// Backdrops are kept 1280 wide, posters 500, episode pictures 300, faces 185; a big screen asking for more
/// gets a bigger one from TMDB (fetched once, kept beside it). Without TMDB,
/// or if that fails, the one that is there.
async fn bigger_source(state: &AppState, images: &Path, rel: PathBuf, w: u32) -> PathBuf {
    let Some(tmdb) = state.tmdb.as_ref() else { return rel };
    let Some((rest, size)) = rel.to_str().and_then(|n| bigger_size(n, w)).map(|(r, s)| (r.to_string(), s)) else {
        return rel;
    };
    if rest.contains('/') {
        return rel;
    }
    match tmdb.cache_image(&format!("/{rest}"), size, images).await {
        Ok(name) => PathBuf::from(name),
        Err(_) => rel,
    }
}

/// The picture's name at TMDB and the size to fetch, if the kept copy is
/// smaller than `w`.
fn bigger_size(name: &str, w: u32) -> Option<(&str, &'static str)> {
    if let Some(rest) = name.strip_prefix("w1280-") {
        return (w > 1280).then_some((rest, "original"));
    }
    // Episode pictures: TMDB has nothing between 300 and the full size.
    if let Some(rest) = name.strip_prefix("w300-") {
        return (w > 300).then_some((rest, "original"));
    }
    // Faces: 421 wide.
    if let Some(rest) = name.strip_prefix("w185-") {
        return (w > 185).then_some((rest, "h632"));
    }
    let rest = name.strip_prefix("w500-")?;
    match w {
        0..=500 => None,
        501..=780 => Some((rest, "w780")),
        _ => Some((rest, "original")),
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            // As bytes: a letter like "é" may come right after the %.
            let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
            if let (Some(a), Some(b)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(a * 16 + b);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A few at once: the first visit to a big library asks for hundreds.
fn gate() -> &'static Semaphore {
    static G: OnceLock<Semaphore> = OnceLock::new();
    G.get_or_init(|| Semaphore::new(3))
}

/// WebP until this ffmpeg turns out not to have it.
static NO_WEBP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

async fn make(images: &Path, rel: &Path, w: u32) -> Option<(Vec<u8>, &'static str)> {
    let src = images.join(rel);
    let dir = images.join("sized").join(format!("w{w}"));
    // Title art and other see-through pictures must stay see-through: JPEG
    // has no transparency (it turned into a black box behind the art).
    // Their copies get their own names, so older copies made without
    // transparency are never served again.
    let clear = has_alpha(&src).await;
    let (webp, other, other_kind) = if clear {
        (dir.join(rel).with_extension("a.webp"), dir.join(rel).with_extension("a.png"), "image/png")
    } else {
        // "b": made with less compression than the first copies, which are
        // cleared away as these are made.
        (dir.join(rel).with_extension("b.webp"), dir.join(rel).with_extension("b.jpg"), "image/jpeg")
    };
    // Made before (and not older than the original).
    let src_time = tokio::fs::metadata(&src).await.ok()?.modified().ok();
    let ready = async || {
        for (p, kind) in [(&webp, "image/webp"), (&other, other_kind)] {
            if let Ok(m) = tokio::fs::metadata(p).await {
                if src_time.is_none() || m.modified().ok() >= src_time {
                    if let Ok(b) = tokio::fs::read(p).await {
                        return Some((b, kind));
                    }
                }
            }
        }
        None
    };
    if let Some(r) = ready().await {
        return Some(r);
    }
    let _permit = gate().acquire().await.ok()?;
    // Someone else may have made it while this one waited.
    if let Some(r) = ready().await {
        return Some(r);
    }
    tokio::fs::create_dir_all(webp.parent()?).await.ok()?;
    if !clear {
        for old in ["webp", "jpg"] {
            let _ = tokio::fs::remove_file(dir.join(rel).with_extension(old)).await;
        }
    }
    let use_webp = !NO_WEBP.load(std::sync::atomic::Ordering::Relaxed);
    if use_webp {
        if let Some(b) = run(&src, &webp, w, Out::Webp { alpha: clear }).await {
            return Some((b, "image/webp"));
        }
    }
    let out = if clear { Out::Png } else { Out::Jpeg };
    let b = run(&src, &other, w, out).await?;
    // The picture itself is fine, so it is WebP this ffmpeg can't make.
    if use_webp {
        NO_WEBP.store(true, std::sync::atomic::Ordering::Relaxed);
        tracing::info!("ffmpeg made no WebP picture; using JPEG/PNG for smaller pictures");
    }
    Some((b, other_kind))
}

/// Does the picture have see-through parts (an alpha channel)? Asked of
/// ffprobe once per picture.
pub async fn has_alpha(src: &Path) -> bool {
    static SEEN: OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, bool>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(&v) = seen.lock().ok().and_then(|m| m.get(src).copied()).as_ref() {
        return v;
    }
    let v = probe_alpha(src).await;
    if let Ok(mut m) = seen.lock() {
        m.insert(src.to_path_buf(), v);
    }
    v
}

async fn probe_alpha(src: &Path) -> bool {
    let Ok(o) = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=pix_fmt", "-of", "csv=p=0"])
        .arg(src)
        .output()
        .await
    else {
        return false;
    };
    let f = String::from_utf8_lossy(&o.stdout).trim().to_string();
    // rgba, bgra, ya8, yuva420p, gbrap…, and palette PNGs (which may carry a
    // transparent colour).
    f.contains('a') && !f.starts_with("gray")
}

#[derive(Clone, Copy)]
enum Out {
    Webp { alpha: bool },
    Jpeg,
    Png,
}

async fn run(src: &Path, out: &Path, w: u32, kind: Out) -> Option<Vec<u8>> {
    let ext = match kind {
        Out::Webp { .. } => "webp",
        Out::Jpeg => "jpg",
        Out::Png => "png",
    };
    let tmp = out.with_extension(format!("{}.tmp.{ext}", crate::unique()));
    let scale = format!("scale='min({w},iw)':-2:flags=lanczos");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(src)
        .args(["-vf", &scale, "-frames:v", "1"]);
    match kind {
        Out::Webp { alpha } => {
            // The tiny blur copy can be rough; the rest stays sharp.
            // Title art (see-through) gets more: its sharp edges show it.
            let q = if w <= 32 { "40" } else if alpha { "92" } else { "88" };
            cmd.args(["-c:v", "libwebp", "-quality", q, "-compression_level", "4"]);
            if alpha {
                cmd.args(["-pix_fmt", "yuva420p"]);
            }
        }
        Out::Jpeg => {
            cmd.args(["-c:v", "mjpeg", "-q:v", if w <= 32 { "8" } else { "3" }]);
        }
        Out::Png => {
            cmd.args(["-c:v", "png", "-pix_fmt", "rgba"]);
        }
    }
    cmd.arg(&tmp);
    let ok = cmd
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        let _ = tokio::fs::remove_file(&tmp).await;
        return None;
    }
    tokio::fs::rename(&tmp, out).await.ok()?;
    tokio::fs::read(out).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_round_up() {
        assert_eq!(bucket(1), 32);
        assert_eq!(bucket(310), 360);
        assert_eq!(bucket(360), 360);
        assert_eq!(bucket(5000), 3840);
    }

    #[test]
    fn big_screens_get_bigger_pictures() {
        assert_eq!(bigger_size("w500-a.jpg", 480), None);
        assert_eq!(bigger_size("w500-a.jpg", 600), Some(("a.jpg", "w780")));
        assert_eq!(bigger_size("w500-a.jpg", 960), Some(("a.jpg", "original")));
        assert_eq!(bigger_size("w1280-a.jpg", 1280), None);
        assert_eq!(bigger_size("w1280-a.jpg", 1920), Some(("a.jpg", "original")));
        assert_eq!(bigger_size("w300-a.jpg", 300), None);
        assert_eq!(bigger_size("w300-a.jpg", 480), Some(("a.jpg", "original")));
        assert_eq!(bigger_size("w185-a.jpg", 240), Some(("a.jpg", "h632")));
        assert_eq!(bigger_size("still.jpg", 1920), None);
    }

    #[test]
    fn names_stay_inside() {
        assert!(safe_name("w500-x.jpg").is_some());
        assert!(safe_name("tmdb/a.jpg").is_some());
        assert!(safe_name("../etc/passwd").is_none());
        assert!(safe_name("/etc/passwd").is_none());
        assert_eq!(wanted_width(Some("w=360")), Some(360));
        assert_eq!(wanted_width(Some("a=1&w=32")), Some(32));
        assert_eq!(wanted_width(None), None);
        assert_eq!(percent_decode("a%20b.jpg"), "a b.jpg");
        assert_eq!(percent_decode("a%2é.jpg"), "a%2é.jpg");
        assert_eq!(percent_decode("a%é"), "a%é");
        assert_eq!(percent_decode("%+1%"), "%+1%");
    }
}
