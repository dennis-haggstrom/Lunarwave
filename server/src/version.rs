//! "A new version is ready": this image's build number (baked in when the
//! image is made) against the newest image on the registry, with what's
//! new in it, read from the image's labels. Checked at most once an hour.

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::AdminUser;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/admin/version", get(version))
}

/// What's new, newest first; the apps show the same list after an update.
#[derive(Serialize, Deserialize, Clone)]
pub struct Change {
    pub id: i64,
    pub date: String,
    pub title: String,
    pub items: Vec<String>,
    /// The same in Swedish: { title, items }.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sv: Option<serde_json::Value>,
}

pub fn changes() -> Vec<Change> {
    serde_json::from_str(include_str!("../../app/assets/changes.json")).unwrap_or_default()
}

#[derive(Serialize)]
struct VersionInfo {
    /// This image's build (None when run outside the image).
    image: Option<i64>,
    /// The newest image's build, if the registry could be asked.
    latest: Option<i64>,
    /// What's new in the newest image (or in this one).
    changes: Vec<Change>,
    /// This one's own changes, so the page can show only the new ones.
    current_change: Option<i64>,
    checked: Option<String>,
    /// The page can update this server itself (see updates.rs) ...
    can_update: bool,
    /// ... but the newest one has to come through Unraid.
    needs_unraid: bool,
    update: crate::updates::Progress,
    previous: Option<crate::updates::Previous>,
    /// A new version is running but hasn't proved itself yet.
    trying: bool,
    last: Option<crate::launcher::Outcome>,
}

#[derive(Deserialize)]
struct Ask {
    /// Ask the registry now, not at most once an hour.
    #[serde(default)]
    fresh: bool,
}

/// The newest image, as the registry describes it.
#[derive(Clone)]
pub struct Newest {
    pub build: i64,
    pub changes: Vec<Change>,
    /// What the image around the server is made of (see PALANTIRI_BASE).
    pub base: String,
    /// The layer with the server and the apps, and its size.
    pub layer: String,
    pub size: u64,
}

static CACHE: LazyLock<Mutex<Option<(Instant, Option<Newest>)>>> = LazyLock::new(|| Mutex::new(None));

/// The newest image, asked for at most once an hour, or now if `fresh`
/// (then at most every 10 seconds).
pub async fn newest(fresh: bool) -> Option<Newest> {
    let keep = Duration::from_secs(if fresh { 10 } else { 3600 });
    let cached = CACHE.lock().unwrap().clone();
    if let Some((t, v)) = cached {
        if t.elapsed() < keep {
            return v;
        }
    }
    let v = match tokio::time::timeout(Duration::from_secs(20), ask_registry()).await {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            tracing::debug!("asking for the newest version: {e:#}");
            None
        }
        Err(_) => None,
    };
    *CACHE.lock().unwrap() = Some((Instant::now(), v.clone()));
    v
}

async fn version(State(s): State<AppState>, Query(ask): Query<Ask>, _: AdminUser) -> Json<VersionInfo> {
    let mine = changes();
    let new = newest(ask.fresh).await;
    let state = crate::launcher::state(&s.config.data_dir).filter(|_| crate::updates::available());
    Json(VersionInfo {
        image: crate::updates::running(),
        latest: new.as_ref().map(|n| n.build),
        needs_unraid: new.as_ref().is_some_and(crate::updates::needs_unraid),
        changes: new.map(|n| n.changes).filter(|c| !c.is_empty()).unwrap_or_else(|| mine.clone()),
        current_change: mine.first().map(|c| c.id),
        checked: Some(crate::now()),
        can_update: crate::updates::available(),
        update: crate::updates::progress(),
        previous: crate::updates::previous(&s.config.data_dir),
        trying: state.as_ref().is_some_and(|s| s.trial.is_some()),
        last: state.and_then(|s| s.last),
    })
}

/// The image name, e.g. "dennis-haggstrom/palantiri-server".
fn repo() -> Option<String> {
    std::env::var("PALANTIRI_IMAGE_REPO").ok().filter(|r| !r.is_empty())
}

/// ghcr.io, for our own image only.
pub struct Registry {
    http: reqwest::Client,
    /// https://ghcr.io/v2/<image name>
    url: String,
    token: String,
}

impl Registry {
    pub async fn open() -> anyhow::Result<Self> {
        let repo = repo().ok_or_else(|| anyhow::anyhow!("no image name"))?;
        // Another address is only for tests.
        let host = std::env::var("PALANTIRI_REGISTRY").unwrap_or_else(|_| "https://ghcr.io".into());
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()?;
        #[derive(Deserialize)]
        struct Tok {
            token: String,
        }
        let tok: Tok = http
            .get(format!("{host}/token?scope=repository:{repo}:pull"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(Self { http, url: format!("{host}/v2/{repo}"), token: tok.token })
    }

    async fn get(&self, path: &str) -> anyhow::Result<reqwest::Response> {
        let accept = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, \
                      application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
        Ok(self
            .http
            .get(format!("{}/{path}", self.url))
            .bearer_auth(&self.token)
            .header("Accept", accept)
            .send()
            .await?
            .error_for_status()?)
    }

    pub async fn blob(&self, digest: &str) -> anyhow::Result<reqwest::Response> {
        self.get(&format!("blobs/{digest}")).await
    }
}

/// Build number, changes and contents of the newest `:latest` image.
async fn ask_registry() -> anyhow::Result<Newest> {
    let reg = Registry::open().await?;
    let mut m: serde_json::Value = reg.get("manifests/latest").await?.json().await?;
    // A list of images (one per platform, plus attestations): take linux/amd64.
    if let Some(list) = m["manifests"].as_array() {
        let digest = list
            .iter()
            .find(|x| x["platform"]["os"] == "linux" && x["platform"]["architecture"] == "amd64")
            .and_then(|x| x["digest"].as_str())
            .ok_or_else(|| anyhow::anyhow!("no linux/amd64 image"))?
            .to_string();
        m = reg.get(&format!("manifests/{digest}")).await?.json().await?;
    }
    let config = m["config"]["digest"].as_str().ok_or_else(|| anyhow::anyhow!("no config"))?;
    let c: serde_json::Value = reg.blob(config).await?.json().await?;
    let labels = &c["config"]["Labels"];
    let build = labels["palantiri.image"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| anyhow::anyhow!("no build label"))?;
    let changes = labels["palantiri.changes"]
        .as_str()
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
        .and_then(|j| serde_json::from_slice(&j).ok())
        .unwrap_or_default();
    // The Dockerfile copies the server and the apps in last.
    let layer = m["layers"].as_array().and_then(|l| l.last()).ok_or_else(|| anyhow::anyhow!("no layers"))?;
    Ok(Newest {
        build,
        changes,
        base: labels["palantiri.base"].as_str().unwrap_or_default().to_string(),
        layer: layer["digest"].as_str().unwrap_or_default().to_string(),
        size: layer["size"].as_u64().unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn changes_parse() {
        let c = super::changes();
        assert!(!c.is_empty());
        assert!(c.windows(2).all(|w| w[0].id > w[1].id), "newest first, ids going down");
    }
}
