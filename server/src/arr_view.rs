//! What Radarr and Sonarr say, for the Admin and the read-only key: the
//! queue, the history, warnings, scores, and why a file isn't imported.
//!
//! Only looks: every question is a GET that changes nothing and searches for
//! nothing. And only tells what is on the lists below. Radarr and Sonarr also
//! send download links with keys in them; those aren't on any list, and
//! [clean] goes through the texts in case a key is written inside one.

use std::path::{Component, Path as FsPath};
use std::sync::LazyLock;

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::AppState;
use crate::arr::ArrClient;
use crate::auth::AdminUser;
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/admin/arr/{which}/{what}", get(look))
}

#[derive(Deserialize)]
struct Ask {
    /// Radarr's or Sonarr's own number for the title.
    id: Option<i64>,
    tmdb: Option<i64>,
    tvdb: Option<i64>,
    season: Option<i64>,
    /// Part of a title.
    search: Option<String>,
    /// A file or folder among the downloads, as Radarr/Sonarr see it.
    path: Option<String>,
    /// A download in the queue, by its downloadId.
    download: Option<String>,
    page: Option<u32>,
    size: Option<u32>,
}

async fn look(State(s): State<AppState>, AdminUser(_): AdminUser, Path((which, what)): Path<(String, String)>, Query(q): Query<Ask>) -> Result<Json<Value>, ApiError> {
    let films = match which.as_str() {
        "radarr" => true,
        "sonarr" => false,
        _ => return Err(ApiError::NotFound),
    };
    let arr = if films { &s.radarr } else { &s.sonarr };
    let Some(arr) = arr else {
        return Err(ApiError::BadRequest(if films { "Radarr is not set up" } else { "Sonarr is not set up" }.into()));
    };
    let pages = |more: &[(&'static str, &str)]| {
        let mut p = vec![("page", q.page.unwrap_or(1).max(1).to_string()), ("pageSize", q.size.unwrap_or(50).clamp(1, 200).to_string())];
        p.extend(more.iter().map(|(k, v)| (*k, v.to_string())));
        p
    };
    let found = match what.as_str() {
        "status" => status(arr).await,
        "health" => one(arr, "health", &[], &json!({ "source": 1, "type": 1, "message": 1 })).await,
        // Every disk it sees, also the one with the downloads.
        "disks" => one(arr, "diskspace", &[], &json!({ "path": 1, "label": 1, "freeSpace": 1, "totalSpace": 1 })).await,
        "queue" => {
            let more: &[_] = if films { &[("includeMovie", "true"), ("includeUnknownMovieItems", "true")] } else { &[("includeSeries", "true"), ("includeEpisode", "true"), ("includeUnknownSeriesItems", "true")] };
            one(arr, "queue", &pages(more), &paged(queue_line())).await
        }
        "history" => match (q.id, films) {
            (Some(id), true) => one(arr, "history/movie", &[("movieId", id.to_string())], &history_line()).await,
            (Some(id), false) => {
                let mut p = vec![("seriesId", id.to_string()), ("includeEpisode", "true".into())];
                p.extend(q.season.map(|n| ("seasonNumber", n.to_string())));
                one(arr, "history/series", &p, &history_line()).await
            }
            (None, _) => {
                let more: &[_] = if films { &[("includeMovie", "true")] } else { &[("includeSeries", "true"), ("includeEpisode", "true")] };
                let mut p = pages(more);
                p.extend([("sortKey", "date".to_string()), ("sortDirection", "descending".to_string())]);
                one(arr, "history", &p, &paged(history_line())).await
            }
        },
        "profiles" => one(arr, "qualityprofile", &[], &profile()).await,
        "formats" => {
            let rule = json!({ "name": 1, "implementation": 1, "negate": 1, "required": 1, "fields": { "name": 1, "value": 1 } });
            one(arr, "customformat", &[], &json!({ "id": 1, "name": 1, "specifications": rule })).await
        }
        "commands" => one(arr, "command", &[], &json!({ "id": 1, "name": 1, "status": 1, "result": 1, "trigger": 1, "queued": 1, "started": 1, "ended": 1, "message": 1 })).await,
        "titles" => titles(arr, films, q.search.as_deref().unwrap_or_default()).await,
        "title" => match title(arr, films, &q).await {
            Ok(Some(t)) => Ok(t),
            Ok(None) => return Err(ApiError::NotFound),
            Err(e) => Err(e),
        },
        "import" => {
            let ask = match (&q.download, &q.path) {
                (Some(d), _) => ("downloadId", d.clone()),
                (None, Some(p)) if is_download(&s, &which, p).await? => ("folder", p.clone()),
                _ => return Err(ApiError::BadRequest("say which download it is, or where it is among the downloads".into())),
            };
            one(arr, "manualimport", &[ask, ("filterExistingFiles", "false".into())], &import_line()).await
        }
        _ => return Err(ApiError::NotFound),
    };
    match found {
        Ok(mut v) => {
            clean(&mut v, arr.key());
            Ok(Json(v))
        }
        Err(e) => {
            let mut why = json!(format!("{e:#}"));
            clean(&mut why, arr.key());
            let why = why.as_str().unwrap_or_default();
            Err(ApiError::BadRequest(if films { format!("Radarr didn't answer: {why}") } else { format!("Sonarr didn't answer: {why}") }))
        }
    }
}

async fn one(arr: &ArrClient, path: &str, query: &[(&str, String)], shape: &Value) -> anyhow::Result<Value> {
    Ok(keep(&arr.look(path, query).await?, shape))
}

async fn status(arr: &ArrClient) -> anyhow::Result<Value> {
    let (about, downloads) = (json!({ "appName": 1, "version": 1, "startTime": 1 }), json!({ "enableCompletedDownloadHandling": 1, "autoRedownloadFailed": 1 }));
    let (about, downloads) = tokio::try_join!(one(arr, "system/status", &[], &about), one(arr, "config/downloadclient", &[], &downloads))?;
    Ok(json!({ "about": about, "downloads": downloads }))
}

async fn titles(arr: &ArrClient, films: bool, search: &str) -> anyhow::Result<Value> {
    let mut all = one(arr, if films { "movie" } else { "series" }, &[], &title_line()).await?;
    let search = search.to_lowercase();
    if let Some(l) = all.as_array_mut() {
        l.retain(|t| ["title", "originalTitle"].iter().any(|k| t[*k].as_str().is_some_and(|t| t.to_lowercase().contains(&search))));
    }
    Ok(all)
}

/// One film or show with its files, and a show's episodes.
async fn title(arr: &ArrClient, films: bool, q: &Ask) -> anyhow::Result<Option<Value>> {
    let (all, key, outside) = if films { ("movie", "tmdbId", q.tmdb) } else { ("series", "tvdbId", q.tvdb) };
    let list = match (q.id, outside) {
        (Some(_), _) => arr.look(all, &[]).await?,
        (None, Some(n)) => arr.look(all, &[(key, n.to_string())]).await?,
        (None, None) => return Ok(None),
    };
    // Looked for here too, in case it doesn't know the filter.
    let Some(t) = list.as_array().into_iter().flatten().find(|t| q.id.map_or(t[key].as_i64() == outside, |id| t["id"].as_i64() == Some(id))) else { return Ok(None) };
    let Some(id) = t["id"].as_i64() else { return Ok(None) };
    if films {
        let files = one(arr, "moviefile", &[("movieId", id.to_string())], &file_line()).await?;
        return Ok(Some(json!({ "title": keep(t, &title_line()), "files": files })));
    }
    let (file, episode) = (file_line(), json!({ "id": 1, "seasonNumber": 1, "episodeNumber": 1, "title": 1, "airDateUtc": 1, "monitored": 1, "hasFile": 1, "episodeFileId": 1 }));
    let of = [("seriesId", id.to_string())];
    let (mut files, mut episodes) = tokio::try_join!(one(arr, "episodefile", &of, &file), one(arr, "episode", &of, &episode))?;
    if let Some(season) = q.season {
        for l in [&mut files, &mut episodes] {
            l.as_array_mut().into_iter().for_each(|l| l.retain(|x| x["seasonNumber"].as_i64() == Some(season)));
        }
    }
    Ok(Some(json!({ "title": keep(t, &title_line()), "files": files, "episodes": episodes })))
}

/// Only the folders Lunarwave shares with Radarr/Sonarr can be looked into.
async fn is_download(s: &AppState, which: &str, path: &str) -> Result<bool, ApiError> {
    let path = FsPath::new(path);
    if path.components().any(|c| c == Component::ParentDir) {
        return Ok(false);
    }
    let ours: Vec<String> = sqlx::query_scalar("SELECT arr_path FROM libraries WHERE arr = ? AND arr_path <> ''").bind(which).fetch_all(&s.db).await?;
    // Not the whole folder: reading every download in it takes minutes.
    Ok(ours.iter().any(|o| path.strip_prefix(o).is_ok_and(|rest| rest.components().next().is_some())))
}

// ---------- what may be told ----------

/// The parts of `v` that are in `shape`: {"name": 1} is a text, number or
/// yes/no (or a list of them), and {"movie": {…}} what is inside. Lists are
/// gone through by themselves.
fn keep(v: &Value, shape: &Value) -> Value {
    match (v, shape) {
        (Value::Array(l), _) => l.iter().map(|x| keep(x, shape)).collect(),
        (Value::Object(o), Value::Object(want)) => Value::Object(want.iter().filter_map(|(k, inner)| Some((k.clone(), keep(o.get(k)?, inner)))).collect()),
        (Value::Object(_), _) | (_, Value::Object(_)) => Value::Null,
        _ => v.clone(),
    }
}

fn paged(line: Value) -> Value {
    json!({ "page": 1, "pageSize": 1, "totalRecords": 1, "records": line })
}

fn with(mut a: Value, b: Value) -> Value {
    if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
        a.extend(b);
    }
    a
}

/// What a release is, and how it scores.
fn release() -> Value {
    json!({
        "quality": { "quality": { "name": 1, "resolution": 1 }, "revision": { "version": 1, "real": 1, "isRepack": 1 } },
        "languages": { "name": 1 }, "customFormats": { "id": 1, "name": 1 }, "customFormatScore": 1, "releaseGroup": 1,
    })
}

/// The film, or the show and the episode, that a line is about.
fn about() -> Value {
    let episode = json!({ "id": 1, "seasonNumber": 1, "episodeNumber": 1, "title": 1 });
    json!({
        "movieId": 1, "seriesId": 1, "episodeId": 1, "seasonNumber": 1,
        "movie": { "id": 1, "title": 1, "year": 1, "tmdbId": 1 }, "series": { "id": 1, "title": 1, "year": 1, "tvdbId": 1 },
        "episode": episode, "episodes": episode,
    })
}

fn queue_line() -> Value {
    with(with(release(), about()), json!({
        "id": 1, "title": 1, "size": 1, "sizeleft": 1, "timeleft": 1, "added": 1, "status": 1, "trackedDownloadStatus": 1, "trackedDownloadState": 1,
        "statusMessages": { "title": 1, "messages": 1 }, "errorMessage": 1, "downloadId": 1, "protocol": 1, "downloadClient": 1, "indexer": 1, "outputPath": 1,
    }))
}

fn history_line() -> Value {
    with(with(release(), about()), json!({
        "id": 1, "sourceTitle": 1, "date": 1, "eventType": 1, "downloadId": 1, "qualityCutoffNotMet": 1,
        // Not nzbInfoUrl, downloadUrl or guid: links, with keys in them.
        "data": {
            "indexer": 1, "releaseGroup": 1, "age": 1, "size": 1, "protocol": 1, "releaseSource": 1, "downloadClient": 1, "downloadClientName": 1,
            "message": 1, "reason": 1, "droppedPath": 1, "importedPath": 1, "sourcePath": 1, "path": 1, "fileId": 1, "customFormats": 1, "customFormatScore": 1,
        },
    }))
}

fn import_line() -> Value {
    with(with(release(), about()), json!({
        "path": 1, "relativePath": 1, "folderName": 1, "name": 1, "size": 1, "downloadId": 1, "rejections": { "reason": 1, "type": 1 },
    }))
}

fn profile() -> Value {
    let quality = json!({ "id": 1, "name": 1 });
    json!({
        "id": 1, "name": 1, "upgradeAllowed": 1, "cutoff": 1, "minFormatScore": 1, "cutoffFormatScore": 1, "minUpgradeFormatScore": 1, "language": { "name": 1 },
        "items": { "id": 1, "name": 1, "allowed": 1, "quality": quality, "items": { "allowed": 1, "quality": quality } },
        "formatItems": { "format": 1, "name": 1, "score": 1 },
    })
}

fn title_line() -> Value {
    json!({
        "id": 1, "title": 1, "originalTitle": 1, "year": 1, "tmdbId": 1, "tvdbId": 1, "status": 1, "monitored": 1, "hasFile": 1, "isAvailable": 1,
        "minimumAvailability": 1, "qualityProfileId": 1, "path": 1, "added": 1, "lastSearchTime": 1,
        "statistics": { "episodeFileCount": 1, "episodeCount": 1, "totalEpisodeCount": 1, "sizeOnDisk": 1 },
        "seasons": { "seasonNumber": 1, "monitored": 1, "statistics": { "episodeFileCount": 1, "episodeCount": 1, "sizeOnDisk": 1 } },
    })
}

fn file_line() -> Value {
    with(release(), json!({
        "id": 1, "seasonNumber": 1, "relativePath": 1, "path": 1, "size": 1, "dateAdded": 1, "sceneName": 1, "originalFilePath": 1, "qualityCutoffNotMet": 1,
        "mediaInfo": { "audioChannels": 1, "audioCodec": 1, "audioLanguages": 1, "subtitles": 1, "videoCodec": 1, "videoBitDepth": 1, "videoDynamicRange": 1, "videoDynamicRangeType": 1, "resolution": 1, "runTime": 1 },
    }))
}

/// Takes what opens something out of every text: sign-ins and the end of web
/// addresses, "apikey=…", and Radarr's or Sonarr's own key. Long codes go too
/// from what is written as a message; elsewhere they are a download's number
/// or a name.
pub(crate) fn clean(v: &mut Value, key: &str) {
    fn walk(v: &mut Value, key: &str, message: bool) {
        static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\b([a-z][a-z0-9+.-]*://)(?:[^\s/?#"'<>]*@)?([^\s/?#"'<>@]*)[^\s"'<>]*"#).unwrap());
        static MAGNET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bmagnet:\S+").unwrap());
        static NAMED: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)\b((?:x-)?api[-_ ]?key|(?:torrent[-_]?)?pass(?:key|word|wd)?|(?:[a-z]+[-_])?token|rsskey|secret|user(?:name)?|authorization|cookie)(["']?\s*[=:]\s*["']?)(?:(?:bearer|basic)\s+)?[^\s"'&,;]+"#).unwrap()
        });
        static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Za-z0-9_-]{28,}\b").unwrap());
        match v {
            Value::String(t) => {
                let mut out = ADDRESS.replace_all(t, "$1$2").into_owned();
                out = MAGNET.replace_all(&out, "magnet").into_owned();
                out = NAMED.replace_all(&out, "$1$2***").into_owned();
                if key.len() >= 8 {
                    out = out.replace(key, "***");
                }
                if message {
                    let code = |c: &regex::Captures| if c[0].contains(|c: char| c.is_ascii_digit()) { "***".to_string() } else { c[0].to_string() };
                    out = CODE.replace_all(&out, code).into_owned();
                }
                *t = out;
            }
            Value::Array(l) => l.iter_mut().for_each(|x| walk(x, key, message)),
            Value::Object(o) => o.iter_mut().for_each(|(k, x)| walk(x, key, matches!(k.as_str(), "message" | "messages" | "errorMessage" | "reason"))),
            _ => {}
        }
    }
    walk(v, key, v.is_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn keys_never_get_out() {
        let after = |t: &str| {
            let mut v = json!({ "message": t, "title": t });
            clean(&mut v, KEY);
            (v["message"].as_str().unwrap().to_string(), v["title"].as_str().unwrap().to_string())
        };
        for t in [
            "see https://nzb.example/api?t=get&id=5&apikey=hunter2",
            "see http://me:hunter2@192.168.68.57:8081/sabnzbd",
            "see http://me:hunt@hunter2@host/x",
            "https://tracker.example/hunter2/announce failed",
            "magnet:?xt=urn:btih:hunter2",
            "apikey=hunter2&t=search", "API Key: hunter2", r#"{"apiKey": "hunter2"}"#, "torrent_pass=hunter2", "passkey=hunter2", "Password: hunter2",
            "access_token=hunter2", "Authorization: Bearer hunter2", "username=hunter2",
            &format!("key {KEY}"),
        ] {
            let (m, n) = after(t);
            for x in [&m, &n] {
                assert!(!x.contains("hunter2") && !x.contains(KEY), "{t} -> {x}");
            }
        }
        assert!(!after("rejected 9f8e7d6c5b4a39281706f5e4d3c2b1a0 there").0.contains("9f8e"));
        // And what helps stays.
        assert_eq!(after("http://192.168.68.57:8080/api refused").0, "http://192.168.68.57:8080 refused");
        for t in [
            "Not a Custom Format upgrade for existing movie file(s). New: [DV without HDR10 fallback] (0) do not improve on Existing: [Dolby Only, HDR10] (100)",
            "/downloads/complete/movies/Fury.2014.2160p.UHD.BluRay.DV.HEVC.REMUX-FraMeSToR/Fury.mkv",
            "Mission: Impossible",
        ] {
            assert_eq!(after(t), (t.to_string(), t.to_string()));
        }
    }

    #[test]
    fn only_what_is_on_the_list() {
        let shape = json!({ "a": 1, "b": { "c": 1 } });
        assert_eq!(keep(&json!([{ "a": [1, "x"], "b": [{ "c": true, "d": 2 }], "url": "x" }]), &shape), json!([{ "a": [1, "x"], "b": [{ "c": true }] }]));
        // Something unexpected where a text should be stays home.
        assert_eq!(keep(&json!({ "a": { "apiKey": "x" }, "b": "x" }), &shape), json!({ "a": null, "b": null }));
    }

    type Asked = Arc<Mutex<Vec<String>>>;

    /// A pretend Radarr and Sonarr in one, with a secret in every corner.
    async fn answer(State(asked): State<Asked>, m: axum::http::Method, uri: axum::http::Uri) -> Json<Value> {
        asked.lock().unwrap().push(format!("{m} {uri}"));
        let bad = json!("https://x.example/get?apikey=hunter2");
        let quality = json!({ "quality": { "id": 1, "name": "Remux-2160p" } });
        let line = json!({ "id": 1, "movieId": 5, "seriesId": 4, "title": "Fury", "sourceTitle": "Fury.2014-X", "quality": quality, "customFormats": [{ "id": 2, "name": "HDR10", "specifications": [bad] }],
            "customFormatScore": 100, "downloadId": "SABnzbd_nzo_1", "outputPath": "/downloads/movies/Fury", "movie": { "id": 5, "title": "Fury", "images": [bad] },
            "statusMessages": [{ "title": "Fury", "messages": ["failed: apikey=hunter2"] }], "eventType": "grabbed",
            "data": { "indexer": "Geek", "downloadUrl": bad, "nzbInfoUrl": bad, "guid": bad, "reason": "Upgrade" } });
        Json(match uri.path() {
            "/api/v3/queue" | "/api/v3/history" => json!({ "page": 1, "pageSize": 50, "totalRecords": 1, "records": [line] }),
            "/api/v3/history/movie" | "/api/v3/history/series" => json!([line]),
            "/api/v3/health" => json!([{ "source": "IndexerStatusCheck", "type": "warning", "message": "could not reach http://me:hunter2@host:1/x", "wikiUrl": bad }]),
            "/api/v3/qualityprofile" => json!([{ "id": 1, "name": "4K", "minFormatScore": 0, "formatItems": [{ "format": 2, "name": "HDR10", "score": 100 }], "extra": bad }]),
            "/api/v3/customformat" => json!([{ "id": 2, "name": "HDR10", "specifications": [{ "name": "a", "fields": [{ "name": "value", "value": "\\bHDR10\\b", "helpLink": bad }] }] }]),
            "/api/v3/diskspace" => json!([{ "path": "/downloads", "label": "", "freeSpace": 5, "totalSpace": 9, "x": bad }]),
            "/api/v3/command" => json!([{ "id": 1, "name": "RssSync", "status": "started", "body": { "secret": bad } }]),
            "/api/v3/system/status" => json!({ "appName": "Radarr", "version": "6", "authentication": bad }),
            "/api/v3/config/downloadclient" => json!({ "enableCompletedDownloadHandling": false, "downloadClientWorkingFolders": bad }),
            "/api/v3/movie" => json!([{ "id": 5, "tmdbId": 50, "title": "Fury", "monitored": true, "remotePoster": bad }, { "id": 6, "tmdbId": 60, "title": "Seven" }]),
            "/api/v3/series" => json!([{ "id": 4, "tvdbId": 40, "title": "Lost", "images": [bad] }]),
            "/api/v3/moviefile" => json!([{ "id": 9, "path": "/movies/Fury/f.mkv", "customFormatScore": 100, "x": bad }]),
            "/api/v3/episodefile" => json!([{ "id": 9, "seasonNumber": 1 }, { "id": 10, "seasonNumber": 2 }]),
            "/api/v3/episode" => json!([{ "id": 1, "seasonNumber": 1, "episodeNumber": 1, "episodeFileId": 9 }, { "id": 2, "seasonNumber": 2, "episodeNumber": 1 }]),
            "/api/v3/manualimport" => json!([{ "path": "/downloads/movies/Fury/f.mkv", "movie": { "id": 5, "title": "Fury" }, "rejections": [{ "reason": "Sample", "type": "permanent" }], "x": bad }]),
            p => panic!("not a question of ours: {p}"),
        })
    }

    #[tokio::test]
    async fn looks_and_never_touches() {
        use tower::ServiceExt;
        let asked = Asked::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let app = Router::new().fallback(answer).with_state(asked.clone());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let client = ArrClient::new(crate::config::Arr { url, key: KEY.into(), root_folder: None, quality_profile: None });

        let dir = tempfile::tempdir().unwrap();
        let mut c = crate::Config::from_env();
        c.data_dir = dir.path().into();
        c.admin_user = Some("Admin".into());
        c.admin_password = Some("the admin's password".into());
        let mut s = AppState::new(c).await.unwrap();
        (s.radarr, s.sonarr) = (Some(client.clone()), Some(client));
        sqlx::query("DELETE FROM libraries").execute(&s.db).await.unwrap();
        sqlx::query("INSERT INTO libraries (name, path, enabled, arr, arr_path, updated_at) VALUES ('d', '/dl', 1, 'radarr', '/downloads/movies', '')").execute(&s.db).await.unwrap();
        let admin: i64 = sqlx::query_scalar("SELECT id FROM users LIMIT 1").fetch_one(&s.db).await.unwrap();
        sqlx::query("INSERT INTO sessions (token, user_id, device, created_at) VALUES (?, ?, 'x', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))")
            .bind(crate::auth::stored("t")).bind(admin).execute(&s.db).await.unwrap();
        let app = crate::api::router(s);
        let ask = async |method: &str, path: &str| {
            let r = axum::http::Request::builder().method(method).uri(format!("/api/admin/arr/{path}")).header("authorization", "Bearer t")
                .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([10, 77, 0, 2], 1))));
            let r = app.clone().oneshot(r.body(axum::body::Body::empty()).unwrap()).await.unwrap();
            let st = r.status().as_u16();
            let b = http_body_util::BodyExt::collect(r.into_body()).await.unwrap().to_bytes();
            (st, String::from_utf8_lossy(&b).into_owned())
        };
        for what in ["status", "health", "disks", "queue", "history", "history?id=5", "profiles", "formats", "commands", "titles", "import?download=SABnzbd_nzo_1"] {
            for which in ["radarr", "sonarr"] {
                let (st, b) = ask("GET", &format!("{which}/{what}")).await;
                assert_eq!(st, 200, "{which}/{what} {b}");
                assert!(!b.contains("hunter2") && !b.contains(KEY), "{which}/{what} {b}");
            }
        }
        for (path, holds) in [
            ("radarr/queue", r#""customFormatScore":100"#), ("radarr/history", r#""indexer":"Geek""#), ("radarr/health", "http://host:1"),
            ("radarr/formats", r"\\bHDR10\\b"), ("radarr/status", r#""enableCompletedDownloadHandling":false"#),
            ("radarr/title?tmdb=50", "/movies/Fury/f.mkv"), ("radarr/title?id=5", "/movies/Fury/f.mkv"), ("sonarr/title?tvdb=40&season=1", r#""episodeFileId":9"#),
            ("radarr/import?path=/downloads/movies/Fury", r#""reason":"Sample""#),
        ] {
            let (st, b) = ask("GET", path).await;
            assert!(st == 200 && b.contains(holds) && !b.contains("hunter2"), "{path}: {st} {b}");
        }
        assert!(!ask("GET", "sonarr/title?tvdb=40&season=1").await.1.contains(r#""seasonNumber":2"#));
        let (_, b) = ask("GET", "radarr/titles?search=sev").await;
        assert!(b.contains("Seven") && !b.contains("Fury"), "{b}");
        for (path, want) in [
            ("radarr/title?tmdb=1", 404), ("radarr/title", 404), ("radarr/indexer", 404), ("prowlarr/queue", 404),
            ("radarr/import", 400), ("radarr/import?path=/etc/x", 400), ("radarr/import?path=/downloads/movies", 400), ("radarr/import?path=/downloads/movies/../../etc", 400),
            ("sonarr/import?path=/downloads/movies/Fury", 400),
        ] {
            assert_eq!(ask("GET", path).await.0, want, "{path}");
        }
        for m in ["POST", "PUT", "DELETE"] {
            assert_eq!(ask(m, "radarr/queue").await.0, 405);
        }
        let asked = asked.lock().unwrap();
        assert!(asked.len() > 20 && asked.iter().all(|a| a.starts_with("GET ")), "{asked:?}");
    }
}
