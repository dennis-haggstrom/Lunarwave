//! Radarr and Sonarr tell Palantíri when they import, upgrade, rename or
//! delete a file (Settings › Connect › Webhook). Palantíri then scans
//! right away instead of waiting for the next timed scan: requests are
//! marked as here, the family is told, and the subtitles are checked.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::AdminUser;
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/hooks/arr/{key}", post(arr_hook))
        .route("/api/admin/hooks", get(hook_info))
}

/// The secret part of the webhook address, made once.
pub async fn hook_key(s: &AppState) -> Result<String, sqlx::Error> {
    if let Some((k,)) =
        sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = 'hook_key'")
            .fetch_optional(&s.db)
            .await?
    {
        return Ok(k);
    }
    let k = crate::auth::new_token()[..32].to_string();
    sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('hook_key', ?)")
        .bind(&k)
        .execute(&s.db)
        .await?;
    let (k,): (String,) = sqlx::query_as("SELECT value FROM settings WHERE key = 'hook_key'")
        .fetch_one(&s.db)
        .await?;
    Ok(k)
}

#[derive(Serialize)]
struct HookInfo {
    /// Path to put after the server address, e.g. http://192.168.68.57:8420.
    path: String,
    last: Option<String>,
}

async fn hook_info(State(s): State<AppState>, _: AdminUser) -> Result<Json<HookInfo>, ApiError> {
    let last = sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = 'hook_last'")
        .fetch_optional(&s.db)
        .await?
        .map(|r| r.0);
    Ok(Json(HookInfo {
        path: format!("/api/hooks/arr/{}", hook_key(&s).await?),
        last,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArrEvent {
    #[serde(default)]
    event_type: String,
    #[serde(default)]
    instance_name: Option<String>,
}

async fn arr_hook(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(ev): Json<ArrEvent>,
) -> Result<StatusCode, ApiError> {
    if !crate::auth::same(key.as_bytes(), hook_key(&s).await?.as_bytes()) {
        return Err(ApiError::Unauthorized);
    }
    let from = ev.instance_name.unwrap_or_else(|| "Radarr/Sonarr".into());
    let note = format!("{} · {} · {}", crate::now(), from, ev.event_type);
    sqlx::query("INSERT INTO settings (key, value) VALUES ('hook_last', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(&note)
        .execute(&s.db)
        .await?;
    match ev.event_type.as_str() {
        // "Test" only proves the address works.
        "Test"
        | "Grab"
        | "Health"
        | "HealthRestored"
        | "ApplicationUpdate"
        | "ManualInteractionRequired" => {
            tracing::info!("webhook from {from}: {}", ev.event_type);
        }
        // Download (= import, also upgrades), Rename, *FileDelete, *Delete …
        _ => {
            tracing::info!("webhook from {from}: {}, scanning", ev.event_type);
            s.rescan.notify_one();
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Runs forever: after a webhook, waits a few seconds for more (a season
/// pack imports many files at once), then scans once.
pub async fn rescan_loop(s: AppState) {
    loop {
        s.rescan.notified().await;
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        if let Err(e) = crate::scanner::scan(&s).await {
            tracing::warn!("scan after webhook failed: {e:#}");
        }
    }
}
