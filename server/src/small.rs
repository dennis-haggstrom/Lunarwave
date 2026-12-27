//! Smaller copies of films and episodes for phones: 1080p in H.264 with
//! stereo sound and the text subtitles inside, about 2 GB an hour.
//!
//! The phone asks for the copy like for any file. Until it is made the
//! answer is "come back in so many seconds", which Android's download
//! manager does by itself, also with the app closed. One copy is made at a
//! time, and it is thrown away a few days after it was last fetched.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;
use crate::media::{self, ConvertQuery};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/sizes", get(sizes))
        .route("/api/movies/{id}/small", get(film))
        .route("/api/episodes/{id}/small", get(episode))
}

const HEIGHT: u32 = 1080;
const PICTURE: &str = "4000k";
/// Bytes a second at most: the picture and the sound.
const RATE: f64 = (4_000_000.0 + 192_000.0) / 8.0;
/// How long a copy stays after it was last fetched.
const KEPT: Duration = Duration::from_secs(3 * 86_400);
/// Left free on the disk with the server's own data, always.
const SPARE: u64 = 5_000_000_000;

fn about(secs: f64) -> u64 {
    (secs * RATE) as u64
}

// ---------- how big ----------

#[derive(Deserialize)]
struct Which {
    movie: Option<i64>,
    show: Option<i64>,
}

#[derive(Serialize)]
struct Size {
    id: i64,
    /// As it is on the server.
    bytes: i64,
    /// About how big the smaller copy gets; none where it isn't worth it, or
    /// when the server has no room to make one.
    small: Option<u64>,
}

/// The sizes of a film, or of every episode of a show, before downloading.
async fn sizes(State(s): State<AppState>, _: CurrentUser, Query(q): Query<Which>) -> Result<Json<Vec<Size>>, ApiError> {
    let (sql, id) = match (q.movie, q.show) {
        (Some(id), _) => ("SELECT id, size_bytes, runtime_min FROM movies WHERE id = ? AND missing = 0", id),
        (_, Some(id)) => ("SELECT id, size_bytes, runtime_min FROM episodes WHERE show_id = ? AND missing = 0", id),
        _ => return Err(ApiError::NotFound),
    };
    let rows: Vec<(i64, i64, Option<i64>)> = sqlx::query_as(sql).bind(id).fetch_all(&s.db).await?;
    let free = crate::api_admin::disk(&s.config.data_dir).await.map_or(u64::MAX, |d| d.1);
    Ok(Json(
        rows.into_iter()
            .map(|(id, bytes, minutes)| {
                let small = minutes.filter(|m| *m > 0).map(|m| about(m as f64 * 60.0));
                Size { id, bytes, small: small.filter(|x| (*x as f64) * 1.4 < bytes as f64 && x + SPARE < free) }
            })
            .collect(),
    ))
}

// ---------- making one ----------

struct Making {
    secs: f64,
    /// Seconds of the film done; None while it waits for its turn.
    done: Option<f64>,
    since: Instant,
    failed: Option<Instant>,
    /// Its place in the line.
    nr: u64,
}

static JOBS: LazyLock<Mutex<HashMap<PathBuf, Making>>> = LazyLock::new(Default::default);

/// How long until the copy is there: everything before it in the line, at
/// the speed of the one being made (four times playing, until that is known).
fn wait_for(jobs: &HashMap<PathBuf, Making>, target: &FsPath) -> Duration {
    let Some(me) = jobs.get(target) else { return Duration::from_secs(60) };
    let ahead: Vec<&Making> = jobs.values().filter(|j| j.failed.is_none() && j.nr <= me.nr).collect();
    let speed = ahead
        .iter()
        .find_map(|j| j.done.filter(|d| *d > 60.0).map(|d| d / j.since.elapsed().as_secs_f64().max(1.0)))
        .unwrap_or(4.0)
        .max(0.2);
    let left: f64 = ahead.iter().map(|j| (j.secs - j.done.unwrap_or(0.0)).max(0.0)).sum();
    // Rather a little late: Android gives up after five tries in vain.
    Duration::from_secs_f64((left / speed * 1.25 + 30.0).clamp(60.0, 6.0 * 3600.0))
}

async fn film(State(s): State<AppState>, _: CurrentUser, Path(id): Path<i64>, req: Request) -> Result<Response, ApiError> {
    let path = crate::api::movie_path(&s, id).await?;
    hand_out(&s, path, req).await
}

async fn episode(State(s): State<AppState>, _: CurrentUser, Path(id): Path<i64>, req: Request) -> Result<Response, ApiError> {
    let path = crate::api_shows::path_of(&s, id).await?;
    hand_out(&s, path, req).await
}

/// Where the copy of that file is kept. Another file (an upgrade) has
/// another copy.
async fn target_for(s: &AppState, path: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, crate::processing::stamp(FsPath::new(path)).await, HEIGHT, PICTURE).hash(&mut h);
    s.config.data_dir.join("small").join(format!("{:016x}.mkv", h.finish()))
}

async fn hand_out(s: &AppState, path: String, req: Request) -> Result<Response, ApiError> {
    let target = target_for(s, &path).await;
    if tokio::fs::metadata(&target).await.is_ok() {
        // It was wanted now: keep it some more days.
        let t = target.clone();
        let _ = tokio::task::spawn_blocking(move || std::fs::File::options().append(true).open(t).and_then(|f| f.set_modified(SystemTime::now()))).await;
        return media::direct(target.to_string_lossy().into_owned(), req).await;
    }
    let known = {
        let mut jobs = JOBS.lock().unwrap();
        // One that failed is tried again, but not at once.
        if jobs.get(&target).is_some_and(|j| j.failed.is_some_and(|t| t.elapsed() > Duration::from_secs(600))) {
            jobs.remove(&target);
        }
        match jobs.get(&target) {
            Some(j) if j.failed.is_some() => return Err(ApiError::BadRequest("the smaller copy could not be made".into())),
            Some(_) => true,
            None if jobs.len() >= 200 => return Err(ApiError::BadRequest("too many smaller copies are waiting, try again later".into())),
            None => false,
        }
    };
    if !known {
        let secs = media::length(&path).await.ok_or_else(|| ApiError::BadRequest("the smaller copy could not be made".into()))?;
        static NR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nr = NR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let fresh = {
            let mut jobs = JOBS.lock().unwrap();
            // It may have been finished since the look above: a job is taken
            // off the list only once its file is in place.
            let fresh = !jobs.contains_key(&target) && !target.exists();
            if fresh {
                jobs.insert(target.clone(), Making { secs, done: None, since: Instant::now(), failed: None, nr });
            }
            fresh
        };
        if fresh {
            tokio::spawn(make(s.clone(), path, target.clone(), secs));
        }
    }
    let wait = wait_for(&JOBS.lock().unwrap(), &target);
    Ok((StatusCode::SERVICE_UNAVAILABLE, [(header::RETRY_AFTER, wait.as_secs().to_string())], "the smaller copy is being made").into_response())
}

async fn make(s: AppState, path: String, target: PathBuf, secs: f64) {
    static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let Ok(_one) = ONE.acquire().await else { return };
    if let Some(j) = JOBS.lock().unwrap().get_mut(&target) {
        j.done = Some(0.0);
        j.since = Instant::now();
    }
    let dir = target.parent().unwrap_or(FsPath::new("/")).to_path_buf();
    let _ = tokio::fs::create_dir_all(&dir).await;
    clear_old(&dir).await;
    let part = target.with_extension("part.mkv");
    let made = write(&s, &path, &part, &target, secs).await;
    let made = match made {
        Ok(()) => tokio::fs::rename(&part, &target).await.map_err(anyhow::Error::from),
        Err(e) => Err(e),
    };
    let mut failed = false;
    if let Err(e) = made {
        tracing::warn!("smaller copy of {path}: {e:#}");
        let _ = tokio::fs::remove_file(&part).await;
        failed = true;
    }
    let mut jobs = JOBS.lock().unwrap();
    match jobs.get_mut(&target) {
        Some(j) if failed => j.failed = Some(Instant::now()),
        _ => {
            jobs.remove(&target);
        }
    }
}

/// Copies nobody fetched for some days, and what an interrupted one left.
async fn clear_old(dir: &FsPath) {
    let dir = dir.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || {
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            // Only one is made at a time, and it hasn't begun: no part is in use.
            let part = f.file_name().to_string_lossy().contains(".part.");
            let old = f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > KEPT));
            if part || old {
                let _ = std::fs::remove_file(f.path());
            }
        }
    })
    .await;
}

/// For [clear_old] when nothing new is asked for.
pub async fn clear_forever(s: AppState) {
    loop {
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        let making = JOBS.lock().unwrap().values().any(|j| j.failed.is_none());
        if !making {
            clear_old(&s.config.data_dir.join("small")).await;
        }
    }
}

async fn write(s: &AppState, path: &str, part: &FsPath, target: &FsPath, secs: f64) -> anyhow::Result<()> {
    if let Some((_, free)) = crate::api_admin::disk(part.parent().unwrap_or(FsPath::new("/"))).await {
        anyhow::ensure!(free > about(secs) + SPARE, "not enough room for it in the server's own folder");
    }
    // The text subtitles: those inside, and those next to the film (as UTF-8).
    let mut beside: Vec<PathBuf> = Vec::new();
    let mut subs: Vec<(String, crate::subtitles::Subtitle)> = Vec::new();
    for sub in media::subtitle_list(path).await {
        if let Some(n) = sub.stream {
            subs.push((format!("0:s:{n}"), sub));
        } else if let Ok(b) = tokio::fs::read(&sub.path).await {
            let copy = part.with_extension(format!("part.{}.{}", beside.len(), sub.format));
            tokio::fs::write(&copy, crate::subfix::as_utf8(b)).await?;
            beside.push(copy);
            subs.push((format!("{}:0", beside.len()), sub));
        }
    }
    let q = ConvertQuery { height: Some(HEIGHT), start: None, audio: None, channels: Some(2), format: None, video: None, burn: None, night: None, length: None };
    let hw = media::hardware(&s.config);
    let hdr = media::video_info(path).await.hdr;
    let mut last = Err(anyhow::anyhow!("ffmpeg could not convert this file"));
    for tonemap in if hdr { vec![true, false] } else { vec![false] } {
        let mut cmd = media::picture_cmd(&s.config, path, &beside, &q, HEIGHT, PICTURE, hw, tonemap);
        cmd.args(["-map", "0:a?", "-c:a", "aac", "-ac", "2", "-b:a", "192k"]);
        for (i, (from, sub)) in subs.iter().enumerate() {
            cmd.args(["-map", from.as_str()]);
            if let Some(l) = &sub.language {
                cmd.args([format!("-metadata:s:s:{i}"), format!("language={l}")]);
            }
            cmd.args([format!("-disposition:s:{i}"), if sub.forced { "forced" } else { "0" }.to_string()]);
        }
        cmd.args(["-c:s", "srt", "-map_chapters", "0", "-progress", "pipe:1", "-stats_period", "2", "-y"]).arg(part);
        last = run(cmd, target).await;
        if last.is_ok() {
            break;
        }
    }
    for f in &beside {
        let _ = tokio::fs::remove_file(f).await;
    }
    last?;
    let got = media::length(&part.to_string_lossy()).await.unwrap_or(0.0);
    anyhow::ensure!((got - secs).abs() <= (secs * 0.01).max(5.0), "the copy is {got:.0} s long, the original {secs:.0} s");
    Ok(())
}

async fn run(mut cmd: tokio::process::Command, target: &FsPath) -> anyhow::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    let mut child = cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true).spawn()?;
    let mut err = child.stderr.take().expect("piped");
    let errors = tokio::spawn(async move {
        let mut t = Vec::new();
        let _ = err.read_to_end(&mut t).await;
        String::from_utf8_lossy(&t).into_owned()
    });
    let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        if let Some(us) = l.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
            if let Some(j) = JOBS.lock().unwrap().get_mut(target) {
                j.done = Some(us / 1e6);
            }
        }
    }
    let status = child.wait().await?;
    let errors = errors.await.unwrap_or_default();
    anyhow::ensure!(status.success(), "ffmpeg failed: {}", errors.lines().last().unwrap_or("no message"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_counts_what_is_before() {
        let job = |secs, done, nr| Making { secs, done, since: Instant::now() - Duration::from_secs(100), failed: None, nr };
        let mut jobs = HashMap::new();
        jobs.insert(PathBuf::from("a"), job(1000.0, Some(500.0), 0)); // five times playing
        jobs.insert(PathBuf::from("b"), job(1000.0, None, 1));
        jobs.insert(PathBuf::from("c"), job(9000.0, None, 2));
        let secs = |p: &str| wait_for(&jobs, FsPath::new(p)).as_secs();
        assert_eq!(secs("a"), 155); // 500 s left at 5×, and a quarter
        assert_eq!(secs("b"), 405);
    }
}
