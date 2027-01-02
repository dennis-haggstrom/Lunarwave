//! Download clients for built-in Radarr/Sonarr:
//! SABnzbd, NZBGet, qBittorrent, and Transmission.

use anyhow::{Result, anyhow, bail};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::indexer::scrub_secrets;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct DownloadClient {
    pub id: i64,
    pub name: String,
    /// "sabnzbd", "nzbget", "qbittorrent", or "transmission".
    pub kind: String,
    pub url: String,
    #[serde(skip_serializing)]
    pub api_key: String,
    pub username: String,
    #[serde(skip_serializing)]
    pub password: String,
    pub category_movies: String,
    pub category_shows: String,
    pub remote_path: String,
    pub local_path: String,
    pub priority: i64,
    pub remove_completed: bool,
    pub enabled: bool,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl DownloadClient {
    pub fn protocol(&self) -> &'static str {
        match self.kind.as_str() {
            "sabnzbd" | "nzbget" => "usenet",
            _ => "torrent",
        }
    }

    pub fn category_for(&self, movies: bool) -> &str {
        if movies {
            self.category_movies.trim()
        } else {
            self.category_shows.trim()
        }
    }

    /// Translates a download path reported by the client into the local path
    /// Lunarwave sees on disk, if remote/local mapping is configured.
    pub fn map_path(&self, path: &str) -> String {
        let remote = self.remote_path.trim().trim_end_matches(['/', '\\']);
        let local = self.local_path.trim().trim_end_matches(['/', '\\']);
        if remote.is_empty() || local.is_empty() {
            return path.to_string();
        }
        let norm_path = path.replace('\\', "/");
        let norm_remote = remote.replace('\\', "/");
        if let Some(rest) = norm_path.strip_prefix(&norm_remote) {
            if rest.is_empty() || rest.starts_with('/') {
                return format!("{local}{rest}");
            }
        }
        path.to_string()
    }
}

/// One active or recently completed download reported by a client.
#[derive(Debug, Clone)]
pub struct ClientItem {
    pub external_id: String,
    pub name: String,
    pub category: String,
    /// "queued", "downloading", "completed", "failed"
    pub status: String,
    pub size_bytes: i64,
    pub size_left: i64,
    pub progress: f64,
    pub output_path: Option<String>,
    pub error: Option<String>,
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("Lunarwave/1.0")
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .expect("http client")
}

fn clean_err(c: &DownloadClient, label: &str, err: impl std::fmt::Display) -> anyhow::Error {
    let scrubbed = scrub_secrets(&err.to_string(), &[c.api_key.trim(), c.password.as_str()]);
    anyhow!("{label}: {scrubbed}")
}

fn check_status(name: &str, status: reqwest::StatusCode) -> Result<()> {
    if !status.is_success() {
        bail!("{name} HTTP {status}");
    }
    Ok(())
}

/// Tests connectivity and returns the client's version label.
pub async fn test_client(c: &DownloadClient) -> Result<String> {
    let base = c.url.trim().trim_end_matches('/');
    match c.kind.as_str() {
        "sabnzbd" => {
            let res = http()
                .get(format!("{base}/api"))
                .query(&[
                    ("mode", "version"),
                    ("output", "json"),
                    ("apikey", c.api_key.trim()),
                ])
                .send()
                .await
                .map_err(|e| clean_err(c, "could not reach SABnzbd", e))?;
            check_status("SABnzbd", res.status())?;
            let v: Value = res.json().await.map_err(|e| clean_err(c, "SABnzbd", e))?;
            let ver = v["version"].as_str().ok_or_else(|| anyhow!("unexpected SABnzbd answer"))?;
            Ok(format!("SABnzbd {ver}"))
        }
        "nzbget" => {
            let v = nzbget_rpc(c, "version", json!([])).await?;
            let ver = v.as_str().unwrap_or("?");
            Ok(format!("NZBGet {ver}"))
        }
        "qbittorrent" => {
            let cookie = qbit_login(c).await?;
            let mut req = http().get(format!("{base}/api/v2/app/version"));
            if let Some(ck) = cookie {
                req = req.header("Cookie", ck);
            }
            let res = req
                .send()
                .await
                .map_err(|e| clean_err(c, "could not reach qBittorrent", e))?;
            check_status("qBittorrent", res.status())?;
            let ver = res.text().await.map_err(|e| clean_err(c, "qBittorrent", e))?;
            Ok(format!("qBittorrent {}", ver.trim()))
        }
        "transmission" => {
            let v = transmission_rpc(c, "session-get", json!({})).await?;
            let ver = v["arguments"]["version"].as_str().unwrap_or("?");
            Ok(format!("Transmission {ver}"))
        }
        other => bail!("unsupported download client: {other}"),
    }
}

/// Sends a release URL (NZB, torrent URL, or magnet link) to the client.
/// Returns the client's download id when available.
pub async fn add_download(
    c: &DownloadClient,
    url: &str,
    title: &str,
    movies: bool,
) -> Result<String> {
    let base = c.url.trim().trim_end_matches('/');
    let cat = c.category_for(movies);
    match c.kind.as_str() {
        "sabnzbd" => {
            let mut params = vec![
                ("mode", "addurl".to_string()),
                ("output", "json".to_string()),
                ("apikey", c.api_key.trim().to_string()),
                ("name", url.to_string()),
                ("nzbname", title.to_string()),
            ];
            if !cat.is_empty() {
                params.push(("cat", cat.to_string()));
            }
            let res = http()
                .post(format!("{base}/api"))
                .form(&params)
                .send()
                .await
                .map_err(|e| clean_err(c, "could not reach SABnzbd", e))?;
            check_status("SABnzbd", res.status())?;
            let v: Value = res.json().await.map_err(|e| clean_err(c, "SABnzbd", e))?;
            if v["status"].as_bool() == Some(false) {
                let err = scrub_secrets(
                    v["error"].as_str().unwrap_or("rejected"),
                    &[c.api_key.trim(), c.password.as_str()],
                );
                bail!("SABnzbd: {err}");
            }
            let id = v["nzo_ids"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string();
            Ok(id)
        }
        "nzbget" => {
            let res = nzbget_rpc(
                c,
                "append",
                json!([
                    format!("{title}.nzb"),
                    url,
                    cat,
                    0,
                    false,
                    false,
                    "",
                    0,
                    "SCORE"
                ]),
            )
            .await?;
            let id = res.as_i64().unwrap_or(0);
            if id <= 0 {
                bail!("NZBGet rejected the NZB");
            }
            Ok(id.to_string())
        }
        "qbittorrent" => {
            let cookie = qbit_login(c).await?;
            let mut form = vec![("urls", url.to_string())];
            if !cat.is_empty() {
                form.push(("category", cat.to_string()));
            }
            let mut req = http()
                .post(format!("{base}/api/v2/torrents/add"))
                .form(&form);
            if let Some(ck) = cookie {
                req = req.header("Cookie", ck);
            }
            let res = req
                .send()
                .await
                .map_err(|e| clean_err(c, "could not reach qBittorrent", e))?;
            check_status("qBittorrent", res.status())?;
            let body = res.text().await.unwrap_or_default();
            if body.trim().eq_ignore_ascii_case("Fails.") {
                bail!("qBittorrent rejected the torrent");
            }
            Ok(extract_magnet_hash(url).unwrap_or_default())
        }
        "transmission" => {
            let v = transmission_rpc(c, "torrent-add", json!({ "filename": url })).await?;
            let added = &v["arguments"]["torrent-added"];
            let dup = &v["arguments"]["torrent-duplicate"];
            let obj = if added.is_object() { added } else { dup };
            let id = obj["hashString"]
                .as_str()
                .map(str::to_string)
                .or_else(|| obj["id"].as_i64().map(|n| n.to_string()))
                .unwrap_or_default();
            Ok(id)
        }
        other => bail!("unsupported download client: {other}"),
    }
}

/// Fetches both active queue items and recently completed/failed items.
pub async fn poll_items(c: &DownloadClient) -> Result<Vec<ClientItem>> {
    let base = c.url.trim().trim_end_matches('/');
    match c.kind.as_str() {
        "sabnzbd" => {
            let q_req = http()
                .get(format!("{base}/api"))
                .query(&[("mode", "queue"), ("output", "json"), ("apikey", c.api_key.trim())])
                .send();
            let h_req = http()
                .get(format!("{base}/api"))
                .query(&[
                    ("mode", "history"),
                    ("limit", "60"),
                    ("output", "json"),
                    ("apikey", c.api_key.trim()),
                ])
                .send();
            let (q_res, h_res) = tokio::try_join!(q_req, h_req)
                .map_err(|e| clean_err(c, "could not reach SABnzbd", e))?;
            check_status("SABnzbd", q_res.status())?;
            check_status("SABnzbd", h_res.status())?;
            let qv: Value = q_res.json().await.map_err(|e| clean_err(c, "SABnzbd", e))?;
            let hv: Value = h_res.json().await.map_err(|e| clean_err(c, "SABnzbd", e))?;
            let mut items = Vec::new();
            for s in qv["queue"]["slots"].as_array().into_iter().flatten() {
                let mb = s["mb"].as_str().and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
                let mbleft = s["mbleft"].as_str().and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
                let size_bytes = (mb * 1024.0 * 1024.0) as i64;
                let size_left = (mbleft * 1024.0 * 1024.0) as i64;
                let pct = s["percentage"]
                    .as_str()
                    .and_then(|x| x.parse::<f64>().ok())
                    .map(|p| (p / 100.0).clamp(0.0, 1.0))
                    .unwrap_or_else(|| if size_bytes > 0 { 1.0 - (size_left as f64 / size_bytes as f64) } else { 0.0 });
                let st = match s["status"].as_str().unwrap_or("") {
                    "Paused" | "Queued" => "queued",
                    _ => "downloading",
                };
                items.push(ClientItem {
                    external_id: s["nzo_id"].as_str().unwrap_or_default().to_string(),
                    name: s["filename"].as_str().unwrap_or_default().to_string(),
                    category: s["cat"].as_str().unwrap_or_default().to_string(),
                    status: st.into(),
                    size_bytes,
                    size_left,
                    progress: pct,
                    output_path: None,
                    error: None,
                });
            }
            for s in hv["history"]["slots"].as_array().into_iter().flatten() {
                let raw_st = s["status"].as_str().unwrap_or("");
                let (status, error) = if raw_st.eq_ignore_ascii_case("Completed") {
                    ("completed", None)
                } else if raw_st.eq_ignore_ascii_case("Failed") {
                    (
                        "failed",
                        Some(
                            s["fail_message"]
                                .as_str()
                                .filter(|m| !m.is_empty())
                                .unwrap_or("Download failed")
                                .to_string(),
                        ),
                    )
                } else {
                    ("downloading", None)
                };
                let size_bytes = s["bytes"].as_i64().unwrap_or(0);
                let out = s["storage"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(|p| c.map_path(p));
                items.push(ClientItem {
                    external_id: s["nzo_id"].as_str().unwrap_or_default().to_string(),
                    name: s["name"].as_str().unwrap_or_default().to_string(),
                    category: s["category"].as_str().unwrap_or_default().to_string(),
                    status: status.into(),
                    size_bytes,
                    size_left: if status == "completed" { 0 } else { size_bytes },
                    progress: if status == "completed" { 1.0 } else { 0.0 },
                    output_path: out,
                    error,
                });
            }
            Ok(items)
        }
        "nzbget" => {
            let (groups, hist) = tokio::try_join!(
                nzbget_rpc(c, "listgroups", json!([0])),
                nzbget_rpc(c, "history", json!([false])),
            )?;
            let mut items = Vec::new();
            for g in groups.as_array().into_iter().flatten() {
                let size = g["FileSizeMB"].as_i64().unwrap_or(0) * 1024 * 1024;
                let left = g["RemainingSizeMB"].as_i64().unwrap_or(0) * 1024 * 1024;
                let progress = if size > 0 {
                    (1.0 - left as f64 / size as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                items.push(ClientItem {
                    external_id: g["NZBID"].as_i64().unwrap_or(0).to_string(),
                    name: g["NZBName"].as_str().unwrap_or_default().to_string(),
                    category: g["Category"].as_str().unwrap_or_default().to_string(),
                    status: if g["Status"].as_str() == Some("PAUSED") { "queued" } else { "downloading" }.into(),
                    size_bytes: size,
                    size_left: left,
                    progress,
                    output_path: None,
                    error: None,
                });
            }
            for h in hist.as_array().into_iter().flatten().take(60) {
                let st = h["Status"].as_str().unwrap_or("");
                let (status, error) = if st.starts_with("SUCCESS") {
                    ("completed", None)
                } else if st.starts_with("FAILURE") || st.starts_with("DELETED") {
                    ("failed", Some(format!("NZBGet: {st}")))
                } else {
                    ("downloading", None)
                };
                let size = h["FileSizeMB"].as_i64().unwrap_or(0) * 1024 * 1024;
                let out = h["DestDir"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(|p| c.map_path(p));
                items.push(ClientItem {
                    external_id: h["NZBID"].as_i64().unwrap_or(0).to_string(),
                    name: h["Name"].as_str().unwrap_or_default().to_string(),
                    category: h["Category"].as_str().unwrap_or_default().to_string(),
                    status: status.into(),
                    size_bytes: size,
                    size_left: if status == "completed" { 0 } else { size },
                    progress: if status == "completed" { 1.0 } else { 0.0 },
                    output_path: out,
                    error,
                });
            }
            Ok(items)
        }
        "qbittorrent" => {
            let cookie = qbit_login(c).await?;
            let mut req = http().get(format!("{base}/api/v2/torrents/info"));
            if let Some(ck) = cookie {
                req = req.header("Cookie", ck);
            }
            let res = req
                .send()
                .await
                .map_err(|e| clean_err(c, "could not reach qBittorrent", e))?;
            check_status("qBittorrent", res.status())?;
            let list: Value = res.json().await.map_err(|e| clean_err(c, "qBittorrent", e))?;
            let mut items = Vec::new();
            for t in list.as_array().into_iter().flatten() {
                let progress = t["progress"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
                let state = t["state"].as_str().unwrap_or("");
                let (status, error) = if matches!(state, "error" | "missingFiles") {
                    ("failed", Some(format!("qBittorrent: {state}")))
                } else if progress >= 0.9999
                    || matches!(state, "uploading" | "stalledUP" | "queuedUP" | "pausedUP" | "stoppedUP" | "forcedUP")
                {
                    ("completed", None)
                } else if matches!(state, "queuedDL" | "pausedDL" | "stoppedDL" | "metaDL") {
                    ("queued", None)
                } else {
                    ("downloading", None)
                };
                let size_bytes = t["total_size"].as_i64().or_else(|| t["size"].as_i64()).unwrap_or(0);
                let size_left = t["amount_left"].as_i64().unwrap_or(0);
                let out = t["content_path"]
                    .as_str()
                    .or_else(|| t["save_path"].as_str())
                    .filter(|p| !p.is_empty())
                    .map(|p| c.map_path(p));
                items.push(ClientItem {
                    external_id: t["hash"].as_str().unwrap_or_default().to_string(),
                    name: t["name"].as_str().unwrap_or_default().to_string(),
                    category: t["category"].as_str().unwrap_or_default().to_string(),
                    status: status.into(),
                    size_bytes,
                    size_left,
                    progress,
                    output_path: out,
                    error,
                });
            }
            Ok(items)
        }
        "transmission" => {
            let v = transmission_rpc(
                c,
                "torrent-get",
                json!({
                    "fields": ["id", "hashString", "name", "status", "totalSize", "leftUntilDone", "percentDone", "downloadDir", "error", "errorString"]
                }),
            )
            .await?;
            let mut items = Vec::new();
            for t in v["arguments"]["torrents"].as_array().into_iter().flatten() {
                let progress = t["percentDone"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
                let err_code = t["error"].as_i64().unwrap_or(0);
                let err_msg = t["errorString"].as_str().unwrap_or("");
                let (status, error) = if err_code > 0 && !err_msg.is_empty() {
                    ("failed", Some(err_msg.to_string()))
                } else if progress >= 0.9999 {
                    ("completed", None)
                } else if t["status"].as_i64() == Some(0) {
                    ("queued", None)
                } else {
                    ("downloading", None)
                };
                let name = t["name"].as_str().unwrap_or_default().to_string();
                let dir = t["downloadDir"].as_str().unwrap_or("");
                let out = if !dir.is_empty() && !name.is_empty() {
                    Some(c.map_path(&format!("{}/{}", dir.trim_end_matches('/'), name)))
                } else {
                    None
                };
                items.push(ClientItem {
                    external_id: t["hashString"]
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| t["id"].as_i64().map(|n| n.to_string()))
                        .unwrap_or_default(),
                    name,
                    category: String::new(),
                    status: status.into(),
                    size_bytes: t["totalSize"].as_i64().unwrap_or(0),
                    size_left: t["leftUntilDone"].as_i64().unwrap_or(0),
                    progress,
                    output_path: out,
                    error,
                });
            }
            Ok(items)
        }
        other => bail!("unsupported download client: {other}"),
    }
}

/// Removes an item from the download client (and optionally its files).
pub async fn remove_download(c: &DownloadClient, external_id: &str, delete_files: bool) -> Result<()> {
    if external_id.is_empty() {
        return Ok(());
    }
    let base = c.url.trim().trim_end_matches('/');
    match c.kind.as_str() {
        "sabnzbd" => {
            let del = if delete_files { "1" } else { "0" };
            for mode in ["queue", "history"] {
                let _ = http()
                    .get(format!("{base}/api"))
                    .query(&[
                        ("mode", mode),
                        ("name", "delete"),
                        ("value", external_id),
                        ("del_files", del),
                        ("output", "json"),
                        ("apikey", c.api_key.trim()),
                    ])
                    .send()
                    .await;
            }
            Ok(())
        }
        "nzbget" => {
            if let Ok(id) = external_id.parse::<i64>() {
                let _ = nzbget_rpc(c, "editqueue", json!(["GroupDelete", "", [id]])).await;
                let _ = nzbget_rpc(c, "editqueue", json!(["HistoryFinalDelete", "", [id]])).await;
            }
            Ok(())
        }
        "qbittorrent" => {
            let cookie = qbit_login(c).await?;
            let mut req = http()
                .post(format!("{base}/api/v2/torrents/delete"))
                .form(&[
                    ("hashes", external_id),
                    ("deleteFiles", if delete_files { "true" } else { "false" }),
                ]);
            if let Some(ck) = cookie {
                req = req.header("Cookie", ck);
            }
            let _ = req.send().await?;
            Ok(())
        }
        "transmission" => {
            let _ = transmission_rpc(
                c,
                "torrent-remove",
                json!({ "ids": [external_id], "delete-local-data": delete_files }),
            )
            .await?;
            Ok(())
        }
        _ => Ok(()),
    }
}

async fn nzbget_rpc(c: &DownloadClient, method: &str, params: Value) -> Result<Value> {
    let base = c.url.trim().trim_end_matches('/');
    let mut req = http()
        .post(format!("{base}/jsonrpc"))
        .json(&json!({ "method": method, "params": params, "id": 1 }));
    if !c.username.is_empty() || !c.password.is_empty() {
        let cred = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", c.username, c.password));
        req = req.header("Authorization", format!("Basic {cred}"));
    }
    let res = req
        .send()
        .await
        .map_err(|e| clean_err(c, "could not reach NZBGet", e))?;
    check_status("NZBGet", res.status())?;
    let v: Value = res.json().await.map_err(|e| clean_err(c, "NZBGet", e))?;
    if !v["error"].is_null() {
        let err = scrub_secrets(
            v["error"]["message"].as_str().unwrap_or("RPC error"),
            &[c.api_key.trim(), c.password.as_str()],
        );
        bail!("NZBGet: {err}");
    }
    Ok(v["result"].clone())
}

async fn qbit_login(c: &DownloadClient) -> Result<Option<String>> {
    if c.username.is_empty() && c.password.is_empty() {
        return Ok(None);
    }
    let base = c.url.trim().trim_end_matches('/');
    let res = http()
        .post(format!("{base}/api/v2/auth/login"))
        .form(&[("username", c.username.as_str()), ("password", c.password.as_str())])
        .send()
        .await
        .map_err(|e| clean_err(c, "could not reach qBittorrent", e))?;
    let cookie = res
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .collect::<Vec<_>>()
        .join("; ");
    let body = res.text().await.unwrap_or_default();
    if body.trim().eq_ignore_ascii_case("Fails.") {
        bail!("qBittorrent rejected the username or password");
    }
    Ok((!cookie.is_empty()).then_some(cookie))
}

async fn transmission_rpc(c: &DownloadClient, method: &str, args: Value) -> Result<Value> {
    let base = c.url.trim().trim_end_matches('/');
    let url = if base.ends_with("/transmission/rpc") {
        base.to_string()
    } else {
        format!("{base}/transmission/rpc")
    };
    let auth = if !c.username.is_empty() || !c.password.is_empty() {
        Some(format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", c.username, c.password))
        ))
    } else {
        None
    };
    let body = json!({ "method": method, "arguments": args });
    let mut sid: Option<String> = None;
    for _ in 0..2 {
        let mut req = http().post(&url).json(&body);
        if let Some(a) = &auth {
            req = req.header("Authorization", a);
        }
        if let Some(id) = &sid {
            req = req.header("X-Transmission-Session-Id", id);
        }
        let res = req
            .send()
            .await
            .map_err(|e| clean_err(c, "could not reach Transmission", e))?;
        if res.status().as_u16() == 409 {
            sid = res
                .headers()
                .get("X-Transmission-Session-Id")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            continue;
        }
        check_status("Transmission", res.status())?;
        let v: Value = res.json().await.map_err(|e| clean_err(c, "Transmission", e))?;
        if v["result"].as_str() != Some("success") {
            let err = scrub_secrets(
                v["result"].as_str().unwrap_or("error"),
                &[c.api_key.trim(), c.password.as_str()],
            );
            bail!("Transmission: {err}");
        }
        return Ok(v);
    }
    bail!("Transmission session handshake failed")
}

fn extract_magnet_hash(url: &str) -> Option<String> {
    let low = url.to_ascii_lowercase();
    let pos = low.find("xt=urn:btih:")?;
    let rest = &low[pos + 12..];
    let hash = rest.split('&').next()?;
    (!hash.is_empty()).then(|| hash.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_client(kind: &str, url: String) -> DownloadClient {
        DownloadClient {
            id: 1,
            name: "Test".into(),
            kind: kind.into(),
            url,
            api_key: "k".into(),
            username: "u".into(),
            password: "p".into(),
            category_movies: "movies".into(),
            category_shows: "tv".into(),
            remote_path: "/downloads".into(),
            local_path: "/data/downloads".into(),
            priority: 1,
            remove_completed: true,
            enabled: true,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn maps_remote_paths_to_local() {
        let c = mk_client("sabnzbd", "http://127.0.0.1".into());
        assert_eq!(c.map_path("/downloads/complete/Film"), "/data/downloads/complete/Film");
        assert_eq!(c.map_path("/other/Film"), "/other/Film");
        assert_eq!(
            extract_magnet_hash("magnet:?xt=urn:btih:ABCDEF0123456789&dn=Film").as_deref(),
            Some("abcdef0123456789")
        );
    }

    #[tokio::test]
    async fn sabnzbd_test_add_and_poll() {
        use axum::{Json, Router, extract::Query, routing::get};
        use std::collections::HashMap;

        async fn sab(Query(q): Query<HashMap<String, String>>) -> Json<Value> {
            match q.get("mode").map(String::as_str) {
                Some("version") => Json(json!({ "version": "4.3.2" })),
                Some("queue") => Json(json!({
                    "queue": { "slots": [{ "nzo_id": "nzo_1", "filename": "Dune.2024", "cat": "movies", "mb": "1000", "mbleft": "250", "percentage": "75", "status": "Downloading" }] }
                })),
                Some("history") => Json(json!({
                    "history": { "slots": [{ "nzo_id": "nzo_2", "name": "Arrival.2016", "category": "movies", "bytes": 5000000000i64, "status": "Completed", "storage": "/downloads/complete/Arrival.2016" }] }
                })),
                _ => Json(json!({ "status": true, "nzo_ids": ["nzo_99"] })),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().route("/api", get(sab).post(|| async { Json(json!({ "status": true, "nzo_ids": ["nzo_99"] })) }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let c = mk_client("sabnzbd", url);
        assert_eq!(test_client(&c).await.unwrap(), "SABnzbd 4.3.2");
        assert_eq!(add_download(&c, "http://x/1.nzb", "Dune", true).await.unwrap(), "nzo_99");
        let items = poll_items(&c).await.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].status, "downloading");
        assert!((items[0].progress - 0.75).abs() < 0.01);
        assert_eq!(items[1].status, "completed");
        assert_eq!(items[1].output_path.as_deref(), Some("/data/downloads/complete/Arrival.2016"));
    }
}
