//! Starts the server and swaps it for another version when the Keeper asks
//! from the web page. It runs as the container's first program
//! (`palantiri-server launch`), so an update needs no access to Docker: the
//! new version is a folder in <data>/versions, and only the program inside
//! this container is replaced.
//!
//! Before a new version runs, the database is copied. If the new version
//! stops, or doesn't answer, the old one is started again with that copy.
//!
//! This file is part of the image and is NOT replaced by an update from the
//! web page. CI counts it into PALANTIRI_BASE, so a change here asks for one
//! Force update in Unraid.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sqlx::Connection;

/// The server stops with this code when it wants the launcher to look at
/// the request file.
pub const SWAP: i32 = 75;
const SERVER: &str = "palantiri-server";
/// A new version has this long to answer (big databases take a while).
const ANSWER_WITHIN: Duration = Duration::from_secs(300);
/// ... and must then keep running this long before it counts as good.
const STEADY_FOR: Duration = Duration::from_secs(30);

/// About one version, in <data>/versions/<build>/info.json.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub build: i64,
    /// The database changes this version knows.
    pub schema: Vec<i64>,
    /// The version that ran before it, and when it took over.
    #[serde(default)]
    pub prev: Option<i64>,
    #[serde(default)]
    pub since: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Request {
    pub to: i64,
    /// Going back to the version before, rather than on to a new one.
    #[serde(default)]
    pub back: bool,
}

/// What to do if the version being tried doesn't work.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Trial {
    pub from: i64,
    pub back: bool,
    /// The database to put back.
    pub db: Option<PathBuf>,
}

/// How the last change of version went, for the web page.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Outcome {
    pub from: i64,
    pub to: i64,
    pub back: bool,
    pub ok: bool,
    pub message: String,
    pub at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The build inside the image, as last seen (it changes with a Force update).
    pub image: i64,
    pub current: i64,
    #[serde(default)]
    pub trial: Option<Trial>,
    /// A database to put in place before starting (kept until it's done, so
    /// a power cut halfway is no problem).
    #[serde(default)]
    pub restore: Option<PathBuf>,
    #[serde(default)]
    pub last: Option<Outcome>,
}

pub fn versions_dir(data: &Path) -> PathBuf {
    data.join("versions")
}

pub fn read<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Writes the whole file or nothing.
pub fn write<T: Serialize>(p: &Path, v: &T) -> anyhow::Result<()> {
    let tmp = p.with_extension("part");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, p)?;
    Ok(())
}

pub fn info(data: &Path, build: i64) -> Option<Info> {
    let d = versions_dir(data).join(build.to_string());
    if !d.join(SERVER).is_file() {
        return None;
    }
    read(&d.join("info.json"))
}

pub fn state(data: &Path) -> Option<State> {
    read(&versions_dir(data).join("state.json"))
}

/// Can `to` use the database as `from` leaves it? Only if `from` made no
/// change to it that `to` doesn't know.
pub fn same_db(from: &Info, to: &Info) -> bool {
    from.schema.iter().all(|m| to.schema.contains(m))
}

struct Launcher {
    data: PathBuf,
    /// The version in the image.
    release: PathBuf,
    state: State,
}

/// Runs until the container stops; returns the exit code.
pub async fn run() -> anyhow::Result<i32> {
    let config = crate::Config::from_env();
    let release: PathBuf = std::env::var("PALANTIRI_RELEASE")
        .unwrap_or_else(|_| "/opt/palantiri/release".into())
        .into();
    let image: i64 = std::env::var("PALANTIRI_IMAGE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let health = health_url(&config.listen);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut int = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;

    let why_root = crate::rights::step_down(&config).await.err();
    if let Some(why) = &why_root {
        tracing::warn!("still running as root: {why}");
    }

    let mut l = Launcher { data: config.data_dir, release, state: State::default() };
    // Without a build number or a writable folder there is nothing to
    // choose between: just run the image's own version.
    let managed = image > 0
        && match l.arrive(image).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("updates from the web page are off: {e:#}");
                false
            }
        };
    if !managed {
        l.state = State { image, current: image, ..State::default() };
    }

    loop {
        if managed {
            if let Some(db) = l.state.restore.clone() {
                l.put_back(&db)?;
            }
        }
        let build = l.state.current;
        let dir = l.dir(build);
        tracing::info!("starting version {build}");
        let mut cmd = tokio::process::Command::new(dir.join(SERVER));
        cmd.env("PALANTIRI_APPS", dir.join("apps"))
            // Its conversions stop with it (see the kill below).
            .process_group(0)
            .env_remove(crate::rights::WHY_ROOT);
        match &why_root {
            Some(why) => cmd.env(crate::rights::WHY_ROOT, why),
            // root's own home is closed to it now.
            None => cmd.env("HOME", "/tmp"),
        };
        if managed {
            cmd.env("PALANTIRI_IMAGE", build.to_string()).env("PALANTIRI_LAUNCHER", "1");
        } else {
            cmd.env_remove("PALANTIRI_LAUNCHER");
        }
        let mut problem = None;
        let mut code = 1;
        match cmd.spawn() {
            Err(e) => problem = Some(format!("it couldn't be started ({e})")),
            Ok(mut child) => {
                let pid = child.id().map(|p| p as i32).unwrap_or(0);
                let trying = l.state.trial.is_some();
                let mut stopping = false;
                let started = Instant::now();
                let check = watch(&health);
                tokio::pin!(check);
                let mut checking = trying;
                loop {
                    tokio::select! {
                        st = child.wait() => {
                            code = st.ok().and_then(|s| s.code()).unwrap_or(1);
                            if checking && !stopping {
                                problem = Some(format!("it stopped after {} seconds", started.elapsed().as_secs()));
                            }
                            break;
                        }
                        good = &mut check, if checking => {
                            checking = false;
                            if good {
                                l.settled();
                            } else {
                                problem = Some("it didn't answer within 5 minutes".into());
                                signal(-pid, libc::SIGKILL);
                            }
                        }
                        _ = term.recv() => { stopping = true; signal(pid, libc::SIGTERM); }
                        _ = int.recv() => { stopping = true; signal(pid, libc::SIGTERM); }
                    }
                }
                // Conversions it left behind.
                signal(-pid, libc::SIGKILL);
                if stopping {
                    return Ok(code);
                }
            }
        }
        if let Some(why) = problem {
            if l.state.trial.is_some() {
                tracing::error!("version {build}: {why}; going back");
                l.undo(&why)?;
                continue;
            }
            tracing::error!("version {build}: {why}");
            return Ok(code);
        }
        if !managed || code != SWAP {
            return Ok(code);
        }
        let file = versions_dir(&l.data).join("request.json");
        if let Some(req) = read::<Request>(&file) {
            if let Err(e) = l.change(&req).await {
                tracing::error!("changing to version {}: {e:#}", req.to);
                l.outcome(build, req.to, req.back, false, format!("{e:#}"));
                l.save()?;
            }
        }
        let _ = std::fs::remove_file(&file);
        // Never spin if something keeps asking.
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

impl Launcher {
    /// Where a version is: the image's own runs from the image.
    fn dir(&self, build: i64) -> PathBuf {
        if build == self.state.image {
            self.release.clone()
        } else {
            versions_dir(&self.data).join(build.to_string())
        }
    }

    fn save(&self) -> anyhow::Result<()> {
        write(&versions_dir(&self.data).join("state.json"), &self.state)
    }

    /// The container started: is this a new image (Force update)?
    async fn arrive(&mut self, image: i64) -> anyhow::Result<()> {
        let dir = versions_dir(&self.data);
        std::fs::create_dir_all(&dir)?;
        let _ = std::fs::remove_file(dir.join("request.json"));
        self.keep_image(image)?;
        let Some(mut st) = state(&self.data) else {
            self.state = State { image, current: image, ..State::default() };
            return self.save();
        };
        let new_image = st.image != image;
        st.image = image;
        self.state = st;
        if new_image {
            // Whatever was being tried is overtaken by the new image, but a
            // database waiting to be put back still is.
            if let Some(db) = self.state.restore.clone() {
                self.put_back(&db)?;
            }
            if self.state.trial.take().is_some() {
                tracing::info!("the image changed while a version was being tried");
            }
            if self.state.current != image {
                self.change(&Request { to: image, back: false }).await?;
            }
        } else if info(&self.data, self.state.current).is_none() && self.state.current != image {
            // Its folder was deleted by hand.
            tracing::warn!("version {} is gone; using the image's", self.state.current);
            self.state.current = image;
            self.state.trial = None;
        }
        self.save()
    }

    /// Keeps a copy of the image's version, to go back to after the next one.
    fn keep_image(&self, image: i64) -> anyhow::Result<()> {
        if info(&self.data, image).is_some() {
            return Ok(());
        }
        let to = versions_dir(&self.data).join(image.to_string());
        let part = versions_dir(&self.data).join(format!("{image}.part"));
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(part.join("apps"))?;
        std::fs::copy(self.release.join(SERVER), part.join(SERVER))?;
        if let Ok(rd) = std::fs::read_dir(self.release.join("apps")) {
            for f in rd.flatten().filter(|f| f.path().is_file()) {
                std::fs::copy(f.path(), part.join("apps").join(f.file_name()))?;
            }
        }
        write(&part.join("info.json"), &Info { build: image, schema: crate::schema(), ..Info::default() })?;
        let _ = std::fs::remove_dir_all(&to);
        std::fs::rename(&part, &to)?;
        Ok(())
    }

    /// Makes another version the current one, on trial.
    async fn change(&mut self, req: &Request) -> anyhow::Result<()> {
        let from = self.state.current;
        anyhow::ensure!(req.to != from, "that version is already running");
        let old = info(&self.data, from);
        let mut new = info(&self.data, req.to).ok_or_else(|| anyhow::anyhow!("version {} isn't here", req.to))?;
        let dir = versions_dir(&self.data);
        let mut trial = Trial { from, back: req.back, db: None };
        let mut restore = None;
        if req.back {
            let old = old.ok_or_else(|| anyhow::anyhow!("version {from} isn't here"))?;
            anyhow::ensure!(old.prev == Some(req.to), "version {} isn't the one before", req.to);
            if !same_db(&old, &new) {
                let before = dir.join(from.to_string()).join("before.db");
                anyhow::ensure!(before.is_file(), "the database copy from before version {from} is gone");
                // What is there now is kept next to the nightly backups.
                let backups = self.data.join("backups");
                std::fs::create_dir_all(&backups)?;
                let left = backups.join(format!("undone-version-{from}.db"));
                self.copy_db(&left).await?;
                trial.db = Some(left);
                restore = Some(before);
            }
        } else {
            let before = dir.join(req.to.to_string()).join("before.db");
            self.copy_db(&before).await?;
            trial.db = Some(before);
            new.prev = Some(from);
            new.since = Some(crate::now());
            write(&dir.join(req.to.to_string()).join("info.json"), &new)?;
        }
        self.state.trial = Some(trial);
        self.state.restore = restore;
        self.state.current = req.to;
        self.save()
    }

    /// The version on trial works.
    fn settled(&mut self) {
        let Some(t) = self.state.trial.take() else { return };
        tracing::info!("version {} works", self.state.current);
        self.outcome(t.from, self.state.current, t.back, true, String::new());
        if let Err(e) = self.save() {
            tracing::warn!("saving the version: {e:#}");
        }
        self.tidy();
    }

    /// The version on trial doesn't work: back to the one before.
    fn undo(&mut self, why: &str) -> anyhow::Result<()> {
        let Some(t) = self.state.trial.take() else { return Ok(()) };
        self.outcome(t.from, self.state.current, t.back, false, why.to_string());
        self.state.current = t.from;
        self.state.restore = t.db;
        self.save()
    }

    fn outcome(&mut self, from: i64, to: i64, back: bool, ok: bool, message: String) {
        self.state.last = Some(Outcome { from, to, back, ok, message, at: crate::now() });
    }

    /// Deletes versions nobody can go back to.
    fn tidy(&self) {
        let cur = self.state.current;
        let prev = info(&self.data, cur).and_then(|i| i.prev);
        let Ok(rd) = std::fs::read_dir(versions_dir(&self.data)) else { return };
        for e in rd.flatten().filter(|e| e.path().is_dir()) {
            let name = e.file_name().to_string_lossy().to_string();
            let build = name.trim_end_matches(".part").parse::<i64>().ok();
            let keep = !name.ends_with(".part")
                && (build == Some(cur) || build == prev || build == Some(self.state.image));
            // Only folders this file made.
            if build.is_some() && !keep {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }

    fn db(&self) -> PathBuf {
        self.data.join("palantiri.db")
    }

    /// A consistent copy of the database (the server is stopped).
    async fn copy_db(&self, to: &Path) -> anyhow::Result<()> {
        let part = to.with_extension("db.part");
        let _ = std::fs::remove_file(&part);
        let opts = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(self.db())
            .busy_timeout(Duration::from_secs(30));
        let mut c = sqlx::SqliteConnection::connect_with(&opts).await?;
        sqlx::query("VACUUM INTO ?").bind(part.to_string_lossy().to_string()).execute(&mut c).await?;
        c.close().await?;
        std::fs::File::open(&part)?.sync_all()?;
        std::fs::rename(&part, to)?;
        Ok(())
    }

    /// Puts a copy in place of the database. The copy stays where it is.
    fn put_back(&mut self, copy: &Path) -> anyhow::Result<()> {
        let db = self.db();
        let part = self.data.join("palantiri.db.part");
        std::fs::copy(copy, &part)?;
        std::fs::File::open(&part)?.sync_all()?;
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(self.data.join(format!("palantiri.db{ext}")));
        }
        std::fs::rename(&part, &db)?;
        tracing::info!("put back the database from {}", copy.display());
        self.state.restore = None;
        self.save()
    }
}

fn signal(pid: i32, sig: i32) {
    // 0 and -0 would mean our own group.
    if pid != 0 {
        unsafe { libc::kill(pid, sig) };
    }
}

fn health_url(listen: &str) -> String {
    let (host, port) = listen.rsplit_once(':').unwrap_or(("", "8420"));
    let host = match host {
        "" | "0.0.0.0" | "[::]" => "127.0.0.1",
        h => h,
    };
    format!("http://{host}:{port}/api/health")
}

/// True once the server answers and still does after a while.
async fn watch(url: &str) -> bool {
    let Ok(http) = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(10)).build() else {
        return true;
    };
    let ok = async || http.get(url).send().await.is_ok_and(|r| r.status().is_success());
    let start = Instant::now();
    while start.elapsed() < ANSWER_WITHIN {
        if ok().await {
            tokio::time::sleep(STEADY_FOR).await;
            if ok().await {
                return true;
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn exec(data: &Path, sql: &str) {
        let opts = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(data.join("palantiri.db"))
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .create_if_missing(true);
        let mut c = sqlx::SqliteConnection::connect_with(&opts).await.unwrap();
        sqlx::raw_sql(sql).execute(&mut c).await.unwrap();
        c.close().await.unwrap();
    }

    async fn rows(data: &Path) -> i64 {
        let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(data.join("palantiri.db"));
        let mut c = sqlx::SqliteConnection::connect_with(&opts).await.unwrap();
        let n = sqlx::query_scalar("SELECT COUNT(*) FROM t").fetch_one(&mut c).await.unwrap();
        c.close().await.unwrap();
        n
    }

    fn add(data: &Path, build: i64, schema: &[i64]) {
        let d = versions_dir(data).join(build.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(SERVER), "x").unwrap();
        write(&d.join("info.json"), &Info { build, schema: schema.to_vec(), ..Info::default() }).unwrap();
    }

    /// An image with build 10 that has run once.
    async fn start(tmp: &Path) -> Launcher {
        let release = tmp.join("release");
        std::fs::create_dir_all(release.join("apps")).unwrap();
        std::fs::write(release.join(SERVER), "ten").unwrap();
        std::fs::write(release.join("apps/a.apk"), "app").unwrap();
        let data = tmp.join("data");
        std::fs::create_dir_all(&data).unwrap();
        exec(&data, "CREATE TABLE t (x); INSERT INTO t VALUES (1)").await;
        let mut l = Launcher { data, release, state: State::default() };
        l.arrive(10).await.unwrap();
        assert_eq!(l.state.current, 10);
        l
    }

    fn restore(l: &mut Launcher) {
        if let Some(db) = l.state.restore.clone() {
            l.put_back(&db).unwrap();
        }
    }

    #[tokio::test]
    async fn failed_update_puts_everything_back() {
        let tmp = tempfile::tempdir().unwrap();
        let mut l = start(tmp.path()).await;
        assert!(versions_dir(&l.data).join("10/apps/a.apk").is_file());
        add(&l.data, 11, &[1, 99]);
        l.change(&Request { to: 11, back: false }).await.unwrap();
        assert_eq!(state(&l.data).unwrap().current, 11);
        exec(&l.data, "INSERT INTO t VALUES (2)").await;
        l.undo("it stopped").unwrap();
        restore(&mut l);
        assert_eq!((l.state.current, rows(&l.data).await), (10, 1));
        let last = state(&l.data).unwrap().last.unwrap();
        assert!(!last.ok && last.to == 11);
    }

    #[tokio::test]
    async fn going_back_restores_only_a_changed_database() {
        for (extra, left) in [(true, 1), (false, 2)] {
            let tmp = tempfile::tempdir().unwrap();
            let mut l = start(tmp.path()).await;
            let mut schema = crate::schema();
            if extra {
                schema.push(9999);
            }
            add(&l.data, 11, &schema);
            l.change(&Request { to: 11, back: false }).await.unwrap();
            l.settled();
            exec(&l.data, "INSERT INTO t VALUES (2)").await;
            assert!(l.change(&Request { to: 7, back: true }).await.is_err());
            l.change(&Request { to: 10, back: true }).await.unwrap();
            restore(&mut l);
            assert_eq!((l.state.current, rows(&l.data).await), (10, left));
            assert_eq!(l.data.join("backups/undone-version-11.db").is_file(), extra);
            // Version 10 won't start after all: on with 11 and all its data.
            l.undo("no").unwrap();
            restore(&mut l);
            assert_eq!((l.state.current, rows(&l.data).await), (11, 2));
        }
    }

    #[tokio::test]
    async fn restarts_keep_the_version_and_a_new_image_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let mut l = start(tmp.path()).await;
        add(&l.data, 11, &crate::schema());
        l.change(&Request { to: 11, back: false }).await.unwrap();
        // The container restarts halfway through the trial.
        l.state = State::default();
        l.arrive(10).await.unwrap();
        assert_eq!(l.state.current, 11);
        assert!(l.state.trial.is_some());
        l.settled();
        // Force update in Unraid.
        l.arrive(12).await.unwrap();
        assert_eq!((l.state.current, l.state.image), (12, 12));
        assert_eq!(info(&l.data, 12).unwrap().prev, Some(11));
        l.settled();
        assert!(info(&l.data, 10).is_none(), "tidied");
        assert!(info(&l.data, 11).is_some());
    }

    #[test]
    fn health_address() {
        assert_eq!(health_url("0.0.0.0:8420"), "http://127.0.0.1:8420/api/health");
        assert_eq!(health_url("192.168.1.2:90"), "http://192.168.1.2:90/api/health");
    }
}
