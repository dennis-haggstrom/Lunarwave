//! Every address the server answers, tried by someone who isn't signed in,
//! by a member and by the read-only key. The addresses are read from the
//! source itself, so a new one fails here until someone has decided who may
//! use it. CI runs this before an image is built.

use std::collections::BTreeSet;
use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{AppState, Config};

/// Anyone, also strangers.
const PUBLIC: &[&str] = &[
    "GET /",
    "POST /api/auth/code",
    "POST /api/auth/code/poll",
    "POST /api/auth/login",
    "GET /api/health",
    "POST /api/setup",
    "GET /api/tmdb/image/{seal}/{size}/{file}",
    "GET /favicon.png",
    "GET /icon.png",
    "GET /tv",
    "GET /tv/",
    "GET /tv/palantiri.wgt",
    "GET /tv/ping",
    "GET /web/fonts/{name}",
];

/// Anyone who is signed in. Everything else is the Admin's.
const MEMBER: &[&str] = &[
    "GET /api/app/download/{name}",
    "GET /api/app/latest",
    "POST /api/app/problem",
    "POST /api/auth/code/approve",
    "POST /api/auth/logout",
    "GET /api/avatars",
    "GET /api/bugs",
    "POST /api/bugs",
    "DELETE /api/bugs/{id}",
    "GET /api/bugs/{id}",
    "POST /api/bugs/{id}/close",
    "POST /api/bugs/{id}/comments",
    "POST /api/bugs/{id}/pictures",
    "GET /api/bugs/{id}/pictures/{name}",
    "POST /api/bugs/{id}/reopen",
    "GET /api/calendar",
    "GET /api/collections",
    "GET /api/collections/{id}",
    "GET /api/devices",
    "POST /api/devices/sign-out-others",
    "PUT /api/devices/this",
    "DELETE /api/devices/{id}",
    "PUT /api/devices/{id}",
    "GET /api/discover",
    "GET /api/discover/row",
    "GET /api/episodes/new",
    "GET /api/episodes/{id}",
    "GET /api/episodes/{id}/audio",
    "GET /api/episodes/{id}/chapters",
    "GET /api/episodes/{id}/convert",
    "GET /api/episodes/{id}/picture-sub/{stream}",
    "POST /api/episodes/{id}/prepare",
    "PUT /api/episodes/{id}/progress",
    "GET /api/episodes/{id}/recap",
    "GET /api/episodes/{id}/small",
    "GET /api/episodes/{id}/stream",
    "GET /api/episodes/{id}/subtitles",
    "GET /api/episodes/{id}/subtitles/{index}",
    "GET /api/episodes/{id}/video",
    "POST /api/episodes/{id}/watched",
    "GET /api/eye-sound",
    "GET /api/eye-sound/info",
    "GET /api/find",
    "GET /api/follows",
    "DELETE /api/follows/{id}",
    "PUT /api/follows/{id}",
    "GET /api/home",
    // Radarr and Sonarr: with the key in the address, nobody without.
    "POST /api/hooks/arr/{key}",
    "GET /api/library/formats",
    "GET /api/library/status",
    "GET /api/livetv/channels",
    "GET /api/livetv/channels/{id}/archive",
    "POST /api/livetv/channels/{id}/favourite",
    "GET /api/livetv/channels/{id}/picture",
    "GET /api/livetv/channels/{id}/programmes",
    "GET /api/livetv/channels/{id}/stream",
    "PUT /api/livetv/countries",
    "GET /api/livetv/guide",
    "GET /api/me",
    "PUT /api/me/avatar",
    "GET /api/me/history",
    "GET /api/me/home",
    "PUT /api/me/home",
    "GET /api/me/links",
    "POST /api/me/lock",
    "PUT /api/me/language",
    "PUT /api/me/password",
    "GET /api/me/pin",
    "PUT /api/me/pin",
    "POST /api/me/pin/check",
    // Ends an Admin's look as someone else; for others there is nothing to end.
    "DELETE /api/me/preview",
    "PUT /api/me/subtitles",
    "GET /api/me/two-step",
    "POST /api/me/two-step/codes",
    "POST /api/me/two-step/off",
    "GET /api/me/year",
    "GET /api/movies",
    "GET /api/movies/{id}",
    "GET /api/movies/{id}/audio",
    "GET /api/movies/{id}/chapters",
    "GET /api/movies/{id}/convert",
    "GET /api/movies/{id}/more",
    "GET /api/movies/{id}/picture-sub/{stream}",
    "GET /api/movies/{id}/preview",
    "PUT /api/movies/{id}/progress",
    "GET /api/movies/{id}/small",
    "GET /api/movies/{id}/stream",
    "GET /api/movies/{id}/subtitles",
    "GET /api/movies/{id}/subtitles/{index}",
    "GET /api/movies/{id}/video",
    "POST /api/movies/{id}/watched",
    "GET /api/mylist",
    "DELETE /api/mylist/{kind}/{id}",
    "PUT /api/mylist/{kind}/{id}",
    "GET /api/ratings",
    "PUT /api/ratings/{kind}/{id}",
    "GET /api/remote/players",
    "DELETE /api/remote/players/{device}",
    "POST /api/remote/players/{device}",
    "POST /api/remote/players/{device}/command",
    "GET /api/remote/players/{device}/commands",
    "GET /api/release",
    "GET /api/requests",
    "POST /api/requests",
    "GET /api/requests/arrived",
    "GET /api/requests/seasons",
    "DELETE /api/requests/{id}",
    "POST /api/requests/{id}/seen",
    "GET /api/search",
    "GET /api/shows",
    "GET /api/shows/{id}",
    "GET /api/shows/{id}/more",
    "GET /api/shows/{id}/seasons/{season}/badges",
    "POST /api/shows/{id}/watched",
    "GET /api/sizes",
    "GET /api/streams",
    "GET /api/thumbs/{kind}/{id}",
    "GET /api/thumbs/{kind}/{id}/{n}",
    "POST /api/together",
    "GET /api/together/{code}",
    "POST /api/together/{code}",
    "GET /api/together/{code}/events",
    "GET /api/versions",
    "GET /api/{kind}/{id}/keyframes",
];

/// "GET /api/me" for every route in the source.
fn routes() -> BTreeSet<String> {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let route = regex::Regex::new(r#"\.route\(\s*"([^"]+)"\s*,"#).unwrap();
    let verb = regex::Regex::new(r"\b(get|post|put|delete|patch|any)\(").unwrap();
    let mut out = BTreeSet::new();
    for f in walkdir::WalkDir::new(src).into_iter().flatten() {
        // launcher.rs answers on its own, only while the server is down.
        if f.path().extension().is_none_or(|e| e != "rs") || f.file_name() == "access_tests.rs" {
            continue;
        }
        let all = std::fs::read_to_string(f.path()).unwrap();
        let text = all.split("#[cfg(test)]\nmod tests").next().unwrap();
        for m in route.captures_iter(text) {
            // Up to the bracket that closes .route( .
            let rest = &text[m.get(0).unwrap().end()..];
            let mut depth = 1;
            let end = rest.find(|c| {
                depth += (c == '(') as i32 - (c == ')') as i32;
                depth == 0
            });
            for v in verb.captures_iter(&rest[..end.unwrap()]) {
                out.insert(format!("{} {}", v[1].to_uppercase().replace("ANY", "GET"), &m[1]));
            }
        }
    }
    assert!(out.len() > 150, "only {} addresses found", out.len());
    out
}

struct T {
    app: Router,
    s: AppState,
    _dir: tempfile::TempDir,
}

impl T {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Config::from_env();
        c.data_dir = dir.path().into();
        c.admin_user = Some("Admin".into());
        c.admin_password = Some("the keeper's password".into());
        let s = AppState::new(c).await.unwrap();
        T { app: crate::api::router(s.clone()), s, _dir: dir }
    }

    async fn ask(&self, method: &str, path: &str, token: &str, body: Value) -> (u16, Value) {
        let mut r = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .extension(ConnectInfo(SocketAddr::from(([10, 77, 0, 1], 1))));
        if !token.is_empty() {
            r = r.header("authorization", format!("Bearer {token}"));
        }
        let r = self.app.clone().oneshot(r.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let st = r.status().as_u16();
        if st == 200 && body == json!({}) {
            return (st, Value::Null); // some never end
        }
        let b = r.into_body().collect().await.unwrap().to_bytes();
        (st, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    async fn sign_in(&self, name: &str, password: &str) -> String {
        let (_, r) = self.ask("POST", "/api/auth/login", "", json!({"name": name, "password": password, "device": "Test"})).await;
        r["token"].as_str().unwrap_or_else(|| panic!("{r}")).to_string()
    }
}

/// A real-looking address: numbers for ids.
fn filled(path: &str) -> String {
    regex::Regex::new(r"\{[^}]+\}").unwrap().replace_all(&path.replace("{kind}", "movie"), "1").into_owned()
}

#[tokio::test]
async fn who_may_ask_for_what() {
    let t = T::new().await;
    let keeper = t.sign_in("Admin", "the keeper's password").await;
    let (st, r) = t.ask("POST", "/api/users", &keeper, json!({"name": "Member", "password": "a member's password", "is_admin": false})).await;
    assert!(st < 300, "{r}");
    let member = t.sign_in("Member", "a member's password").await;

    // The first account can only be made once.
    let (st, _) = t.ask("POST", "/api/setup", "", json!({"name": "Someone", "password": "a stranger's password"})).await;
    assert_eq!(st, 403);

    let all = routes();
    let known = |l: &[&str], r: &str| l.contains(&r);
    for r in PUBLIC.iter().chain(MEMBER) {
        assert!(all.contains(*r), "{r} is gone; take it off the list");
    }
    let mut wrong = Vec::new();
    for r in &all {
        let (method, path) = r.split_once(' ').unwrap();
        if known(PUBLIC, r) {
            continue;
        }
        let (st, _) = t.ask(method, &filled(path), "", json!({})).await;
        if st != 401 {
            wrong.push(format!("PUBLIC {r} ({st})"));
            continue;
        }
        if known(MEMBER, r) {
            continue;
        }
        let (st, _) = t.ask(method, &filled(path), &member, json!({})).await;
        if st != 403 {
            wrong.push(format!("MEMBER {r} ({st})"));
        }
    }
    assert!(wrong.is_empty(), "open to more people than the lists say:\n{}", wrong.join("\n"));
}

/// Ids 1: a film for adults, and a show without a rating with one episode.
#[tokio::test]
async fn children_and_people_without_films_get_none() {
    let t = T::new().await;
    let s = &t.s;
    for q in [
        "INSERT INTO movies (id, path, title, age, size_bytes, added_at) VALUES (1, '/x/a.mkv', 'A', 18, 1, '2026-01-01T00:00:00Z')",
        "INSERT INTO shows (id, path, title, added_at) VALUES (1, '/x/s', 'S', '2026-01-01T00:00:00Z')",
        "INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES (1, 1, '/x/s/1.mkv', 1, 1, 1, '2026-01-01T00:00:00Z')",
        "INSERT INTO channels (id, key, number, name, group_name, stream_url) VALUES (1, 'k', 1, 'Sport 1', 'Sport', 'http://127.0.0.1:1/x.ts')",
    ] {
        sqlx::query(q).execute(&s.db).await.unwrap();
    }
    let keeper = t.sign_in("Admin", "the keeper's password").await;
    for (name, more) in [("Child", json!({})), ("Guest", json!({"can_films": false, "can_shows": false, "can_livetv": false}))] {
        let mut b = json!({"name": name, "password": "a member's password"});
        b.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        assert!(t.ask("POST", "/api/users", &keeper, b).await.0 < 300);
    }
    let id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE name = 'Child'").fetch_one(&s.db).await.unwrap();
    assert_eq!(t.ask("PUT", &format!("/api/users/{id}/age"), &keeper, json!({"max_age": 7})).await.0, 204);
    let (child, guest) = (t.sign_in("Child", "a member's password").await, t.sign_in("Guest", "a member's password").await);

    let mut tried = 0;
    for r in routes() {
        let (method, path) = r.split_once(' ').unwrap();
        let of = ["/api/movies/{", "/api/shows/{", "/api/episodes/{", "/api/thumbs/{", "/api/livetv/channels/{", "/api/{kind}/{"];
        if !of.iter().any(|p| path.starts_with(p)) {
            continue;
        }
        tried += 1;
        for path in [path.replace("/api/{kind}", "/api/movies"), path.replace("/api/{kind}", "/api/episodes").replace("{kind}", "episode")] {
            let path = filled(&path);
            assert_eq!(t.ask(method, &path, &child, json!({})).await.0, 404, "a child: {method} {path}");
            assert_eq!(t.ask(method, &path, &guest, json!({})).await.0, 400, "no access: {method} {path}");
        }
    }
    assert!(tried > 30, "{tried}");
    // And the lists.
    for path in ["/api/movies", "/api/shows", "/api/livetv/channels"] {
        let (st, r) = t.ask("GET", path, &child, Value::Null).await;
        assert_eq!(st, 200);
        assert!(!r.to_string().contains("\"id\":1,"), "{path} {r}");
    }
}

/// Watched while the server was out of reach: saved afterwards, but never
/// over something newer.
#[tokio::test]
async fn progress_from_before() {
    let t = T::new().await;
    for q in [
        "INSERT INTO movies (id, path, title, size_bytes, added_at) VALUES (1, '/x/a.mkv', 'A', 1, '2026-01-01T00:00:00Z')",
        "INSERT INTO shows (id, path, title, added_at) VALUES (1, '/x/s', 'S', '2026-01-01T00:00:00Z')",
        "INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES (1, 1, '/x/s/1.mkv', 1, 1, 1, '2026-01-01T00:00:00Z')",
    ] {
        sqlx::query(q).execute(&t.s.db).await.unwrap();
    }
    let me = t.sign_in("Admin", "the keeper's password").await;
    for (kind, table) in [("movies", "progress"), ("episodes", "episode_progress")] {
        let sql = format!("SELECT position_secs, watched FROM {table}");
        let now = || async { sqlx::query_as::<_, (f64, bool)>(&sql).fetch_one(&t.s.db).await.unwrap() };
        let at = |p: f64, ago: Option<i64>| json!({"position_secs": p, "duration_secs": 1000.0, "ago_secs": ago});
        let path = format!("/api/{kind}/1/progress");
        assert_eq!(t.ask("PUT", &path, &me, at(100.0, Some(7200))).await.0, 204);
        assert_eq!(now().await, (100.0, false));
        assert_eq!(t.ask("PUT", &path, &me, at(200.0, Some(3600))).await.0, 204);
        assert_eq!(now().await, (200.0, false));
        // Older than what is there.
        assert_eq!(t.ask("PUT", &path, &me, at(50.0, Some(5000))).await.0, 204);
        assert_eq!(now().await, (200.0, false));
        assert_eq!(t.ask("PUT", &path, &me, at(300.0, None)).await.0, 204);
        assert_eq!(t.ask("PUT", &path, &me, at(990.0, Some(60))).await.0, 204);
        assert_eq!(now().await, (300.0, false));
        let watched = format!("/api/{kind}/1/watched");
        assert_eq!(t.ask("POST", &watched, &me, json!({"watched": true, "ago_secs": 60})).await.0, 204);
        assert_eq!(now().await, (300.0, false));
        assert_eq!(t.ask("POST", &watched, &me, json!({"watched": true})).await.0, 204);
        assert_eq!(now().await, (0.0, true));
    }
}

#[tokio::test]
async fn lists_are_sent_once() {
    let t = T::new().await;
    let me = t.sign_in("Admin", "the keeper's password").await;
    let get = |tag: Option<String>| {
        let mut r = Request::builder().uri("/api/movies").header("authorization", format!("Bearer {me}"));
        if let Some(tag) = tag {
            r = r.header("if-none-match", tag);
        }
        t.app.clone().oneshot(r.body(Body::empty()).unwrap())
    };
    let r = get(None).await.unwrap();
    let tag = r.headers()["etag"].to_str().unwrap().to_string();
    assert_eq!(get(Some(tag.clone())).await.unwrap().status(), 304);
    sqlx::query("INSERT INTO movies (path, title, size_bytes, added_at) VALUES ('/x/a.mkv', 'A', 1, '2026-01-01T00:00:00Z')")
        .execute(&t.s.db).await.unwrap();
    assert_eq!(get(Some(tag.clone())).await.unwrap().status(), 200);
    // Nobody gets one without signing in, whatever they claim to have.
    let r = Request::builder().uri("/api/movies").header("if-none-match", tag).body(Body::empty()).unwrap();
    assert_eq!(t.app.clone().oneshot(r).await.unwrap().status(), 401);
}

/// A show with one season here: the others can be asked for, and asking
/// turns nothing else off.
#[tokio::test]
async fn seasons_are_picked_and_added() {
    use axum::{extract::State, http::{Method, Uri}};
    use std::sync::{Arc, Mutex};
    type Asked = Arc<Mutex<Vec<(String, Value)>>>;
    async fn answer(State(asked): State<Asked>, m: Method, uri: Uri, body: String) -> axum::Json<Value> {
        if m != Method::GET {
            asked.lock().unwrap().push((format!("{m} {}", uri.path()), serde_json::from_str(&body).unwrap()));
        }
        axum::Json(match uri.path() {
            "/tmdb/tv/5" => json!({ "id": 5, "name": "Long Show", "first_air_date": "2010-01-01", "seasons": [
                { "season_number": 0, "episode_count": 3 }, { "season_number": 1, "episode_count": 2 },
                { "season_number": 2, "episode_count": 10 }, { "season_number": 3, "episode_count": 10 }] }),
            "/tmdb/tv/5/external_ids" => json!({ "tvdb_id": 50 }),
            "/api/v3/series" if m == Method::GET => json!([{ "id": 9, "monitored": false, "statistics": { "episodeFileCount": 2 },
                "seasons": [{ "seasonNumber": 1, "monitored": true }, { "seasonNumber": 2, "monitored": false }, { "seasonNumber": 3, "monitored": false }] }]),
            _ => json!({}),
        })
    }
    let asked = Asked::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let fake = Router::new().fallback(answer).with_state(asked.clone());
    tokio::spawn(async move { axum::serve(l, fake).await.unwrap() });

    let mut t = T::new().await;
    t.s.tmdb = Some(crate::tmdb::Tmdb::new("k".into(), format!("{url}/tmdb"), format!("{url}/img")));
    t.s.sonarr = Some(crate::arr::ArrClient::new(crate::config::Arr { url, key: "k".into(), root_folder: None, quality_profile: None }));
    t.app = crate::api::router(t.s.clone());
    let me = t.sign_in("Admin", "the keeper's password").await;
    for q in [
        "INSERT INTO shows (id, path, title, tmdb_id, added_at) VALUES (1, '/x/s', 'Long Show', 5, '2026')",
        "INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES (1, 1, '/x/s/1.mkv', 1, 1, 1, '2026')",
        "INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES (2, 1, '/x/s/2.mkv', 1, 2, 1, '2026')",
    ] {
        sqlx::query(q).execute(&t.s.db).await.unwrap();
    }
    let states = |r: &Value| r["seasons"].as_array().unwrap().iter().map(|s| s["state"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let (st, r) = t.ask("GET", "/api/requests/seasons?show_id=1", &me, Value::Null).await;
    assert_eq!((st, r["tmdb_id"].as_i64()), (200, Some(5)), "{r}");
    assert_eq!(states(&r), ["here", "open", "open"]);

    // Without naming seasons, a show that is here can't be asked for again.
    let (st, _) = t.ask("POST", "/api/requests", &me, json!({"kind": "show", "tmdb_id": 5})).await;
    assert_eq!(st, 400);
    let (st, r) = t.ask("POST", "/api/requests", &me, json!({"kind": "show", "tmdb_id": 5, "seasons": [1, 2]})).await;
    assert_eq!((st, r["seasons"].as_str(), r["status"].as_str()), (201, Some("2"), Some("sent")), "{r}");
    {
        let mut asked = asked.lock().unwrap();
        assert_eq!(asked[0].1["monitored"], true);
        // Nobody followed it, so only what was picked is on now.
        assert_eq!(asked[0].1["seasons"], json!([{ "seasonNumber": 1, "monitored": false }, { "seasonNumber": 2, "monitored": true }, { "seasonNumber": 3, "monitored": false }]));
        assert_eq!(asked[1].1, json!({ "name": "SeasonSearch", "seriesId": 9, "seasonNumber": 2 }));
        asked.clear();
    }
    // Then one more: the first pick stays.
    let (_, r) = t.ask("POST", "/api/requests", &me, json!({"kind": "show", "tmdb_id": 5, "seasons": [3]})).await;
    assert_eq!(r["seasons"].as_str(), Some("2,3"), "{r}");

    // It has arrived once an episode of those seasons is here.
    crate::api_requests::mark_arrived(&t.s).await.unwrap();
    let status = || sqlx::query_scalar::<_, String>("SELECT status FROM requests").fetch_one(&t.s.db);
    assert_eq!(status().await.unwrap(), "sent");
    sqlx::query("INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES (3, 1, '/x/s/3.mkv', 2, 1, 1, '2026')")
        .execute(&t.s.db).await.unwrap();
    crate::api_requests::mark_arrived(&t.s).await.unwrap();
    assert_eq!(status().await.unwrap(), "available");
    // A new round after that lists only the new pick.
    let (_, r) = t.ask("POST", "/api/requests", &me, json!({"kind": "show", "tmdb_id": 5, "seasons": [3]})).await;
    assert_eq!((r["seasons"].as_str(), r["status"].as_str()), (Some("3"), Some("sent")), "{r}");
}
