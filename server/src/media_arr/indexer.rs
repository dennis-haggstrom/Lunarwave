//! Newznab (Usenet) and Torznab (Torrent / Prowlarr / Jackett) XML indexer
//! client: capabilities test, movie search, TV search, and RSS sync.

use anyhow::{Context, Result, bail};
use quick_xml::events::Event;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use time::OffsetDateTime;
use time::format_description::well_known::{Rfc2822, Rfc3339};

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Indexer {
    pub id: i64,
    pub name: String,
    /// "newznab" or "torznab".
    pub kind: String,
    pub url: String,
    #[serde(skip_serializing)]
    pub api_key: String,
    pub categories_movies: String,
    pub categories_shows: String,
    pub enable_movies: bool,
    pub enable_shows: bool,
    pub enable_rss: bool,
    pub enable_search: bool,
    pub priority: i64,
    pub min_seeders: i64,
    pub enabled: bool,
    pub last_error: Option<String>,
    pub last_sync_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Indexer {
    pub fn protocol(&self) -> &'static str {
        if self.kind == "torznab" { "torrent" } else { "usenet" }
    }
}

#[derive(Debug, Clone)]
pub struct IndexerRelease {
    pub indexer_id: i64,
    pub indexer_name: String,
    pub protocol: String,
    pub title: String,
    pub guid: String,
    pub download_url: String,
    pub info_url: Option<String>,
    pub size_bytes: i64,
    pub seeders: Option<i64>,
    pub peers: Option<i64>,
    pub age_days: Option<i64>,
    pub published_at: Option<String>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    pub tvdb_id: Option<i64>,
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("Lunarwave/1.0")
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("http client")
}

/// Builds the base API endpoint. Accepts either `https://host` or `https://host/api`.
fn endpoint(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    if u.ends_with("/api") || u.contains("/api?") || u.contains("torznab") || u.contains("newznab") {
        u.to_string()
    } else {
        format!("{u}/api")
    }
}

/// Strips URL credentials/queries, magnet links, named tokens/keys, and any
/// explicit secret strings so keys never leak into errors, logs, or JSON.
pub fn scrub_secrets(msg: &str, secrets: &[&str]) -> String {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b([a-z][a-z0-9+.-]*://)(?:[^\s/?#"'<>]*@)?([^\s/?#"'<>@]*)[^\s"'<>]*"#)
            .unwrap()
    });
    static MAGNET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bmagnet:\S+").unwrap());
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b((?:x-)?api[-_ ]?key|(?:torrent[-_]?)?pass(?:key|word|wd)?|(?:[a-z]+[-_])?token|rsskey|secret|user(?:name)?|authorization|cookie)(["']?\s*[=:]\s*["']?)(?:(?:bearer|basic)\s+)?[^\s"'&,;]+"#)
            .unwrap()
    });
    let mut out = ADDRESS.replace_all(msg, "$1$2").into_owned();
    out = MAGNET.replace_all(&out, "magnet").into_owned();
    out = NAMED.replace_all(&out, "$1$2***").into_owned();
    for secret in secrets {
        let s = secret.trim();
        if s.len() >= 4 {
            out = out.replace(s, "***");
            let encoded: String = s
                .bytes()
                .flat_map(|b| {
                    if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                        vec![b as char]
                    } else {
                        format!("%{b:02X}").chars().collect()
                    }
                })
                .collect();
            if encoded != s {
                out = out.replace(&encoded, "***");
                out = out.replace(&encoded.to_ascii_lowercase(), "***");
            }
        }
    }
    out
}

/// Strips API keys from error messages so they never appear in logs or the UI.
pub fn redact(msg: &str, key: &str) -> String {
    scrub_secrets(msg, &[key])
}

/// Tests an indexer using `?t=caps` and returns its reported name/summary.
pub async fn test_indexer(url: &str, api_key: &str) -> Result<String> {
    let mut q: Vec<(&str, &str)> = vec![("t", "caps")];
    if !api_key.trim().is_empty() {
        q.push(("apikey", api_key.trim()));
    }
    let res = http()
        .get(endpoint(url))
        .query(&q)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("{}", redact(&e.to_string(), api_key)))?;
    let status = res.status();
    let body = res.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("HTTP {status}");
    }
    if let Some(err) = xml_error(&body) {
        bail!("{}", redact(&err, api_key));
    }
    if !body.contains("<caps") && !body.contains("<rss") {
        bail!("unexpected response from indexer");
    }
    let title = extract_server_title(&body).unwrap_or_else(|| "Connected".into());
    Ok(title)
}

/// Searches a single indexer for a movie by TMDB id, IMDb id, or title+year.
pub async fn search_movie(
    idx: &Indexer,
    tmdb_id: i64,
    imdb_id: Option<&str>,
    title: &str,
    year: Option<i64>,
) -> Result<Vec<IndexerRelease>> {
    let mut params: Vec<(&str, String)> = vec![("t", "movie".into())];
    if !idx.categories_movies.trim().is_empty() {
        params.push(("cat", idx.categories_movies.trim().to_string()));
    }
    if tmdb_id > 0 {
        params.push(("tmdbid", tmdb_id.to_string()));
    }
    if let Some(imdb) = imdb_id.filter(|i| !i.is_empty()) {
        params.push(("imdbid", imdb.trim_start_matches("tt").to_string()));
    }
    // Try ID search first; if empty, fall back to title+year query.
    let mut found = query_feed(idx, &params).await.unwrap_or_default();
    if found.is_empty() && !title.trim().is_empty() {
        let mut q = title.trim().to_string();
        if let Some(y) = year {
            q.push_str(&format!(" {y}"));
        }
        let mut text_params: Vec<(&str, String)> = vec![("t", "movie".into()), ("q", q)];
        if !idx.categories_movies.trim().is_empty() {
            text_params.push(("cat", idx.categories_movies.trim().to_string()));
        }
        found = query_feed(idx, &text_params).await?;
    }
    Ok(found)
}

/// Searches a single indexer for a TV show season or episode.
pub async fn search_show(
    idx: &Indexer,
    tmdb_id: i64,
    tvdb_id: Option<i64>,
    imdb_id: Option<&str>,
    title: &str,
    season: i64,
    episode: Option<i64>,
) -> Result<Vec<IndexerRelease>> {
    let mut params: Vec<(&str, String)> = vec![
        ("t", "tvsearch".into()),
        ("season", season.to_string()),
    ];
    if let Some(ep) = episode {
        params.push(("ep", ep.to_string()));
    }
    if !idx.categories_shows.trim().is_empty() {
        params.push(("cat", idx.categories_shows.trim().to_string()));
    }
    let has_id = if let Some(tvdb) = tvdb_id.filter(|id| *id > 0) {
        params.push(("tvdbid", tvdb.to_string()));
        true
    } else if tmdb_id > 0 {
        params.push(("tmdbid", tmdb_id.to_string()));
        true
    } else if let Some(imdb) = imdb_id.filter(|i| !i.is_empty()) {
        params.push(("imdbid", imdb.trim_start_matches("tt").to_string()));
        true
    } else {
        false
    };

    let mut found = if has_id {
        query_feed(idx, &params).await.unwrap_or_default()
    } else {
        Vec::new()
    };

    if found.is_empty() && !title.trim().is_empty() {
        let mut text_params: Vec<(&str, String)> = vec![
            ("t", "tvsearch".into()),
            ("q", title.trim().to_string()),
            ("season", season.to_string()),
        ];
        if let Some(ep) = episode {
            text_params.push(("ep", ep.to_string()));
        }
        if !idx.categories_shows.trim().is_empty() {
            text_params.push(("cat", idx.categories_shows.trim().to_string()));
        }
        found = query_feed(idx, &text_params).await?;
    }
    Ok(found)
}

/// Fetches the latest RSS feed for movies (`movies = true`) or shows (`movies = false`).
pub async fn fetch_rss(idx: &Indexer, movies: bool) -> Result<Vec<IndexerRelease>> {
    let (mode, cats) = if movies {
        ("movie", idx.categories_movies.trim())
    } else {
        ("tvsearch", idx.categories_shows.trim())
    };
    let mut params: Vec<(&str, String)> = vec![("t", mode.into()), ("limit", "100".into())];
    if !cats.is_empty() {
        params.push(("cat", cats.to_string()));
    }
    query_feed(idx, &params).await
}

async fn query_feed(idx: &Indexer, params: &[(&str, String)]) -> Result<Vec<IndexerRelease>> {
    let mut full: Vec<(&str, String)> = params.to_vec();
    if !idx.api_key.trim().is_empty() {
        full.push(("apikey", idx.api_key.trim().to_string()));
    }
    let res = http()
        .get(endpoint(&idx.url))
        .query(&full)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("{}", redact(&e.to_string(), &idx.api_key)))?;
    let status = res.status();
    let body = res
        .text()
        .await
        .map_err(|e| anyhow::anyhow!("{}", redact(&e.to_string(), &idx.api_key)))
        .context("read indexer response")?;
    if !status.is_success() {
        bail!("HTTP {status}");
    }
    if let Some(err) = xml_error(&body) {
        bail!("{}", redact(&err, &idx.api_key));
    }
    parse_rss(&body, idx)
}

fn xml_error(body: &str) -> Option<String> {
    let mut xml = quick_xml::Reader::from_str(body);
    xml.config_mut().allow_dangling_amp = true;
    let mut buf = Vec::new();
    while let Ok(ev) = xml.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"error" => {
                let mut code = String::new();
                let mut desc = String::new();
                for a in e.attributes().flatten() {
                    let v = a
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .unwrap_or_default()
                        .to_string();
                    match a.key.as_ref() {
                        b"code" => code = v,
                        b"description" => desc = v,
                        _ => {}
                    }
                }
                if !desc.is_empty() {
                    return Some(format!("indexer error {code}: {desc}"));
                }
                return Some(format!("indexer error {code}"));
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

fn extract_server_title(body: &str) -> Option<String> {
    let mut xml = quick_xml::Reader::from_str(body);
    xml.config_mut().allow_dangling_amp = true;
    let mut buf = Vec::new();
    while let Ok(ev) = xml.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"server" => {
                for a in e.attributes().flatten() {
                    if a.key.as_ref() == b"title" {
                        let v = a
                            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            .unwrap_or_default()
                            .trim()
                            .to_string();
                        if !v.is_empty() {
                            return Some(v);
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

/// Parses a Newznab/Torznab RSS XML document into releases.
pub fn parse_rss(body: &str, idx: &Indexer) -> Result<Vec<IndexerRelease>> {
    let mut xml = quick_xml::Reader::from_str(body);
    xml.config_mut().allow_dangling_amp = true;
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut in_item = false;
    let mut field: Option<&'static str> = None;
    let mut text = String::new();

    let mut title = String::new();
    let mut guid = String::new();
    let mut link = String::new();
    let mut comments = String::new();
    let mut enclosure_url = String::new();
    let mut size_bytes: i64 = 0;
    let mut pub_date = String::new();
    let mut seeders: Option<i64> = None;
    let mut peers: Option<i64> = None;
    let mut tmdb_id: Option<i64> = None;
    let mut imdb_id: Option<String> = None;
    let mut tvdb_id: Option<i64> = None;

    let now_ts = OffsetDateTime::now_utc().unix_timestamp();

    loop {
        match xml.read_event_into(&mut buf)? {
            Event::Start(e) if e.name().as_ref() == b"item" => {
                in_item = true;
                field = None;
                title.clear();
                guid.clear();
                link.clear();
                comments.clear();
                enclosure_url.clear();
                size_bytes = 0;
                pub_date.clear();
                seeders = None;
                peers = None;
                tmdb_id = None;
                imdb_id = None;
                tvdb_id = None;
            }
            Event::Start(e) | Event::Empty(e) if in_item => {
                let raw_name = e.name();
                let local = raw_name.as_ref().rsplit(|b| *b == b':').next().unwrap_or(raw_name.as_ref());
                match local {
                    b"enclosure" => {
                        for a in e.attributes().flatten() {
                            let v = a
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .unwrap_or_default()
                                .to_string();
                            match a.key.as_ref() {
                                b"url" if enclosure_url.is_empty() => enclosure_url = v,
                                b"length" if size_bytes == 0 => {
                                    size_bytes = v.parse().unwrap_or(0);
                                }
                                _ => {}
                            }
                        }
                        field = None;
                    }
                    b"attr" => {
                        let (mut k, mut v) = (String::new(), String::new());
                        for a in e.attributes().flatten() {
                            let val = a
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .unwrap_or_default()
                                .to_string();
                            match a.key.as_ref() {
                                b"name" => k = val.to_ascii_lowercase(),
                                b"value" => v = val,
                                _ => {}
                            }
                        }
                        match k.as_str() {
                            "size" => {
                                if let Ok(s) = v.parse::<i64>() {
                                    if s > 0 {
                                        size_bytes = s;
                                    }
                                }
                            }
                            "seeders" => seeders = v.parse().ok(),
                            "peers" => peers = v.parse().ok(),
                            "tmdbid" => tmdb_id = v.parse().ok().filter(|n| *n > 0),
                            "tvdbid" => tvdb_id = v.parse().ok().filter(|n| *n > 0),
                            "imdb" | "imdbid" => {
                                let clean = v.trim();
                                if !clean.is_empty() && clean != "0" {
                                    imdb_id = Some(if clean.starts_with("tt") {
                                        clean.to_string()
                                    } else {
                                        format!("tt{clean}")
                                    });
                                }
                            }
                            "magneturl" if !v.is_empty() && idx.kind == "torznab" => {
                                enclosure_url = v;
                            }
                            _ => {}
                        }
                        field = None;
                    }
                    b"title" => {
                        text.clear();
                        field = Some("title");
                    }
                    b"guid" => {
                        text.clear();
                        field = Some("guid");
                    }
                    b"link" => {
                        text.clear();
                        field = Some("link");
                    }
                    b"comments" => {
                        text.clear();
                        field = Some("comments");
                    }
                    b"pubDate" => {
                        text.clear();
                        field = Some("pubDate");
                    }
                    b"size" => {
                        text.clear();
                        field = Some("size");
                    }
                    _ => field = None,
                }
            }
            Event::Text(t) if in_item && field.is_some() => {
                text.push_str(&String::from_utf8_lossy(&t));
            }
            Event::CData(t) if in_item && field.is_some() => {
                text.push_str(&String::from_utf8_lossy(&t));
            }
            Event::GeneralRef(r) if in_item && field.is_some() => {
                let name = String::from_utf8_lossy(&r).into_owned();
                match (r.resolve_char_ref(), quick_xml::escape::resolve_predefined_entity(&name)) {
                    (Ok(Some(c)), _) => text.push(c),
                    (_, Some(known)) => text.push_str(known),
                    _ => {
                        text.push('&');
                        text.push_str(&name);
                        text.push(';');
                    }
                }
            }
            Event::End(e) if in_item && e.name().as_ref() == b"item" => {
                in_item = false;
                let download_url = if !enclosure_url.is_empty() {
                    enclosure_url.clone()
                } else {
                    link.clone()
                };
                let t = title.trim().to_string();
                if !t.is_empty() && !download_url.is_empty() {
                    let parsed_dt = parse_pub_date(&pub_date);
                    let age_days = parsed_dt.map(|dt| ((now_ts - dt.unix_timestamp()).max(0)) / 86_400);
                    let published_at = parsed_dt.and_then(|dt| dt.format(&Rfc3339).ok());
                    let info_url = if !comments.is_empty() {
                        Some(comments.trim().to_string())
                    } else if !guid.is_empty() && guid.starts_with("http") {
                        Some(guid.trim().to_string())
                    } else {
                        None
                    };
                    out.push(IndexerRelease {
                        indexer_id: idx.id,
                        indexer_name: idx.name.clone(),
                        protocol: idx.protocol().to_string(),
                        title: t,
                        guid: if guid.is_empty() { download_url.clone() } else { guid.trim().to_string() },
                        download_url: download_url.trim().to_string(),
                        info_url,
                        size_bytes,
                        seeders,
                        peers,
                        age_days,
                        published_at,
                        tmdb_id,
                        imdb_id: imdb_id.clone(),
                        tvdb_id,
                    });
                }
            }
            Event::End(_) if in_item && field.is_some() => {
                let val = text.trim().to_string();
                match field {
                    Some("title") => title = val,
                    Some("guid") => guid = val,
                    Some("link") => link = val,
                    Some("comments") => comments = val,
                    Some("pubDate") => pub_date = val,
                    Some("size") if size_bytes == 0 => size_bytes = val.parse().unwrap_or(0),
                    _ => {}
                }
                field = None;
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn parse_pub_date(raw: &str) -> Option<OffsetDateTime> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    OffsetDateTime::parse(s, &Rfc2822)
        .or_else(|_| OffsetDateTime::parse(s, &Rfc3339))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_idx(kind: &str) -> Indexer {
        Indexer {
            id: 1,
            name: "TestIdx".into(),
            kind: kind.into(),
            url: "http://127.0.0.1".into(),
            api_key: "secret-key".into(),
            categories_movies: "2000".into(),
            categories_shows: "5000".into(),
            enable_movies: true,
            enable_shows: true,
            enable_rss: true,
            enable_search: true,
            priority: 10,
            min_seeders: 1,
            enabled: true,
            last_error: None,
            last_sync_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn parses_newznab_and_torznab_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/" xmlns:torznab="http://torznab.com/schemas/2015/feed">
          <channel>
            <item>
              <title>Dune.Part.Two.2024.2160p.BluRay.x265-GRP</title>
              <guid>https://idx.example/details/1</guid>
              <pubDate>Mon, 01 Apr 2024 12:00:00 +0000</pubDate>
              <enclosure url="https://idx.example/get?id=1&amp;apikey=abc" length="24000000000" type="application/x-nzb"/>
              <newznab:attr name="tmdbid" value="693134"/>
              <newznab:attr name="imdb" value="15239678"/>
              <torznab:attr name="seeders" value="42"/>
              <torznab:attr name="peers" value="55"/>
            </item>
          </channel>
        </rss>"#;
        let idx = test_idx("torznab");
        let list = parse_rss(xml, &idx).unwrap();
        assert_eq!(list.len(), 1);
        let r = &list[0];
        assert_eq!(r.title, "Dune.Part.Two.2024.2160p.BluRay.x265-GRP");
        assert_eq!(r.download_url, "https://idx.example/get?id=1&apikey=abc");
        assert_eq!(r.size_bytes, 24_000_000_000);
        assert_eq!(r.tmdb_id, Some(693134));
        assert_eq!(r.imdb_id.as_deref(), Some("tt15239678"));
        assert_eq!(r.seeders, Some(42));
        assert_eq!(r.protocol, "torrent");
    }

    #[test]
    fn detects_newznab_xml_error() {
        let xml = r#"<?xml version="1.0"?><error code="100" description="Incorrect user credentials"/>"#;
        assert_eq!(xml_error(xml).as_deref(), Some("indexer error 100: Incorrect user credentials"));
    }
}
