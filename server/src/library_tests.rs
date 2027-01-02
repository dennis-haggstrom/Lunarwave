//! The library with a real (temporary) database: what a scan, a request and
//! "Continue watching" do in the cases that went wrong before.

use crate::{AppState, Config, auth::User};

pub(crate) async fn state() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Config::from_env();
    c.data_dir = dir.path().into();
    c.admin_user = Some("Dennis".into());
    c.admin_password = Some("ring".into());
    c.movie_dirs = vec![dir.path().join("films")];
    c.show_dirs = vec![dir.path().join("shows")];
    std::fs::create_dir_all(&c.movie_dirs[0]).unwrap();
    std::fs::create_dir_all(&c.show_dirs[0]).unwrap();
    let s = AppState::new(c).await.unwrap();
    (s, dir)
}

pub(crate) async fn sql(s: &AppState, q: &str) {
    sqlx::query(q).execute(&s.db).await.unwrap();
}

pub(crate) async fn count(s: &AppState, q: &str) -> i64 {
    sqlx::query_scalar(q).fetch_one(&s.db).await.unwrap()
}

/// A disk that isn't mounted looks like an empty folder: the films on it
/// must not vanish from the library.
#[tokio::test]
async fn an_empty_folder_does_not_empty_the_library() {
    let (s, dir) = state().await;
    let films = dir.path().join("films");
    for i in 0..6 {
        let p = films.join(format!("Film {i} (2001).mkv"));
        std::fs::write(&p, "x").unwrap();
    }
    crate::scanner::scan(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) FROM movies WHERE missing = 0").await, 6);
    std::fs::rename(&films, dir.path().join("elsewhere")).unwrap();
    std::fs::create_dir(&films).unwrap();
    crate::scanner::scan(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) FROM movies WHERE missing = 0").await, 6);
    // One film taken away is still noticed.
    std::fs::remove_dir(&films).unwrap();
    std::fs::rename(dir.path().join("elsewhere"), &films).unwrap();
    std::fs::remove_file(films.join("Film 0 (2001).mkv")).unwrap();
    crate::scanner::scan(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) FROM movies WHERE missing = 0").await, 5);
}

/// Without Radarr or Sonarr answering, a request is still done once the
/// film is in the library.
#[tokio::test]
async fn a_request_arrives_with_the_film() {
    let (s, _dir) = state().await;
    sql(&s, "INSERT INTO requests (user_id, kind, tmdb_id, title, status, created_at, updated_at) \
             SELECT id, 'movie', 7, 'Seven', 'sent', '2026', '2026' FROM users LIMIT 1").await;
    crate::api_requests::mark_arrived(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) FROM requests WHERE status = 'available'").await, 0);
    sql(&s, "INSERT INTO movies (path, title, tmdb_id, size_bytes, added_at) VALUES ('/x/7.mkv', 'Seven', 7, 1, '2026')").await;
    crate::api_requests::check_requests(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) FROM requests WHERE status = 'available'").await, 1);
}

/// An episode somebody started long ago doesn't come back when they are
/// further on in the show.
#[tokio::test]
async fn next_up_follows_the_last_thing_watched() {
    let (s, _dir) = state().await;
    sql(&s, "INSERT INTO shows (id, path, title, added_at) VALUES (1, '/x/s', 'S', '2026')").await;
    for e in 1..=4 {
        sql(&s, &format!("INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES ({e}, 1, '/x/s/{e}.mkv', 1, {e}, 1, '2026')")).await;
    }
    let user: User = sqlx::query_as("SELECT * FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
    let seen = |e: i64, pos: f64, watched: bool, at: &str| {
        format!(
            "INSERT INTO episode_progress (user_id, episode_id, position_secs, watched, updated_at) VALUES ({}, {e}, {pos}, {}, '{at}')",
            user.id, watched as i64
        )
    };
    sql(&s, &seen(1, 300.0, false, "2026-01-01T00:00:00Z")).await;
    sql(&s, &seen(2, 0.0, true, "2026-01-02T00:00:00Z")).await;
    let n = crate::api_shows::next_up_for(&s, &user, 1).await.unwrap().unwrap();
    assert_eq!(n.episode, 3);
    // Started again after that: this one it is.
    sql(&s, "UPDATE episode_progress SET updated_at = '2026-01-03T00:00:00Z' WHERE episode_id = 1").await;
    let n = crate::api_shows::next_up_for(&s, &user, 1).await.unwrap().unwrap();
    assert_eq!(n.episode, 1);
}

/// Somebody who watches a show again gets the episode after, not nothing.
#[tokio::test]
async fn next_up_when_watching_again() {
    let (s, _dir) = state().await;
    sql(&s, "INSERT INTO shows (id, path, title, added_at) VALUES (1, '/x/s', 'S', '2026')").await;
    let user: User = sqlx::query_as("SELECT * FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
    for e in 1..=3 {
        sql(&s, &format!("INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES ({e}, 1, '/x/s/{e}.mkv', 1, {e}, 1, '2026')")).await;
        sql(&s, &format!("INSERT INTO episode_progress (user_id, episode_id, position_secs, watched, updated_at) VALUES ({}, {e}, 0, 1, '2026-01-0{e}T00:00:00Z')", user.id)).await;
    }
    assert!(crate::api_shows::next_up_for(&s, &user, 1).await.unwrap().is_none());
    // The first one, seen to the end once more.
    sql(&s, "UPDATE episode_progress SET again = 1, updated_at = '2026-02-01T00:00:00Z' WHERE episode_id = 1").await;
    assert_eq!(crate::api_shows::next_up_for(&s, &user, 1).await.unwrap().unwrap().episode, 2);
    // And the last one: done again.
    sql(&s, "UPDATE episode_progress SET again = 1, updated_at = '2026-02-03T00:00:00Z' WHERE episode_id = 3").await;
    assert!(crate::api_shows::next_up_for(&s, &user, 1).await.unwrap().is_none());
}

/// A download Sonarr holds back because of its name is imported once this
/// server has converted it, and only asked for once.
#[tokio::test]
async fn held_back_downloads_are_imported() {
    use axum::{Json, Router, extract::State, http::{Method, Uri}};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    type Asked = Arc<Mutex<Vec<Value>>>;
    async fn answer(State(asked): State<Asked>, m: Method, uri: Uri, body: String) -> Json<Value> {
        if m == Method::POST {
            asked.lock().unwrap().push(serde_json::from_str(&body).unwrap());
        }
        let record = |id: &str, why: &str| json!({ "downloadId": id, "status": "completed", "trackedDownloadState": "importPending", "statusMessages": [{ "title": "x", "messages": [why] }] });
        Json(match (uri.path(), uri.query().unwrap_or("")) {
            ("/api/v3/queue", _) => json!({ "records": [
                record("held-a", "Found matching series via grab history, but release was matched to series by ID. Automatic import is not possible."),
                record("other", "Not an upgrade for existing episode file(s)"),
            ] }),
            ("/api/v3/manualimport", q) if q.contains("downloadId=held-a") => json!([{ "path": "/downloads/tv/stone.s01e01/stone.s01e01.mkv", "folderName": "stone.s01e01",
                "series": { "id": 4 }, "episodes": [{ "id": 40 }], "quality": { "quality": { "id": 3 } }, "languages": [{ "id": 1 }], "rejections": [] }]),
            _ => json!([]),
        })
    }
    let asked = Asked::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = Router::new().fallback(answer).with_state(asked.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let (mut s, _dir) = state().await;
    s.sonarr = Some(crate::arr::ArrClient::new(crate::config::Arr { url, key: "k".into(), root_folder: None, quality_profile: None }));
    sql(&s, "DELETE FROM libraries").await;
    sql(&s, "INSERT INTO libraries (name, path, enabled, arr, arr_path, updated_at) VALUES ('d', '/media/downloads/tv', 1, 'sonarr', '/downloads/tv', '')").await;

    // Still being converted: hands off.
    crate::processing::queue(&s.db, None, None, "flow", "/media/downloads/tv/stone.s01e01/stone.s01e01.mkv").await.unwrap();
    crate::processing::finish_imports(&s).await;
    assert!(asked.lock().unwrap().is_empty());

    sql(&s, "UPDATE jobs SET status = 'done'").await;
    crate::processing::finish_imports(&s).await;
    crate::processing::finish_imports(&s).await;
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["name"], "ManualImport");
    assert_eq!(asked[0]["importMode"], "move");
    assert_eq!(asked[0]["files"][0]["seriesId"], 4);
    assert_eq!(asked[0]["files"][0]["episodeIds"], json!([40]));
    assert_eq!(asked[0]["files"][0]["downloadId"], "held-a");
}

/// With Sonarr's own import off, its queue is empty: the file is still there
/// after it was asked, and its history says what it was picked for.
#[tokio::test]
async fn files_left_behind_are_imported() {
    use axum::{Json, Router, extract::State, http::{Method, Uri}};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    type Asked = Arc<Mutex<Vec<Value>>>;
    async fn answer(State(asked): State<Asked>, m: Method, uri: Uri, body: String) -> Json<Value> {
        let body: Value = serde_json::from_str(&body).unwrap_or_default();
        Json(match (m, uri.path()) {
            (Method::GET, "/api/v3/queue") => json!({ "records": [] }),
            (Method::GET, "/api/v3/manualimport") => json!([{ "path": "/downloads/tv/rock.s01e01/rock.s01e01.mkv", "episodes": [], "releaseGroup": "g",
                "quality": { "quality": { "id": 3 } }, "languages": [{ "id": 0 }], "releaseType": "unknown", "rejections": [{ "reason": "Unknown Series", "type": "permanent" }] }]),
            (Method::GET, "/api/v3/history") => json!({ "records": [{ "eventType": "grabbed", "sourceTitle": "rock.s01e01", "seriesId": 4, "episodeId": 40 }] }),
            (Method::POST, "/api/v3/manualimport") => {
                let mut f = body[0].clone();
                assert_eq!(f["seriesId"], 4);
                f["episodes"] = json!([{ "id": 40 }]);
                f["languages"] = json!([{ "id": 1 }]);
                f["rejections"] = json!([]);
                json!([f])
            }
            (Method::POST, "/api/v3/command") => {
                asked.lock().unwrap().push(body);
                json!({})
            }
            _ => json!([]),
        })
    }
    let asked = Asked::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = Router::new().fallback(answer).with_state(asked.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let (mut s, dir) = state().await;
    s.sonarr = Some(crate::arr::ArrClient::new(crate::config::Arr { url, key: "k".into(), root_folder: None, quality_profile: None }));
    let lib = dir.path().join("dl");
    let file = lib.join("rock.s01e01/rock.s01e01.mkv");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"x").unwrap();
    sql(&s, "DELETE FROM libraries").await;
    sqlx::query("INSERT INTO libraries (name, path, enabled, arr, arr_path, updated_at) VALUES ('d', ?, 1, 'sonarr', '/downloads/tv', '')").bind(lib.to_str().unwrap()).execute(&s.db).await.unwrap();
    crate::processing::queue(&s.db, None, None, "flow", file.to_str().unwrap()).await.unwrap();

    // Just asked: Sonarr may still be moving it.
    sqlx::query("UPDATE jobs SET status = 'done', note = 'x; sent to sonarr', finished_at = ?").bind(crate::now()).execute(&s.db).await.unwrap();
    crate::processing::finish_imports(&s).await;
    assert!(asked.lock().unwrap().is_empty());

    sql(&s, "UPDATE jobs SET finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-10 minutes')").await;
    crate::processing::finish_imports(&s).await;
    crate::processing::finish_imports(&s).await;
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["name"], "ManualImport");
    assert_eq!(asked[0]["files"][0]["path"], "/downloads/tv/rock.s01e01/rock.s01e01.mkv");
    assert_eq!(asked[0]["files"][0]["seriesId"], 4);
    assert_eq!(asked[0]["files"][0]["episodeIds"], json!([40]));
}

/// A file Sonarr would take but never did (it loses requests) is asked for
/// again, not while it is importing, and not for ever.
#[tokio::test]
async fn lost_imports_are_asked_for_again() {
    use axum::{Json, Router, extract::State, http::{Method, Uri}};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Sonarr {
        asked: Vec<Value>,
        busy: bool,
    }
    type Pretend = Arc<Mutex<Sonarr>>;
    async fn answer(State(p): State<Pretend>, m: Method, uri: Uri, body: String) -> Json<Value> {
        let mut p = p.lock().unwrap();
        Json(match (m, uri.path()) {
            (Method::GET, "/api/v3/queue") => json!({ "records": [] }),
            (Method::GET, "/api/v3/command") => json!([{ "name": "DownloadedEpisodesScan", "status": if p.busy { "queued" } else { "completed" } }, { "name": "RssSync", "status": "started" }]),
            (Method::GET, "/api/v3/manualimport") => {
                let q = uri.query().unwrap_or("");
                let no = q.contains("e02") || q.contains("e03");
                json!([{ "path": "/downloads/tv/lost/x.mkv", "series": { "id": 4 }, "episodes": [{ "id": if q.contains("e03") { 43 } else { 40 } }], "quality": {}, "languages": [],
                    "rejections": if no { json!([{ "reason": "Not an upgrade for existing episode file(s)" }]) } else { json!([]) } }])
            }
            (Method::GET, "/api/v3/history") => json!({ "records": [{ "eventType": "grabbed", "sourceTitle": "lost.s01e03", "episodeId": 43 }, { "eventType": "grabbed", "sourceTitle": "lost.s01e02", "episodeId": 42 }] }),
            (Method::POST, "/api/v3/command") => {
                p.asked.push(serde_json::from_str(&body).unwrap());
                json!({})
            }
            _ => json!([]),
        })
    }
    let sonarr = Pretend::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = Router::new().fallback(answer).with_state(sonarr.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let (mut s, dir) = state().await;
    s.sonarr = Some(crate::arr::ArrClient::new(crate::config::Arr { url, key: "k".into(), root_folder: None, quality_profile: None }));
    let lib = dir.path().join("dl");
    std::fs::create_dir_all(lib.join("lost")).unwrap();
    sql(&s, "DELETE FROM libraries").await;
    sqlx::query("INSERT INTO libraries (name, path, enabled, arr, arr_path, updated_at) VALUES ('d', ?, 1, 'sonarr', '/downloads/tv', '')").bind(lib.to_str().unwrap()).execute(&s.db).await.unwrap();
    for f in ["lost.s01e01.mkv", "lost.s01e02.mkv", "lost.s01e03.mkv"] {
        let file = lib.join("lost").join(f);
        std::fs::write(&file, b"x").unwrap();
        crate::processing::queue(&s.db, None, None, "flow", file.to_str().unwrap()).await.unwrap();
    }
    sql(&s, "UPDATE jobs SET status = 'done', note = 'x; sent to sonarr', finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-10 minutes')").await;

    sonarr.lock().unwrap().busy = true;
    crate::processing::finish_imports(&s).await;
    assert!(sonarr.lock().unwrap().asked.is_empty());

    sonarr.lock().unwrap().busy = false;
    for _ in 0..6 {
        crate::processing::finish_imports(&s).await;
    }
    let asked = sonarr.lock().unwrap().asked.clone();
    // The third was picked last for its episode: in with it, once.
    let (told, asked): (Vec<_>, Vec<_>) = asked.into_iter().partition(|a| a["name"] == "ManualImport");
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["files"][0]["episodeIds"], json!([43]));
    assert_eq!(asked.len(), 3);
    assert!(asked.iter().all(|a| a["name"] == "DownloadedEpisodesScan" && a["path"] == "/downloads/tv/lost/lost.s01e01.mkv" && a["importMode"] == "Move"));
    assert_ne!(asked[0]["downloadClientId"], asked[1]["downloadClientId"]);
    for (text, times) in [("asked it again", 1), ("on the Manage page", 1), ("e02.mkv: Not an upgrade", 1), ("x.mkv. That one was downloaded last", 1)] {
        assert_eq!(count(&s, &format!("SELECT COUNT(*) FROM activity WHERE text LIKE '%{text}%'")).await, times, "{text}");
    }
}

/// The same file is never in the queue twice.
#[tokio::test]
async fn a_file_is_queued_once() {
    let (s, _dir) = state().await;
    let q = async || crate::processing::queue(&s.db, None, None, "flow", "/x/a.mkv").await.unwrap();
    assert!(q().await);
    assert!(!q().await);
    sql(&s, "UPDATE jobs SET status = 'done'").await;
    assert!(q().await);
}

/// Without room for the new file nothing is started: the job waits in the
/// queue, and the film stays as it is.
#[tokio::test]
async fn a_conversion_waits_for_room() {
    let (s, dir) = state().await;
    let f = dir.path().join("films/Big (2001).mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=64x64:rate=5:duration=2", "-f", "lavfi", "-i", "sine=duration=2"])
        .args(["-map", "0:v", "-map", "1:a", "-map", "1:a", "-c:v", "mpeg4", "-c:a", "aac"])
        .arg(&f)
        .status();
    if !made.is_ok_and(|x| x.success()) {
        return;
    }
    // A file with a hole in it, which says it is bigger than the disk has room for.
    let (_, free) = crate::api_admin::disk(dir.path()).await.unwrap();
    if std::fs::File::options().write(true).open(&f).unwrap().set_len(free + 1_000_000_000).is_err() {
        return;
    }
    crate::processing::queue(&s.db, None, None, "drop_audio:1", &f.to_string_lossy()).await.unwrap();
    crate::processing::run_job(&s, 1).await;
    let (status, note): (String, String) = sqlx::query_as("SELECT status, note FROM jobs WHERE id = 1").fetch_one(&s.db).await.unwrap();
    assert_eq!(status, "queued", "{note}");
    assert!(note.starts_with("not enough room on the film's disk"), "{note}");
    assert!(s.processing.live.lock().await.is_empty());
    assert_eq!(std::fs::read_dir(dir.path().join("films")).unwrap().count(), 1);
}

/// Old Swedish subtitles aren't UTF-8; no line may go missing for it.
#[tokio::test]
async fn old_subtitles_keep_their_letters() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.srt");
    std::fs::write(&f, b"1\n00:00:01,000 --> 00:00:02,000\nJag \xe4r h\xe4r \x96 nu\n\n2\n00:00:03,000 --> 00:00:04,000\nOk\n").unwrap();
    let text = String::from_utf8(crate::subfix::as_utf8(std::fs::read(&f).unwrap())).unwrap();
    assert!(text.contains("Jag är här – nu"));
    // Pictures are left alone.
    assert_eq!(crate::subfix::as_utf8(vec![0, 0, 1, 0xBA]), vec![0, 0, 1, 0xBA]);
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err() {
        return;
    }
    let c = crate::subfix::read_subtitle(&f.to_string_lossy(), None).await.unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].text, "Jag är här – nu");
}

/// Blu-ray subtitles become an SRT file next to the film, and the film
/// itself is left alone.
#[tokio::test]
async fn picture_subtitles_become_a_file() {
    let there = |p: &str, a: &str| std::process::Command::new(p).arg(a).output().is_ok_and(|o| o.status.success());
    if !there("ffmpeg", "-version") || !there("tesseract", "--version") {
        return;
    }
    let (s, d) = state().await;
    let dir = d.path().join("Film (2000)");
    std::fs::create_dir_all(&dir).unwrap();
    let film = dir.join("Film (2000).mkv");
    let sup = dir.join("p.sup");
    std::fs::write(&sup, include_bytes!("testdata/pictures.en.sup")).unwrap();
    let sv = dir.join("t.txt.srt");
    std::fs::write(&sv, "1\n00:00:01,000 --> 00:00:02,500\nJag är strax där.\n\n").unwrap();
    let ok = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-copyts", "-f", "lavfi", "-i", "testsrc=s=64x64:d=10:r=5", "-f", "lavfi", "-i", "sine=d=10"])
        .arg("-i").arg(&sup).arg("-i").arg(&sv)
        .args(["-map", "0", "-map", "1", "-map", "2", "-map", "3", "-c:s:0", "copy", "-c:s:1", "srt"])
        .args(["-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English", "-metadata:s:s:1", "language=swe", "-metadata:s:s:1", "title=Swedish"])
        .arg(&film)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    std::fs::remove_file(&sup).unwrap();
    std::fs::remove_file(&sv).unwrap();
    let before = std::fs::read(&film).unwrap();
    let path = film.to_string_lossy().to_string();
    sql(&s, &format!("INSERT INTO movies (id, path, title, added_at) VALUES (1, '{path}', 'Film', '2026-01-01')")).await;
    assert_eq!(crate::subcheck::judge(&crate::subcheck::tracks_of(&path).await).status, "embed");

    // An older file of the same name that doesn't fit the film.
    let old = dir.join("Film (2000).en.srt");
    std::fs::write(&old, "1\n00:00:01,000 --> 00:00:02,000\nAnother film.\n\n").unwrap();
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(past).unwrap();

    let o = crate::subfix::fix(&s, "movie", 1, None).await;
    assert_eq!(o.status, "done", "{:#?}", o.log);
    assert!(o.log.iter().any(|l| (l.starts_with("Moved") || l.starts_with("Deleted")) && l.contains("Film (2000).en.srt")), "{:#?}", o.log);
    let srt = std::fs::read_to_string(dir.join("Film (2000).en.srt")).unwrap();
    let c = crate::subfix::parse_srt(&srt);
    assert_eq!(c.len(), 3, "{srt}");
    assert!((c[0].start - 1000).abs() < 20 && (c[0].end - 2500).abs() < 20, "{srt}");
    assert_eq!(c[0].text, "I'll be there in a minute.");
    assert_eq!(c[1].text, "- Is it still ill?\n- I don't think so.");
    assert!(std::fs::read(&film).unwrap() == before);
    let v = crate::subcheck::judge(&crate::subcheck::tracks_of(&path).await);
    assert_eq!(v.status, "ok", "{v:?}");

    // The next run leaves it as it is.
    let o = crate::subfix::fix(&s, "movie", 1, None).await;
    assert!(o.log.iter().any(|l| l.contains("is shown instead")), "{:#?}", o.log);
    assert_eq!(std::fs::read_to_string(dir.join("Film (2000).en.srt")).unwrap(), srt);
}

/// A film with only SDH pictures in English gets clean text named "English",
/// and the SDH track goes.
#[tokio::test]
async fn only_sdh_pictures_become_clean_text() {
    let there = |p: &str, a: &str| std::process::Command::new(p).arg(a).output().is_ok_and(|o| o.status.success());
    if !there("ffmpeg", "-version") || !there("tesseract", "--version") {
        return;
    }
    let (s, d) = state().await;
    let dir = d.path().join("Film (2001)");
    std::fs::create_dir_all(&dir).unwrap();
    let film = dir.join("Film (2001).mkv");
    // The same lines again every ten seconds: enough for a film.
    let one = include_bytes!("testdata/pictures.en.sup");
    let mut all = Vec::new();
    for n in 0..10u32 {
        let mut at = 0;
        while at + 13 <= one.len() {
            let end = at + 13 + usize::from(u16::from_be_bytes([one[at + 11], one[at + 12]]));
            let mut b = one[at..end].to_vec();
            let pts = u32::from_be_bytes([b[2], b[3], b[4], b[5]]) + n * 900_000;
            b[2..6].copy_from_slice(&pts.to_be_bytes());
            all.extend(b);
            at = end;
        }
    }
    let sup = d.path().join("p.sup");
    std::fs::write(&sup, all).unwrap();
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-copyts", "-f", "lavfi", "-i", "testsrc=s=64x64:d=100:r=5", "-f", "lavfi", "-i", "sine=d=100", "-i"])
        .arg(&sup)
        .args(["-map", "0", "-map", "1", "-map", "2", "-c:s", "copy", "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English SDH"])
        .arg(&film)
        .status();
    assert!(made.is_ok_and(|x| x.success()));
    let path = film.to_string_lossy().to_string();
    sql(&s, &format!("INSERT INTO movies (id, path, title, added_at) VALUES (1, '{path}', 'Film', '2026-01-01')")).await;
    let o = crate::subfix::fix(&s, "movie", 1, None).await;
    let left = crate::subcheck::tracks_of(&path).await;
    let english: Vec<_> = left.iter().filter(|t| t.language.as_deref() == Some("en")).collect();
    assert!(matches!(english[..], [t] if t.embedded && !t.image && !t.sdh), "{left:?} {:#?}", o.log);
    let c = crate::subfix::read_subtitle(&path, Some(0)).await.unwrap();
    assert_eq!((c.len(), c[0].text.as_str()), (30, "I'll be there in a minute."));
}

/// A subtitle inside the film, as a TV gets it on a converted stream.
#[tokio::test]
async fn a_subtitle_in_the_film_is_handed_out() {
    let (s, d) = state().await;
    let film = d.path().join("f.mkv");
    let srt = d.path().join("t.srt");
    std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,500\nHej på dig.\n\n2\n00:00:03,000 --> 00:00:04,000\n<i>Hallå?</i>\n\n").unwrap();
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=s=64x64:d=6:r=5", "-i"])
        .arg(&srt)
        .args(["-map", "0", "-map", "1", "-c:s", "srt", "-metadata:s:s:0", "language=swe"])
        .arg(&film)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        return;
    }
    let path = film.to_string_lossy().to_string();
    let get = || async {
        let r = crate::media::subtitle_file(&s.config, &path, 0, Default::default()).await.ok().unwrap();
        String::from_utf8(axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap()
    };
    // Two at once, then again from what was kept.
    let (a, b) = tokio::join!(get(), get());
    assert!(a.starts_with("WEBVTT") && a.contains("Hej på dig.") && a.contains("Hallå?"), "{a}");
    assert_eq!(a, b);
    assert_eq!(get().await, a);
    let kept: Vec<_> = std::fs::read_dir(s.config.data_dir.join("subtitles")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
}

/// The daily search downloads each subtitle once for a film, leaves some of
/// the day's downloads for new films, and stops asking once it has found one.
#[tokio::test]
async fn missing_subtitles_are_looked_for_again() {
    use axum::{Json, Router, extract::State};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Site {
        base: String,
        there: Vec<i64>,
        left: i64,
        downloads: Vec<i64>,
        fits: String,
    }
    type Shared = Arc<Mutex<Site>>;
    let cues = |mut x: u64, word: &str| {
        let mut t = 3000i64;
        (0..70)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let start = t + 500 + (x >> 33) as i64 % 5000;
                t = start + 800 + (x >> 20) as i64 % 2500;
                crate::subfix::Cue { start, end: t, text: word.into() }
            })
            .collect::<Vec<_>>()
    };
    let (s, d) = state().await;
    let en = d.path().join("en.srt");
    std::fs::write(&en, crate::subfix::write_srt(&cues(7, "What is that? I don't know."))).unwrap();
    let film = d.path().join("films/Far (2003).mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=s=64x64:d=420:r=1", "-f", "lavfi", "-i", "sine=d=420", "-i"])
        .arg(&en)
        .args(["-map", "0", "-map", "1", "-map", "2", "-c:s", "srt", "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English"])
        .arg(&film)
        .status();
    if !made.is_ok_and(|x| x.success()) {
        return;
    }
    let path = film.to_string_lossy().to_string();
    sql(&s, &format!("INSERT INTO movies (id, path, title, tmdb_id, added_at) VALUES (1, '{path}', 'Far', 122, '2026-01-01')")).await;
    crate::subcheck::check_one(&s, "movie", &path, 1).await.unwrap();

    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let site: Shared = Arc::new(Mutex::new(Site { base: base.clone(), there: vec![1], left: 900, fits: crate::subfix::write_srt(&cues(7, "Vad är det? Jag vet inte.")), ..Default::default() }));
    async fn answer(State(x): State<Shared>, uri: axum::http::Uri, body: String) -> axum::response::Response {
        use axum::response::IntoResponse;
        let mut x = x.lock().unwrap();
        match uri.path() {
            "/subtitles" => Json(json!({ "data": x.there.iter().map(|i| json!({ "attributes": { "language": if uri.query().unwrap().contains("languages=en") { "en" } else { "sv" }, "release": format!("r{i}"), "files": [{ "file_id": i }] } })).collect::<Vec<_>>() })).into_response(),
            "/infos/user" => Json(json!({ "data": { "allowed_downloads": 1000, "remaining_downloads": x.left } })).into_response(),
            "/download" => {
                let id = serde_json::from_str::<Value>(&body).unwrap()["file_id"].as_i64().unwrap();
                x.downloads.push(id);
                x.left -= 1;
                Json(json!({ "link": format!("{}/file/{id}", x.base), "remaining": x.left })).into_response()
            }
            "/file/1" => "nothing of use".into_response(),
            "/file/5" => x.fits.replace("Vad är det? Jag vet inte.", "What is that? I don't know.").into_response(),
            _ => x.fits.clone().into_response(),
        }
    }
    let app = Router::new().fallback(answer).with_state(site.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    crate::subfix::PRETEND_OS.set(base).unwrap();
    let got = || site.lock().unwrap().downloads.clone();

    // One that doesn't fit: tried today, not tomorrow.
    assert_eq!(crate::subfix::search_once(&s).await, 1);
    assert_eq!(got(), [1]);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM subtitle_fixes WHERE status = 'missing'").await, 1);
    assert_eq!(crate::subfix::search_once(&s).await, 0);
    assert_eq!(got(), [1]);
    // A new one turns up on a day with few downloads left: later.
    site.lock().unwrap().there = vec![1, 2];
    site.lock().unwrap().left = 150;
    assert_eq!(crate::subfix::search_once(&s).await, 0);
    site.lock().unwrap().left = 900;
    assert_eq!(crate::subfix::search_once(&s).await, 1);
    assert_eq!(got(), [1, 2]);
    let log: String = sqlx::query_scalar("SELECT log FROM subtitle_fixes ORDER BY id DESC LIMIT 1").fetch_one(&s.db).await.unwrap();
    let t = crate::subcheck::tracks_of(&path).await;
    assert!(t.iter().any(|t| t.language.as_deref() == Some("sv") && t.embedded), "{log}");
    // Found: nothing more to look for.
    site.lock().unwrap().there = vec![1, 2, 3];
    assert_eq!(crate::subfix::search_once(&s).await, 0);

    // Only Swedish pictures inside. The sound is no help, so nothing fits;
    // against the Swedish lines read from the pictures one does, although it
    // was turned down before.
    let film = d.path().join("films/Near (2001).mkv");
    let sup = d.path().join("p.sup");
    std::fs::write(&sup, include_bytes!("testdata/pictures.en.sup")).unwrap();
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-copyts", "-f", "lavfi", "-i", "testsrc=s=64x64:d=420:r=1", "-f", "lavfi", "-i", "sine=d=420", "-i"])
        .arg(&sup)
        .args(["-map", "0", "-map", "1", "-map", "2", "-c:s", "copy", "-metadata:s:s:0", "language=swe", "-metadata:s:s:0", "title=Swedish"])
        .arg(&film)
        .status();
    assert!(made.is_ok_and(|x| x.success()));
    let sv = film.with_extension("sv.srt");
    std::fs::write(&sv, crate::subfix::write_srt(&cues(7, "Vad är det? Jag vet inte."))).unwrap();
    let path = film.to_string_lossy().to_string();
    sql(&s, &format!("INSERT INTO movies (id, path, title, tmdb_id, added_at) VALUES (2, '{path}', 'Near', 120, '2026-01-01')")).await;
    crate::subcheck::check_one(&s, "movie", &path, 2).await.unwrap();
    site.lock().unwrap().there = vec![1, 5];
    site.lock().unwrap().downloads.clear();
    assert_eq!(crate::subfix::search_once(&s).await, 1);
    assert_eq!(got(), [1, 5]);
    assert_eq!(crate::subfix::search_once(&s).await, 0);
    sql(&s, &format!("INSERT INTO subtitle_fixes (kind, item_id, path, status, log, started_at) VALUES ('movie', 2, '{path}', 'done', 'Swedish: saved as {} (the film itself is untouched)', '2026')", sv.display())).await;
    assert_eq!(crate::subfix::search_once(&s).await, 1);
    assert_eq!(got(), [1, 5, 1, 5]);
    let log: String = sqlx::query_scalar("SELECT log FROM subtitle_fixes ORDER BY id DESC LIMIT 1").fetch_one(&s.db).await.unwrap();
    assert!(log.contains("English: timing checked against the Swedish lines"), "{log}");
    let t = crate::subcheck::tracks_of(&path).await;
    assert!(t.iter().any(|t| t.language.as_deref() == Some("en") && t.embedded), "{log}");
}

/// In a film whose English subtitles were read from pictures, Swedish ones
/// are timed against those lines (the sound of this one, a steady tone, is no help).
#[tokio::test]
async fn swedish_is_timed_against_lines_saved_here() {
    let (s, d) = state().await;
    let dir = d.path().join("Long (2003)");
    std::fs::create_dir_all(&dir).unwrap();
    let film = dir.join("Long (2003).mkv");
    let sup = d.path().join("p.sup");
    std::fs::write(&sup, include_bytes!("testdata/pictures.en.sup")).unwrap();
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-copyts", "-f", "lavfi", "-i", "testsrc=s=64x64:d=420:r=1", "-f", "lavfi", "-i", "sine=d=420", "-i"])
        .arg(&sup)
        .args(["-map", "0", "-map", "1", "-map", "2", "-c:s", "copy", "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English"])
        .arg(&film)
        .status();
    if !made.is_ok_and(|x| x.success()) {
        return;
    }
    let mut t = 3000i64;
    let cues = |text: &str, t: &mut i64| (0..70i64).map(|i| {
        let start = *t + 500 + (i * i * 137) % 4900;
        *t = start + 800 + (i * 731) % 2500;
        crate::subfix::Cue { start, end: *t, text: text.into() }
    }).collect::<Vec<_>>();
    let en = dir.join("Long (2003).en.srt");
    let en_cues = cues("What is that? I don't know.", &mut t);
    std::fs::write(&en, crate::subfix::write_srt(&en_cues)).unwrap();
    let sv: Vec<_> = en_cues.iter().map(|c| crate::subfix::Cue { start: c.start + 2000, end: c.end + 2000, text: "Vad är det? Jag vet inte.".into() }).collect();
    std::fs::write(dir.join("Long (2003).sv.srt"), crate::subfix::write_srt(&sv)).unwrap();
    let path = film.to_string_lossy().to_string();
    sql(&s, &format!("INSERT INTO movies (id, path, title, added_at) VALUES (1, '{path}', 'Long', '2026-01-01')")).await;
    // From somewhere else, its timing may be wrong too: not relied on.
    let o = crate::subfix::fix(&s, "movie", 1, None).await;
    assert_eq!(o.status, "missing", "{:#?}", o.log);
    sql(&s, &format!("INSERT INTO subtitle_fixes (kind, item_id, path, status, log, started_at) VALUES ('movie', 1, '{path}', 'missing', 'English: saved as {} (the film itself is untouched)', '2026')", en.display())).await;
    let o = crate::subfix::fix(&s, "movie", 1, None).await;
    assert_eq!(o.status, "done", "{:#?}", o.log);
    assert!(o.log.iter().any(|l| l.contains("moved -2.0 s")), "{:#?}", o.log);
}

/// After a scan the subtitles inside every film are read, once for each
/// file, and again when the file has changed.
#[tokio::test]
async fn subtitles_are_read_before_anyone_plays() {
    let (s, d) = state().await;
    let film = d.path().join("films/Old (1999).mkv");
    let srt = d.path().join("t.srt");
    let make = |text: &str| {
        std::fs::write(&srt, format!("1\n00:00:00,500 --> 00:00:01,500\n{text}\n")).unwrap();
        std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=64x64:d=2:r=5", "-i"])
            .arg(&srt)
            .args(["-map", "0", "-map", "1", "-c:s", "srt"])
            .arg(&film)
            .status()
            .is_ok_and(|s| s.success())
    };
    if !make("First") {
        return;
    }
    sql(&s, &format!("INSERT INTO movies (id, path, title, size_bytes, added_at) VALUES (1, '{}', 'Old', 1, '2020-01-01T00:00:00Z')", film.display())).await;
    let dir = s.config.data_dir.join("subtitles");
    let kept = |end: &str| std::fs::read_dir(&dir).map(|d| d.filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(end)).count()).unwrap_or(0);
    let read = async |n: usize| {
        crate::media::read_library(&s).await;
        assert_eq!((kept(".read"), kept(".vtt")), (n, n));
    };
    read(1).await;
    read(1).await;
    assert!(make("Second"));
    read(2).await;
}

/// The phone asks for a smaller copy, is told to come back, and then gets
/// it, with the subtitles from inside and from beside the film.
#[tokio::test]
async fn a_smaller_copy_for_the_phone() {
    use tower::ServiceExt;
    let (s, dir) = state().await;
    let f = dir.path().join("films/Small (2001).mkv");
    let srt = dir.path().join("in.srt");
    std::fs::write(&srt, "1\n00:00:00,500 --> 00:00:01,500\nInside\n").unwrap();
    let made = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=12:duration=3", "-f", "lavfi", "-i", "sine=duration=3", "-i"])
        .arg(&srt)
        .args(["-map", "0", "-map", "1", "-map", "2", "-c:v", "mpeg4", "-c:a", "ac3", "-c:s", "srt", "-metadata:s:s:0", "language=eng"])
        .arg(&f)
        .status();
    if !made.is_ok_and(|x| x.success()) {
        return;
    }
    std::fs::write(f.with_extension("sv.srt"), b"1\n00:00:00,500 --> 00:00:01,500\nH\xe4r\n").unwrap();
    sql(&s, &format!("INSERT INTO movies (id, path, title, size_bytes, runtime_min, added_at) VALUES (1, '{}', 'Small', 90000000000, 120, '2026')", f.display())).await;
    let app = crate::api::router(s.clone());
    let login = axum::http::Request::post("/api/auth/login")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(r#"{"name":"Dennis","password":"ring","device":"t"}"#))
        .unwrap();
    let r = app.clone().oneshot(login).await.unwrap();
    let r: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 99_999).await.unwrap()).unwrap();
    let token = r["token"].as_str().unwrap().to_string();
    let get = async |p: &str| {
        let r = axum::http::Request::get(p).header("authorization", format!("Bearer {token}")).body(axum::body::Body::empty()).unwrap();
        app.clone().oneshot(r).await.unwrap()
    };
    let sizes: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(get("/api/sizes?movie=1").await.into_body(), 9999).await.unwrap()).unwrap();
    assert_eq!(sizes[0]["bytes"], 90_000_000_000i64);
    let r = get("/api/movies/1/small").await;
    assert_eq!(r.status(), 503);
    assert!(r.headers()["retry-after"].to_str().unwrap().parse::<u64>().unwrap() >= 60);
    let mut body = None;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let r = get("/api/movies/1/small").await;
        if r.status() == 200 {
            body = Some(axum::body::to_bytes(r.into_body(), 50_000_000).await.unwrap());
            break;
        }
        assert_eq!(r.status(), 503);
    }
    let copy = dir.path().join("copy.mkv");
    std::fs::write(&copy, body.expect("made in time")).unwrap();
    let p = crate::media::probe_all(&copy.to_string_lossy()).await.unwrap();
    let kinds: Vec<_> = p["streams"].as_array().unwrap().iter().map(|x| x["codec_name"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds, ["h264", "aac", "subrip", "subrip"]);
    let left: Vec<_> = std::fs::read_dir(dir.path().join("small")).unwrap().flatten().map(|f| f.file_name()).collect();
    assert_eq!(left.len(), 1, "{left:?}");
}

/// Runs a tool to make a small film; the checks need a real one.
fn make_film(path: &std::path::Path, secs: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let ok = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc=d={secs}:s=160x90:r=5"), "-f", "lavfi", "-i", &format!("sine=d={secs}")])
        .args(["-c:v", "mpeg4", "-c:a", "aac", "-metadata:s:a:0", "language=eng"])
        .arg(path)
        .status()
        .unwrap();
    assert!(ok.success());
}

async fn texts(s: &AppState) -> Vec<String> {
    sqlx::query_scalar("SELECT text FROM activity WHERE level = 'alert' ORDER BY id").fetch_all(&s.db).await.unwrap()
}

/// A new film stays out of the app until its sound and subtitles have been
/// looked at, and comes in even when no subtitles can be found.
#[tokio::test]
async fn new_films_are_finished_before_they_are_shown() {
    let (s, dir) = state().await;
    let user: User = sqlx::query_as("SELECT * FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
    let films = dir.path().join("films");
    let shown = async || {
        let sql = format!("SELECT title FROM ({}) ORDER BY title", crate::api::MOVIE_SELECT);
        sqlx::query_scalar::<_, String>(&sql).bind(user.id).fetch_all(&s.db).await.unwrap()
    };
    // The first time, a whole library is shown as it is.
    make_film(&films.join("Old (2001)/Old (2001).mkv"), 3);
    crate::scanner::scan(&s).await.unwrap();
    assert_eq!(shown().await, ["Old"]);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM preparing").await, 0);

    let new = films.join("New (2002)/New (2002).mkv");
    make_film(&new, 3);
    sql(&s, "INSERT INTO requests (user_id, kind, tmdb_id, title, status, created_at, updated_at) SELECT id, 'movie', 7, 'New', 'sent', '2026', '2026' FROM users LIMIT 1").await;
    crate::scanner::scan(&s).await.unwrap();
    sql(&s, "UPDATE movies SET tmdb_id = 7 WHERE title = 'New'").await;
    crate::api_requests::mark_arrived(&s).await.unwrap();
    assert_eq!(shown().await, ["Old"]);
    let open = crate::api_requests::open_for(&s, user.id).await.unwrap();
    assert_eq!((open[0].status.as_str(), open[0].library_id), ("preparing", None));

    // Its conversion comes first.
    let path = new.to_string_lossy().to_string();
    assert!(crate::processing::queue(&s.db, None, None, "flow", &path).await.unwrap());
    assert!(!crate::prepare::step(&s).await.unwrap());
    assert_eq!(shown().await, ["Old"]);
    sql(&s, "DELETE FROM jobs").await;

    assert!(crate::prepare::step(&s).await.unwrap());
    assert_eq!(shown().await, ["New", "Old"]);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM requests WHERE status = 'available'").await, 1);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM audio_checks WHERE path LIKE '%New%'").await, 1);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM subtitle_fixes").await, 1);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM preparing").await, 0);
    let told = texts(&s).await;
    assert_eq!(told, ["New (2002) is in the app, but not everything could be put right: no English subtitles, no Swedish subtitles."]);
    assert_eq!(crate::words::swedish(&told[0]), "New (2002) finns i appen, men allt gick inte att rätta till: engelska undertexter saknas, svenska undertexter saknas.");
    assert!(!crate::prepare::step(&s).await.unwrap());

    // What this server made of it itself isn't a new film; another file is,
    // but the film stays where it is meanwhile.
    make_film(&new, 4);
    crate::processing::mark_processed(&s, &path).await;
    crate::scanner::scan(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) FROM preparing").await, 0);
    std::fs::remove_file(&new).unwrap();
    make_film(&films.join("New (2002)/New (2002) Dolby.mkv"), 5);
    crate::scanner::scan(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) FROM preparing WHERE hidden = 0").await, 1);
    assert_eq!(shown().await, ["New", "Old"]);
    assert!(crate::prepare::step(&s).await.unwrap());
    assert_eq!(count(&s, "SELECT COUNT(*) FROM subtitle_fixes").await, 2);
}

/// A new show comes with its first finished episode, the news about new
/// episodes waits for them, and the Admin hears about a season once.
#[tokio::test]
async fn new_episodes_are_finished_before_they_are_shown() {
    let (s, dir) = state().await;
    let user: User = sqlx::query_as("SELECT * FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
    let shows = dir.path().join("shows");
    make_film(&shows.join("Old/Season 01/Old S01E01.mkv"), 3);
    crate::scanner::scan(&s).await.unwrap();
    for e in 1..=2 {
        make_film(&shows.join(format!("New/Season 01/New S01E0{e}.mkv")), 3);
    }
    crate::scanner::scan(&s).await.unwrap();
    let list = async || {
        let sql = format!("SELECT title, episode_count FROM ({}) ORDER BY title", crate::api_shows::SHOW_SELECT);
        sqlx::query_as::<_, (String, i64)>(&sql).bind(user.id).fetch_all(&s.db).await.unwrap()
    };
    assert_eq!(list().await, [("Old".into(), 1)]);
    assert!(crate::prepare::step(&s).await.unwrap());
    assert_eq!(list().await, [("New".into(), 1), ("Old".into(), 1)]);
    let first: i64 = sqlx::query_scalar("SELECT e.episode FROM episodes e WHERE e.id NOT IN (SELECT id FROM hidden_episodes) AND e.show_id = 2").fetch_one(&s.db).await.unwrap();
    assert_eq!(first, 1);
    assert!(texts(&s).await.is_empty());
    assert!(crate::prepare::step(&s).await.unwrap());
    assert_eq!(list().await, [("New".into(), 2), ("Old".into(), 1)]);
    let told = texts(&s).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("no Swedish subtitles (S01E02)"), "{told:?}");
    assert!(crate::words::swedish(&told[0]).contains("svenska undertexter saknas (S01E02)"));
}

/// Nothing stays hidden for ever.
#[tokio::test]
async fn what_takes_too_long_is_shown() {
    let (s, _dir) = state().await;
    sql(&s, "INSERT INTO movies (id, path, title, size_bytes, added_at) VALUES (1, '/x/a.mkv', 'A', 1, '2026'), (2, '/x/b.mkv', 'B', 1, '2026')").await;
    for id in 1..=2 {
        crate::prepare::add(&s.db, "movie", id, true).await.unwrap();
    }
    sql(&s, "UPDATE preparing SET since = '2026-01-01T00:00:00Z' WHERE item_id = 1").await;
    crate::prepare::show_late(&s).await.unwrap();
    assert_eq!(count(&s, "SELECT id FROM hidden_movies").await, 2);
    assert_eq!(texts(&s).await.len(), 1);
    crate::prepare::show_late(&s).await.unwrap();
    assert_eq!(texts(&s).await.len(), 1);
}

/// A better copy is followed from the converter to the end of its checks,
/// also when nothing but Radarr knows which film it is.
#[tokio::test]
async fn a_new_version_is_followed_until_it_is_ready() {
    use axum::{Json, Router, http::Uri};
    use serde_json::json;
    async fn answer(uri: Uri) -> Json<serde_json::Value> {
        Json(match uri.path() {
            "/api/v3/history" => json!({ "records": [{ "eventType": "grabbed", "sourceTitle": "LOTR.Return-GRP", "movieId": 5 }] }),
            "/api/v3/movie/5" => json!({ "title": "The Return of the King", "year": 2003, "path": "/movies/The King Extended (2004)" }),
            _ => json!([]),
        })
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, Router::new().fallback(answer)).await.unwrap() });
    let (mut s, dir) = state().await;
    s.radarr = Some(crate::arr::ArrClient::new(crate::config::Arr { url, key: "k".into(), root_folder: None, quality_profile: None }));
    let film = dir.path().join("films/The King Extended (2004)/The King (2003).mkv");
    make_film(&film, 3);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86400);
    std::fs::File::options().write(true).open(&film).unwrap().set_modified(old).unwrap();
    crate::scanner::scan(&s).await.unwrap();

    let got = dir.path().join("downloads/LOTR.Return-GRP.1/lotr.mkv");
    make_film(&got, 6);
    let whole = std::fs::read(&got).unwrap();
    let got_s = got.to_string_lossy().to_string();
    let at = async |want: &str| {
        crate::versions::look(&s).await.unwrap();
        let (state, item): (String, Option<i64>) = sqlx::query_as("SELECT state, item_id FROM new_versions").fetch_one(&s.db).await.unwrap();
        assert_eq!(state, want);
        assert_eq!(item, Some(1));
    };
    crate::processing::queue(&s.db, None, None, "flow", &got_s).await.unwrap();
    at("waiting").await;
    sql(&s, "UPDATE jobs SET status = 'running'").await;
    at("converting").await;
    sqlx::query("UPDATE jobs SET status = 'done', output = path, size_after = ?, finished_at = ?").bind(whole.len() as i64).bind(crate::now()).execute(&s.db).await.unwrap();
    // Converted, but the old one still plays.
    at("importing").await;

    // Half of it is there: the scan sees a better copy, but nothing looks into it yet.
    std::fs::write(&film, &whole[..whole.len() / 2]).unwrap();
    at("copying").await;
    crate::scanner::scan(&s).await.unwrap();
    assert!(!crate::prepare::step(&s).await.unwrap());
    assert_eq!(count(&s, "SELECT COUNT(*) FROM subtitle_fixes").await, 0);
    // The copy has stood still for an hour.
    sql(&s, "UPDATE new_versions SET seen_at = '2026-01-01T00:00:00Z'").await;
    at("stuck").await;

    std::fs::write(&film, &whole).unwrap();
    std::fs::remove_file(&got).unwrap();
    at("checking").await;
    // The history may be cleared meanwhile, and the scan has nothing to add.
    sql(&s, "DELETE FROM jobs").await;
    crate::scanner::scan(&s).await.unwrap();
    at("checking").await;
    assert!(crate::prepare::step(&s).await.unwrap());
    let (state, note): (String, String) = sqlx::query_as("SELECT state, note FROM new_versions").fetch_one(&s.db).await.unwrap();
    assert_eq!((state.as_str(), note.as_str()), ("ready", "no English subtitles, no Swedish subtitles"));
    assert_eq!(count(&s, "SELECT COUNT(*) FROM preparing").await, 0);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM activity WHERE text LIKE 'The new version of The King%is ready.'").await, 1);
}

/// Only what a conversion noted, only when the new version is ready, and only
/// if the sound is right.
#[tokio::test]
async fn an_original_is_deleted_once_the_new_version_is_ready() {
    let (mut s, dir) = state().await;
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    s.config = std::sync::Arc::new(Config { recycle_dir: Some(bin.clone()), ..(*s.config).clone() });
    let film = dir.path().join("films/Old (2001)/Old (2001).mkv");
    make_film(&film, 3);
    // (Without a scan: its own check of the sound would come in between.)
    sqlx::query("INSERT INTO movies (id, path, title, added_at) VALUES (1, ?, 'Old', '2026')").bind(film.to_string_lossy()).execute(&s.db).await.unwrap();
    crate::processing::mark_processed(&s, &film.to_string_lossy()).await;
    sql(&s, "INSERT INTO shows (id, path, title, added_at) VALUES (1, '/x/s', 'S', '2026')").await;
    sqlx::query("INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES (1, 1, ?, 1, 1, 1, '2026')").bind(film.to_string_lossy()).execute(&s.db).await.unwrap();

    // Another one from before, which nothing speaks of.
    std::fs::write(bin.join("before.mkv"), "x").unwrap();
    let start = async |job: i64, kind: &str, state: &str, note: &str| {
        for t in ["jobs", "new_versions", "originals"] {
            sql(&s, &format!("DELETE FROM {t}")).await;
        }
        sql(&s, &format!("INSERT INTO jobs (id, action, path, status, created_at) VALUES ({job}, 'flow', '/d/{job}.mkv', 'done', '2026-0{job}')")).await;
        sql(&s, &format!("INSERT INTO new_versions (job_id, job_at, path, kind, item_id, title, state, note) VALUES ({job}, '2026-0{job}', '/d', '{kind}', 1, 'Old', '{state}', '{note}')")).await;
        let f = bin.join(format!("{job}.mkv"));
        std::fs::write(&f, "original").unwrap();
        crate::originals::note(&s, job, &f).await;
        crate::originals::clear(&s).await.unwrap();
        f
    };
    let noted = async || count(&s, "SELECT COUNT(*) FROM originals").await;

    // Not in the library yet, or not checked yet: it waits.
    for (job, state) in [(1, "copying"), (2, "checking"), (3, "failed")] {
        assert!(start(job, "movie", state, "").await.exists(), "{state}");
        assert_eq!(noted().await, 1);
    }
    // The new version isn't there after all.
    let away = dir.path().join("away.mkv");
    std::fs::rename(&film, &away).unwrap();
    let f = start(4, "movie", "ready", "").await;
    assert!(f.exists());
    std::fs::rename(&away, &film).unwrap();
    crate::originals::clear(&s).await.unwrap();
    assert!(!f.exists());
    assert_eq!(noted().await, 0);
    assert_eq!(count(&s, "SELECT COUNT(*) FROM activity WHERE text = 'Deleted the original of Old (0.0 GB).'").await, 1);
    // Missing subtitles are no reason to keep it, a commentary is.
    assert!(!start(5, "movie", "ready", "no Swedish subtitles").await.exists());
    assert!(start(6, "movie", "ready", "no Swedish subtitles, the sound may be a commentary").await.exists());
    assert_eq!((noted().await, count(&s, "SELECT COUNT(*) FROM activity WHERE text LIKE '%stays in the recycle bin, because the sound may be a commentary.'").await), (0, 1));
    // The note says nothing, but the check found the wrong sound.
    let checked = async |status: &str, why: &str| {
        sql(&s, "DELETE FROM audio_checks").await;
        sqlx::query("INSERT INTO audio_checks (path, kind, item_id, stamp, status, detail, checked_at) VALUES (?, 'movie', 1, '', ?, json_object('why', ?), '2026')").bind(film.to_string_lossy()).bind(status).bind(why).execute(&s.db).await.unwrap();
    };
    checked("mismatch", "wrong_sound").await;
    assert!(start(6, "movie", "ready", "").await.exists());
    checked("mismatch", "subtitles_off").await;
    assert!(!start(5, "movie", "ready", "").await.exists());
    sql(&s, "DELETE FROM audio_checks").await;
    // Episodes only when asked for, and what was kept then stays kept.
    let kept = start(7, "episode", "ready", "").await;
    crate::originals::set(&s, false, true).await.unwrap();
    crate::originals::clear(&s).await.unwrap();
    assert!(kept.exists());
    assert!(!start(8, "episode", "ready", "").await.exists());
    assert!(start(9, "movie", "ready", "").await.exists());
    // Another file by that name.
    crate::originals::set(&s, true, false).await.unwrap();
    let f = start(1, "movie", "checking", "").await;
    std::fs::write(&f, "something else").unwrap();
    sql(&s, "UPDATE new_versions SET state = 'ready'").await;
    crate::originals::clear(&s).await.unwrap();
    assert!(f.exists() && bin.join("before.mkv").exists() && film.exists());
}

/// Putting subtitles in leaves the film as it was in the recycle bin. That
/// goes too, if it was a converted one.
#[tokio::test]
async fn the_copy_a_subtitle_fix_leaves_goes_too() {
    let (mut s, dir) = state().await;
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    s.config = std::sync::Arc::new(Config { recycle_dir: Some(bin.clone()), ..(*s.config).clone() });
    let srt = dir.path().join("t.srt");
    std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello there, my friend.\n").unwrap();
    let film = dir.path().join("films/Old (2001)/Old (2001).mkv");
    make_film(&film, 3);
    let path = film.to_string_lossy().to_string();
    sqlx::query("INSERT INTO movies (id, path, title, added_at) VALUES (1, ?, 'Old', '2026-01-01')").bind(&path).execute(&s.db).await.unwrap();
    // The film with a French track, which the fix takes out.
    let fix = async || {
        for e in std::fs::read_dir(&bin).unwrap().flatten() {
            std::fs::remove_file(e.path()).unwrap();
        }
        let plain = dir.path().join("plain.mkv");
        make_film(&plain, 3);
        let ok = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"]).arg(&plain).arg("-i").arg(&srt).arg("-i").arg(&srt)
            .args(["-map", "0", "-map", "1", "-map", "2", "-c", "copy", "-metadata:s:s:0", "language=eng", "-metadata:s:s:1", "language=fre"])
            .arg(&film).status().unwrap();
        assert!(ok.success());
    };
    let run = async || {
        let o = crate::subfix::fix(&s, "movie", 1, None).await;
        assert!(o.log.iter().any(|l| l.ends_with("Saved.")), "{:#?}", o.log);
        crate::originals::clear(&s).await.unwrap();
    };
    let binned = || std::fs::read_dir(&bin).unwrap().count();
    let noted = async || count(&s, "SELECT COUNT(*) FROM originals WHERE copy = 1").await;

    // Never converted: that is the original, and it stays.
    fix().await;
    run().await;
    assert_eq!((binned(), noted().await), (1, 0));

    // Converted: it waits for the end of the checks. The sound is the same in both.
    sql(&s, "INSERT INTO new_versions (job_id, job_at, path, kind, item_id, title, state, placed_at) VALUES (4, '2026', '/d', 'movie', 1, 'Old', 'checking', '2026')").await;
    fix().await;
    run().await;
    assert_eq!((binned(), noted().await), (1, 1));
    sql(&s, "UPDATE new_versions SET state = 'ready', note = 'the sound may be a commentary'").await;
    crate::originals::clear(&s).await.unwrap();
    assert_eq!((binned(), noted().await), (0, 0));
    assert_eq!(count(&s, "SELECT COUNT(*) FROM activity WHERE text LIKE 'Deleted the copy of Old from before its subtitles were fixed%'").await, 1);
    assert!(film.exists());

    // Fixed again later, when it is ready already.
    fix().await;
    crate::processing::mark_processed(&s, &path).await;
    run().await;
    assert_eq!((binned(), noted().await), (0, 0));

    // Another file has come from somewhere else since: that is no converted one.
    sql(&s, "DELETE FROM processed").await;
    fix().await;
    run().await;
    assert_eq!((binned(), noted().await), (1, 0));
}

/// Nosferatu: taken off the queue, deleted, and downloaded again a day later
/// with the same name, size and date. And before that, while SABnzbd unpacks.
#[tokio::test]
async fn a_film_downloaded_again_is_queued_again() {
    let (s, dir) = state().await;
    let root = dir.path().join("complete");
    let film = root.join("Nosferatu.2024/Nosferatu.2024.mkv");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(90 * 86400);
    let download = |to: &std::path::Path| {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, "film").unwrap();
        std::fs::File::options().write(true).open(to).unwrap().set_modified(old).unwrap();
    };
    let flow = crate::processing::load_flows(&s.db).await.unwrap().iter().map(|f| f.id).min().unwrap();
    sql(&s, "DELETE FROM libraries").await;
    sql(&s, &format!("INSERT INTO libraries (name, path, flow_id, enabled, settle_min, updated_at) VALUES ('Downloads', '{}', {flow}, 1, 2, '2026')", root.display())).await;
    let look = async || crate::processing::find_work(&s).await.unwrap();

    // Not while it is being unpacked, nor when that failed.
    download(&root.join("_UNPACK_Nosferatu.2024/7xsMM7.mkv"));
    download(&root.join("_FAILED_Other.2024/other.mkv"));
    assert_eq!(look().await, 0);
    std::fs::remove_dir_all(root.join("_UNPACK_Nosferatu.2024")).unwrap();
    download(&film);
    assert_eq!(look().await, 1);

    // Taken off the queue: it stays off.
    sql(&s, "UPDATE jobs SET status = 'cancelled'").await;
    crate::processing::mark_processed(&s, &film.to_string_lossy()).await;
    assert_eq!((look().await, look().await), (0, 0));

    // The whole folder is away for a moment (the disk): still the same film.
    let away = dir.path().join("away");
    std::fs::rename(&root, &away).unwrap();
    assert_eq!(look().await, 0);
    std::fs::create_dir(&root).unwrap();
    assert_eq!(look().await, 0);
    std::fs::remove_dir(&root).unwrap();
    std::fs::rename(&away, &root).unwrap();
    assert_eq!(look().await, 0);

    // Deleted, and downloaded again.
    std::fs::remove_dir_all(film.parent().unwrap()).unwrap();
    assert_eq!(look().await, 0);
    download(&film);
    assert_eq!(look().await, 1);
}

/// A first copy of a film, a failed one, and one that was thrown away.
#[tokio::test]
async fn new_versions_that_do_not_replace_anything() {
    let (s, dir) = state().await;
    make_film(&dir.path().join("films/Old (2001)/Old (2001).mkv"), 3);
    crate::scanner::scan(&s).await.unwrap();
    let states = async || {
        crate::versions::look(&s).await.unwrap();
        sqlx::query_as::<_, (String, String)>("SELECT title, state FROM new_versions ORDER BY id").fetch_all(&s.db).await.unwrap()
    };
    let is = |t: &str, st: &str| (t.to_string(), st.to_string());
    let path = "/downloads/Bad.Film.2002.1080p-X/bad.film.2002.1080p.mkv";
    crate::processing::queue(&s.db, None, None, "flow", path).await.unwrap();
    sql(&s, "UPDATE jobs SET status = 'failed', note = 'the disk is full'").await;
    assert_eq!(states().await, [is("bad film (2002)", "failed")]);
    // Run again: the failure is history, once and for all.
    crate::processing::queue(&s.db, None, None, "flow", path).await.unwrap();
    assert_eq!(states().await, [is("bad film (2002)", "gone"), is("bad film (2002)", "waiting")]);
    assert_eq!(states().await, [is("bad film (2002)", "gone"), is("bad film (2002)", "waiting")]);
    // Converted, then deleted before it was imported.
    sql(&s, "UPDATE jobs SET status = 'done', output = path, size_after = 5, finished_at = '2026-01-01T00:00:00Z' WHERE status = 'queued'").await;
    assert_eq!(states().await[1], is("bad film (2002)", "gone"));
}

/// Cut off by a restart: a checked copy is put in the film's place only when
/// the original is already in the recycle bin.
#[tokio::test]
async fn a_fix_cut_off_halfway_never_loses_the_film() {
    let (s, dir) = state().await;
    let film = dir.path().join("films/Film.mkv");
    let copy = dir.path().join("films/.Film.subtitles.mkv");
    for (there, log, left) in [(true, "Hashes match (3 streams).", "old"), (false, "Hashes match (3 streams).", "new"), (false, "Writing the new file", "")] {
        let _ = std::fs::remove_file(&film);
        if there {
            std::fs::write(&film, "old").unwrap();
        }
        std::fs::write(&copy, "new").unwrap();
        sql(&s, &format!("INSERT INTO subtitle_fixes (kind, item_id, path, status, log, started_at) VALUES ('movie', 1, '{}', 'running', '{log}', '2026')", film.display())).await;
        crate::subfix::after_restart(&s).await;
        assert_eq!(std::fs::read_to_string(&film).unwrap_or_default(), left);
        assert!(!copy.exists());
    }
}

/// "Because you like …" goes by what was watched, thumbs down count against,
/// and a film is in one of those rows only.
#[tokio::test]
async fn rows_by_what_somebody_likes() {
    let (s, _dir) = state().await;
    for i in 1..=12 {
        let genre = match i {
            1..=2 => "Thriller",
            3..=4 => "Comedy",
            5 => "War",
            _ => ["Thriller", "Comedy", "War"][i % 3],
        };
        sql(&s, &format!("INSERT INTO movies (id, path, title, genres, rating, runtime_min, size_bytes, added_at) VALUES ({i}, '/x/{i}.mkv', 'F{i}', '{genre}', 7, 118, 1, '2026')")).await;
    }
    for i in 1..=5 {
        sql(&s, &format!("INSERT INTO progress (user_id, movie_id, watched, updated_at) SELECT id, {i}, 1, '2026-01-0{i}' FROM users LIMIT 1")).await;
    }
    let user: User = sqlx::query_as("SELECT * FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
    let liked = |v: Vec<(&'static str, &'static str)>| v.into_iter().map(|g| g.1).collect::<Vec<_>>();
    // One war film is not a habit.
    assert_eq!(liked(crate::api::favourite_genres(&s, &user).await.unwrap()), ["comedies", "thrillers"]);
    sql(&s, "INSERT INTO ratings (user_id, kind, item_id, value, at) SELECT id, 'movie', 3, -1, '2026' FROM users LIMIT 1").await;
    assert_eq!(liked(crate::api::favourite_genres(&s, &user).await.unwrap()), ["thrillers"]);
}

/// Every film once, a show by its newest episode, and again after another
/// file has come.
#[tokio::test]
async fn formats_are_read_once_per_file() {
    let (s, _dir) = state().await;
    sql(&s, "INSERT INTO movies (id, path, title, size_bytes, added_at) VALUES (1, '/x/1.mkv', 'A', 5, '2026')").await;
    sql(&s, "INSERT INTO shows (id, path, title, added_at) VALUES (3, '/x/s', 'S', '2026')").await;
    for e in 1..=2 {
        sql(&s, &format!("INSERT INTO episodes (id, show_id, path, season, episode, size_bytes, added_at) VALUES ({e}, 3, '/x/s/{e}.mkv', 1, {e}, 1, '202{e}')")).await;
    }
    assert_eq!(crate::formats::waiting_ids(&s.db).await, [("movie".into(), 1), ("show".into(), 3)]);
    sql(&s, "INSERT INTO file_formats (kind, item_id, source) VALUES ('movie', 1, '5 /x/1.mkv'), ('show', 3, '1 /x/s/2.mkv')").await;
    assert!(crate::formats::waiting_ids(&s.db).await.is_empty());
    sql(&s, "UPDATE movies SET size_bytes = 6").await;
    assert_eq!(crate::formats::waiting_ids(&s.db).await, [("movie".into(), 1)]);
}
