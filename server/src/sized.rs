//! Pictures in the size a screen needs. `/images/<name>?w=360` gives the
//! picture at most 360 pixels wide as WebP (JPEG if this ffmpeg has no WebP
//! encoder), made once with ffmpeg and kept in `images/sized/`. Without `w`
//! the original is served as before. `w=32` is the tiny copy the apps blur
//! while the real one loads.

use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::AppState;

/// The sizes made. A wish is rounded up to the next one, so a handful of
/// copies cover every screen.
const WIDTHS: [u32; 8] = [32, 160, 240, 360, 480, 720, 960, 1280];

pub fn bucket(w: u32) -> u32 {
    WIDTHS.iter().copied().find(|&b| b >= w).unwrap_or(1280)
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

pub async fn sized_images(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let (Some(name), Some(w)) = (path.strip_prefix("/images/"), wanted_width(req.uri().query())) else {
        return next.run(req).await;
    };
    let name = percent_decode(name);
    let Some(rel) = safe_name(&name) else {
        return next.run(req).await;
    };
    match make(&state.config.images_dir(), &rel, bucket(w)).await {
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

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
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
    let webp = dir.join(rel).with_extension("webp");
    let jpg = dir.join(rel).with_extension("jpg");
    // Made before (and not older than the original).
    let src_time = tokio::fs::metadata(&src).await.ok()?.modified().ok();
    for (p, kind) in [(&webp, "image/webp"), (&jpg, "image/jpeg")] {
        if let Ok(m) = tokio::fs::metadata(p).await {
            if src_time.is_none() || m.modified().ok() >= src_time {
                return Some((tokio::fs::read(p).await.ok()?, kind));
            }
        }
    }
    let _permit = gate().acquire().await.ok()?;
    tokio::fs::create_dir_all(webp.parent()?).await.ok()?;
    let use_webp = !NO_WEBP.load(std::sync::atomic::Ordering::Relaxed);
    if use_webp {
        if let Some(b) = run(&src, &webp, w, true).await {
            return Some((b, "image/webp"));
        }
        NO_WEBP.store(true, std::sync::atomic::Ordering::Relaxed);
        tracing::info!("ffmpeg made no WebP picture; using JPEG for smaller pictures");
    }
    run(&src, &jpg, w, false).await.map(|b| (b, "image/jpeg"))
}

async fn run(src: &Path, out: &Path, w: u32, webp: bool) -> Option<Vec<u8>> {
    let tmp = out.with_extension(if webp { "tmp.webp" } else { "tmp.jpg" });
    let scale = format!("scale='min({w},iw)':-2:flags=lanczos");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(src)
        .args(["-vf", &scale, "-frames:v", "1"]);
    if webp {
        // The tiny blur copy can be rough; the rest stays sharp.
        let q = if w <= 32 { "40" } else { "78" };
        cmd.args(["-c:v", "libwebp", "-quality", q, "-compression_level", "4"]);
    } else {
        cmd.args(["-c:v", "mjpeg", "-q:v", if w <= 32 { "8" } else { "4" }]);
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
        assert_eq!(bucket(300), 360);
        assert_eq!(bucket(360), 360);
        assert_eq!(bucket(5000), 1280);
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
    }
}
