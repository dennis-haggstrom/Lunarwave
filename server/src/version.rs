//! "A new version is ready": this image's build number (baked in when the
//! image is made) against the newest image on the registry, with what's
//! new in it, read from the image's labels. Checked at most once an hour.

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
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
}

pub fn changes() -> Vec<Change> {
    serde_json::from_str(include_str!("../../app/assets/changes.json")).unwrap_or_default()
}

#[derive(Serialize, Clone, Default)]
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
}

static CACHE: LazyLock<Mutex<Option<(Instant, Option<(i64, Vec<Change>)>)>>> = LazyLock::new(|| Mutex::new(None));

async fn version(State(_s): State<AppState>, _: AdminUser) -> Json<VersionInfo> {
    let image = std::env::var("PALANTIRI_IMAGE").ok().and_then(|v| v.parse().ok());
    let mine = changes();
    let cached = CACHE.lock().unwrap().clone();
    let newest = match cached {
        Some((t, v)) if t.elapsed() < Duration::from_secs(3600) => v,
        _ => {
            let v = tokio::time::timeout(Duration::from_secs(20), newest()).await.ok().and_then(|r| r.ok());
            *CACHE.lock().unwrap() = Some((Instant::now(), v.clone()));
            v
        }
    };
    let (latest, changes) = match newest {
        Some((b, c)) if !c.is_empty() => (Some(b), c),
        Some((b, _)) => (Some(b), mine.clone()),
        None => (None, mine.clone()),
    };
    Json(VersionInfo {
        image,
        latest,
        changes,
        current_change: mine.first().map(|c| c.id),
        checked: Some(crate::now()),
    })
}

/// The image name, e.g. "dennis-haggstrom/palantiri-server".
fn repo() -> Option<String> {
    std::env::var("PALANTIRI_IMAGE_REPO").ok().filter(|r| !r.is_empty())
}

/// Build number and changes of the newest `:latest` image on ghcr.io.
async fn newest() -> anyhow::Result<(i64, Vec<Change>)> {
    let repo = repo().ok_or_else(|| anyhow::anyhow!("no image name"))?;
    let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
    #[derive(Deserialize)]
    struct Tok {
        token: String,
    }
    let tok: Tok = http
        .get(format!("https://ghcr.io/token?scope=repository:{repo}:pull"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let accept = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, \
                  application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
    let get = |path: String| {
        http.get(format!("https://ghcr.io/v2/{repo}/{path}"))
            .bearer_auth(&tok.token)
            .header("Accept", accept)
            .send()
    };
    let mut m: serde_json::Value = get("manifests/latest".into()).await?.error_for_status()?.json().await?;
    // A list of images (one per platform, plus attestations): take linux/amd64.
    if let Some(list) = m["manifests"].as_array() {
        let digest = list
            .iter()
            .find(|x| x["platform"]["os"] == "linux" && x["platform"]["architecture"] == "amd64")
            .and_then(|x| x["digest"].as_str())
            .ok_or_else(|| anyhow::anyhow!("no linux/amd64 image"))?
            .to_string();
        m = get(format!("manifests/{digest}")).await?.error_for_status()?.json().await?;
    }
    let config = m["config"]["digest"].as_str().ok_or_else(|| anyhow::anyhow!("no config"))?.to_string();
    let c: serde_json::Value = get(format!("blobs/{config}")).await?.error_for_status()?.json().await?;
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
    Ok((build, changes))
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
