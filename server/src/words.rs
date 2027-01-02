//! The server writes everything in English. What it says to a person
//! (errors, alerts, activity, the shelves on Home) is put in their language
//! on the way out, from the list in swedish.txt.

use std::sync::LazyLock;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use axum::{Json, Router};
use regex::Regex;
use serde_json::Value;

use crate::AppState;
use crate::auth::{self, CurrentUser};
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/me/language", put(set_language))
}

/// The web page and the Samsung page, with the Swedish words their tr() uses.
pub static INDEX: LazyLock<String> = LazyLock::new(|| with_words(include_str!("web/index.html")));
pub static TV: LazyLock<String> = LazyLock::new(|| with_words(include_str!("web/tv.html")));

fn page_words() -> impl Iterator<Item = (String, Value)> {
    let line = |s: &str| s.replace("\\n", "\n");
    include_str!("web/swedish.txt").lines().filter_map(move |l| l.split_once('⇒').map(|(en, sv)| (line(en), line(sv).into())))
}

fn with_words(html: &str) -> String {
    // Inside a script a "<" could be read as the end of it.
    let words = Value::Object(page_words().collect()).to_string().replace('<', "\\u003c");
    html.replacen("/*SWEDISH*/{}", &words, 1)
}

/// Answers with texts of the server's own, and where in them those are.
/// "*" is every entry of a list.
const TEXTS: &[(&str, &[&str])] = &[
    ("/api/home", &["shelves.*.title"]),
    ("/api/alerts", &["*.text"]),
    ("/api/admin/activity", &["*.text"]),
    ("/api/admin/subtitles", &["items.*.problems.*"]),
    ("/api/admin/processing", &["live.*.step", "history.*.note"]),
    ("/api/versions", &["*.notes.*"]),
    ("/api/admin/version", &["update.error", "last.message"]),
    ("/api/admin/manage", &["stuck.*.reason"]),
];

/// The apps recognise these two and act on them: never in another language.
const SIGNALS: &[&str] = &["sign in first", "enter your PIN first"];

/// "{0} left." becomes a pattern that finds the value, and "{0} kvar." says
/// where it goes. {0t}: the value is one of the server's own texts too.
/// {0c}: several of them, with commas between.
struct Line {
    find: Regex,
    /// How each value of the English text is translated: ' ', 't' or 'c'.
    kinds: Vec<char>,
    swedish: &'static str,
}

static HOLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\d)([tc]?)\}").expect("a pattern"));

static LINES: LazyLock<Vec<Line>> = LazyLock::new(|| {
    include_str!("swedish.txt")
        .lines()
        .filter_map(|l| l.split_once('⇒'))
        .map(|(en, swedish)| {
            let (mut find, mut kinds, mut at) = (String::from("(?s)^"), Vec::new(), 0);
            for m in HOLE.captures_iter(en) {
                let all = m.get(0).expect("the whole");
                find += &regex::escape(&en[at..all.start()]);
                find += "(.+?)";
                kinds.push(m[2].chars().next().unwrap_or(' '));
                at = all.end();
            }
            find += &regex::escape(&en[at..]);
            find.push('$');
            Line { find: Regex::new(&find).expect("a pattern"), kinds, swedish }
        })
        .collect()
});

/// One of the server's texts in Swedish; anything it doesn't know stays.
pub fn swedish(text: &str) -> String {
    if SIGNALS.contains(&text) {
        return text.into();
    }
    // Details below the first line are for whoever looks into it.
    if let Some((first, rest)) = text.split_once('\n') {
        return format!("{}\n{rest}", swedish(first));
    }
    for l in LINES.iter() {
        let Some(found) = l.find.captures(text) else { continue };
        return HOLE
            .replace_all(l.swedish, |h: &regex::Captures| {
                let n: usize = h[1].parse().unwrap_or(0);
                let v = found.get(n + 1).map_or("", |v| v.as_str());
                match l.kinds.get(n) {
                    Some('t') => swedish(v),
                    Some('c') => v.split(", ").map(swedish).collect::<Vec<_>>().join(", "),
                    _ => v.into(),
                }
            })
            .into_owned();
    }
    text.into()
}

/// [text] in [lang].
pub fn say(lang: &str, text: &str) -> String {
    if lang == "sv" { swedish(text) } else { text.into() }
}

/// What the browser or app says its owner reads.
fn asked(h: &HeaderMap) -> &'static str {
    let wanted = h.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).unwrap_or("");
    for l in wanted.split(',') {
        match l.trim().get(..2).map(str::to_ascii_lowercase).as_deref() {
            Some("sv") => return "sv",
            Some("en") => return "en",
            _ => {}
        }
    }
    "en"
}

fn put_in_swedish(v: &mut Value, path: &str) {
    let (here, rest) = path.split_once('.').map_or((path, None), |(a, b)| (a, Some(b)));
    let go = |v: &mut Value| match (rest, &mut *v) {
        (Some(rest), v) => put_in_swedish(v, rest),
        (None, Value::String(s)) => *s = swedish(s),
        _ => {}
    };
    match (here, v) {
        ("*", Value::Array(all)) => all.iter_mut().for_each(go),
        (key, Value::Object(o)) => {
            if let Some(v) = o.get_mut(key) {
                go(v);
            }
        }
        _ => {}
    }
}

/// Puts what the server says in the language of whoever asked.
pub async fn speak(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let places = (req.method() == Method::GET).then(|| TEXTS.iter().find(|(p, _)| *p == path)).flatten().map(|(_, at)| *at);
    let token = auth::token_of(req.headers(), req.uri());
    let (method, asked) = (req.method().clone(), asked(req.headers()));
    let res = next.run(req).await;
    let failed = res.status().is_client_error() || res.status().is_server_error();
    let json = res.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    let places: &[&str] = match places {
        _ if !json => return res,
        _ if failed => &["error"],
        Some(at) => at,
        None => return res,
    };
    let own = match token {
        Some(t) => auth::who(&s, &t, &method, &path).await.ok().flatten().and_then(|w| w.user.lang),
        None => None,
    };
    if own.as_deref().unwrap_or(asked) != "sv" {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 64 << 20).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    let Ok(mut v) = serde_json::from_slice::<Value>(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    for p in places {
        put_in_swedish(&mut v, p);
    }
    parts.headers.insert(header::CONTENT_LANGUAGE, HeaderValue::from_static("sv"));
    Response::from_parts(parts, Body::from(v.to_string()))
}

#[derive(serde::Deserialize)]
struct Language {
    lang: String,
    /// Only if they have none yet: what their device speaks.
    #[serde(default)]
    first: bool,
}

/// The language a person reads, on all their devices. Answers with the one
/// that counts now.
async fn set_language(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Json(l): Json<Language>) -> Result<Json<Value>, ApiError> {
    if !matches!(l.lang.as_str(), "en" | "sv") {
        return Err(ApiError::BadRequest("that isn't a language".into()));
    }
    let lang: String = sqlx::query_scalar("UPDATE users SET lang = CASE WHEN ? THEN COALESCE(lang, ?) ELSE ? END WHERE id = ? RETURNING lang")
        .bind(l.first)
        .bind(&l.lang)
        .bind(&l.lang)
        .bind(u.id)
        .fetch_one(&s.db)
        .await?;
    Ok(Json(serde_json::json!({ "lang": lang })))
}

#[cfg(test)]
mod tests {
    /// Every text the web pages put through tr() or count() has its Swedish,
    /// with the same values in it.
    #[test]
    fn the_web_pages_have_all_their_words() {
        let words: std::collections::HashMap<String, serde_json::Value> = super::page_words().collect();
        let hole = regex::Regex::new(r"\{(\d)l?\}").unwrap();
        for (en, sv) in &words {
            let sv = sv.as_str().unwrap();
            let holes = |s: &str| hole.captures_iter(s).map(|c| c[1].to_string()).collect::<std::collections::BTreeSet<_>>();
            assert_eq!(holes(en), holes(sv), "{en}");
        }
        let said = regex::Regex::new(r"\btr\('((?:\\.|[^'\\])*)'").unwrap();
        let counted = regex::Regex::new(r"\bcount\((?:[^,()]|\([^()]*(?:\([^()]*\))?[^()]*\))+, '([^']*)'(?:, '([^']*)')?\)").unwrap();
        for html in [include_str!("web/index.html"), include_str!("web/tv.html")] {
            let mut keys: Vec<String> = said.captures_iter(html).map(|c| c[1].replace("\\n", "\n").replace("\\'", "'")).collect();
            for c in counted.captures_iter(html) {
                keys.push(c[1].to_string());
                keys.push(c.get(2).map_or_else(|| format!("{}s", &c[1]), |m| m.as_str().to_string()));
            }
            assert!(keys.len() > 50);
            for k in keys {
                assert!(words.contains_key(&k), "no Swedish in web/swedish.txt for: {k}");
            }
            let page = super::with_words(html);
            assert!(!page.contains("/*SWEDISH*/") && page.matches("</script>").count() == html.matches("</script>").count());
        }
    }

    use super::*;

    #[test]
    fn says_it_in_swedish() {
        for (en, sv) in [
            ("wrong name or password", "fel namn eller lösenord"),
            ("too many tries, wait 3 minutes and try again", "för många försök, vänta 3 minuter och försök igen"),
            ("too many tries, wait a minute and try again", "för många försök, vänta en minut och försök igen"),
            ("The disk for Shows is nearly full: 7 GB free.", "Disken för serier är nästan full: 7 GB ledigt."),
            ("Library scan: 2 new films, 1 new show, 1 film gone.", "Biblioteket genomsökt: 2 nya filmer, 1 ny serie, 1 film borta."),
            (
                "New sign-in: Frodo on Pixel, at home. Not one of you? Sign it out under Settings, Signed-in devices, and change Frodo's password.",
                "Ny inloggning: Frodo på Pixel, hemma. Var det ingen av er? Logga ut enheten under Inställningar, Inloggade enheter, och byt lösenord för Frodo.",
            ),
            ("Because you watched Up", "Eftersom du såg Up"),
            ("From the '90s", "Från 90-talet"),
            ("From the 2010s", "Från 2010-talet"),
            ("No Swedish subtitle", "Ingen svensk undertext"),
            ("Frodo signed out 1 other device.", "Frodo loggade ut 1 annan enhet."),
            ("Processed Up.mkv: nothing to change.", "Bearbetade Up.mkv: inget att ändra."),
            ("Processing a.mkv failed: ffmpeg said no\nline two", "Bearbetningen av a.mkv misslyckades: ffmpeg said no\nline two"),
            ("A request arrived in the library.", "Ett önskemål har kommit till biblioteket."),
            // Not known, or a signal to the apps: as it is.
            ("something nobody wrote down", "something nobody wrote down"),
            ("sign in first", "sign in first"),
            ("enter your PIN first", "enter your PIN first"),
        ] {
            assert_eq!(swedish(en), sv);
        }
    }

    /// Each person gets their own language, on every device; the first one to
    /// say what it speaks counts until they choose.
    #[tokio::test]
    async fn everyone_reads_their_own_language() {
        use axum::extract::ConnectInfo;
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap();
        let mut c = crate::config::Config::from_env();
        c.data_dir = dir.path().into();
        c.admin_user = Some("Dennis".into());
        c.admin_password = Some("ring".into());
        let s = AppState::new(c).await.unwrap();
        let app = crate::api::router(s.clone());
        let call = async |method: &str, path: &str, token: &str, reads: &str, body: Value| {
            let r = axum::http::Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .header("accept-language", reads)
                .header("content-type", "application/json")
                .extension(ConnectInfo(std::net::SocketAddr::from(([10, 9, 1, 26], 1))))
                .body(if body.is_null() { Body::empty() } else { Body::from(body.to_string()) })
                .unwrap();
            let b = app.clone().oneshot(r).await.unwrap().into_body().collect().await.unwrap().to_bytes();
            serde_json::from_slice::<Value>(&b).unwrap_or(Value::Null)
        };
        let json = |s: &str| serde_json::from_str::<Value>(s).unwrap();

        // Nobody signed in: what the browser asks for.
        let wrong = json(r#"{"name": "Dennis", "password": "no"}"#);
        let e = call("POST", "/api/auth/login", "", "sv-SE,sv;q=0.9,en;q=0.8", wrong.clone()).await;
        assert_eq!(e["error"], "fel namn eller lösenord");
        let e = call("POST", "/api/auth/login", "", "de,en;q=0.8,sv;q=0.7", wrong).await;
        assert_eq!(e["error"], "wrong name or password");
        let e = call("GET", "/api/me", "", "sv", Value::Null).await;
        assert_eq!(e["error"], "sign in first");

        let me = call("POST", "/api/auth/login", "", "en", json(r#"{"name": "Dennis", "password": "ring", "device": "Test"}"#)).await;
        let t = me["token"].as_str().unwrap().to_string();
        assert_eq!(call("GET", "/api/me", &t, "en", Value::Null).await["lang"], Value::Null);

        let set = |b: &str| (json(b), t.clone());
        let (b, tok) = set(r#"{"lang": "sv", "first": true}"#);
        assert_eq!(call("PUT", "/api/me/language", &tok, "en", b).await["lang"], "sv");
        // A second device speaks English, but there is a language already.
        let (b, tok) = set(r#"{"lang": "en", "first": true}"#);
        assert_eq!(call("PUT", "/api/me/language", &tok, "en", b).await["lang"], "sv");
        assert_eq!(call("GET", "/api/me", &t, "en", Value::Null).await["lang"], "sv");

        crate::activity::alert(&s.db, "health", "Radarr isn't answering. Requests can't reach it.").await;
        let a = call("GET", "/api/alerts?after=0", &t, "en", Value::Null).await;
        assert!(a.as_array().unwrap().iter().any(|x| x["text"] == "Radarr svarar inte. Önskemål når inte fram."), "{a}");

        // Chosen by hand: always.
        let (b, tok) = set(r#"{"lang": "en"}"#);
        assert_eq!(call("PUT", "/api/me/language", &tok, "sv", b).await["lang"], "en");
        let a = call("GET", "/api/alerts?after=0", &t, "sv", Value::Null).await;
        assert!(a.as_array().unwrap().iter().any(|x| x["text"] == "Radarr isn't answering. Requests can't reach it."));
        let e = call("PUT", "/api/me/language", &t, "sv", json(r#"{"lang": "de"}"#)).await;
        assert_eq!(e["error"], "that isn't a language");
    }

    /// Every line is well formed, with the same values on both sides.
    #[test]
    fn both_sides_have_the_same_values() {
        let holes = |s: &str| {
            let mut v: Vec<String> = HOLE.captures_iter(s).map(|c| c[1].to_string()).collect();
            v.sort();
            v
        };
        for l in include_str!("swedish.txt").lines() {
            let (en, sv) = l.split_once('⇒').unwrap_or_else(|| panic!("no arrow in {l}"));
            let (a, b) = (holes(en), holes(sv));
            // Leaving out a value that repeats another is fine.
            assert!(b.iter().all(|x| a.contains(x)) && a.len() - b.len() <= 1, "{l}");
            let order: Vec<String> = HOLE.captures_iter(en).map(|c| c[1].to_string()).collect();
            assert_eq!(order, a, "numbered in order: {l}");
        }
    }

    /// A new error or activity text needs its Swedish line. Reads them from
    /// the source.
    #[test]
    fn every_text_has_swedish_words() {
        let bad = Regex::new(
            r#"(?:ApiError::(?:BadRequest|NeedCode)\(|activity::(?:log|alert)\(\s*&[\w.]+,\s*"\w+",)\s*(?:format!\(\s*)?"((?:[^"\\]|\\.)*)""#,
        )
        .unwrap();
        // Told to programs, not to people.
        let technical = ["mode must be", "kind must be", "kind is", "TMDB: ", "{e:#}", "{what} ", "{n} sign-in{"];
        let mut missing = Vec::new();
        let mut seen = 0;
        let mut dirs = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(d) = dirs.pop() {
            for f in std::fs::read_dir(d).unwrap().flatten() {
                let p = f.path();
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                if p.extension().is_none_or(|e| e != "rs") || p.ends_with("words.rs") {
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                for m in bad.captures_iter(&src) {
                    let text = m[1].replace("\\\"", "\"");
                    if technical.iter().any(|t| text.starts_with(t)) {
                        continue;
                    }
                    seen += 1;
                    let filled = Regex::new(r"\{[^}]*\}").unwrap().replace_all(&text, "7").into_owned();
                    if swedish(&filled) == filled {
                        missing.push(format!("{}: {text}", p.display()));
                    }
                }
            }
        }
        assert!(seen > 80, "found only {seen}");
        assert!(missing.is_empty(), "add these to swedish.txt:\n{}", missing.join("\n"));
    }
}
