//! Processing: what FileFlows did, inside Lunarwave. Libraries are
//! watched folders; each new or changed video there becomes a job that
//! runs the library's flow. One job runs at a time (it uses the GPU).
//! The new file is written next to the original, checked, and only then
//! swapped in; the original goes to the recycle bin (if one is set).

pub mod api;
pub mod audio_check;
pub mod boxes;
pub mod dolby;
pub mod flows;
pub mod listen;
pub mod probe;
mod quality;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, Notify};

use crate::{AppState, now};
use flows::{AudioOut, Flow, Plan, VideoOut};

/// The job running now, as the Processing page shows it.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Live {
    pub job_id: i64,
    pub path: String,
    pub percent: f64,
    pub fps: Option<f64>,
    pub speed: Option<f64>,
    pub eta_secs: Option<f64>,
    pub step: String,
    /// The steps of this job in order (the flows it goes through, then
    /// convert, check, replace and import), and which one it is on.
    pub stages: Vec<String>,
    pub stage: usize,
    /// It is writing a new file (and so needs room for it).
    #[serde(skip)]
    pub converting: bool,
}

#[derive(Default)]
pub struct Engine {
    /// The jobs running now (as many as the "at once" setting allows).
    pub live: Mutex<Vec<Live>>,
    pub wake: Notify,
    /// Running jobs the Admin has asked to stop.
    pub cancel: std::sync::Mutex<std::collections::HashSet<i64>>,
}

impl Engine {
    pub fn stop(&self, id: i64) {
        self.cancel.lock().unwrap().insert(id);
    }
    fn stopping(&self, id: i64) -> bool {
        self.cancel.lock().unwrap().contains(&id)
    }
}

/// How many files are converted at the same time (setting, 1 to 4; 2 if unset).
pub async fn workers(s: &AppState) -> usize {
    let v: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = 'processing_workers'")
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten();
    v.and_then(|(v,)| v.parse::<usize>().ok())
        .unwrap_or(2)
        .clamp(1, 4)
}

pub type Shared = Arc<Engine>;

// ---------- flows and libraries in the database ----------

pub async fn load_flows(db: &sqlx::SqlitePool) -> anyhow::Result<Vec<Flow>> {
    let rows: Vec<(i64, String, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, name, description, steps, graph FROM flows ORDER BY id")
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, description, steps, graph)| {
            let steps: Vec<flows::Step> = serde_json::from_str(&steps).unwrap_or_default();
            // Always hand out boxes and wires; old step lists are drawn as one.
            let graph = graph
                .and_then(|g| serde_json::from_str::<flows::Graph>(&g).ok())
                .filter(|g| !g.nodes.is_empty())
                .unwrap_or_else(|| flows::Graph::from_steps(&steps));
            Flow {
                id,
                name,
                description,
                steps,
                graph,
            }
        })
        .collect())
}

/// Puts the HEVC flow beside the others, once: removed, it stays away.
pub async fn add_hevc_flow(db: &sqlx::SqlitePool) -> anyhow::Result<()> {
    let f = flows::hevc_dolby();
    let mut t = db.begin().await?;
    let new = sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('hevc_flow_added', '1')").execute(&mut *t).await?;
    if new.rows_affected() > 0 {
        sqlx::query("INSERT INTO flows (name, description, steps, graph, updated_at) VALUES (?, ?, '[]', ?, ?)")
            .bind(&f.name)
            .bind(&f.description)
            .bind(serde_json::to_string(&f.graph)?)
            .bind(now())
            .execute(&mut *t)
            .await?;
    }
    // The flow's own words follow what its box does now.
    sqlx::query("UPDATE flows SET description = ? WHERE description = ?").bind(&f.description).bind(flows::HEVC_DOLBY_415).execute(&mut *t).await?;
    // Once: Dolby Digital Plus alone, instead of TrueHD beside Opus.
    let old = sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('hevc_flow_no_opus', '1')").execute(&mut *t).await?;
    if old.rows_affected() > 0 {
        let rows: Vec<(i64, String, Option<String>)> = sqlx::query_as("SELECT id, description, graph FROM flows WHERE name = ? OR description = ?")
            .bind(&f.name)
            .bind(flows::HEVC_DOLBY_366)
            .fetch_all(&mut *t)
            .await?;
        for (id, words, graph) in rows {
            let Some(mut graph) = graph.and_then(|g| serde_json::from_str::<flows::Graph>(&g).ok()) else { continue };
            if flows::without_opus(&mut graph) {
                let words = if words == flows::HEVC_DOLBY_366 { &f.description } else { &words };
                sqlx::query("UPDATE flows SET description = ?, graph = ?, updated_at = ? WHERE id = ?")
                    .bind(words)
                    .bind(serde_json::to_string(&graph)?)
                    .bind(now())
                    .bind(id)
                    .execute(&mut *t)
                    .await?;
            }
        }
    }
    t.commit().await?;
    Ok(())
}

/// The flow that goes by quality, once, as `add_hevc_flow`.
pub async fn add_quality_flow(db: &sqlx::SqlitePool) -> anyhow::Result<()> {
    let f = flows::hevc_quality();
    let mut t = db.begin().await?;
    let new = sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('quality_flow_added', '1')").execute(&mut *t).await?;
    if new.rows_affected() > 0 {
        sqlx::query("INSERT INTO flows (name, description, steps, graph, updated_at) VALUES (?, ?, '[]', ?, ?)")
            .bind(&f.name)
            .bind(&f.description)
            .bind(serde_json::to_string(&f.graph)?)
            .bind(now())
            .execute(&mut *t)
            .await?;
    }
    // Once: the slowest speed, in the flow of version 467 too.
    let slow = sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('quality_flow_slow', '1')").execute(&mut *t).await?;
    if slow.rows_affected() > 0 {
        let rows: Vec<(i64, Option<String>)> = sqlx::query_as("SELECT id, graph FROM flows WHERE name = ?").bind(&f.name).fetch_all(&mut *t).await?;
        for (id, graph) in rows {
            let Some(mut graph) = graph.and_then(|g| serde_json::from_str::<flows::Graph>(&g).ok()) else { continue };
            if flows::slowed(&mut graph) {
                sqlx::query("UPDATE flows SET graph = ?, updated_at = ? WHERE id = ?").bind(serde_json::to_string(&graph)?).bind(now()).bind(id).execute(&mut *t).await?;
            }
        }
    }
    t.commit().await?;
    Ok(())
}

/// The flow that tests the picture, once, as `add_hevc_flow`.
pub async fn add_tested_flow(db: &sqlx::SqlitePool) -> anyhow::Result<()> {
    let f = flows::hevc_tested();
    let mut t = db.begin().await?;
    let new = sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('tested_flow_added', '1')").execute(&mut *t).await?;
    if new.rows_affected() > 0 {
        sqlx::query("INSERT INTO flows (name, description, steps, graph, updated_at) VALUES (?, ?, '[]', ?, ?)")
            .bind(&f.name)
            .bind(&f.description)
            .bind(serde_json::to_string(&f.graph)?)
            .bind(now())
            .execute(&mut *t)
            .await?;
    }
    t.commit().await?;
    Ok(())
}

/// First start: Dennis's FileFlows flows, and libraries for the usual
/// folders, all switched off until he turns them on.
pub async fn seed(db: &sqlx::SqlitePool) -> anyhow::Result<()> {
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM flows")
        .fetch_one(db)
        .await?;
    if n > 0 {
        return Ok(());
    }
    let mut ids = [0i64; 3];
    for (i, name) in ["Router", "Convert to AV1 UHD", "Convert to AV1 FHD"]
        .iter()
        .enumerate()
    {
        ids[i] = sqlx::query("INSERT INTO flows (name, updated_at) VALUES (?, ?)")
            .bind(name)
            .bind(now())
            .execute(db)
            .await?
            .last_insert_rowid();
    }
    for f in flows::defaults(ids) {
        sqlx::query("UPDATE flows SET description = ?, steps = ? WHERE id = ?")
            .bind(&f.description)
            .bind(serde_json::to_string(&f.steps)?)
            .bind(f.id)
            .execute(db)
            .await?;
    }
    for (name, path, arr, arr_path) in [
        (
            "Downloads: films",
            "/media/downloads/movies",
            Some("radarr"),
            Some("/downloads/movies"),
        ),
        (
            "Downloads: shows",
            "/media/downloads/tv",
            Some("sonarr"),
            Some("/downloads/tv"),
        ),
        ("Films", "/media/movies", None, None),
        ("Shows", "/media/tv", None, None),
    ] {
        sqlx::query(
            "INSERT INTO libraries (name, path, flow_id, enabled, arr, arr_path, updated_at) VALUES (?, ?, ?, 0, ?, ?, ?)",
        )
        .bind(name)
        .bind(path)
        .bind(ids[0])
        .bind(arr)
        .bind(arr_path)
        .bind(now())
        .execute(db)
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize, serde::Deserialize)]
pub struct Library {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub flow_id: Option<i64>,
    pub enabled: bool,
    pub arr: Option<String>,
    pub arr_path: Option<String>,
    pub settle_min: i64,
}

pub async fn libraries(db: &sqlx::SqlitePool) -> anyhow::Result<Vec<Library>> {
    Ok(sqlx::query_as(
        "SELECT id, name, path, flow_id, enabled, arr, arr_path, settle_min FROM libraries ORDER BY id",
    )
    .fetch_all(db)
    .await?)
}

// ---------- finding work ----------

/// The library a file lies in, if any.
async fn library_of(s: &AppState, path: &str) -> Option<Library> {
    let all = libraries(&s.db).await.ok()?;
    all.into_iter().filter(|l| Path::new(path).starts_with(&l.path)).max_by_key(|l| l.path.len())
}

fn stamp_of(meta: &std::fs::Metadata) -> String {
    let m = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{}:{m}", meta.len())
}

/// Size and time of a file, to see whether it is still the same one.
pub(crate) async fn stamp(path: &Path) -> Option<String> {
    tokio::fs::metadata(path).await.ok().map(|m| stamp_of(&m))
}

/// Puts a file in the queue, unless it is there or being worked on already.
pub(crate) async fn queue(db: &sqlx::SqlitePool, library: Option<i64>, flow: Option<i64>, action: &str, path: &str) -> sqlx::Result<bool> {
    let r = sqlx::query(
        "INSERT INTO jobs (library_id, flow_id, action, path, created_at) SELECT ?1, ?2, ?3, ?4, ?5 \
         WHERE NOT EXISTS (SELECT 1 FROM jobs WHERE path = ?4 AND status IN ('queued', 'running'))",
    )
    .bind(library)
    .bind(flow)
    .bind(action)
    .bind(path)
    .bind(now())
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// The job that gives a finished film its Dolby Digital stereo track.
const ADD_STEREO: &str = "add_stereo";

/// Once: films and episodes that were made before the flow added a stereo
/// track get one. Their picture and other sound are copied as they are.
async fn add_missing_stereo(s: &AppState) -> anyhow::Result<()> {
    const KEY: &str = "dolby_stereo_added";
    let done: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ?").bind(KEY).fetch_optional(&s.db).await?;
    if done.is_some() {
        return Ok(());
    }
    let paths: Vec<(String,)> = sqlx::query_as("SELECT path FROM movies WHERE missing = 0 UNION SELECT path FROM episodes WHERE missing = 0").fetch_all(&s.db).await?;
    for (path,) in paths {
        let Ok(p) = probe::probe(&path).await else { continue };
        if flows::stereo_beside(&p, "eng", "English").is_some() && queue(&s.db, None, None, ADD_STEREO, &path).await? {
            s.processing.wake.notify_one();
        }
    }
    sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES (?, '1')").bind(KEY).execute(&s.db).await?;
    Ok(())
}

/// Looks through the enabled libraries and queues new or changed videos.
pub async fn find_work(s: &AppState) -> anyhow::Result<usize> {
    look_in(s, |_| true).await
}

/// Folders of the film and show library. New files there are announced by
/// Radarr, Sonarr and the library scan, so they needn't be searched as
/// often as a downloads folder.
fn in_library(c: &crate::Config, path: &str) -> bool {
    c.movie_dirs.iter().chain(&c.show_dirs).any(|r| Path::new(path).starts_with(r))
}

/// Something new came into the film or show library.
pub fn library_changed() {
    LOOK_SOON.store(true, Ordering::Relaxed);
}

static LOOK_SOON: AtomicBool = AtomicBool::new(true);

/// SABnzbd's name (in small letters) for a folder that it is still unpacking
/// to, or that it gave up on.
fn unpacking(folder: &str) -> bool {
    folder.starts_with("_unpack_") || folder.starts_with("_failed_")
}

/// Downloads that are done with and no longer there: the same film downloaded
/// again has the same name, size and date, and is new all the same.
async fn forget_gone(s: &AppState, lib: &Library) -> anyhow::Result<()> {
    let root = PathBuf::from(&lib.path);
    // Empty may also mean that the disk isn't there just now.
    if !std::fs::read_dir(&root).is_ok_and(|mut d| d.next().is_some()) {
        return Ok(());
    }
    let done: Vec<String> = sqlx::query_scalar("SELECT path FROM processed").fetch_all(&s.db).await?;
    let gone = tokio::task::spawn_blocking(move || {
        done.into_iter()
            .filter(|p| Path::new(p).starts_with(&root))
            .filter(|p| std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
            .collect::<Vec<_>>()
    })
    .await?;
    for path in gone {
        sqlx::query("DELETE FROM processed WHERE path = ?").bind(&path).execute(&s.db).await?;
        // Radarr/Sonarr may be asked about the next one, too.
        ask_again(|p| p == path || local_path(lib, p).is_some_and(|l| l == path));
    }
    Ok(())
}

async fn look_in(s: &AppState, wanted: impl Fn(&Library) -> bool) -> anyhow::Result<usize> {
    let mut added = 0;
    for lib in libraries(&s.db).await? {
        if !wanted(&lib) {
            continue;
        }
        if !lib.enabled || lib.flow_id.is_none() {
            continue;
        }
        let root = PathBuf::from(&lib.path);
        if !root.is_dir() {
            tracing::warn!(
                "processing: library {} ({}) is not there",
                lib.name,
                lib.path
            );
            continue;
        }
        if !in_library(&s.config, &lib.path) {
            forget_gone(s, &lib).await?;
        }
        let settle = std::time::Duration::from_secs(lib.settle_min.max(0) as u64 * 60);
        let takes = boxes::takes(&s.db, lib.flow_id).await;
        if takes == boxes::Takes::Nothing {
            continue;
        }
        let files = tokio::task::spawn_blocking(move || {
            if takes == boxes::Takes::Folders {
                return boxes::folders(&root, settle);
            }
            walkdir::WalkDir::new(&root)
                .follow_links(true)
                .into_iter()
                .filter_entry(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    !(e.file_type().is_dir()
                        && (n.starts_with('.') || n == "recycle-bin" || n == "@eadir" || unpacking(&n)))
                })
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_file() && takes.wants(e.path()))
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    !n.starts_with('.') && !n.contains("sample")
                })
                .filter_map(|e| {
                    let meta = e.metadata().ok()?;
                    let still = meta
                        .modified()
                        .ok()
                        .and_then(|m| m.elapsed().ok())
                        .is_some_and(|age| age >= settle);
                    if !still {
                        // Just written: looked at again in five minutes.
                        library_changed();
                    }
                    still.then(|| (e.path().to_string_lossy().to_string(), stamp_of(&meta)))
                })
                .collect::<Vec<_>>()
        })
        .await?;
        for (path, stamp) in files {
            let done: Option<(String,)> =
                sqlx::query_as("SELECT stamp FROM processed WHERE path = ?")
                    .bind(&path)
                    .fetch_optional(&s.db)
                    .await?;
            if done.is_some_and(|d| d.0 == stamp) {
                continue;
            }
            if queue(&s.db, Some(lib.id), lib.flow_id, "flow", &path).await? {
                added += 1;
            }
        }
    }
    if added > 0 {
        tracing::info!("processing: {added} files queued");
        s.processing.wake.notify_one();
    }
    Ok(added)
}

/// Imports Radarr/Sonarr was asked for, once each; a new try comes after a
/// restart.
static ASKED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);

/// How often a file's lost import was asked for again.
static LOST: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, u32>>> = std::sync::LazyLock::new(Default::default);
const LOST_TRIES: u32 = 3;

/// The files `these` says yes to may be asked for again.
pub(crate) fn ask_again(these: impl Fn(&str) -> bool) {
    LOST.lock().unwrap().retain(|p, _| !these(p));
    ASKED.lock().unwrap().retain(|p| !these(p));
}

/// Presses Import on downloads that Radarr/Sonarr only holds back because of
/// their name, once this server is done converting them.
pub(crate) async fn finish_imports(s: &AppState) {
    let Ok(libs) = libraries(&s.db).await else { return };
    for (client, arr, name) in [(&s.radarr, "radarr", "Radarr"), (&s.sonarr, "sonarr", "Sonarr")] {
        let libs: Vec<&Library> = libs.iter().filter(|l| l.enabled && l.arr.as_deref() == Some(arr)).collect();
        let Some(client) = client.as_ref().filter(|_| !libs.is_empty()) else { continue };
        let held = match client.held_by_name(arr == "radarr").await {
            Ok(h) => h,
            Err(e) => {
                tracing::debug!("processing: {arr}'s waiting imports: {e:#}");
                continue;
            }
        };
        for h in held {
            if ASKED.lock().unwrap().contains(&h.download_id) {
                continue;
            }
            let mut ready = true;
            for p in h.paths() {
                ready &= match libs.iter().find_map(|l| local_path(l, p)) {
                    Some(local) => is_converted(&s.db, &local).await,
                    None => false,
                };
            }
            if ready && import_held(s, client, name, &h, false).await {
                let mut asked = ASKED.lock().unwrap();
                asked.insert(h.download_id.clone());
                asked.extend(h.paths().map(str::to_string));
            }
        }
        let left: Vec<String> = left_behind(&s.db, &libs, arr, 3).await.into_iter().filter(|p| !ASKED.lock().unwrap().contains(p)).collect();
        // While it imports, a file may only be waiting for its turn.
        if left.is_empty() || client.is_importing().await.unwrap_or(true) {
            continue;
        }
        for path in left {
            use crate::arr::LeftBehind;
            match client.held_file(arr == "radarr", &path).await {
                Ok(LeftBehind::Held(h)) => {
                    if import_held(s, client, name, &h, false).await {
                        ASKED.lock().unwrap().insert(path);
                    }
                }
                Ok(LeftBehind::Newest(h)) => {
                    if import_held(s, client, name, &h, true).await {
                        ASKED.lock().unwrap().insert(path);
                    }
                }
                Ok(LeftBehind::Wanted) => import_lost(s, client, arr == "radarr", name, path).await,
                Ok(LeftBehind::Refused(why)) => {
                    let file = Path::new(&path).file_name().unwrap_or_default().to_string_lossy().to_string();
                    crate::activity::alert(&s.db, "convert", format!("{name} doesn't want to import {file}: {why}")).await;
                    ASKED.lock().unwrap().insert(path);
                }
                Ok(LeftBehind::Unclear) => {}
                Err(e) => tracing::debug!("processing: {arr} about {path}: {e:#}"),
            }
        }
    }
}

/// Radarr/Sonarr would take the file but never did: asks once more, a few
/// times at most.
async fn import_lost(s: &AppState, client: &crate::arr::ArrClient, films: bool, name: &str, path: String) {
    let file = Path::new(&path).file_name().unwrap_or_default().to_string_lossy().to_string();
    let tries = LOST.lock().unwrap().get(&path).copied().unwrap_or(0);
    if tries >= LOST_TRIES {
        crate::activity::alert(&s.db, "convert", format!("{name} still hasn't imported {file}. Fix it on the Manage page.")).await;
        ASKED.lock().unwrap().insert(path);
        return;
    }
    if let Err(e) = client.import_path(films, &path).await {
        tracing::warn!("processing: {name} did not import {file}: {e:#}");
        return;
    }
    if tries == 0 {
        crate::activity::log(&s.db, "convert", format!("{name} hadn't imported {file}, so Lunarwave asked it again.")).await;
    }
    LOST.lock().unwrap().insert(path, tries + 1);
    look_soon(s);
}

/// Presses Import in Radarr/Sonarr, which doubts the file's name, or (`worse`)
/// that it is better than the old one. Whether it took the order.
async fn import_held(s: &AppState, client: &crate::arr::ArrClient, name: &str, h: &crate::arr::Held, worse: bool) -> bool {
    let file = h.paths().next().and_then(|p| Path::new(p).file_name()).unwrap_or_default().to_string_lossy().to_string();
    if let Err(e) = client.import_held(h).await {
        tracing::warn!("processing: {name} did not import {file}: {e:#}");
        return false;
    }
    let said = if worse {
        format!("{name} wanted to keep the old file instead of {file}. That one was downloaded last, so Lunarwave told it to import it.")
    } else {
        format!("{name} was unsure about the name of {file}, so Lunarwave told it to import it.")
    };
    crate::activity::log(&s.db, "convert", said).await;
    look_soon(s);
    true
}

/// Moved in a moment: then the library looks for it.
fn look_soon(s: &AppState) {
    let rescan = s.rescan.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        rescan.notify_one();
    });
}

/// Files Radarr/Sonarr was asked to import the last few days that are still
/// among the downloads, as it sees them. The newest get a moment to move.
pub(crate) async fn left_behind(db: &sqlx::SqlitePool, libs: &[&Library], arr: &str, days: u32) -> Vec<String> {
    let files: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT COALESCE(output, path) FROM jobs WHERE status = 'done' AND note LIKE '%sent to ' || ? || '%' \
         AND datetime(finished_at) BETWEEN datetime('now', '-' || ? || ' days') AND datetime('now', '-3 minutes')",
    )
    .bind(arr)
    .bind(days)
    .fetch_all(db)
    .await
    .unwrap_or_default();
    let mut out = Vec::new();
    for f in files {
        let seen = libs.iter().find_map(|l| Some(Path::new(l.arr_path.as_deref()?).join(Path::new(&f).strip_prefix(&l.path).ok()?)));
        if let Some(p) = seen
            && is_converted(db, &f).await
            && tokio::fs::try_exists(&f).await.unwrap_or(false)
        {
            out.push(p.to_string_lossy().to_string());
        }
    }
    out
}

/// Where this server sees a file that Radarr/Sonarr sees at `path`.
pub(crate) fn local_path(l: &Library, path: &str) -> Option<String> {
    let rel = Path::new(path).strip_prefix(l.arr_path.as_deref()?).ok()?;
    Some(Path::new(&l.path).join(rel).to_string_lossy().to_string())
}

/// The file went through its flow, and nothing more is waiting for it.
async fn is_converted(db: &sqlx::SqlitePool, path: &str) -> bool {
    sqlx::query_as::<_, (i64, i64)>(
        "SELECT COALESCE(SUM(status IN ('done', 'skipped')), 0), COALESCE(SUM(status IN ('queued', 'running')), 0) FROM jobs WHERE path = ?1 OR output = ?1",
    )
    .bind(path)
    .fetch_one(db)
    .await
    .is_ok_and(|(done, waiting)| done > 0 && waiting == 0)
}

/// Is the file in the queue, or will its library's flow want it soon?
pub(crate) async fn is_waiting(s: &AppState, path: &str) -> anyhow::Result<bool> {
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM jobs WHERE path = ? AND status IN ('queued', 'running'))").bind(path).fetch_one(&s.db).await? {
        return Ok(true);
    }
    let Some(lib) = library_of(s, path).await.filter(|l| l.enabled && l.flow_id.is_some()) else { return Ok(false) };
    if !boxes::takes(&s.db, lib.flow_id).await.wants(Path::new(path)) {
        return Ok(false);
    }
    let done: Option<String> = sqlx::query_scalar("SELECT stamp FROM processed WHERE path = ?").bind(path).fetch_optional(&s.db).await?;
    let now = stamp(Path::new(path)).await;
    Ok(now.is_some() && done != now)
}

pub async fn mark_processed(s: &AppState, path: &str) {
    if let Ok(meta) = tokio::fs::metadata(path).await {
        let _ = sqlx::query(
            "INSERT INTO processed (path, stamp, at) VALUES (?, ?, ?) \
             ON CONFLICT(path) DO UPDATE SET stamp = excluded.stamp, at = excluded.at",
        )
        .bind(path)
        .bind(stamp_of(&meta))
        .bind(now())
        .execute(&s.db)
        .await;
    }
}

pub async fn paused(s: &AppState) -> bool {
    sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = 'processing_paused'")
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten()
        .is_some_and(|v| v.0 == "1")
}

/// Looks for work every few minutes, and runs jobs one at a time.
pub async fn run_forever(s: AppState) {
    // A job that was running when the server stopped starts again.
    let _ = sqlx::query("UPDATE jobs SET status = 'queued' WHERE status = 'running'")
        .execute(&s.db)
        .await;
    // Disc images and Blu-ray/DVD folder pieces queued by older versions go.
    if let Ok(rows) = sqlx::query_as::<_, (i64, String)>(
        "SELECT id, path FROM jobs WHERE status = 'queued' AND action = 'flow'",
    )
    .fetch_all(&s.db)
    .await
    {
        for (id, path) in rows {
            // Sound files, pictures and folders have flows of their own.
            if crate::names::is_video(Path::new(&path)) && !crate::names::is_convertible(Path::new(&path)) {
                let _ = sqlx::query("DELETE FROM jobs WHERE id = ?")
                    .bind(id)
                    .execute(&s.db)
                    .await;
            }
        }
    }
    let old = s.clone();
    tokio::spawn(async move {
        if let Err(e) = add_missing_stereo(&old).await {
            tracing::warn!("processing: looking for films without stereo failed: {e:#}");
        }
    });
    let finder = s.clone();
    tokio::spawn(async move {
        // Downloads every five minutes; the film and show folders when
        // something changed there, and once an hour to be sure.
        let mut full = std::time::Instant::now();
        loop {
            let everything = LOOK_SOON.swap(false, Ordering::Relaxed) || full.elapsed().as_secs() >= 3600;
            if everything {
                full = std::time::Instant::now();
            }
            if let Err(e) = look_in(&finder, |l| everything || !in_library(&finder.config, &l.path)).await {
                tracing::warn!("processing: looking for work failed: {e:#}");
                library_changed();
            }
            finish_imports(&finder).await;
            tokio::time::sleep(std::time::Duration::from_secs(5 * 60)).await;
        }
    });
    let mut running = tokio::task::JoinSet::new();
    loop {
        // Collect finished workers.
        while running.try_join_next().is_some() {}
        if paused(&s).await {
            tokio::select! {
                _ = s.processing.wake.notified() => {}
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
            }
            continue;
        }
        if running.len() < workers(&s).await {
            // Take the next waiting job; marking it running here means two
            // workers never pick the same file.
            let next: Option<(i64,)> = sqlx::query_as(&format!(
                "UPDATE jobs SET status = 'running' WHERE id = \
                 (SELECT id FROM jobs WHERE status = 'queued' AND id NOT IN ({}) AND (not_before IS NULL OR not_before <= unixepoch()) \
                  AND path NOT IN (SELECT path FROM jobs WHERE status = 'running') ORDER BY priority DESC, id LIMIT 1) RETURNING id",
                waiting_for_room()
            ))
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten();
            if let Some((id,)) = next {
                let st = s.clone();
                running.spawn(async move { run_job(&st, id).await });
                continue;
            }
        }
        tokio::select! {
            _ = s.processing.wake.notified() => {}
            Some(_) = running.join_next(), if !running.is_empty() => {}
            _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
        }
    }
}

// ---------- running one job ----------

struct Job {
    id: i64,
    path: String,
    action: String,
    flow_id: Option<i64>,
    library: Option<Library>,
}

static QSV_BROKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Log(String);

impl Log {
    fn line(&mut self, l: impl AsRef<str>) {
        let t = time::OffsetDateTime::now_utc();
        self.0.push_str(&format!(
            "{:02}:{:02}:{:02}  {}\n",
            t.hour(),
            t.minute(),
            t.second(),
            l.as_ref()
        ));
        // Keep the end of a very long log.
        if self.0.len() > 96_000 {
            let mut cut = self.0.len() - 64_000;
            while !self.0.is_char_boundary(cut) {
                cut += 1;
            }
            let cut = self.0[cut..].find('\n').map(|n| cut + n + 1).unwrap_or(cut);
            self.0 = format!("…\n{}", &self.0[cut..]);
        }
    }
}

/// Writes the log so far, so it can be read while the job runs.
async fn save_log(s: &AppState, id: i64, log: &Log) {
    let _ = sqlx::query("UPDATE jobs SET log = ? WHERE id = ?")
        .bind(&log.0)
        .bind(id)
        .execute(&s.db)
        .await;
}

/// Moves the job to the named step of its step list.
async fn set_stage(s: &AppState, id: i64, name: &str) {
    set_live(s, id, |l| {
        if let Some(i) = l.stages.iter().position(|x| x == name) {
            l.stage = i;
        }
    })
    .await;
}

async fn set_live(s: &AppState, id: i64, f: impl FnOnce(&mut Live)) {
    if let Some(l) = s
        .processing
        .live
        .lock()
        .await
        .iter_mut()
        .find(|l| l.job_id == id)
    {
        f(l);
    }
}

pub async fn run_job(s: &AppState, id: i64) {
    let row: Option<(i64, String, String, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT id, path, action, flow_id, library_id FROM jobs WHERE id = ? AND status IN ('queued', 'running')",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    let Some((id, path, action, flow_id, library_id)) = row else {
        return;
    };
    let library = match library_id {
        Some(l) => libraries(&s.db)
            .await
            .ok()
            .and_then(|all| all.into_iter().find(|x| x.id == l)),
        None => None,
    };
    let job = Job {
        id,
        path: path.clone(),
        action,
        // The flow its library has now: it may have got another one while the
        // file waited, or since it ran the first time.
        flow_id: library.as_ref().and_then(|l| l.flow_id).or(flow_id),
        library,
    };
    let size_before = tokio::fs::metadata(&path)
        .await
        .map(|m| m.len() as i64)
        .ok();
    let _ = sqlx::query(
        "UPDATE jobs SET status = 'running', started_at = ?, size_before = ?, log = '' WHERE id = ?",
    )
    .bind(now())
    .bind(size_before)
    .bind(id)
    .execute(&s.db)
    .await;
    s.processing.cancel.lock().unwrap().remove(&id);
    s.processing.live.lock().await.push(Live {
        job_id: id,
        path: path.clone(),
        step: "Reading the file".into(),
        stages: vec!["Read the file".into()],
        ..Live::default()
    });
    let mut log = Log(String::new());
    log.line(format!("Processing {path}"));
    let result = execute(s, &job, &mut log).await;
    if let Ok(Outcome { status: "queued", note, .. }) = &result {
        // No room for it now: back in the queue, first in line again.
        let known: Option<String> = sqlx::query_scalar("SELECT note FROM jobs WHERE id = ?").bind(id).fetch_optional(&s.db).await.ok().flatten();
        let _ = sqlx::query("UPDATE jobs SET status = 'queued', note = ?, started_at = NULL, log = ? WHERE id = ?")
            .bind(note)
            .bind(&log.0)
            .bind(id)
            .execute(&s.db)
            .await;
        s.processing.live.lock().await.retain(|l| l.job_id != id);
        if known.as_deref().is_none_or(str::is_empty) {
            let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            crate::activity::log(&s.db, "convert", format!("{name} waits to be converted: {note}")).await;
        }
        crate::activity::changed("jobs");
        return;
    }
    let (status, note, output, flows_used) = match result {
        Ok(o) => (o.status, o.note, o.output, o.flows_used),
        Err(e) => {
            let cancelled = s.processing.stopping(id);
            log.line(format!(
                "{}: {e:#}",
                if cancelled { "Stopped" } else { "Failed" }
            ));
            (
                if cancelled { "cancelled" } else { "failed" },
                format!("{e:#}"),
                None,
                None,
            )
        }
    };
    log.line(format!("Finished: {status}"));
    let size_after = match &output {
        Some(o) => tokio::fs::metadata(o).await.map(|m| m.len() as i64).ok(),
        None => None,
    };
    let _ = sqlx::query(
        "UPDATE jobs SET status = ?, note = ?, output = ?, flows_used = ?, size_after = ?, log = ?, finished_at = ? WHERE id = ?",
    )
    .bind(status)
    .bind(&note)
    .bind(&output)
    .bind(&flows_used)
    .bind(size_after)
    .bind(&log.0)
    .bind(now())
    .bind(id)
    .execute(&s.db)
    .await;
    // Not again until the file changes: a failed one, or one the Admin
    // stopped, waits for Run again.
    // (A commentary fix that found another file than it expected did nothing:
    // that file may still need its library's flow.)
    if status != "skipped" || job.action == "flow" {
        mark_processed(s, output.as_deref().unwrap_or(&path)).await;
        if output.as_deref() != Some(path.as_str()) {
            mark_processed(s, &path).await;
        }
    }
    s.processing.live.lock().await.retain(|l| l.job_id != id);
    let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match status {
        "failed" => crate::activity::log(&s.db, "convert", format!("Processing {name} failed: {note}")).await,
        "cancelled" => {}
        _ => crate::activity::log(&s.db, "convert", format!("Processed {name}{}.", if note.is_empty() { String::new() } else { format!(": {note}") })).await,
    }
    crate::activity::changed("jobs");
    s.processing.cancel.lock().unwrap().remove(&id);
}

struct Outcome {
    status: &'static str,
    note: String,
    output: Option<String>,
    flows_used: Option<String>,
}

async fn execute(s: &AppState, job: &Job, log: &mut Log) -> anyhow::Result<Outcome> {
    let other = job.action == "flow" && !crate::names::is_video(Path::new(&job.path));
    if job.action == "flow" && (other || crate::names::is_convertible(Path::new(&job.path))) {
        let all = load_flows(&s.db).await?;
        let start = all.iter().find(|f| Some(f.id) == job.flow_id).ok_or_else(|| anyhow::anyhow!("the library has no flow"))?;
        if boxes::wanted(start, &all) {
            return with_boxes(s, job, &all, start, log).await;
        }
    }
    if job.action == "flow" && !crate::names::is_convertible(Path::new(&job.path)) {
        let note = "a disc image or a piece of a Blu-ray/DVD folder: Radarr/Sonarr can't import these, so pick another release".to_string();
        log.line(format!("Skipped: {note}"));
        return Ok(Outcome {
            status: "skipped",
            note,
            output: None,
            flows_used: None,
        });
    }
    // The commentary check named a track by its number. In a file that has
    // changed since, that can be another track; it is checked again by itself.
    if job.action != "flow" {
        let checked: Option<(String,)> = sqlx::query_as("SELECT stamp FROM audio_checks WHERE path = ?").bind(&job.path).fetch_optional(&s.db).await?;
        if checked.is_some_and(|c| c.0 != audio_check::stamp(&job.path)) {
            let note = "the file has changed since it was checked, so it is checked again first".to_string();
            log.line(format!("Skipped: {note}"));
            s.rescan.notify_one();
            return Ok(Outcome { status: "skipped", note, output: None, flows_used: None });
        }
    }
    let mut probe = probe::probe(&job.path).await?;
    let duration = probe.duration().unwrap_or(0.0);
    log.line(format!(
        "{}, {:.0} min, video {} {}p {} kbit/s, {} audio, {} subtitles",
        Path::new(&job.path)
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default(),
        duration / 60.0,
        probe
            .video()
            .and_then(|v| v.codec_name.clone())
            .unwrap_or_else(|| "?".into()),
        probe.video().and_then(|v| v.height).unwrap_or(0),
        probe.video_kbps().unwrap_or(0),
        probe.audio().len(),
        probe.subtitles().len()
    ));
    for (i, a) in probe.audio().iter().enumerate() {
        log.line(format!("  audio {}: {}", i + 1, a.describe()));
    }
    for (i, t) in probe.subtitles().iter().enumerate() {
        log.line(format!("  subtitle {}: {}", i + 1, t.describe()));
    }

    let plan = if let Some(n) = job.action.strip_prefix("drop_audio:") {
        let n: usize = n.parse()?;
        let audio = probe.audio();
        anyhow::ensure!(n < audio.len(), "the file has no audio track {}", n + 1);
        anyhow::ensure!(audio.len() > 1, "it is the only audio track in the file");
        Plan {
            video: VideoOut::Copy,
            audio: (0..audio.len())
                .filter(|i| *i != n)
                .map(|i| AudioOut::Copy { input: i })
                .collect(),
            subs: (0..probe.subtitles().len()).collect(),
            changes: vec![format!(
                "remove audio track {} ({})",
                n + 1,
                audio[n].describe()
            )],
            flows_used: vec!["Remove an audio track".into()],
            ..Plan::default()
        }
    } else if job.action == ADD_STEREO {
        match flows::stereo_beside(&probe, "eng", "English") {
            Some(plan) => plan,
            None => Plan { skipped: Some("it has a stereo track, or no Dolby surround".into()), ..Plan::default() },
        }
    } else if let Some(rest) = job.action.strip_prefix("rebuild_stereo:") {
        // The stereo track was a commentary: make it again from the surround.
        let (st, su) = rest.split_once(':').ok_or_else(|| anyhow::anyhow!("bad job"))?;
        let (st, su): (usize, usize) = (st.parse()?, su.parse()?);
        let audio = probe.audio();
        anyhow::ensure!(st < audio.len() && su < audio.len(), "the file has fewer audio tracks now");
        anyhow::ensure!(audio[su].channels.unwrap_or(2) > 2, "audio track {} isn't surround", su + 1);
        let kbps = audio[st].bps().map(|b| (b / 1000) as u32).filter(|k| (96..=320).contains(k)).unwrap_or(192);
        Plan {
            video: VideoOut::Copy,
            audio: (0..audio.len())
                .map(|i| {
                    if i == st && audio[st].is_codec("ac3") {
                        // Films with Dolby sound have no Opus.
                        AudioOut::DolbyStereo {
                            input: su,
                            kbps,
                            language: audio[st].language().unwrap_or("eng").to_string(),
                            title: audio[st].title().unwrap_or("English").to_string(),
                        }
                    } else if i == st {
                        AudioOut::Opus {
                            input: su,
                            kbps,
                            stereo: true,
                            channels: 2,
                            language: audio[st].language().unwrap_or("eng").to_string(),
                            title: audio[st].title().unwrap_or("English").to_string(),
                        }
                    } else {
                        AudioOut::Copy { input: i }
                    }
                })
                .collect(),
            subs: (0..probe.subtitles().len()).collect(),
            changes: vec![format!(
                "make stereo track {} again from surround track {} (it was a commentary)",
                st + 1,
                su + 1
            )],
            flows_used: vec!["Fix commentary stereo".into()],
            ..Plan::default()
        }
    } else {
        let mut notes = Vec::new();
        let guarded = audio_check::guard_main(&mut probe, &job.path, "eng", &mut notes).await;
        for n in notes {
            log.line(n);
        }
        guarded?;
        let all = load_flows(&s.db).await?;
        let start = all
            .iter()
            .find(|f| Some(f.id) == job.flow_id)
            .ok_or_else(|| anyhow::anyhow!("the library has no flow"))?;
        let mut plan = flows::plan_at(start, &all, &probe, &job.path);
        choose_subtitles(&mut plan, &probe, &job.path).await;
        plan
    };
    let flows_used = Some(plan.flows_used.join(" → "));
    log.line(format!("Flow: {}", plan.flows_used.join(" → ")));
    {
        let mut stages = vec!["Read the file".to_string()];
        stages.extend(plan.flows_used.iter().cloned());
        if plan.skipped.is_none() && !plan.nothing_to_do() {
            if matches!(plan.video, VideoOut::Hevc { keep: Some(_), .. }) {
                stages.push(quality::STAGE.into());
            }
            stages.extend(
                ["Convert", "Check the new file", "Replace the original"].map(String::from),
            );
        }
        if plan.arr_import {
            if let Some(arr) = job.library.as_ref().and_then(|l| l.arr.clone()) {
                stages.push(format!(
                    "{} import",
                    if arr == "sonarr" { "Sonarr" } else { "Radarr" }
                ));
            }
        }
        stages.push("Done".into());
        let at = plan.flows_used.len();
        set_live(s, job.id, |l| {
            l.stages = stages;
            l.stage = at;
        })
        .await;
    }
    if let Some(reason) = &plan.failed {
        log.line(format!("Failed by the flow: {reason}"));
        anyhow::bail!("{reason}");
    }
    if let Some(reason) = &plan.skipped {
        log.line(format!("Skipped: {reason}"));
        return Ok(Outcome {
            status: "skipped",
            note: reason.clone(),
            output: None,
            flows_used,
        });
    }

    let mut output = job.path.clone();
    let note;
    if plan.nothing_to_do() {
        log.line("Nothing to change.");
        note = "nothing to change".to_string();
    } else {
        for c in &plan.changes {
            log.line(format!("  will {c}"));
        }
        // "Film.mp4" becomes "Film.mkv": never over another film's file.
        let target = Path::new(&job.path).with_extension("mkv");
        if target != Path::new(&job.path) && target.exists() {
            anyhow::bail!("{} is already there next to it. Remove one of the two first", target.file_name().unwrap_or_default().to_string_lossy());
        }
        let mut plan = plan.clone();
        // Once Quick Sync has failed, go straight to VA-API until the server restarts.
        if plan.video.encoder() == Some("qsv") && QSV_BROKEN.load(Ordering::SeqCst) {
            log.line("Quick Sync failed earlier, so this uses VA-API");
            plan.video.set_encoder("vaapi");
        }
        if let Some(why) = room_to_convert(s, job, &plan, duration).await {
            log.line(format!("Waits: {why}"));
            NO_ROOM.lock().unwrap().insert(job.id, std::time::Instant::now());
            return Ok(Outcome { status: "queued", note: why, output: None, flows_used });
        }
        set_live(s, job.id, |l| l.converting = true).await;
        output = loop {
            let mut tested = plan.clone();
            quality::settle(s, job.id, Path::new(&job.path), &probe, &mut tested, log).await?;
            if tested.nothing_to_do() {
                plan = tested;
                break job.path.clone();
            }
            match convert(s, job, &probe, &tested, log).await {
                Ok(o) => {
                    plan = tested;
                    break o;
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    let hopeless = ["stopped by the Admin", REPLACED, DISK_FULL, NO_DOLBY, quality::NOT_GOOD].iter().any(|w| msg.contains(w));
                    let next = match plan.video.encoder() {
                        Some("qsv") if !hopeless => Some("vaapi"),
                        Some("vaapi") if !hopeless => Some("cpu"),
                        _ => None,
                    };
                    let Some(next) = next else { return Err(e) };
                    // It may only be the quality it can't do.
                    if next == "vaapi" && !matches!(plan.video, VideoOut::Hevc { quality: Some(_), .. }) {
                        QSV_BROKEN.store(true, Ordering::SeqCst);
                    }
                    log.line(format!("{msg}"));
                    log.line(format!(
                        "Trying again with the {} encoder",
                        if next == "cpu" { "CPU" } else { "VA-API" }
                    ));
                    save_log(s, job.id, log).await;
                    plan.video.set_encoder(next);
                }
            }
        };
        note = if plan.nothing_to_do() { "nothing to change".into() } else { plan.changes.join("; ") };
    }

    after(s, job, log, &plan, output, note, flows_used).await
}

/// A flow with boxes from the catalog: gone through box by box.
async fn with_boxes(s: &AppState, job: &Job, all: &[Flow], start: &Flow, log: &mut Log) -> anyhow::Result<Outcome> {
    set_live(s, job.id, |l| {
        l.stages = ["Read the file", &start.name, "Convert", "Check the new file", "Replace the original", "Done"].map(String::from).to_vec();
        l.stage = 1;
        // It may write a new file at any time.
        l.converting = true;
    })
    .await;
    let (plan, output) = boxes::run(s, job, all, start, log, false).await?;
    let flows_used = Some(plan.flows_used.join(" → "));
    log.line(format!("Flow: {}", plan.flows_used.join(" → ")));
    if let Some(reason) = &plan.skipped {
        log.line(format!("Skipped: {reason}"));
        return Ok(Outcome { status: "skipped", note: reason.clone(), output: None, flows_used });
    }
    plan.changes.iter().for_each(|c| log.line(format!("  did {c}")));
    let note = if plan.nothing_to_do() { "nothing to change".to_string() } else { plan.changes.join("; ") };
    after(s, job, log, &plan, output.to_string_lossy().to_string(), note, flows_used).await
}

/// The file is as it should be: imports it if the flow says so, and has the
/// library look for it.
async fn after(s: &AppState, job: &Job, log: &mut Log, plan: &Plan, output: String, mut note: String, flows_used: Option<String>) -> anyhow::Result<Outcome> {
    if plan.arr_import {
        if let Some(lib) = &job.library {
            if let (Some(arr), Some(arr_root)) = (&lib.arr, &lib.arr_path) {
                let rel = Path::new(&output)
                    .strip_prefix(&lib.path)
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|_| {
                        PathBuf::from(Path::new(&output).file_name().unwrap_or_default())
                    });
                let arr_path = Path::new(arr_root).join(rel).to_string_lossy().to_string();
                let client = if arr == "radarr" {
                    &s.radarr
                } else {
                    &s.sonarr
                };
                set_live(s, job.id, |l| l.step = format!("Asking {arr} to import")).await;
                set_stage(
                    s,
                    job.id,
                    if arr == "sonarr" {
                        "Sonarr import"
                    } else {
                        "Radarr import"
                    },
                )
                .await;
                match client {
                    Some(c) => match c.import_path(arr == "radarr", &arr_path).await {
                        Ok(()) => {
                            log.line(format!("Asked {arr} to import {arr_path}"));
                            note = format!("{note}; sent to {arr}");
                        }
                        Err(e) => log.line(format!("{arr} import failed: {e:#}")),
                    },
                    None => log.line(format!("{arr} is not set up, so nothing was imported")),
                }
            }
        }
    }
    // A file in the Lunarwave library changed: scan.
    let in_library = s
        .config
        .movie_dirs
        .iter()
        .chain(s.config.show_dirs.iter())
        .any(|d| Path::new(&output).starts_with(d));
    if in_library && output != job.path || in_library && !plan.nothing_to_do() {
        s.rescan.notify_one();
    }
    Ok(Outcome {
        status: "done",
        note,
        output: Some(output),
        flows_used,
    })
}

/// Why a finished conversion is thrown away: no other encoder helps.
const REPLACED: &str = "the original was replaced by another file while it was being converted";

/// The disk filled up on the way: no other encoder helps there either.
const DISK_FULL: &str = "the disk is full. Make room and run it again";

/// The Dolby Vision data could not be read or put back: the film stays as it
/// was, and no other encoder helps.
const NO_DOLBY: &str = "the Dolby Vision could not be kept";

/// "Film.mp4" → ".Film.palantiri.mkv" next to it (hidden while written).
fn temp_path(src: &Path) -> PathBuf {
    let stem = src.file_stem().unwrap_or_default().to_string_lossy();
    src.with_file_name(format!(".{stem}.palantiri-tmp.mkv"))
}

/// Which graphics card ffmpeg uses, before the file it reads.
fn card_args(s: &AppState, video: &VideoOut) -> Vec<String> {
    let mut a = Vec::new();
    let dev = s.config.render_device.clone();
    if let Some(encoder) = video.encoder() {
        match encoder {
            "qsv" => a.extend([
                "-init_hw_device".into(),
                format!("vaapi=va:{dev}"),
                "-init_hw_device".into(),
                "qsv=qs@va".into(),
                "-filter_hw_device".into(),
                "qs".into(),
            ]),
            "vaapi" => a.extend([
                "-init_hw_device".into(),
                format!("vaapi=va:{dev}"),
                "-filter_hw_device".into(),
                "va".into(),
            ]),
            _ => {}
        }
    }
    a
}

/// How ffmpeg makes the picture.
fn picture_args(p: &probe::Probe, video: &VideoOut, tmp: &Path) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    match video {
        VideoOut::Copy => a.extend(["-c:v".into(), "copy".into()]),
        VideoOut::Av1 { encoder, kbps } => {
            let k = format!("{kbps}k");
            let buf = format!("{}k", kbps * 2);
            match encoder.as_str() {
                "qsv" => a.extend([
                    "-vf".into(),
                    "format=p010le,hwupload=extra_hw_frames=64".into(),
                    "-c:v".into(),
                    "av1_qsv".into(),
                    "-b:v".into(),
                    k.clone(),
                    "-minrate".into(),
                    k.clone(),
                    "-maxrate".into(),
                    k,
                    "-bufsize".into(),
                    buf,
                ]),
                "vaapi" => a.extend([
                    "-vf".into(),
                    "format=p010le,hwupload".into(),
                    "-c:v".into(),
                    "av1_vaapi".into(),
                    "-b:v".into(),
                    k.clone(),
                    "-maxrate".into(),
                    k,
                    "-bufsize".into(),
                    buf,
                ]),
                _ => a.extend([
                    "-c:v".into(),
                    "libsvtav1".into(),
                    "-preset".into(),
                    "8".into(),
                    "-b:v".into(),
                    k,
                    "-pix_fmt".into(),
                    "yuv420p10le".into(),
                ]),
            }
        }
        VideoOut::Hevc { encoder, kbps, quality, speed, dolby, .. } => {
            let upload = if encoder == "qsv" { "format=p010le,hwupload=extra_hw_frames=64" } else { "format=p010le,hwupload" };
            let made: &[&str] = match encoder.as_str() {
                "qsv" => &["-vf", upload, "-c:v", "hevc_qsv", "-profile:v", "main10"],
                "vaapi" => &["-vf", upload, "-c:v", "hevc_vaapi", "-profile:v", "main10"],
                _ => &["-c:v", "libx265", "-preset", "fast", "-pix_fmt", "yuv420p10le"],
            };
            a.extend(made.iter().map(|x| x.to_string()));
            // Slower on the CPU would take days for a film.
            if encoder == "qsv" && !speed.is_empty() {
                a.extend(["-preset".into(), speed.clone()]);
            }
            // With a quality, Quick Sync and VA-API need the ceiling as -b:v too
            // (QVBR): with only -maxrate they forget the quality.
            if let Some(q) = quality {
                a.extend([if made.contains(&"libx265") { "-crf" } else { "-global_quality:v" }.into(), q.to_string()]);
            }
            let ceiling_only = quality.is_some() && made.contains(&"libx265");
            for (flag, k) in [("-b:v", *kbps), ("-maxrate", kbps * 3 / 2), ("-bufsize", kbps * 2)] {
                if ceiling_only && flag == "-b:v" {
                    continue;
                }
                a.extend([flag.into(), format!("{k}k")]);
            }
            // Every picture has its own Dolby Vision data: none more, none less.
            a.extend(["-fps_mode".into(), "passthrough".into()]);
            if *dolby {
                a.extend(dolby::note_pictures(tmp));
            }
        }
    }
    if *video != VideoOut::Copy {
        // A key picture every 4 seconds or so (encoders default to 10):
        // jumping in the film has to decode from the last one.
        a.extend(["-g".into(), "96".into()]);
        // Keep HDR10's colour description.
        if let Some(v) = p.video() {
            for (flag, val) in [
                ("-color_primaries", &v.color_primaries),
                ("-color_trc", &v.color_transfer),
                ("-colorspace", &v.color_space),
            ] {
                if let Some(val) = val.as_deref().filter(|x| !matches!(*x, "" | "unknown" | "reserved")) {
                    a.extend([flag.into(), val.into()]);
                }
            }
        }
    }
    a
}

fn ffmpeg_args(s: &AppState, src: &str, tmp: &Path, p: &probe::Probe, plan: &Plan) -> Vec<String> {
    let mut a: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-y",
        "-loglevel",
        "warning",
        "-nostats",
        "-progress",
        "pipe:1",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    a.extend(card_args(s, &plan.video));
    a.extend(["-i".into(), src.into()]);
    // The film itself: some files have their cover first.
    a.extend(["-map".into(), p.video().map_or("0:v:0".into(), |v| format!("0:{}", v.index))]);
    for o in &plan.audio {
        let i = match o {
            AudioOut::Copy { input } | AudioOut::Opus { input, .. } | AudioOut::Dolby { input, .. } | AudioOut::DolbyStereo { input, .. } => *input,
        };
        a.extend(["-map".into(), format!("0:a:{i}")]);
    }
    for i in &plan.subs {
        a.extend(["-map".into(), format!("0:s:{i}")]);
    }
    a.extend(["-map".into(), "0:t?".into()]);
    a.extend([
        "-map_metadata".into(),
        "0".into(),
        "-map_chapters".into(),
        "0".into(),
    ]);
    a.extend(picture_args(p, &plan.video, tmp));
    for (n, o) in plan.audio.iter().enumerate() {
        match o {
            AudioOut::Copy { .. } => a.extend([format!("-c:a:{n}"), "copy".into()]),
            AudioOut::DolbyStereo { kbps, language, title, .. } => a.extend([
                format!("-c:a:{n}"),
                "ac3".into(),
                format!("-b:a:{n}"),
                format!("{kbps}k"),
                format!("-filter:a:{n}"),
                "aformat=channel_layouts=stereo".into(),
                format!("-metadata:s:a:{n}"),
                format!("title={title}"),
                format!("-metadata:s:a:{n}"),
                format!("language={language}"),
                // The surround it is made from stays the first choice.
                format!("-disposition:a:{n}"),
                "0".into(),
            ]),
            AudioOut::Dolby { kbps, language, title, .. } => a.extend([
                format!("-c:a:{n}"),
                "eac3".into(),
                format!("-b:a:{n}"),
                format!("{kbps}k"),
                format!("-filter:a:{n}"),
                "aformat=channel_layouts=5.1".into(),
                format!("-metadata:s:a:{n}"),
                format!("title={title}"),
                format!("-metadata:s:a:{n}"),
                format!("language={language}"),
            ]),
            AudioOut::Opus {
                kbps,
                stereo,
                channels,
                language,
                title,
                ..
            } => {
                a.extend([
                    format!("-c:a:{n}"),
                    "libopus".into(),
                    format!("-b:a:{n}"),
                    format!("{kbps}k"),
                ]);
                if *stereo {
                    a.extend([format!("-ac:a:{n}"), "2".into()]);
                } else {
                    let layout = match channels {
                        8 => "7.1",
                        7 => "6.1",
                        6 => "5.1",
                        5 => "5.0",
                        4 => "quad",
                        3 => "2.1",
                        _ => "stereo",
                    };
                    a.extend([
                        format!("-filter:a:{n}"),
                        format!("aformat=channel_layouts={layout}"),
                        format!("-mapping_family:a:{n}"),
                        "1".into(),
                    ]);
                }
                a.extend([
                    format!("-metadata:s:a:{n}"),
                    format!("title={title}"),
                    format!("-metadata:s:a:{n}"),
                    format!("language={language}"),
                ]);
            }
        }
    }
    // One codec per subtitle: MP4 text subtitles (mov_text) can't go into
    // MKV as they are, so they become SRT; everything else is copied.
    let subs = p.subtitles();
    for (n, i) in plan.subs.iter().enumerate() {
        let mp4_text = subs
            .get(*i)
            .and_then(|t| t.codec_name.as_deref())
            .is_some_and(|c| matches!(c, "mov_text" | "tx3g"));
        a.extend([
            format!("-c:s:{n}"),
            if mp4_text { "srt" } else { "copy" }.into(),
        ]);
        let name = match subs.get(*i).and_then(|t| t.language()).and_then(crate::subcheck::lang_code) {
            Some("en") => "English",
            Some("sv") => "Swedish",
            _ => continue,
        };
        // An SDH one keeps its name, so that the subtitle check cleans it.
        if plan.one_sub_each && !flows::is_sdh(subs[*i]) {
            a.extend([format!("-metadata:s:s:{n}"), format!("title={name}")]);
        }
    }
    if matches!(plan.video, VideoOut::Hevc { .. }) {
        a.extend(["-metadata".into(), format!("{}=1", flows::PICTURE_MARK)]);
    }
    a.extend([
        "-c:t".into(),
        "copy".into(),
        "-max_muxing_queue_size".into(),
        "9999".into(),
        "-f".into(),
        "matroska".into(),
    ]);
    a.push(tmp.to_string_lossy().into());
    a
}

/// Where a language has several subtitles, their text decides which stays.
async fn choose_subtitles(plan: &mut Plan, p: &probe::Probe, path: &str) {
    if plan.skipped.is_some() || plan.failed.is_some() {
        return;
    }
    let mut lines = std::collections::HashMap::new();
    for i in flows::subtitles_to_compare(plan, p) {
        match crate::subfix::read_subtitle(path, Some(i)).await {
            Ok(c) => {
                lines.insert(i, c);
            }
            Err(e) => tracing::warn!("processing: subtitle {} of {path}: {e:#}", i + 1),
        }
    }
    flows::one_subtitle_each(plan, p, &lines);
}

/// Runs ffmpeg and shows how far it has come. It is stopped when the Admin
/// says so, or when it stands still.
async fn run_ffmpeg(s: &AppState, id: i64, args: &[String], duration: f64, src_fps: f64, log: &mut Log) -> anyhow::Result<()> {
    let mut raw_logged = 0;
    let mut last_out = -1.0f64;
    let mut last_change = std::time::Instant::now();
    let mut stalled = false;
    let mut last_frame = 0u64;
    let mut frame: Option<u64> = None;
    let mut child = Command::new("ffmpeg")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow::anyhow!("could not start ffmpeg: {e}"))?;
    let mut stderr = child.stderr.take().expect("stderr");
    let err_task = tokio::spawn(async move {
        let mut buf = String::new();
        let _ = stderr.read_to_string(&mut buf).await;
        buf
    });
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let started = std::time::Instant::now();
    let (mut fps, mut speed) = (None, None);
    let mut last_save = std::time::Instant::now();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                let Some((k, v)) = line.split_once('=') else { continue };
                match k {
                    "fps" => fps = v.trim().parse::<f64>().ok(),
                    "frame" => {
                        frame = v.trim().parse::<u64>().ok();
                        if let Some(f) = frame {
                            if f != last_frame {
                                last_frame = f;
                                last_change = std::time::Instant::now();
                            }
                        }
                    }
                    "speed" => speed = v.trim().trim_end_matches('x').parse::<f64>().ok(),
                    "out_time_us" | "out_time_ms" => {
                        if raw_logged < 3 && started.elapsed().as_secs() >= 5 {
                            raw_logged += 1;
                            log.line(format!("progress: frame {} {k}={} speed {:?} (film is {duration:.0} s)", frame.map(|f| f.to_string()).unwrap_or_else(|| "?".into()), v.trim(), speed));
                            save_log(s, id, log).await;
                        }
                        // ffmpeg 7 says N/A until every output stream has
                        // written something (a subtitle may come late): then
                        // count frames instead.
                        let us = v.trim().parse::<f64>().ok().or_else(|| {
                            frame.filter(|_| src_fps > 0.0).map(|f| f as f64 / src_fps * 1e6)
                        });
                        if speed.is_none() && src_fps > 0.0 {
                            if let Some(f) = fps { speed = Some(f / src_fps); }
                        }
                        if let Some(us) = us {
                            if us != last_out {
                                last_out = us;
                                last_change = std::time::Instant::now();
                            }
                            // The time can lag behind (the file is written in
                            // step with the subtitles), the frame count can't.
                            let by_frames = frame.filter(|_| src_fps > 0.0).map(|f| f as f64 / src_fps).unwrap_or(0.0);
                            let done = (us / 1e6).max(by_frames);
                            let pct = if duration > 0.0 { (done / duration * 100.0).clamp(0.0, 100.0) } else { 0.0 };
                            let el = started.elapsed().as_secs_f64();
                            let eta = (pct > 0.5).then(|| el * (100.0 - pct) / pct);
                            set_live(s, id, |l| { l.percent = pct; l.fps = fps; l.speed = speed; l.eta_secs = eta; }).await;
                            if last_save.elapsed().as_secs() > 60 {
                                last_save = std::time::Instant::now();
                                log.line(format!("{pct:.1}%{}{}", speed.map(|x| format!(", {x:.2}x")).unwrap_or_default(), frame.map(|f| format!(", frame {f}")).unwrap_or_default()));
                                save_log(s, id, log).await;
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
        }
        if s.processing.stopping(id) {
            let _ = child.kill().await;
            anyhow::bail!("stopped by the Admin");
        }
        // ffmpeg that hasn't moved for 3 minutes is stuck (a GPU hang, say).
        if last_change.elapsed().as_secs() > 180 {
            log.line("ffmpeg made no progress for 3 minutes, stopping it");
            let _ = child.kill().await;
            stalled = true;
            break;
        }
    }
    let status = child.wait().await?;
    let errors = err_task.await.unwrap_or_default();
    for l in errors.lines().filter(|l| !l.trim().is_empty()).take(60) {
        log.line(format!("ffmpeg: {l}"));
    }
    if stalled || !status.success() {
        anyhow::ensure!(
            !stalled,
            "ffmpeg got stuck: {}",
            errors.lines().last().unwrap_or("no message")
        );
        let why = errors
            .lines()
            .rev()
            .find(|l| {
                let l = l.to_ascii_lowercase();
                l.contains("error")
                    || l.contains("failed")
                    || l.contains("invalid")
                    || l.contains("not supported")
            })
            .or_else(|| errors.lines().last())
            .unwrap_or("no message");
        if errors.contains("No space left on device") {
            anyhow::bail!("{DISK_FULL}");
        }
        anyhow::bail!("ffmpeg failed ({status}): {why}");
    }
    Ok(())
}

async fn convert(
    s: &AppState,
    job: &Job,
    p: &probe::Probe,
    plan: &Plan,
    log: &mut Log,
) -> anyhow::Result<String> {
    let src = Path::new(&job.path);
    let before = stamp(src).await;
    let tmp = temp_path(src);
    let dolby = matches!(plan.video, VideoOut::Hevc { dolby: true, .. });
    // With Dolby Vision to put back, ffmpeg's file is only half-way there.
    let made = if dolby { tmp.with_extension("dolby.mkv") } else { tmp.clone() };
    let rpus = if dolby {
        set_live(s, job.id, |l| l.step = "Reading the Dolby Vision data".into()).await;
        let from = src.to_path_buf();
        let rpus = dolby_work(s, job.id, move |stop| dolby::read(&from, stop)).await?;
        log.line(format!("Read the Dolby Vision data of {} pictures", rpus.len()));
        Some(rpus)
    } else {
        None
    };
    let args = ffmpeg_args(s, &job.path, &made, p, plan);
    log.line(format!("ffmpeg {}", args.join(" ")));
    set_live(s, job.id, |l| l.step = "Converting".into()).await;
    set_stage(s, job.id, "Convert").await;
    let duration = p.duration().unwrap_or(0.0);
    save_log(s, job.id, log).await;
    let src_fps = p.video().and_then(|v| v.fps()).unwrap_or(0.0);
    if let Err(e) = run_ffmpeg(s, job.id, &args, duration, src_fps, log).await {
        let _ = tokio::fs::remove_file(&made).await;
        let _ = tokio::fs::remove_file(dolby::notes(&made)).await;
        return Err(e);
    }

    if let Some(rpus) = rpus {
        set_live(s, job.id, |l| l.step = "Putting the Dolby Vision data back".into()).await;
        let fps = p.video().and_then(|v| v.avg_frame_rate.clone()).unwrap_or_default();
        let (from, to) = (made.clone(), tmp.clone());
        let done = dolby_work(s, job.id, move |stop| dolby::put_back(&from, &rpus, &fps, &to, stop)).await;
        let _ = tokio::fs::remove_file(&made).await;
        let (lost, unknown) = done?;
        log.line("Put the Dolby Vision data back.");
        if let Some(why) = unknown {
            log.line(format!("The pictures were told apart by their times: {why}."));
        }
        if lost > 0 {
            log.line(format!("{lost} pictures of the original can't be decoded, so the ones before them stay up a moment longer."));
        }
    }

    // Check the result before anything is replaced.
    set_stage(s, job.id, "Check the new file").await;
    set_live(s, job.id, |l| {
        l.step = "Checking the new file".into();
        l.percent = 100.0;
    })
    .await;
    let check = async {
        let out = probe::probe(&tmp.to_string_lossy()).await?;
        let d = out.duration().unwrap_or(0.0);
        anyhow::ensure!(out.video().is_some(), "the new file has no video");
        anyhow::ensure!(
            !dolby || out.video().and_then(|v| v.dolby_vision()) == Some(8),
            "{NO_DOLBY}: the new file doesn't say it has it"
        );
        anyhow::ensure!(
            out.audio().len() == plan.audio.len(),
            "the new file has {} audio tracks, expected {}",
            out.audio().len(),
            plan.audio.len()
        );
        anyhow::ensure!(
            duration <= 0.0 || (d - duration).abs() <= (duration * 0.005).max(2.0),
            "the new file is {d:.0} s long, the original {duration:.0} s"
        );
        // A hardware encoder can leave a green strip at the bottom (its
        // padding); then the next encoder tries.
        let at = if duration > 0.0 { duration * 0.2 } else { 30.0 };
        let new = crate::media::green_rows(&tmp.to_string_lossy(), at).await.unwrap_or(0);
        if new > 0 {
            let old = crate::media::green_rows(&src.to_string_lossy(), at).await.unwrap_or(0);
            anyhow::ensure!(new <= old, "the new file has a green strip at the bottom ({new} rows)");
        }
        Ok(())
    };
    if let Err(e) = check.await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    log.line("The new file checks out.");
    let doubt = match doubt(s, job.id, src, p, &tmp, &plan.video, log).await {
        Ok(d) => d,
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
    };
    if stamp(src).await != before {
        let _ = tokio::fs::remove_file(&tmp).await;
        anyhow::bail!("{REPLACED}. Run it again to convert the new file");
    }

    // Swap it in: the original goes to the recycle bin (or away).
    let final_path = src.with_extension("mkv");
    set_stage(s, job.id, "Replace the original").await;
    set_live(s, job.id, |l| l.step = "Replacing the original".into()).await;
    if let Err(e) = retire_original(s, job.id, src, doubt, log).await {
        // The original is still in place: don't leave a second film behind.
        if src.exists() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        return Err(e);
    }
    tokio::fs::rename(&tmp, &final_path).await?;
    if final_path != src && tokio::fs::metadata(src).await.is_ok() {
        let _ = tokio::fs::remove_file(src).await;
    }
    log.line(format!("Saved {}", final_path.display()));
    Ok(final_path.to_string_lossy().to_string())
}

/// Why the original of a film whose flow tests the picture should stay. An
/// error when there is nowhere to keep it.
async fn doubt(s: &AppState, id: i64, src: &Path, p: &probe::Probe, new: &Path, video: &VideoOut, log: &mut Log) -> anyhow::Result<Option<String>> {
    let VideoOut::Hevc { keep: Some(limit), .. } = video else { return Ok(None) };
    let why = quality::finished(s, id, src, p, new, *limit, log).await?;
    if let (Some(why), None) = (&why, &s.config.recycle_dir) {
        anyhow::bail!("{}: {why}. There is no recycle bin to keep the original in, so it was left as it is", quality::NOT_GOOD);
    }
    Ok(why)
}

/// Runs a piece of the Dolby Vision work away from the server's own threads.
async fn dolby_work<T: Send + 'static>(
    s: &AppState,
    id: i64,
    work: impl FnOnce(dolby::Stop) -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let st = s.clone();
    let done = tokio::task::spawn_blocking(move || work(&|| st.processing.stopping(id))).await?;
    done.map_err(|e| {
        let why = format!("{e:#}");
        if why.contains("stopped by the Admin") {
            e
        } else if why.contains("No space left on device") {
            anyhow::anyhow!("{DISK_FULL}")
        } else {
            anyhow::anyhow!("{NO_DOLBY}: {why}")
        }
    })
}

/// Why a new file of that size can't be made next to `src`: not enough room
/// there, or in the recycle bin the original goes to. None: go ahead.
pub(crate) async fn no_room(s: &AppState, src: &Path, need: u64) -> Option<String> {
    let mut places = vec![("the film's disk", src.parent().unwrap_or(Path::new("/")).to_path_buf())];
    if let Some(bin) = &s.config.recycle_dir {
        let _ = tokio::fs::create_dir_all(bin).await;
        places.push(("the recycle bin's disk", bin.clone()));
    }
    for (name, p) in places {
        if let Some((_, free)) = crate::api_admin::disk(&p).await {
            if free < need {
                return Some(format!("not enough room on {name}: {:.1} GB free, {:.1} GB needed ({})", free as f64 / 1e9, need as f64 / 1e9, p.display()));
            }
        }
    }
    // An Unraid share turns new files away below its "minimum free space",
    // while the disk still says it has room: try with a small one.
    let bin = s.config.recycle_dir.as_ref()?;
    let probe = bin.join(format!(".room-{}", crate::unique()));
    let tried = tokio::fs::write(&probe, b"room?").await;
    let _ = tokio::fs::remove_file(&probe).await;
    match tried {
        Err(e) if e.kind() == std::io::ErrorKind::StorageFull => Some(format!(
            "the recycle bin takes no more files ({}). Empty it, or lower the share's minimum free space in Unraid",
            bin.display()
        )),
        _ => None,
    }
}

/// Room for this conversion and for what the ones running beside it still
/// have to write. The new file is nearly always smaller than the original;
/// this counts on it becoming as big.
async fn room_to_convert(s: &AppState, job: &Job, plan: &Plan, secs: f64) -> Option<String> {
    let size = |p: PathBuf| async move { tokio::fs::metadata(p).await.map(|m| m.len()).unwrap_or(0) };
    let mut need = size(PathBuf::from(&job.path)).await + 500_000_000;
    if let VideoOut::Hevc { kbps, dolby: true, .. } = &plan.video {
        // Three files beside each other at the end: ffmpeg's, the bare
        // picture and the finished one (8000 for the sound).
        need = need.max(((kbps + 8000) as f64 * 125.0 * secs * 3.0) as u64);
    }
    let others: Vec<String> = s.processing.live.lock().await.iter().filter(|l| l.job_id != job.id && l.converting).map(|l| l.path.clone()).collect();
    for p in others {
        let done = size(temp_path(Path::new(&p))).await;
        need += size(PathBuf::from(p)).await.saturating_sub(done);
    }
    no_room(s, Path::new(&job.path), need).await
}

/// Jobs that wait for room, and when to look again.
static NO_ROOM: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<i64, std::time::Instant>>> =
    std::sync::LazyLock::new(Default::default);
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Those still waiting, as "1,2,3" for the query that takes the next job.
fn waiting_for_room() -> String {
    let mut w = NO_ROOM.lock().unwrap();
    w.retain(|_, since| since.elapsed() < LOOK_AGAIN);
    w.keys().map(|k| k.to_string()).collect::<Vec<_>>().join(",")
}

/// Copies a file; a copy that fails half-way (a full disk) is removed.
pub(crate) async fn copy_whole(from: &Path, to: &Path) -> std::io::Result<()> {
    let done = async {
        let n = tokio::fs::copy(from, to).await?;
        if n != tokio::fs::metadata(from).await?.len() {
            return Err(std::io::Error::other("the copy came out shorter than the original"));
        }
        Ok(())
    }
    .await;
    if done.is_err() {
        let _ = tokio::fs::remove_file(to).await;
    }
    done
}

/// Moves the original out of the way: into the recycle bin if one is
/// set, otherwise it is deleted (the new file has been checked). Says where
/// it is now.
async fn retire(s: &AppState, src: &Path, log: &mut Log) -> anyhow::Result<Option<PathBuf>> {
    let Some(bin) = &s.config.recycle_dir else {
        tokio::fs::remove_file(src).await?;
        log.line("Original deleted (no recycle bin set).");
        return Ok(None);
    };
    tokio::fs::create_dir_all(bin).await?;
    let name = src.file_name().unwrap_or_default().to_string_lossy();
    let t = now().replace([':', '-'], "");
    let dest = bin.join(format!("{}.{name}", &t[..15.min(t.len())]));
    if tokio::fs::rename(src, &dest).await.is_err() {
        // Another disk or share: copy, then delete.
        copy_whole(src, &dest).await?;
        tokio::fs::remove_file(src).await?;
    }
    log.line(format!("Original moved to {}", dest.display()));
    Ok(Some(dest))
}

/// A file the Admin took away from a stuck download: to the recycle bin, or
/// deleted when there is none.
pub(crate) async fn discard(s: &AppState, path: &Path) -> anyhow::Result<()> {
    retire(s, path, &mut Log(String::new())).await.map(drop)
}

/// The same for the file a conversion was made from. It is deleted for good
/// once the new version is ready, unless there is a `doubt` about that one.
async fn retire_original(s: &AppState, job: i64, src: &Path, doubt: Option<String>, log: &mut Log) -> anyhow::Result<()> {
    if let Some(bin) = retire(s, src, log).await? {
        if let Some(why) = doubt {
            log.line(format!("It stays there: {why}"));
            let name = src.file_stem().unwrap_or_default().to_string_lossy();
            crate::activity::alert(&s.db, "convert", format!("The original of {name} stays in the recycle bin, because {why}.")).await;
            return Ok(());
        }
        crate::originals::note(s, job, &bin).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
