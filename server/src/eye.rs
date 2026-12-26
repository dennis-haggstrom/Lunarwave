//! The sound of the eye in the stone: tap the orb in the apps' top bar and
//! it plays while the eye opens. An Admin uploads it on the web page
//! (Account › Orb sound); it is kept in the data folder, not in the image.

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::header,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};

use crate::auth::{AdminUser, CurrentUser};
use crate::error::ApiError;
use crate::AppState;

const MAX: usize = 8 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/eye-sound", get(sound).put(upload).delete(remove))
        .route("/api/eye-sound/info", get(info))
        .layer(DefaultBodyLimit::max(MAX + 1024))
}

fn path(s: &AppState) -> std::path::PathBuf {
    s.config.data_dir.join("eye-sound")
}

/// Served with Range support: an .m4a often keeps its index at the end, and
/// a player has to jump there before it can play (it failed without it).
async fn sound(
    State(s): State<AppState>,
    _: CurrentUser,
    req: axum::extract::Request,
) -> Result<Response, ApiError> {
    use tower::ServiceExt;
    let file = path(&s);
    let mut head = [0u8; 8];
    {
        use tokio::io::AsyncReadExt;
        let mut f = tokio::fs::File::open(&file).await.map_err(|_| ApiError::NotFound)?;
        let _ = f.read(&mut head).await;
    }
    let kind = if &head[4..8] == b"ftyp" {
        "audio/mp4"
    } else if head.starts_with(b"ID3") || head[0] == 0xFF {
        "audio/mpeg"
    } else if head.starts_with(b"OggS") {
        "audio/ogg"
    } else {
        "application/octet-stream"
    };
    let mut res = tower_http::services::ServeFile::new(&file)
        .oneshot(req)
        .await
        .map_err(|e| ApiError::Other(anyhow::anyhow!("eye sound: {e}")))?
        .into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(kind));
    h.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-cache"));
    Ok(res)
}

#[derive(serde::Serialize)]
struct Info {
    present: bool,
    bytes: u64,
}

async fn info(State(s): State<AppState>, _: CurrentUser) -> Json<Info> {
    let m = tokio::fs::metadata(path(&s)).await.ok();
    Json(Info { present: m.is_some(), bytes: m.map(|m| m.len()).unwrap_or(0) })
}

async fn upload(State(s): State<AppState>, _: AdminUser, body: Bytes) -> Result<Json<Info>, ApiError> {
    if body.is_empty() || body.len() > MAX {
        return Err(ApiError::BadRequest("Pick a sound file up to 8 MB.".into()));
    }
    let p = path(&s);
    let tmp = p.with_extension("part");
    tokio::fs::write(&tmp, &body).await.map_err(|e| ApiError::Other(e.into()))?;
    tokio::fs::rename(&tmp, &p).await.map_err(|e| ApiError::Other(e.into()))?;
    Ok(Json(Info { present: true, bytes: body.len() as u64 }))
}

async fn remove(State(s): State<AppState>, _: AdminUser) -> Json<Info> {
    let _ = tokio::fs::remove_file(path(&s)).await;
    Json(Info { present: false, bytes: 0 })
}
