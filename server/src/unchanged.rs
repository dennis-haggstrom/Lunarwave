//! The long lists carry a fingerprint (ETag). An app or page that already
//! has the list sends it back, and when nothing changed the answer is a
//! short "304 Not Modified" instead of hundreds of kilobytes.

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

const LISTS: &[&str] = &[
    "/api/movies",
    "/api/shows",
    "/api/collections",
    "/api/livetv/channels",
    "/api/livetv/guide",
    "/api/discover",
];

pub async fn unchanged(req: Request, next: Next) -> Response {
    if req.method() != Method::GET || !LISTS.contains(&req.uri().path()) {
        return next.run(req).await;
    }
    let has = req.headers().get(header::IF_NONE_MATCH).cloned();
    let res = next.run(req).await;
    if res.status() != StatusCode::OK {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 64 << 20).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    // Weak ("W/"): the same list, packed or not.
    let tag = format!("W/\"{}\"", hex::encode(&Sha256::digest(&bytes)[..12]));
    let same = has.as_ref().and_then(|h| h.to_str().ok()).is_some_and(|h| h.split(',').any(|t| t.trim() == tag));
    // Kept by that person's app or browser only, and asked about every time.
    parts.headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    if let Ok(v) = HeaderValue::from_str(&tag) {
        parts.headers.insert(header::ETAG, v);
    }
    if same {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_TYPE);
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::empty());
    }
    Response::from_parts(parts, Body::from(bytes))
}
