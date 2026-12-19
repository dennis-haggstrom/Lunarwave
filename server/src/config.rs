use std::path::PathBuf;

/// Server settings, read from environment variables so the Docker
/// container on Unraid can be configured from its template.
#[derive(Clone, Debug)]
pub struct Config {
    /// Address to listen on, e.g. 0.0.0.0:8420.
    pub listen: String,
    /// Folder for the database and cached artwork (/data in Docker).
    pub data_dir: PathBuf,
    /// Movie folders to scan (read-only), separated by `:` or `;`.
    pub movie_dirs: Vec<PathBuf>,
    /// TMDB API key (v3 key or v4 read token). Optional: without it
    /// films still show, named from their folders, with no posters.
    pub tmdb_key: Option<String>,
    pub tmdb_api: String,
    pub tmdb_images: String,
    /// First admin account, created on start when no users exist yet.
    pub admin_user: Option<String>,
    pub admin_password: Option<String>,
    /// Rescan the library every N minutes (0 = only on start / on demand).
    pub scan_interval_min: u64,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

impl Config {
    pub fn from_env() -> Self {
        let movie_dirs = var("PALANTIRI_MOVIES")
            .map(|v| {
                v.split([':', ';'])
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| PathBuf::from(s.trim()))
                    .collect()
            })
            .unwrap_or_else(|| vec![PathBuf::from("/media/movies")]);
        Self {
            listen: var("PALANTIRI_LISTEN").unwrap_or_else(|| "0.0.0.0:8420".into()),
            data_dir: PathBuf::from(var("PALANTIRI_DATA").unwrap_or_else(|| "/data".into())),
            movie_dirs,
            tmdb_key: var("TMDB_API_KEY"),
            tmdb_api: var("TMDB_API_URL").unwrap_or_else(|| "https://api.themoviedb.org/3".into()),
            tmdb_images: var("TMDB_IMAGE_URL").unwrap_or_else(|| "https://image.tmdb.org/t/p".into()),
            admin_user: var("PALANTIRI_ADMIN_USER"),
            admin_password: var("PALANTIRI_ADMIN_PASSWORD"),
            scan_interval_min: var("PALANTIRI_SCAN_INTERVAL_MIN")
                .and_then(|v| v.parse().ok())
                .unwrap_or(60),
        }
    }

    pub fn images_dir(&self) -> PathBuf {
        self.data_dir.join("images")
    }
}
