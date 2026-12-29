//! Little pictures for the timeline: while someone drags (or a TV
//! remote fast-forwards), the apps show where they would land.
//!
//! Like Jellyfin's trickplay: one picture every ten seconds, 320 wide,
//! put together in sheets of 10 × 10. Only key frames are decoded, so a
//! two-hour film takes well under a minute. Made in the background, one
//! file at a time; a film someone is watching goes first.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use axum::extract::{Path as UrlPath, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::Notify;

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;
use crate::processing::probe;

pub const INTERVAL: f64 = 10.0;
pub const WIDTH: u32 = 320;
pub const COLS: u32 = 10;
pub const ROWS: u32 = 10;
/// Bump to make every sheet again after the method changes.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Meta {
    pub version: u32,
    pub interval: f64,
    pub width: u32,
    pub height: u32,
    pub cols: u32,
    pub rows: u32,
    /// Pictures in all, the first at 0 s.
    pub count: u32,
    pub sheets: u32,
    /// Size of the file they were made from; a new file means new pictures.
    pub source_size: u64,
}

#[derive(Serialize)]
struct Answer {
    ready: bool,
    #[serde(flatten)]
    meta: Option<Meta>,
}

static WANTED: LazyLock<Mutex<VecDeque<(String, i64)>>> = LazyLock::new(Default::default);
static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/thumbs/{kind}/{id}", get(meta))
        .route("/api/thumbs/{kind}/{id}/{n}", get(sheet))
}

fn dir_for(s: &AppState, kind: &str, id: i64) -> PathBuf {
    s.config
        .data_dir
        .join("thumbs")
        .join(format!("{kind}-{id}"))
}

fn read_meta(dir: &Path) -> Option<Meta> {
    let m: Meta = serde_json::from_slice(&std::fs::read(dir.join("meta.json")).ok()?).ok()?;
    (m.version == VERSION).then_some(m)
}

async fn path_of(s: &AppState, kind: &str, id: i64) -> Result<String, ApiError> {
    let sql = match kind {
        "movie" => "SELECT path FROM movies WHERE id = ? AND missing = 0",
        "episode" => "SELECT path FROM episodes WHERE id = ? AND missing = 0",
        _ => return Err(ApiError::NotFound),
    };
    let row: Option<(String,)> = sqlx::query_as(sql).bind(id).fetch_optional(&s.db).await?;
    row.map(|r| r.0).ok_or(ApiError::NotFound)
}

fn fresh(meta: &Meta, path: &str) -> bool {
    std::fs::metadata(path)
        .map(|m| m.len() == meta.source_size)
        .unwrap_or(true)
}

fn same_length(m: &Meta, duration: f64) -> bool {
    duration > 0.0 && ((duration / m.interval).floor() as i64 + 1 - m.count as i64).abs() <= 1
}

async fn meta(
    State(s): State<AppState>,
    CurrentUser(_, _): CurrentUser,
    UrlPath((kind, id)): UrlPath<(String, i64)>,
) -> Result<Json<Answer>, ApiError> {
    let path = path_of(&s, &kind, id).await?;
    let dir = dir_for(&s, &kind, id);
    let made = read_meta(&dir);
    if let Some(m) = made.as_ref().filter(|m| fresh(m, &path)) {
        return Ok(Json(Answer {
            ready: true,
            meta: Some(m.clone()),
        }));
    }
    // Not made yet: this one goes to the front of the line.
    {
        let mut w = WANTED.lock().unwrap();
        w.retain(|(k, i)| !(k == &kind && *i == id));
        w.push_front((kind, id));
    }
    WAKE.notify_one();
    // The film was converted or got other subtitles: the old file's pictures
    // are still right if it is just as long, and do until the new are there.
    if let Some(m) = made
        && let Ok(p) = probe::probe(&path).await
        && same_length(&m, p.duration().unwrap_or(0.0))
    {
        return Ok(Json(Answer { ready: true, meta: Some(m) }));
    }
    Ok(Json(Answer {
        ready: false,
        meta: None,
    }))
}

async fn sheet(
    State(s): State<AppState>,
    CurrentUser(_, _): CurrentUser,
    UrlPath((kind, id, n)): UrlPath<(String, i64, u32)>,
) -> Result<impl IntoResponse, ApiError> {
    if kind != "movie" && kind != "episode" {
        return Err(ApiError::NotFound);
    }
    let file = dir_for(&s, &kind, id).join(format!("sheet-{:03}.jpg", n + 1));
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|_| ApiError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=86400"),
        ],
        bytes,
    ))
}

/// Makes the sheets for one file into `dir`.
pub async fn make(path: &str, dir: &Path) -> anyhow::Result<Meta> {
    let p = probe::probe(path).await?;
    let v = p
        .video()
        .ok_or_else(|| anyhow::anyhow!("no picture in the file"))?;
    let (w, h) = (v.width.unwrap_or(16) as f64, v.height.unwrap_or(9) as f64);
    let height = ((WIDTH as f64 * h / w / 2.0).round() as u32 * 2).max(2);
    let duration = p.duration().unwrap_or(0.0);
    if duration <= 0.0 {
        anyhow::bail!("the file has no length");
    }
    let tmp = dir.with_extension("tmp");
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    tokio::fs::create_dir_all(&tmp).await?;
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-skip_frame",
            "nokey",
            "-i",
        ])
        .arg(path)
        .args(["-map", "0:v:0", "-an", "-sn", "-dn", "-threads", "2", "-vf"])
        .arg(format!(
            "fps=1/{INTERVAL},scale={WIDTH}:{height},tile={COLS}x{ROWS}"
        ))
        .args(["-q:v", "5"])
        .arg(tmp.join("sheet-%03d.jpg"))
        .kill_on_drop(true)
        .output()
        .await?;
    if !out.status.success() {
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        anyhow::bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let mut sheets = 0;
    while tmp.join(format!("sheet-{:03}.jpg", sheets + 1)).exists() {
        sheets += 1;
    }
    let count = ((duration / INTERVAL).floor() as u32 + 1).min(sheets * COLS * ROWS);
    let meta = Meta {
        version: VERSION,
        interval: INTERVAL,
        width: WIDTH,
        height,
        cols: COLS,
        rows: ROWS,
        count,
        sheets,
        source_size: std::fs::metadata(path)?.len(),
    };
    tokio::fs::write(tmp.join("meta.json"), serde_json::to_vec(&meta)?).await?;
    let _ = tokio::fs::remove_dir_all(dir).await;
    tokio::fs::rename(&tmp, dir).await?;
    Ok(meta)
}

/// The next file to do: one someone asked for, else the newest file
/// that has no pictures yet.
async fn next(s: &AppState) -> anyhow::Result<Option<(String, i64, String, i64)>> {
    loop {
        let Some((kind, id)) = WANTED.lock().unwrap().pop_front() else {
            break;
        };
        if let Ok(path) = path_of(s, &kind, id).await {
            return Ok(Some((kind, id, path, 0)));
        }
    }
    // Sizes from the last library scan: no need to wake the disks for files
    // that haven't changed.
    let all: Vec<(String, i64, String, i64)> = sqlx::query_as(
        "SELECT 'movie', id, path, COALESCE(size_bytes, 0) FROM movies WHERE missing = 0 \
         UNION ALL SELECT 'episode', id, path, COALESCE(size_bytes, 0) FROM episodes WHERE missing = 0 \
         ORDER BY 2 DESC",
    )
    .fetch_all(&s.db)
    .await?;
    let failed = FAILED.lock().unwrap().clone();
    for (kind, id, path, size) in all {
        let key = (kind, id);
        if failed.get(&key) == Some(&size) || DONE.lock().unwrap().get(&key) == Some(&size) {
            continue;
        }
        match read_meta(&dir_for(s, &key.0, id)) {
            Some(m) if m.source_size == size as u64 || fresh(&m, &path) => {
                DONE.lock().unwrap().insert(key, size);
            }
            _ => return Ok(Some((key.0, id, path, size))),
        }
    }
    Ok(None)
}

/// Files with their pictures in place, and the size the library scan had
/// for them at the time. Looked at again when that changes.
static DONE: LazyLock<Mutex<HashMap<(String, i64), i64>>> = LazyLock::new(Default::default);

/// Files ffmpeg couldn't read, with their size then: not tried again until
/// the file is replaced or the server restarts.
static FAILED: LazyLock<Mutex<HashMap<(String, i64), i64>>> = LazyLock::new(Default::default);

pub async fn run_forever(s: AppState) {
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let mut made = 0u32;
    loop {
        match next(&s).await {
            Ok(Some((kind, id, path, size))) => {
                let dir = dir_for(&s, &kind, id);
                match make(&path, &dir).await {
                    Ok(_) => made += 1,
                    Err(e) => {
                        tracing::warn!("timeline pictures for {path}: {e:#}");
                        FAILED.lock().unwrap().insert((kind, id), size);
                    }
                }
                // Leave room for everything else the server does.
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            Ok(None) => {
                if made > 0 {
                    tracing::info!("timeline pictures made for {made} files");
                    made = 0;
                }
                let _ = tokio::time::timeout(std::time::Duration::from_secs(600), WAKE.notified())
                    .await;
            }
            Err(e) => {
                tracing::warn!("timeline pictures: {e:#}");
                tokio::time::sleep(std::time::Duration::from_secs(600)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_pictures_only_for_a_film_as_long() {
        let m = Meta { version: 1, interval: 10.0, width: 320, height: 180, cols: 10, rows: 10, count: 1369, sheets: 14, source_size: 1 };
        assert!(same_length(&m, 13689.99));
        assert!(!same_length(&m, 10680.0));
        assert!(!same_length(&m, 0.0));
    }

    #[tokio::test]
    async fn makes_sheets() {
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("in.mkv");
        let ok = std::process::Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=640x272:rate=10",
                "-t",
                "35",
                "-g",
                "20",
            ])
            .arg(&src)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let dir = tmp.path().join("thumbs");
        let m = make(src.to_str().unwrap(), &dir).await.unwrap();
        assert_eq!(m.count, 4);
        assert_eq!(m.sheets, 1);
        assert_eq!(m.height, 136);
        assert!(dir.join("sheet-001.jpg").exists());
        assert_eq!(read_meta(&dir), Some(m));
    }
}
