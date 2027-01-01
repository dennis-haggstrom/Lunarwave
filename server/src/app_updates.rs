//! The apps travel inside the server image (CI puts the newest builds in
//! /opt/palantiri/release/apps, and the launcher says which version's
//! apps to use), so a signed-in app can see there is a newer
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
        .route("/api/app/problem", axum::routing::post(problem))
        .route("/api/app/download/{name}", get(download))
}

fn dir() -> PathBuf {
    std::env::var("PALANTIRI_APPS")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "/opt/palantiri/release/apps".into())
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
    /// android-arm64, android-arm32, android-arm32-lite, android-x86_64, windows, linux-deb
    pub kind: String,
    pub size: u64,
    /// Windows and Ubuntu: the signature the app checks before it installs
    /// (from ci/sign-app.sh). Android checks APKs itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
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
    } else if n.ends_with(".deb") {
        Some("linux-deb")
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
                let signature = match kind {
                    "windows" | "linux-deb" => tokio::fs::read_to_string(d.join(format!("{name}.sig"))).await.ok(),
                    _ => None,
                };
                files.push(AppFile {
                    signature: signature.map(|s| s.trim().to_string()),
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
    fn what_the_phone_tells() {
        for r in ["crash", "native crash", "froze (ANR)", "out of memory", "error", "failed to start"] {
            assert!(super::worth_an_alert(r), "{r}");
        }
        for r in ["stopped by the system (other)", "killed (signal 9)", "stopped (unknown reason)", "player: film", "update to 301"] {
            assert!(!super::worth_an_alert(r), "{r}");
        }
    }

    #[test]
    fn kinds() {
        use super::kind_of;
        assert_eq!(
            kind_of("Lunarwave-android-arm32lite.apk"),
            Some("android-arm32-lite")
        );
        assert_eq!(
            kind_of("Lunarwave-android-arm32.apk"),
            Some("android-arm32")
        );
        assert_eq!(
            kind_of("Palantiri-android-arm64.apk"),
            Some("android-arm64")
        );
        assert_eq!(kind_of("Palantiri-windows.zip"), Some("windows"));
        assert_eq!(kind_of("Palantiri-windows.zip.sig"), None);
        assert_eq!(kind_of("Lunarwave-ubuntu.deb"), Some("linux-deb"));
        assert_eq!(kind_of("Lunarwave-ubuntu.deb.sig"), None);
        assert_eq!(kind_of("Lunarwave-linux-x64.tar.gz"), None);
        assert_eq!(kind_of("version.json"), None);
    }
}

#[derive(Deserialize)]
struct Problem {
    /// "crash", "native crash", "froze (ANR)", "out of memory", "error" ...
    reason: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    build: Option<i64>,
    /// Android's description, memory use, the start of a trace or a Dart error.
    #[serde(default)]
    details: String,
}

/// The app tells the server why it stopped last time (from Android's exit
/// history) or about an error it caught; it shows under Activity › Problems.
async fn problem(
    axum::extract::State(s): axum::extract::State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Json(p): Json<Problem>,
) -> Result<axum::http::StatusCode, ApiError> {
    let details: String = p.details.chars().take(6000).collect();
    let reason: String = p.reason.chars().take(60).collect();
    let device: String = p.device.chars().take(120).collect();
    let build = p.build.map(|b| format!(" (app {b})")).unwrap_or_default();
    let mut text = format!("App on {device} for {}: {reason}{build}", user.name);
    if !details.is_empty() {
        text.push_str("\n");
        text.push_str(&details);
    }
    if worth_an_alert(&reason) {
        crate::activity::alert(&s.db, "app", text).await;
    } else {
        crate::activity::log(&s.db, "app", text).await;
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Should the Admin's phone tell about it? Android also stops apps nobody
/// is using, or that were swiped away, and a film that wouldn't play has a
/// message on the screen already: those are only written down.
fn worth_an_alert(reason: &str) -> bool {
    const QUIET: [&str; 7] =
        ["stopped by the system", "stopped (", "killed (signal", "a service it needs died", "closed itself", "player", "update to"];
    !QUIET.iter().any(|q| reason.starts_with(q))
}
