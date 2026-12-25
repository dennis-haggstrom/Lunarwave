//! The moving Home picture: a short, silent clip from the film itself
//! (up to 1440p H.264, from a fifth of the way in), made once in the background
//! and kept in data/previews.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use tokio::process::Command;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;

const SECONDS: f64 = 14.0;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/movies/{id}/preview", get(preview))
}

static MAKING: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);
/// Films it didn't work for: not tried again until the server restarts.
static FAILED: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);
/// One clip at a time.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn file(s: &AppState, id: i64) -> PathBuf {
    s.config.data_dir.join("previews").join(name(id))
}

/// "b": sharper than the first clips (720p, squeezed hard), which are cleared
/// away as these are made.
pub fn name(id: i64) -> String {
    format!("{id}b.mp4")
}

/// The clip, or 202 while it is being made (ask again later).
async fn preview(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let row: Option<(String, Option<i64>)> = sqlx::query_as(
        "SELECT m.path, m.runtime_min FROM movies m JOIN users u ON u.id = ? WHERE m.id = ? AND m.missing = 0 \
         AND (u.max_age IS NULL OR (m.age IS NOT NULL AND m.age <= u.max_age))",
    )
    .bind(u.id)
    .bind(id)
    .fetch_optional(&s.db)
    .await?;
    let (path, runtime) = row.ok_or(ApiError::NotFound)?;
    let out = file(&s, id);
    if let Ok(bytes) = tokio::fs::read(&out).await {
        return Ok(([(header::CONTENT_TYPE, "video/mp4"), (header::CACHE_CONTROL, "private, max-age=604800")], bytes).into_response());
    }
    if FAILED.lock().unwrap().contains(&id) {
        return Err(ApiError::NotFound);
    }
    if MAKING.lock().unwrap().insert(id) {
        let s = s.clone();
        tokio::spawn(async move {
            let _turn = TURN.lock().await;
            // The file's own length; TMDB's may be of another cut, or missing.
            let secs = match crate::processing::probe::probe(&path).await.ok().and_then(|p| p.duration()) {
                Some(d) => d,
                None => runtime.unwrap_or(50) as f64 * 60.0,
            };
            let start = secs * 0.2;
            if let Err(e) = make(&s, &path, start, &out).await {
                tracing::warn!("preview for film {id}: {e:#}");
                FAILED.lock().unwrap().insert(id);
            }
            let _ = tokio::fs::remove_file(out.with_file_name(format!("{id}.mp4"))).await;
            MAKING.lock().unwrap().remove(&id);
        });
    }
    Ok(StatusCode::ACCEPTED.into_response())
}

async fn make(s: &AppState, path: &str, start: f64, out: &std::path::Path) -> anyhow::Result<()> {
    tokio::fs::create_dir_all(out.parent().unwrap_or(out)).await?;
    let tmp = out.with_extension("part");
    let info = crate::media::video_info(path).await;
    let hdr = info.hdr;
    // Never bigger than the film. By its width: many have no bars in the file.
    let height = if info.width.is_some_and(|w| w > 1920) { 1440.min(info.height.unwrap_or(1440)) } else { 1080.min(info.height.unwrap_or(1080)) };
    let q = crate::media::ConvertQuery {
        height: Some(height),
        start: Some(start),
        audio: None,
        channels: None,
        night: None,
        format: Some("mp4".into()),
        video: None,
        burn: None,
        length: Some(SECONDS),
    };
    let hw = crate::media::hardware(&s.config);
    for tonemap in if hdr { vec![true, false] } else { vec![false] } {
        let f = std::fs::File::create(&tmp)?;
        let mut cmd = crate::media::convert_cmd(&s.config, path, &q, height, "20000k", hw, tonemap);
        cmd.stdout(Stdio::from(f)).stderr(Stdio::null()).kill_on_drop(true);
        let st = tokio::time::timeout(std::time::Duration::from_secs(180), cmd.status()).await??;
        let size = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
        if st.success() && size > 50_000 {
            return finish(&tmp, out).await;
        }
    }
    let _ = tokio::fs::remove_file(&tmp).await;
    anyhow::bail!("ffmpeg could not make it")
}

/// Silent, without the black bars many films carry in the picture, and
/// with its index first so it starts at once.
async fn finish(tmp: &std::path::Path, out: &std::path::Path) -> anyhow::Result<()> {
    let look = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(tmp)
        .args(["-an", "-vf", "cropdetect=limit=24:round=2:reset=0", "-f", "null", "-"])
        .kill_on_drop(true)
        .output()
        .await?;
    let crop = last_crop(&String::from_utf8_lossy(&look.stderr));
    let done = out.with_extension("done");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"]).arg(tmp).arg("-an");
    match crop {
        Some(c) => cmd.args(["-vf", &c, "-c:v", "libx264", "-preset", "faster", "-crf", "21", "-maxrate", "14000k", "-bufsize", "14000k", "-pix_fmt", "yuv420p"]),
        None => cmd.args(["-c:v", "libx264", "-preset", "faster", "-crf", "21", "-maxrate", "14000k", "-bufsize", "14000k", "-pix_fmt", "yuv420p"]),
    };
    cmd.args(["-movflags", "+faststart", "-f", "mp4"]).arg(&done).kill_on_drop(true);
    let ok = cmd.status().await?.success();
    let _ = tokio::fs::remove_file(tmp).await;
    if !ok {
        let _ = tokio::fs::remove_file(&done).await;
        anyhow::bail!("could not finish the clip");
    }
    tokio::fs::rename(&done, out).await?;
    Ok(())
}

/// The last "crop=w:h:x:y" of cropdetect, when it takes off a real bar
/// (not a dark scene: at least half the picture must be left).
fn last_crop(log: &str) -> Option<String> {
    let mut size = None;
    for l in log.lines().filter(|l| l.contains("Video:")) {
        size = size.or_else(|| {
            l.split([' ', ',']).find_map(|w| {
                let (a, b) = w.split_once('x')?;
                Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?))
            })
        });
    }
    let (w, h) = size.filter(|(w, h)| *w > 16.0 && *h > 16.0)?;
    let c = log.rsplit("crop=").next()?.split_whitespace().next()?;
    let n: Vec<f64> = c.split(':').filter_map(|x| x.parse().ok()).collect();
    let [cw, ch, _, _] = n[..] else { return None };
    let (rw, rh) = (cw / w, ch / h);
    (rw > 0.7 && rh > 0.5 && (rw < 0.98 || rh < 0.98)).then(|| format!("crop={c}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn crop_only_for_real_bars() {
        let head = "  Stream #0:0: Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1280x720, 2500 kb/s\n";
        let f = |c: &str| super::last_crop(&format!("{head}[x] t:1 crop=2:2:0:0\n[x] t:2 limit:24 {c}\n"));
        assert_eq!(f("crop=1280:534:0:92").as_deref(), Some("crop=1280:534:0:92"));
        assert_eq!(f("crop=1280:720:0:0"), None);
        assert_eq!(f("crop=300:100:20:40"), None);
        assert_eq!(super::last_crop("nothing"), None);
    }
}
