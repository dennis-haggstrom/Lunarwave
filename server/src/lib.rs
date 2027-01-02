/// A name part nobody else is using right now, for half-written files.
pub(crate) fn unique() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod library_tests;
pub mod activity;
pub mod api;
pub mod api_accounts;
pub mod api_admin;
pub mod api_hooks;
pub mod api_livetv;
pub mod api_requests;
pub mod api_shows;
pub mod app_updates;
pub mod arr;
pub mod arr_view;
pub mod auth;
pub mod backup;
pub mod bugs;
pub mod cleanup;
pub mod config;
pub mod countries;
pub mod day;
pub mod details;
pub mod find;
pub mod error;
pub mod extras;
pub mod formats;
pub mod iptv;
pub mod launcher;
pub mod look;
pub mod markers;
pub mod media;
pub mod media_arr;
pub mod names;
pub mod ocr;
pub mod originals;
pub mod processing;
pub mod removal;
pub mod tizen;
pub mod eye;
pub mod safety;
pub mod scanner;
pub mod shows;
pub mod seasons;
pub mod sized;
pub mod small;
pub mod subcheck;
pub mod subfix;
pub mod subquality;
pub mod subtitles;
pub mod thumbs;
pub mod together;
pub mod mine;
pub mod kids;
pub mod limits;
pub mod remote;
pub mod rights;
pub mod prepare;
pub mod versions;
pub mod preview;
pub mod protect;
pub mod keyframes;
pub mod recap;
pub mod release;
pub mod picture_check;
pub mod tmdb;
pub mod unchanged;
pub mod updates;
pub mod version;
pub mod words;

use std::sync::Arc;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use tokio::sync::Mutex;

pub use config::Config;

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub config: Arc<Config>,
    pub tmdb: Option<tmdb::Tmdb>,
    pub radarr: Option<arr::ArrClient>,
    pub sonarr: Option<arr::ArrClient>,
    pub scan_lock: Arc<Mutex<()>>,
    pub iptv_lock: Arc<Mutex<()>>,
    pub last_scan: Arc<Mutex<Option<(String, scanner::ScanReport)>>>,
    pub subcheck_lock: Arc<Mutex<()>>,
    /// Woken by Radarr/Sonarr webhooks: something was imported or changed.
    pub rescan: Arc<tokio::sync::Notify>,
    pub processing: processing::Shared,
    pub audiocheck_lock: Arc<Mutex<()>>,
    /// What keys for links are made with (auth::link_key).
    pub link_secret: Arc<Vec<u8>>,
}

pub fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The database changes this version knows (their numbers).
pub fn schema() -> Vec<i64> {
    MIGRATIONS.iter().map(|m| m.version).collect()
}

impl AppState {
    pub async fn new(config: Config) -> anyhow::Result<Self> {
        tokio::fs::create_dir_all(&config.data_dir).await?;
        tokio::fs::create_dir_all(config.images_dir()).await?;
        let opts = SqliteConnectOptions::new()
            .filename(config.data_dir.join("palantiri.db"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            // Wait for a busy write rather than fail (big live TV refreshes).
            .busy_timeout(std::time::Duration::from_secs(30))
            .foreign_keys(true);
        let db = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await?;
        MIGRATIONS.run(&db).await?;
        auth::scramble_sign_ins(&db).await?;
        let tmdb = config
            .tmdb_key
            .clone()
            .map(|k| tmdb::Tmdb::new(k, config.tmdb_api.clone(), config.tmdb_images.clone()));
        let radarr = config.radarr.clone().map(arr::ArrClient::new);
        let sonarr = config.sonarr.clone().map(arr::ArrClient::new);
        let link_secret = Arc::new(auth::link_secret(&config.data_dir).await?);
        sized::set_secret(&link_secret);
        let state = Self {
            db,
            link_secret,
            radarr,
            sonarr,
            config: Arc::new(config),
            tmdb,
            scan_lock: Arc::new(Mutex::new(())),
            iptv_lock: Arc::new(Mutex::new(())),
            last_scan: Arc::new(Mutex::new(None)),
            subcheck_lock: Arc::new(Mutex::new(())),
            rescan: Arc::new(tokio::sync::Notify::new()),
            processing: Arc::new(processing::Engine::default()),
            audiocheck_lock: Arc::new(Mutex::new(())),
        };
        processing::seed(&state.db).await?;
        processing::add_hevc_flow(&state.db).await?;
        processing::add_quality_flow(&state.db).await?;
        processing::add_tested_flow(&state.db).await?;
        media_arr::seed(&state.db).await?;
        state.ensure_admin().await?;
        Ok(state)
    }

    /// Creates the first admin from LUNARWAVE_ADMIN_USER / _PASSWORD
    /// when the server has no users yet.
    async fn ensure_admin(&self) -> anyhow::Result<()> {
        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
            .fetch_one(&self.db)
            .await?;
        if count == 0 {
            if let (Some(name), Some(pw)) = (&self.config.admin_user, &self.config.admin_password) {
                sqlx::query("INSERT INTO users (name, password_hash, is_admin, created_at) VALUES (?, ?, 1, ?)")
                    .bind(name)
                    .bind(auth::hash_password(pw)?)
                    .bind(now())
                    .execute(&self.db)
                    .await?;
                tracing::info!("created the Admin account {name:?}");
            } else {
                tracing::info!("no users yet: open the app to create the Admin account");
            }
        }
        Ok(())
    }
}
