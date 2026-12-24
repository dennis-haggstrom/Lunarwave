//! What the answers tell a browser about safety: which code a page may run,
//! that nobody else's page may show it in a frame, and which other websites
//! may read from this server (none, except a player with a link).

use axum::extract::Request;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use base64::Engine;
use sha2::{Digest, Sha256};

fn put(h: &mut HeaderMap, k: HeaderName, v: &'static str) {
    h.insert(k, HeaderValue::from_static(v));
}

pub async fn protect(req: Request, next: Next) -> Response {
    // Google Cast's player is a web page of Google's: it may only read a film
    // and its subtitles if we say so. The link's key decides what it gets.
    let player = crate::auth::plays(req.uri().path());
    let https = req.headers().get("x-forwarded-proto").is_some_and(|v| v == "https");
    let mut res = if player && req.method() == Method::OPTIONS {
        let mut r = StatusCode::NO_CONTENT.into_response();
        put(r.headers_mut(), header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD");
        put(r.headers_mut(), header::ACCESS_CONTROL_ALLOW_HEADERS, "range, content-type, accept-encoding");
        r
    } else {
        next.run(req).await
    };
    let h = res.headers_mut();
    if player {
        put(h, header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
        put(h, header::ACCESS_CONTROL_EXPOSE_HEADERS, "content-length, content-range, accept-ranges");
    }
    put(h, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    // Addresses here can hold a key: never tell another website.
    put(h, header::REFERRER_POLICY, "no-referrer");
    if https {
        // Half a year of only https for this name, once seen over https.
        put(h, header::STRICT_TRANSPORT_SECURITY, "max-age=15552000");
    }
    res
}

/// Only the page's own `<script>` runs, recognised by its checksum; pictures
/// may come from anywhere (channel logos), everything else from this server.
fn rules(html: &str) -> String {
    let own: Vec<String> = html
        .split("<script>")
        .skip(1)
        .filter_map(|s| s.split_once("</script>"))
        .map(|(code, _)| format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(code))))
        .collect();
    format!(
        "default-src 'self'; script-src {}; style-src 'self' 'unsafe-inline'; img-src * data: blob:; media-src 'self' blob:; \
         object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'self'",
        own.join(" ")
    )
}

/// One of the web pages built into the server.
pub fn page(html: &'static str) -> Response {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    static RULES: LazyLock<Mutex<HashMap<usize, HeaderValue>>> = LazyLock::new(Default::default);
    let csp = RULES
        .lock()
        .unwrap()
        .entry(html.as_ptr() as usize)
        .or_insert_with(|| HeaderValue::from_str(&rules(html)).expect("plain text"))
        .clone();
    let mut r = Html(html).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, csp);
    put(h, header::X_FRAME_OPTIONS, "SAMEORIGIN");
    put(h, header::CACHE_CONTROL, "no-cache");
    r
}

#[cfg(test)]
mod tests {
    /// Code inside tags (onclick="…") would silently do nothing.
    #[test]
    fn pages_follow_their_own_rules() {
        let inside = regex::Regex::new(r#"\son[a-z]+=\\?["']"#).unwrap();
        for html in [include_str!("web/index.html"), include_str!("web/tv.html")] {
            assert!(super::rules(html).contains("script-src 'sha256-"));
            assert_eq!(html.matches("<script").count(), html.matches("<script>").count());
            assert_eq!(inside.find(html).map(|m| m.as_str()), None);
            assert!(!html.contains("javascript:"));
        }
    }
}
