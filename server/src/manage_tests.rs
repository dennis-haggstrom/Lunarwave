use super::*;
use std::sync::{Arc, Mutex};

const KEY: &str = "0123456789abcdef0123456789abcdef";

type Asked = Arc<Mutex<Vec<(String, Value)>>>;

/// A pretend Radarr and Sonarr in one.
async fn answer(State(asked): State<Asked>, m: axum::http::Method, uri: axum::http::Uri, body: String) -> Json<Value> {
    if m != axum::http::Method::GET {
        asked.lock().unwrap().push((format!("{m} {}", uri.path()), serde_json::from_str(&body).unwrap_or(Value::Null)));
        return Json(json!({}));
    }
    let q = uri.query().unwrap_or("");
    Json(match uri.path() {
        "/api/v3/movie" => json!([
            { "id": 1, "title": "Here", "year": 2001, "hasFile": true, "monitored": true, "qualityProfileId": 4 },
            { "id": 2, "title": "Later", "hasFile": false, "monitored": true, "isAvailable": false, "inCinemas": "2030-01-01T00:00:00Z" },
            { "id": 3, "title": "Missing", "hasFile": false, "monitored": true, "isAvailable": true },
            { "id": 4, "title": "Coming", "hasFile": false, "monitored": true, "isAvailable": true },
            { "id": 5, "title": "Broken", "hasFile": false, "monitored": true, "isAvailable": true },
            { "id": 6, "title": "Dropped", "hasFile": false, "monitored": false },
            { "id": 7, "title": "Fury", "hasFile": false, "monitored": true, "isAvailable": true },
        ]),
        "/api/v3/movie/3" => json!({ "id": 3, "title": "Missing", "monitored": false, "qualityProfileId": 1 }),
        "/api/v3/series" => json!([{ "id": 9, "title": "Lost", "monitored": true, "statistics": { "episodeFileCount": 3, "episodeCount": 5 } }]),
        "/api/v3/series/9" => json!({ "id": 9, "title": "Lost", "monitored": true, "qualityProfileId": 1,
            "seasons": [{ "seasonNumber": 1, "monitored": true }, { "seasonNumber": 2, "monitored": false }] }),
        "/api/v3/queue" if q.contains("UnknownMovie") => json!({ "records": [
            { "id": 11, "movieId": 4, "status": "downloading", "trackedDownloadStatus": "ok", "size": 100.0, "sizeleft": 25.0 },
            { "id": 12, "movieId": 5, "title": "Broken.2020", "status": "completed", "trackedDownloadStatus": "warning", "downloadId": "SAB1",
              "statusMessages": [{ "title": "x", "messages": ["No files found, apikey=hunter2"] }] },
        ] }),
        "/api/v3/queue" => json!({ "records": [] }),
        "/api/v3/history" => json!({ "records": [{ "eventType": "grabbed", "sourceTitle": "Fury.2014-GRP", "movieId": 7 }] }),
        "/api/v3/qualityprofile" => json!([{ "id": 4, "name": "Dolby Only" }]),
        "/api/v3/health" if q.is_empty() => json!([{ "message": "recycle bin not writable, see http://me:hunter2@host/x" }]),
        "/api/v3/manualimport" => json!([{ "path": "/downloads/Fury.2014-GRP/fury.mkv", "quality": { "q": 1 }, "languages": [], "rejections": [{ "reason": "Unknown Movie" }] }]),
        "/api/v3/episode" => json!([{ "id": 40, "seasonNumber": 1, "episodeNumber": 1, "title": "Pilot" }]),
        _ => json!([]),
    })
}

#[tokio::test]
async fn every_title_and_what_is_stuck() {
    use tower::ServiceExt;
    let asked = Asked::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = Router::new().fallback(answer).with_state(asked.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let arr = ArrClient::new(crate::config::Arr { url, key: KEY.into(), root_folder: None, quality_profile: None });

    let dir = tempfile::tempdir().unwrap();
    let downloads = dir.path().join("downloads");
    let got = downloads.join("Fury.2014-GRP/fury.mkv");
    std::fs::create_dir_all(got.parent().unwrap()).unwrap();
    std::fs::write(&got, "film").unwrap();
    let mut c = crate::Config::from_env();
    c.data_dir = dir.path().into();
    c.recycle_dir = Some(dir.path().join("bin"));
    c.admin_user = Some("Admin".into());
    c.admin_password = Some("the admin's password".into());
    let mut s = AppState::new(c).await.unwrap();
    (s.radarr, s.sonarr) = (Some(arr.clone()), Some(arr));
    sqlx::query("DELETE FROM libraries").execute(&s.db).await.unwrap();
    sqlx::query("INSERT INTO libraries (id, name, path, enabled, arr, arr_path, updated_at) VALUES (1, 'd', ?, 1, 'radarr', '/downloads', '')")
        .bind(downloads.to_string_lossy()).execute(&s.db).await.unwrap();
    sqlx::query("INSERT INTO jobs (library_id, action, path, status, note, created_at, finished_at) VALUES (1, 'flow', ?, 'done', 'sent to radarr', '2026', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 hour'))")
        .bind(got.to_string_lossy()).execute(&s.db).await.unwrap();
    let admin: i64 = sqlx::query_scalar("SELECT id FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
    sqlx::query("INSERT INTO sessions (token, user_id, device, created_at) VALUES (?, ?, 'x', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))")
        .bind(crate::auth::stored("t")).bind(admin).execute(&s.db).await.unwrap();
    let app = crate::api::router(s.clone());
    let call = async |method: &str, path: &str, body: Value| {
        let r = axum::http::Request::builder().method(method).uri(format!("/api/admin/manage{path}")).header("authorization", "Bearer t")
            .header("content-type", "application/json")
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([10, 77, 0, 2], 1))));
        let r = app.clone().oneshot(r.body(axum::body::Body::from(body.to_string())).unwrap()).await.unwrap();
        let st = r.status().as_u16();
        let b = http_body_util::BodyExt::collect(r.into_body()).await.unwrap().to_bytes();
        (st, String::from_utf8_lossy(&b).into_owned())
    };

    let (st, b) = call("GET", "", Value::Null).await;
    assert_eq!(st, 200, "{b}");
    assert!(!b.contains("hunter2") && !b.contains(KEY), "{b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    let state = |title: &str| v["titles"].as_array().unwrap().iter().find(|t| t["title"] == title).unwrap()["state"].as_str().unwrap().to_string();
    for (title, want) in [("Here", "done"), ("Later", "unreleased"), ("Missing", "searching"), ("Coming", "downloading"), ("Broken", "stuck"), ("Dropped", "off"), ("Fury", "stuck"), ("Lost", "searching")] {
        assert_eq!(state(title), want, "{title} {b}");
    }
    let stuck = v["stuck"].as_array().unwrap();
    assert_eq!(stuck.len(), 2, "{b}");
    assert_eq!(stuck[1]["title"], "Fury");
    assert_eq!(stuck[1]["reason"], "Unknown Movie");
    assert_eq!(v["warnings"][0]["text"], "recycle bin not writable, see http://host");

    let file = stuck[1]["key"].as_str().unwrap().to_string();
    let took = || std::mem::take(&mut *asked.lock().unwrap());
    // Nothing that isn't on the list.
    assert_eq!(call("POST", "/stuck", json!({ "key": "radarr:file:/etc/passwd", "action": "remove" })).await.0, 400);
    assert_eq!(call("POST", "/stuck", json!({ "key": "radarr:queue:12", "action": "nonsense" })).await.0, 400);
    assert!(took().is_empty());

    assert_eq!(call("POST", "/stuck", json!({ "key": file, "action": "pick", "title_id": 3 })).await.0, 204);
    let sent = took();
    assert_eq!(sent[0].1["name"], "ManualImport");
    assert_eq!(sent[0].1["files"][0]["movieId"], 3);
    assert_eq!(sent[0].1["files"][0]["path"], "/downloads/Fury.2014-GRP/fury.mkv");

    assert_eq!(call("POST", "/stuck", json!({ "key": "radarr:queue:12", "action": "remove", "another": true })).await.0, 204);
    assert_eq!(took()[0].0, "DELETE /api/v3/queue/12");

    assert_eq!(call("POST", "/stuck", json!({ "key": file, "action": "remove" })).await.0, 204);
    assert!(!got.exists() && std::fs::read_dir(dir.path().join("bin")).unwrap().count() == 1);
    assert!(took().is_empty());

    let (st, b) = call("GET", "/sonarr/9", Value::Null).await;
    assert!(st == 200 && b.contains("Pilot") && b.contains("Dolby Only"), "{st} {b}");
    assert_eq!(call("POST", "/sonarr/9", json!({ "seasons": [1, 2], "quality": 4 })).await.0, 204);
    let sent = took();
    assert_eq!(sent[0].0, "PUT /api/v3/series/9");
    assert_eq!((sent[0].1["qualityProfileId"].as_i64(), sent[0].1["seasons"][1]["monitored"].as_bool()), (Some(4), Some(true)));
    assert_eq!(sent[1].1, json!({ "name": "SeasonSearch", "seriesId": 9, "seasonNumber": 2 }));
    assert_eq!(call("POST", "/radarr/3", json!({ "monitored": true, "search": true })).await.0, 204);
    let sent = took();
    assert_eq!(sent[0].1["monitored"], true);
    assert_eq!(sent[1].1, json!({ "name": "MoviesSearch", "movieIds": [3] }));
}

#[test]
fn following_a_show_with_nothing_on_takes_all_seasons() {
    let m = json!({ "monitored": false, "seasons": [{ "seasonNumber": 0, "monitored": false }, { "seasonNumber": 1, "monitored": false }] });
    let (new, on) = choose(&m, &Change { quality: None, monitored: Some(true), seasons: None, search: false });
    assert_eq!(new["seasons"][1]["monitored"], true);
    assert_eq!(new["seasons"][0]["monitored"], false);
    assert!(on.is_empty());
}
