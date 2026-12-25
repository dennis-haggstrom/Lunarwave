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
    /// TV show folders (read-only): one folder per show, seasons inside.
    pub show_dirs: Vec<PathBuf>,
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
    /// Video conversion on the GPU: none, vaapi (Intel/AMD), qsv (Intel) or nvenc (NVIDIA).
    pub hwaccel: String,
    pub render_device: String,
    /// Radarr (films) and Sonarr (shows), where requests are sent.
    pub radarr: Option<Arr>,
    pub sonarr: Option<Arr>,
    /// Where replaced originals go (empty: deleted once the new file checks out).
    pub recycle_dir: Option<PathBuf>,
}

/// One Radarr or Sonarr server. Root folder and quality profile are
/// optional: without them the first ones Radarr/Sonarr lists are used.
#[derive(Clone, Debug)]
pub struct Arr {
    pub url: String,
    pub key: String,
    pub root_folder: Option<String>,
    pub quality_profile: Option<String>,
}

impl Arr {
    fn from_env(prefix: &str) -> Option<Self> {
        Some(Self {
            url: var(&format!("{prefix}_URL"))?
                .trim_end_matches('/')
                .to_string(),
            key: var(&format!("{prefix}_API_KEY"))?,
            root_folder: var(&format!("{prefix}_ROOT_FOLDER")),
            quality_profile: var(&format!("{prefix}_QUALITY_PROFILE")),
        })
    }
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// Our own settings: LUNARWAVE_<name>, or PALANTIRI_<name> as they were called
/// before the app changed its name (containers out there still have those).
pub fn own(name: &str) -> Option<String> {
    var(&format!("LUNARWAVE_{name}")).or_else(|| var(&format!("PALANTIRI_{name}")))
}

/// The folder and the address, by either name, but the old one first: the
/// image sets it, and a launcher from an older image only knows that one. Both
/// have to find the same database.
fn fixed(name: &str) -> Option<String> {
    var(&format!("PALANTIRI_{name}")).or_else(|| var(&format!("LUNARWAVE_{name}")))
}

impl Config {
    pub fn from_env() -> Self {
        let dirs = |name: &str, default: &str| -> Vec<PathBuf> {
            own(name)
                .map(|v| {
                    v.split([':', ';'])
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| PathBuf::from(s.trim()))
                        .collect()
                })
                .unwrap_or_else(|| vec![PathBuf::from(default)])
        };
        let movie_dirs = dirs("MOVIES", "/media/movies");
        let show_dirs = dirs("SHOWS", "/media/tv");
        Self {
            listen: fixed("LISTEN").unwrap_or_else(|| "0.0.0.0:8420".into()),
            data_dir: PathBuf::from(fixed("DATA").unwrap_or_else(|| "/data".into())),
            movie_dirs,
            show_dirs,
            tmdb_key: var("TMDB_API_KEY"),
            tmdb_api: var("TMDB_API_URL").unwrap_or_else(|| "https://api.themoviedb.org/3".into()),
            tmdb_images: var("TMDB_IMAGE_URL")
                .unwrap_or_else(|| "https://image.tmdb.org/t/p".into()),
            admin_user: own("ADMIN_USER"),
            admin_password: own("ADMIN_PASSWORD"),
            scan_interval_min: own("SCAN_INTERVAL_MIN")
                .and_then(|v| v.parse().ok())
                .unwrap_or(60),
            hwaccel: own("HWACCEL")
                .unwrap_or_else(|| "auto".into())
                .to_lowercase(),
            render_device: own("RENDER_DEVICE")
                .unwrap_or_else(|| "/dev/dri/renderD128".into()),
            radarr: Arr::from_env("RADARR"),
            sonarr: Arr::from_env("SONARR"),
            recycle_dir: own("RECYCLE").map(PathBuf::from),
        }
    }

    pub fn images_dir(&self) -> PathBuf {
        self.data_dir.join("images")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_by_both_names() {
        // Names no other test reads. SAFETY: nothing else changes these.
        unsafe { std::env::set_var("PALANTIRI_NAME_TEST", "old") };
        assert_eq!(super::own("NAME_TEST").as_deref(), Some("old"));
        unsafe { std::env::set_var("LUNARWAVE_NAME_TEST", " ") };
        assert_eq!(super::own("NAME_TEST").as_deref(), Some("old"), "an empty one doesn't count");
        unsafe { std::env::set_var("LUNARWAVE_NAME_TEST", "new") };
        assert_eq!(super::own("NAME_TEST").as_deref(), Some("new"));
        assert_eq!(super::fixed("NAME_TEST").as_deref(), Some("old"), "what the image sets wins");
        unsafe { std::env::remove_var("PALANTIRI_NAME_TEST") };
        assert_eq!(super::fixed("NAME_TEST").as_deref(), Some("new"));
    }
}
