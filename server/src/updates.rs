//! Updating from the web page: fetches the newest version from the registry
//! into <data>/versions, checks it, and hands over to the launcher (see
//! launcher.rs), which can also go back to the version before.
//!
//! Only the image CI published under PALANTIRI_IMAGE_REPO is ever fetched,
//! and every byte is checked against the registry's digest.

use std::io::Read as _;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde::Serialize;
use sha2::Digest as _;
use tokio::io::AsyncWriteExt as _;

use crate::AppState;
use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::launcher::{self, Info, Request};
use crate::version::{Newest, Registry};

pub use crate::launcher::SWAP;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/update", post(update))
        .route("/api/admin/update/back", post(back))
}

/// What the web page shows while it runs.
#[derive(Serialize, Clone, Default)]
pub struct Progress {
    /// "" (nothing going on), "downloading", "checking" or "restarting".
    pub phase: &'static str,
    pub percent: u8,
    pub to: Option<i64>,
    /// Why the last try stopped before the restart.
    pub error: Option<String>,
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress { phase: "", percent: 0, to: None, error: None });
static SWAPPING: AtomicBool = AtomicBool::new(false);
static SWAP_NOW: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn progress() -> Progress {
    PROGRESS.lock().unwrap().clone()
}

/// Started by our launcher, so the version can be changed from here.
pub fn available() -> bool {
    std::env::var("PALANTIRI_LAUNCHER").is_ok_and(|v| v == "1") && running().is_some()
}

pub fn running() -> Option<i64> {
    std::env::var("PALANTIRI_IMAGE").ok().and_then(|v| v.parse().ok())
}

/// The new version needs more than its own program: the rest of the image
/// (ffmpeg and so on) changed too, which only Unraid can replace.
pub fn needs_unraid(new: &Newest) -> bool {
    new.base.is_empty() || std::env::var("PALANTIRI_BASE").ok().as_deref() != Some(new.base.as_str())
}

/// The version one can go back to.
#[derive(Serialize)]
pub struct Previous {
    build: i64,
    /// When the running version took over from it.
    since: Option<String>,
    /// Going back also puts the database of that moment back.
    old_data: bool,
}

pub fn previous(data: &Path) -> Option<Previous> {
    if !available() {
        return None;
    }
    let cur = launcher::info(data, running()?)?;
    let prev = launcher::info(data, cur.prev?)?;
    Some(Previous { build: prev.build, old_data: !launcher::same_db(&cur, &prev), since: cur.since })
}

pub fn swapping() -> bool {
    SWAPPING.load(Ordering::SeqCst)
}

pub async fn wait_for_swap() {
    SWAP_NOW.notified().await;
}

/// Takes the one place for a change of version.
fn begin(phase: &'static str, to: i64) -> Result<(), ApiError> {
    if !available() {
        return Err(ApiError::BadRequest("this server can't change its own version".into()));
    }
    let trial = launcher::state(&data_dir()).is_some_and(|s| s.trial.is_some());
    let mut p = PROGRESS.lock().unwrap();
    if !p.phase.is_empty() || trial {
        return Err(ApiError::BadRequest("the version is already being changed; wait a minute".into()));
    }
    *p = Progress { phase, to: Some(to), ..Progress::default() };
    Ok(())
}

fn data_dir() -> std::path::PathBuf {
    crate::Config::from_env().data_dir
}

fn step(phase: &'static str, percent: u8) {
    let mut p = PROGRESS.lock().unwrap();
    p.phase = phase;
    p.percent = percent;
}

fn swap(data: &Path, req: &Request) -> anyhow::Result<()> {
    launcher::write(&launcher::versions_dir(data).join("request.json"), req)?;
    step("restarting", 100);
    SWAPPING.store(true, Ordering::SeqCst);
    tokio::spawn(async {
        // Long enough for the page to read "restarting".
        tokio::time::sleep(Duration::from_secs(3)).await;
        tracing::info!("stopping for another version");
        SWAP_NOW.notify_one();
        // Streams and open pages would keep the server up for hours.
        tokio::time::sleep(Duration::from_secs(4)).await;
        std::process::exit(SWAP);
    });
    Ok(())
}

async fn update(State(s): State<AppState>, AdminUser(user): AdminUser) -> Result<Json<Progress>, ApiError> {
    let new = crate::version::newest(true)
        .await
        .ok_or_else(|| ApiError::BadRequest("couldn't reach the place new versions come from; try again later".into()))?;
    if running().is_some_and(|r| new.build <= r) {
        return Err(ApiError::BadRequest("this is already the newest version".into()));
    }
    if needs_unraid(&new) {
        return Err(ApiError::BadRequest("this version has to come through Force update in Unraid".into()));
    }
    begin("downloading", new.build)?;
    crate::activity::log(&s.db, "update", format!("{} started the update to version {}.", user.name, new.build)).await;
    let data = s.config.data_dir.clone();
    tokio::spawn(async move {
        let to = new.build;
        let done = match fetch(&data, &new).await {
            Ok(()) => swap(&data, &Request { to, back: false }),
            Err(e) => Err(e),
        };
        if let Err(e) = done {
            let _ = tokio::fs::remove_dir_all(part_dir(&data, to)).await;
            *PROGRESS.lock().unwrap() = Progress { to: Some(to), error: Some(format!("{e:#}")), ..Progress::default() };
            crate::activity::alert(&s.db, "update", format!("The update to version {to} stopped: {e:#}. Nothing was changed.")).await;
        }
    });
    Ok(Json(progress()))
}

async fn back(State(s): State<AppState>, AdminUser(user): AdminUser) -> Result<Json<Progress>, ApiError> {
    let prev = previous(&s.config.data_dir)
        .ok_or_else(|| ApiError::BadRequest("there is no earlier version to go back to".into()))?;
    begin("restarting", prev.build)?;
    crate::activity::log(&s.db, "update", format!("{} asked to go back to version {}.", user.name, prev.build)).await;
    if let Err(e) = swap(&s.config.data_dir, &Request { to: prev.build, back: true }) {
        *PROGRESS.lock().unwrap() = Progress::default();
        return Err(e.into());
    }
    Ok(Json(progress()))
}

fn part_dir(data: &Path, build: i64) -> std::path::PathBuf {
    launcher::versions_dir(data).join(format!("{build}.part"))
}

/// Downloads, checks and unpacks a version into <data>/versions/<build>.
async fn fetch(data: &Path, new: &Newest) -> anyhow::Result<()> {
    if launcher::info(data, new.build).is_some() {
        return Ok(());
    }
    // The download, the same again unpacked, and copies of the database.
    let db = tokio::fs::metadata(data.join("palantiri.db")).await.map(|m| m.len()).unwrap_or(0);
    let need = new.size * 5 / 2 + db * 3 + 200_000_000;
    if let Some((_, free)) = crate::api_admin::disk(data).await {
        anyhow::ensure!(free > need, "the server's disk needs {} MB free", need / 1_000_000);
    }
    let part = part_dir(data, new.build);
    let _ = tokio::fs::remove_dir_all(&part).await;
    tokio::fs::create_dir_all(part.join("apps")).await?;
    let file = part.join("release.tgz");
    download(new, &file).await?;

    step("checking", 100);
    let (from, to) = (file.clone(), part.clone());
    tokio::task::spawn_blocking(move || unpack(&from, &to)).await??;
    tokio::fs::remove_file(&file).await?;
    // Does it run here?
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new(part.join("palantiri-server")).arg("--schema").kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| anyhow::anyhow!("the new version doesn't answer"))??;
    let schema: Vec<i64> = serde_json::from_slice(&out.stdout)
        .ok()
        .filter(|_| out.status.success())
        .ok_or_else(|| anyhow::anyhow!("the new version can't run on this server"))?;
    launcher::write(&part.join("info.json"), &Info { build: new.build, schema, ..Info::default() })?;
    let to = launcher::versions_dir(data).join(new.build.to_string());
    let _ = tokio::fs::remove_dir_all(&to).await;
    tokio::fs::rename(&part, &to).await?;
    Ok(())
}

async fn download(new: &Newest, file: &Path) -> anyhow::Result<()> {
    let mut r = Registry::open().await?.blob(&new.layer).await?;
    let mut out = tokio::fs::File::create(file).await?;
    let mut hash = sha2::Sha256::new();
    let mut got = 0u64;
    while let Some(chunk) = r.chunk().await? {
        got += chunk.len() as u64;
        anyhow::ensure!(got <= new.size, "the download is bigger than it should be");
        hash.update(&chunk);
        out.write_all(&chunk).await?;
        step("downloading", (100 * got / new.size.max(1)) as u8);
    }
    out.sync_all().await?;
    anyhow::ensure!(
        format!("sha256:{}", hex::encode(hash.finalize())) == new.layer,
        "the download is damaged"
    );
    Ok(())
}

/// Takes the server and the apps out of the image's last layer. Nothing
/// else in it is looked at, and names never become paths.
fn unpack(layer: &Path, to: &Path) -> anyhow::Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(layer)?));
    let mut server = false;
    for entry in tar.entries()? {
        let mut e = entry?;
        if !e.header().entry_type().is_file() {
            continue;
        }
        let path = e.path()?.to_string_lossy().to_string();
        let Some(name) = path.trim_start_matches("./").strip_prefix("opt/palantiri/release/") else { continue };
        let target = match name.strip_prefix("apps/") {
            // With the Windows and Ubuntu apps' signatures: apps refuse an update without.
            Some(app) if app == "version.json" || crate::app_updates::kind_of(app.strip_suffix(".sig").unwrap_or(app)).is_some() => {
                if app.contains(['/', '\\']) || app.starts_with('.') {
                    continue;
                }
                to.join("apps").join(app)
            }
            None if name == "palantiri-server" => {
                server = true;
                to.join(name)
            }
            _ => continue,
        };
        let mut f = std::fs::File::create(&target)?;
        std::io::copy(&mut e.by_ref(), &mut f)?;
        f.sync_all()?;
        #[cfg(unix)]
        if name == "palantiri-server" {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    anyhow::ensure!(server, "the download has no server in it");
    Ok(())
}

/// Once the launcher knows how a change of version went, writes it in the
/// activity log (one time).
pub async fn after_start(s: AppState) {
    if !available() {
        return;
    }
    for _ in 0..120 {
        let Some(st) = launcher::state(&s.config.data_dir) else { return };
        if st.trial.is_none() {
            let Some(o) = st.last else { return };
            let noted: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'update_noted'")
                .fetch_optional(&s.db)
                .await
                .ok()
                .flatten();
            if noted.as_deref() == Some(o.at.as_str()) {
                return;
            }
            let _ = sqlx::query("INSERT INTO settings (key, value) VALUES ('update_noted', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
                .bind(&o.at)
                .execute(&s.db)
                .await;
            if o.ok {
                let what = if o.back { "Went back" } else { "Updated" };
                crate::activity::log(&s.db, "update", format!("{what} from version {} to {}.", o.from, o.to)).await;
            } else {
                let text = format!("Version {} didn't work ({}), so the server is on version {} again.", o.to, o.message, o.from);
                crate::activity::alert(&s.db, "update", text).await;
            }
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(files: &[(&str, &str)]) -> tempfile::NamedTempFile {
        let f = tempfile::NamedTempFile::new().unwrap();
        let mut t = tar::Builder::new(flate2::write::GzEncoder::new(f.reopen().unwrap(), flate2::Compression::fast()));
        for (name, body) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            // Written by hand: set_path refuses "..", which is the point here.
            h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_cksum();
            t.append(&h, body.as_bytes()).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap();
        f
    }

    #[test]
    fn unpacks_only_the_server_and_the_apps() {
        let tmp = tempfile::tempdir().unwrap();
        let to = tmp.path().join("v");
        std::fs::create_dir_all(to.join("apps")).unwrap();
        let l = layer(&[
            ("opt/palantiri/release/palantiri-server", "bin"),
            ("opt/palantiri/release/apps/version.json", "{}"),
            ("opt/palantiri/release/apps/Lunarwave-windows.zip", "zip"),
            ("opt/palantiri/release/apps/Lunarwave-windows.zip.sig", "sig"),
            ("opt/palantiri/release/apps/Lunarwave-ubuntu.deb", "deb"),
            ("opt/palantiri/release/apps/Lunarwave-ubuntu.deb.sig", "sig"),
            ("opt/palantiri/release/apps/../../evil.apk", "no"),
            ("opt/palantiri/release/apps/../../arm64.apk", "no"),
            ("etc/passwd", "no"),
        ]);
        unpack(l.path(), &to).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("palantiri-server")).unwrap(), "bin");
        assert_eq!(std::fs::read_dir(to.join("apps")).unwrap().count(), 5);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        assert!(unpack(layer(&[("etc/x", "y")]).path(), &to).is_err());
    }
}
