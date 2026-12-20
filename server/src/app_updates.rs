//! The apps travel inside the server image (CI puts the newest builds in
//! /opt/palantiri/apps), so a signed-in app can see there is a newer
//! version and fetch it from its own server.

use std::path::PathBuf;

use axum::extract::{Path, Request};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/app/latest", get(latest))
        .route("/api/app/download/{name}", get(download))
}

fn dir() -> PathBuf {
    std::env::var("PALANTIRI_APPS")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "/opt/palantiri/apps".into())
        .into()
}

#[derive(Serialize, Default)]
pub struct Latest {
    /// The CI build number of the apps (0 = no apps in this image).
    pub build: u64,
    pub files: Vec<AppFile>,
}

#[derive(Serialize)]
pub struct AppFile {
    pub name: String,
    /// android-arm64, android-arm32, android-arm32-lite, android-x86_64, windows
    pub kind: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct Version {
    build: u64,
}

pub fn kind_of(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    if n.ends_with(".apk") {
        Some(if n.contains("lite") {
            "android-arm32-lite"
        } else if n.contains("arm64") {
            "android-arm64"
        } else if n.contains("arm32") {
            "android-arm32"
        } else if n.contains("x86_64") {
            "android-x86_64"
        } else {
            return None;
        })
    } else if n.ends_with(".zip") && n.contains("windows") {
        Some("windows")
    } else {
        None
    }
}

async fn latest(_: CurrentUser) -> Json<Latest> {
    let d = dir();
    let build = tokio::fs::read(d.join("version.json"))
        .await
        .ok()
        .and_then(|b| serde_json::from_slice::<Version>(&b).ok())
        .map(|v| v.build)
        .unwrap_or(0);
    let mut files = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(&d).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let name = e.file_name().to_string_lossy().to_string();
            if let (Some(kind), Ok(meta)) = (kind_of(&name), e.metadata().await) {
                files.push(AppFile {
                    name,
                    kind: kind.into(),
                    size: meta.len(),
                });
            }
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Json(Latest {
        build: if files.is_empty() { 0 } else { build },
        files,
    })
}

async fn download(
    _: CurrentUser,
    Path(name): Path<String>,
    req: Request,
) -> Result<Response, ApiError> {
    // Only the files listed above, never a path.
    if name.contains('/')
        || name.contains('\\')
        || name.starts_with('.')
        || kind_of(&name).is_none()
    {
        return Err(ApiError::NotFound);
    }
    let path = dir().join(&name);
    if !path.is_file() {
        return Err(ApiError::NotFound);
    }
    crate::media::direct(path.to_string_lossy().to_string(), req).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn kinds() {
        use super::kind_of;
        assert_eq!(
            kind_of("Palantiri-android-arm32-Chromecast4K-lite.apk"),
            Some("android-arm32-lite")
        );
        assert_eq!(
            kind_of("Palantiri-android-arm32-GoogleTVStreamer.apk"),
            Some("android-arm32")
        );
        assert_eq!(
            kind_of("Palantiri-android-arm64.apk"),
            Some("android-arm64")
        );
        assert_eq!(kind_of("Palantiri-windows.zip"), Some("windows"));
        assert_eq!(kind_of("version.json"), None);
    }
}
