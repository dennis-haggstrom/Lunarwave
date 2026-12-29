//! Live TV: reads the IPTV provider's playlist (M3U, or Xtream which
//! serves one) and its XMLTV guide into the database.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};

use anyhow::{Context, Result, bail};
use quick_xml::events::Event;
use sqlx::SqlitePool;

use crate::{AppState, now};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Source {
    pub mode: String,
    pub m3u_url: Option<String>,
    pub xmltv_url: Option<String>,
    pub xtream_server: Option<String>,
    pub xtream_user: Option<String>,
    pub xtream_pass: Option<String>,
}

impl Source {
    /// The playlist and guide links. Xtream serves both from its own
    /// get.php and xmltv.php.
    pub fn links(&self) -> Result<(String, Option<String>)> {
        if self.mode == "xtream" {
            let server = self
                .xtream_server
                .as_deref()
                .map(|s| s.trim().trim_end_matches('/'))
                .filter(|s| !s.is_empty())
                .context("the Xtream server address is missing")?;
            let server = if server.starts_with("http") {
                server.to_string()
            } else {
                format!("http://{server}")
            };
            let user = enc(self.xtream_user.as_deref().unwrap_or_default());
            let pass = enc(self.xtream_pass.as_deref().unwrap_or_default());
            Ok((
                format!("{server}/get.php?username={user}&password={pass}&type=m3u_plus&output=ts"),
                Some(format!(
                    "{server}/xmltv.php?username={user}&password={pass}"
                )),
            ))
        } else {
            let m3u = self
                .m3u_url
                .clone()
                .filter(|s| !s.trim().is_empty())
                .context("the playlist link is missing")?;
            Ok((m3u, self.xmltv_url.clone().filter(|s| !s.trim().is_empty())))
        }
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub async fn source(db: &SqlitePool) -> Result<Option<Source>, sqlx::Error> {
    sqlx::query_as::<_, Source>(
        "SELECT mode, m3u_url, xmltv_url, xtream_server, xtream_user, xtream_pass FROM iptv_source WHERE id = 1",
    )
    .fetch_optional(db)
    .await
}

pub fn user_agent() -> String {
    std::env::var("IPTV_USER_AGENT").unwrap_or_else(|_| "Palantiri/0.1".into())
}

pub fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .expect("http client")
}

#[derive(Debug, Clone, PartialEq)]
pub struct M3uChannel {
    pub name: String,
    pub tvg_id: Option<String>,
    pub logo: Option<String>,
    pub group: Option<String>,
    pub number: Option<i64>,
    pub url: String,
    /// Days the provider keeps for catch-up, when the playlist says.
    pub archive_days: i64,
}

fn attr(line: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let start = line.find(&key)? + key.len();
    let end = line[start..].find('"')? + start;
    Some(line[start..end].trim().to_string()).filter(|s| !s.is_empty())
}

/// Reads an M3U playlist. Films and series from an Xtream playlist
/// (their links contain /movie/ or /series/) are left out: those are
/// for the library, not live TV.
pub fn parse_m3u(text: &str) -> Vec<M3uChannel> {
    let mut out = Vec::new();
    let mut info: Option<&str> = None;
    let mut grp: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXTINF") {
            info = Some(line);
            grp = None;
        } else if let Some(g) = line.strip_prefix("#EXTGRP:") {
            grp = Some(g.trim().to_string());
        } else if line.starts_with('#') {
            continue;
        } else if let Some(inf) = info.take() {
            if line.contains("/movie/") || line.contains("/series/") {
                continue;
            }
            let name = inf
                .rsplit_once("\",")
                .map(|(_, n)| n)
                .or_else(|| inf.split_once(',').map(|(_, n)| n))
                .unwrap_or("")
                .trim()
                .to_string();
            let name = if name.is_empty() {
                attr(inf, "tvg-name").unwrap_or_else(|| "Channel".into())
            } else {
                name
            };
            out.push(M3uChannel {
                name,
                tvg_id: attr(inf, "tvg-id"),
                logo: attr(inf, "tvg-logo"),
                group: attr(inf, "group-title").or(grp.take()),
                number: attr(inf, "tvg-chno").and_then(|n| n.parse().ok()),
                url: line.to_string(),
                archive_days: ["catchup-days", "tvg-rec", "timeshift"]
                    .iter()
                    .find_map(|k| attr(inf, k).and_then(|v| v.parse::<i64>().ok()))
                    .unwrap_or(0)
                    .clamp(0, 30),
            });
        }
    }
    out
}

/// XMLTV time: "20261220093000 +0100" → unix seconds.
pub fn xmltv_time(s: &str) -> Option<i64> {
    let s = s.trim();
    let (dt, tz) = match s.split_once(' ') {
        Some((a, b)) => (a, Some(b.trim())),
        None => (s, None),
    };
    if dt.len() < 12 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| dt.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi) = (n(0..4)?, n(4..6)?, n(6..8)?, n(8..10)?, n(10..12)?);
    let sec = n(12..14).unwrap_or(0);
    // Days from 1970-01-01 (proleptic Gregorian).
    let (yy, mm) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut t = days * 86400 + h * 3600 + mi * 60 + sec;
    if let Some(tz) = tz.filter(|t| t.len() >= 5) {
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let oh: i64 = tz.get(1..3)?.parse().ok()?;
        let om: i64 = tz.get(3..5)?.parse().ok()?;
        t -= sign * (oh * 3600 + om * 60);
    }
    Some(t)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Programme {
    pub epg_id: String,
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub descr: Option<String>,
    pub category: Option<String>,
    pub picture: Option<String>,
}

/// Reads XMLTV programmes for the wanted channel ids inside [from, to).
pub fn parse_xmltv<R: BufRead>(
    reader: R,
    wanted: &HashSet<String>,
    from: i64,
    to: i64,
) -> Result<Vec<Programme>> {
    let mut xml = quick_xml::Reader::from_reader(reader);
    // Many guides write a plain "&" where "&amp;" belongs.
    xml.config_mut().allow_dangling_amp = true;
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut cur: Option<Programme> = None;
    let mut field: Option<&'static str> = None;
    // A text comes in pieces: around every "&amp;" and CDATA.
    let mut text = String::new();
    loop {
        match xml.read_event_into(&mut buf)? {
            Event::Start(e) if e.name().as_ref() == b"programme" => {
                let mut p = Programme::default();
                for a in e.attributes().flatten() {
                    let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).unwrap_or_default().to_string();
                    match a.key.as_ref() {
                        b"channel" => p.epg_id = v,
                        b"start" => p.start = xmltv_time(&v).unwrap_or(0),
                        b"stop" => p.stop = xmltv_time(&v).unwrap_or(0),
                        _ => {}
                    }
                }
                let keep =
                    wanted.contains(&p.epg_id) && p.stop > from && p.start < to && p.stop > p.start;
                cur = keep.then_some(p);
            }
            // The programme's own picture (<icon src="…"/>).
            Event::Start(e) | Event::Empty(e) if cur.is_some() && e.name().as_ref() == b"icon" => {
                let src = e.attributes().flatten().find(|a| a.key.as_ref() == b"src");
                let src = src.and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()).map(|v| v.trim().to_string());
                if let (Some(p), Some(src)) = (cur.as_mut(), src) {
                    if p.picture.is_none() && (src.starts_with("http://") || src.starts_with("https://")) {
                        p.picture = Some(src);
                    }
                }
                field = None;
            }
            Event::Start(e) if cur.is_some() => {
                text.clear();
                field = match e.name().as_ref() {
                    b"title" => Some("title"),
                    b"sub-title" => Some("subtitle"),
                    b"desc" => Some("desc"),
                    b"category" => Some("category"),
                    _ => None,
                };
            }
            Event::Text(t) if field.is_some() => text.push_str(&String::from_utf8_lossy(&t)),
            Event::CData(t) if field.is_some() => text.push_str(&String::from_utf8_lossy(&t)),
            Event::GeneralRef(r) if field.is_some() => {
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
            Event::End(e) if e.name().as_ref() == b"programme" => {
                if let Some(p) = cur.take() {
                    if !p.title.is_empty() {
                        out.push(p);
                    }
                }
                field = None;
            }
            Event::End(_) => {
                if let (Some(p), Some(f)) = (cur.as_mut(), field.take()) {
                    let text = text.trim();
                    if !text.is_empty() {
                        match f {
                            "title" if p.title.is_empty() => p.title = text.into(),
                            "subtitle" if p.subtitle.is_none() => p.subtitle = Some(text.into()),
                            "desc" if p.descr.is_none() => p.descr = Some(text.into()),
                            "category" if p.category.is_none() => p.category = Some(text.into()),
                            _ => {}
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn channel_key(c: &M3uChannel) -> String {
    format!("{}|{}", c.tvg_id.as_deref().unwrap_or(""), c.name)
}

/// Fetches the playlist and guide and stores them. Returns (channels, programmes).
pub async fn refresh(s: &AppState) -> Result<(usize, usize)> {
    let _guard = s.iptv_lock.lock().await;
    let result = refresh_inner(s).await;
    let (ok, err) = match &result {
        Ok(_) => (Some(now()), None),
        Err(e) => (None, Some(format!("{e:#}"))),
    };
    sqlx::query("UPDATE iptv_source SET last_refresh = COALESCE(?, last_refresh), last_error = ? WHERE id = 1")
        .bind(ok)
        .bind(err)
        .execute(&s.db)
        .await?;
    result
}

async fn refresh_inner(s: &AppState) -> Result<(usize, usize)> {
    let Some(src) = source(&s.db).await? else {
        return Ok((0, 0));
    };
    let (m3u_url, xmltv_url) = src.links()?;
    let client = http();
    let res = client
        .get(&m3u_url)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        // The link holds the login: never show it in an error.
        .map_err(|e| anyhow::anyhow!("could not reach the IPTV provider: {}", e.without_url()))?;
    if !res.status().is_success() {
        bail!("the provider answered {} for the playlist", res.status());
    }
    let text = res.text().await.map_err(|e| e.without_url())?;
    if !text.trim_start().starts_with("#EXTM3U") && !text.contains("#EXTINF") {
        bail!("the playlist link did not return an M3U playlist (check the login)");
    }
    let list = parse_m3u(&text);
    if list.is_empty() {
        bail!("the playlist has no live channels");
    }

    // Catch-up days per channel, from Xtream's own channel list.
    let archive = if src.mode == "xtream" {
        match xtream_archive(&src, &client).await {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!("live TV catch-up list: {e:#}");
                HashMap::new()
            }
        }
    } else {
        HashMap::new()
    };
    if src.mode == "xtream" {
        if let Ok(off) = xtream_offset(&src, &client).await {
            let _ = sqlx::query("INSERT INTO settings (key, value) VALUES ('xtream_offset', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
                .bind(off.to_string())
                .execute(&s.db)
                .await;
        }
    }

    // Channels: upsert by key, keep ids (favourites), mark the rest missing.
    // Written in batches of 500 so the database is never held for long.
    let stamp = crate::now();
    let mut seen = HashSet::new();
    let unique: Vec<(usize, &M3uChannel)> = list
        .iter()
        .enumerate()
        .filter(|(_, c)| seen.insert(channel_key(c)))
        .collect();
    for chunk in unique.chunks(500) {
        let mut tx = s.db.begin().await?;
        for (i, c) in chunk {
            sqlx::query(
                "INSERT INTO channels (key, number, name, group_name, logo, epg_id, stream_url, country, ppv, missing, seen_at, archive_days) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?) \
                 ON CONFLICT(key) DO UPDATE SET number = excluded.number, name = excluded.name, group_name = excluded.group_name, \
                 logo = excluded.logo, epg_id = excluded.epg_id, stream_url = excluded.stream_url, country = excluded.country, ppv = excluded.ppv, missing = 0, \
                 seen_at = excluded.seen_at, archive_days = excluded.archive_days",
            )
            .bind(channel_key(c))
            .bind(c.number.unwrap_or(*i as i64 + 1))
            .bind(&c.name)
            .bind(&c.group)
            .bind(&c.logo)
            .bind(&c.tvg_id)
            .bind(&c.url)
            .bind(crate::countries::detect(c.group.as_deref(), &c.name))
            .bind(crate::countries::is_ppv(c.group.as_deref(), &c.name))
            .bind(&stamp)
            .bind(archive.get(&stream_id(&c.url).unwrap_or(-1)).copied().unwrap_or(0).max(c.archive_days))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        tokio::task::yield_now().await;
    }
    sqlx::query("UPDATE channels SET missing = 1 WHERE seen_at IS NOT ?")
        .bind(&stamp)
        .execute(&s.db)
        .await?;
    let channel_count = seen.len();
    tracing::info!("live TV: {channel_count} channels");

    let Some(xmltv_url) = xmltv_url else {
        return Ok((channel_count, 0));
    };
    let programmes = match fetch_guide(s, &client, &xmltv_url).await {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!("live TV guide: {e:#}");
            return Err(e.context(format!(
                "{channel_count} channels loaded, but the guide failed"
            )));
        }
    };
    Ok((channel_count, programmes))
}

async fn fetch_guide(s: &AppState, client: &reqwest::Client, url: &str) -> Result<usize> {
    let wanted: HashSet<String> = sqlx::query_as::<_, (String,)>(
        "SELECT DISTINCT epg_id FROM channels WHERE missing = 0 AND epg_id IS NOT NULL",
    )
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .map(|r| r.0)
    .collect();
    if wanted.is_empty() {
        return Ok(0);
    }
    // Guides can be large: save to a file, then read it as a stream.
    let path = s.config.data_dir.join("guide.xml.part");
    let mut res = client
        .get(url)
        .timeout(std::time::Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("could not reach the guide: {}", e.without_url()))?;
    if !res.status().is_success() {
        bail!("the provider answered {} for the guide", res.status());
    }
    {
        use tokio::io::AsyncWriteExt;
        let mut f = tokio::fs::File::create(&path).await?;
        // Without the link: it holds the login.
        while let Some(chunk) = res.chunk().await.map_err(|e| e.without_url())? {
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
    }
    let t = time::OffsetDateTime::now_utc().unix_timestamp();
    // Channels with catch-up keep their past programmes (up to a week),
    // so they can be played again; the rest only the last few hours.
    let back: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT epg_id, MAX(archive_days) FROM channels WHERE missing = 0 AND epg_id IS NOT NULL AND archive_days > 0 GROUP BY epg_id",
    )
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .collect();
    let (from, to) = (t - 7 * 86400, t + 4 * 86400);
    let p = path.clone();
    let progs = tokio::task::spawn_blocking(move || -> Result<Vec<Programme>> {
        let mut file = std::fs::File::open(&p)?;
        let mut magic = [0u8; 2];
        let gz = file.read(&mut magic)? == 2 && magic == [0x1f, 0x8b];
        let file = std::fs::File::open(&p)?;
        if gz {
            parse_xmltv(
                BufReader::new(flate2::read::GzDecoder::new(file)),
                &wanted,
                from,
                to,
            )
        } else {
            parse_xmltv(BufReader::new(file), &wanted, from, to)
        }
    })
    .await??;
    let _ = tokio::fs::remove_file(&path).await;
    let progs: Vec<Programme> = progs
        .into_iter()
        .filter(|p| {
            p.stop > t - 6 * 3600
                || back
                    .get(&p.epg_id)
                    .is_some_and(|d| p.start >= t - d.min(&7) * 86400)
        })
        .collect();

    // An empty answer (the provider has a bad day): keep what we have.
    if progs.is_empty() {
        bail!("the guide had no programmes for your channels, so the old guide was kept");
    }
    sqlx::query("DELETE FROM programmes").execute(&s.db).await?;
    for chunk in progs.chunks(1000) {
        let mut tx = s.db.begin().await?;
        for p in chunk {
            sqlx::query("INSERT INTO programmes (epg_id, start, stop, title, subtitle, descr, category, picture) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&p.epg_id)
                .bind(p.start)
                .bind(p.stop)
                .bind(&p.title)
                .bind(&p.subtitle)
                .bind(&p.descr)
                .bind(&p.category)
                .bind(&p.picture)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        tokio::task::yield_now().await;
    }
    tracing::info!("live TV guide: {} programmes", progs.len());
    Ok(progs.len())
}

/// The provider's number for a channel, from its link
/// (…/live/user/pass/1234.ts or …/user/pass/1234).
pub fn stream_id(url: &str) -> Option<i64> {
    let last = url
        .split('?')
        .next()?
        .trim_end_matches('/')
        .rsplit('/')
        .next()?;
    last.split('.').next()?.parse().ok()
}

fn xtream_api(src: &Source, action: Option<&str>) -> Result<String> {
    let (m3u, _) = src.links()?;
    let base = m3u.split("/get.php").next().unwrap_or_default().to_string();
    let user = enc(src.xtream_user.as_deref().unwrap_or_default());
    let pass = enc(src.xtream_pass.as_deref().unwrap_or_default());
    Ok(match action {
        Some(a) => format!("{base}/player_api.php?username={user}&password={pass}&action={a}"),
        None => format!("{base}/player_api.php?username={user}&password={pass}"),
    })
}

/// Xtream: catch-up days of each channel, by its number.
async fn xtream_archive(src: &Source, client: &reqwest::Client) -> Result<HashMap<i64, i64>> {
    let list: Vec<serde_json::Value> = client
        .get(xtream_api(src, Some("get_live_streams"))?)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .map_err(|e| e.without_url())?
        .json()
        .await
        .map_err(|e| e.without_url())?;
    let num = |v: &serde_json::Value| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    };
    Ok(list
        .iter()
        .filter_map(|c| {
            let id = num(&c["stream_id"])?;
            let on = num(&c["tv_archive"]).unwrap_or(0) == 1;
            let days = num(&c["tv_archive_duration"]).unwrap_or(0);
            (on && days > 0).then_some((id, days.clamp(1, 30)))
        })
        .collect())
}

/// Xtream's catch-up links name the start in the provider's own clock:
/// seconds its clock is ahead of UTC.
async fn xtream_offset(src: &Source, client: &reqwest::Client) -> Result<i64> {
    let v: serde_json::Value = client
        .get(xtream_api(src, None)?)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.without_url())?
        .json()
        .await
        .map_err(|e| e.without_url())?;
    let info = &v["server_info"];
    let stamp = info["timestamp_now"]
        .as_i64()
        .or_else(|| info["timestamp_now"].as_str().and_then(|s| s.parse().ok()))
        .context("no timestamp_now")?;
    let local = info["time_now"].as_str().context("no time_now")?;
    let fmt = time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
    let t = time::PrimitiveDateTime::parse(local, &fmt)?
        .assume_utc()
        .unix_timestamp();
    // Round to a quarter hour: the two clocks are read a moment apart.
    Ok(((t - stamp) as f64 / 900.0).round() as i64 * 900)
}

/// The link to watch a channel from `start` (unix seconds) for `mins`
/// minutes, on an Xtream provider.
pub fn xtream_timeshift(
    src: &Source,
    stream: i64,
    start: i64,
    mins: i64,
    offset: i64,
) -> Result<String> {
    let (m3u, _) = src.links()?;
    let base = m3u.split("/get.php").next().unwrap_or_default().to_string();
    let user = enc(src.xtream_user.as_deref().unwrap_or_default());
    let pass = enc(src.xtream_pass.as_deref().unwrap_or_default());
    let fmt = time::macros::format_description!("[year]-[month]-[day]:[hour]-[minute]");
    let at = time::OffsetDateTime::from_unix_timestamp(start + offset)?.format(&fmt)?;
    Ok(format!(
        "{base}/timeshift/{user}/{pass}/{mins}/{at}/{stream}.ts"
    ))
}

/// Channel numbers to names, used for logs and tests.
pub fn groups(list: &[M3uChannel]) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for c in list {
        *m.entry(c.group.clone().unwrap_or_default()).or_insert(0) += 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const M3U: &str = r#"#EXTM3U
#EXTINF:-1 tvg-id="svt1.se" tvg-name="SVT1 HD" tvg-logo="http://x/svt1.png" group-title="Sweden" tvg-chno="1",SVT1 HD
http://provider/live/u/p/1.ts
#EXTINF:-1 tvg-id="" group-title="Sweden",TV4, the one with a comma
http://provider/live/u/p/2.ts
#EXTINF:-1 group-title="Movies",Some Film (2020)
http://provider/movie/u/p/3.mkv
#EXTINF:-1,Plain
#EXTGRP:News
http://provider/4.m3u8
"#;

    #[test]
    fn reads_m3u() {
        let l = parse_m3u(M3U);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].name, "SVT1 HD");
        assert_eq!(l[0].tvg_id.as_deref(), Some("svt1.se"));
        assert_eq!(l[0].number, Some(1));
        assert_eq!(l[1].name, "TV4, the one with a comma");
        assert_eq!(l[1].tvg_id, None);
        assert_eq!(l[2].group.as_deref(), Some("News"));
        assert_eq!(groups(&l)["Sweden"], 2);
    }

    #[test]
    fn reads_xmltv_times() {
        assert_eq!(xmltv_time("19700101000000 +0000"), Some(0));
        assert_eq!(
            xmltv_time("20261220100000 +0100"),
            xmltv_time("20261220090000 +0000")
        );
        assert_eq!(xmltv_time("20240229120000"), Some(1709208000));
    }

    #[test]
    fn reads_xmltv() {
        let xml = r#"<?xml version="1.0"?><tv>
<channel id="svt1.se"><display-name>SVT1</display-name></channel>
<programme start="20261220090000 +0000" stop="20261220100000 +0000" channel="svt1.se">
  <title lang="sv">Morgonstudion</title><desc>News &amp; talk</desc><icon src="https://x/m.jpg?a=1&amp;b=2"/><category>News</category></programme>
<programme start="20261220090000 +0000" stop="20261220100000 +0000" channel="other"><title>Skip</title></programme>
</tv>"#;
        let wanted: HashSet<String> = ["svt1.se".to_string()].into();
        let p = parse_xmltv(xml.as_bytes(), &wanted, 0, i64::MAX).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].title, "Morgonstudion");
        assert_eq!(p[0].descr.as_deref(), Some("News & talk"));
        assert_eq!(p[0].category.as_deref(), Some("News"));
        assert_eq!(p[0].picture.as_deref(), Some("https://x/m.jpg?a=1&b=2"));
        assert_eq!(p[0].stop - p[0].start, 3600);
    }

    #[test]
    fn guide_texts_in_pieces() {
        let xml = r#"<tv><programme channel="a&amp;b" start="20261224180000 +0000" stop="20261224190000 +0000">
            <title lang="sv"> Tom &amp; Jerry &#39;s jul </title><title>Second</title>
            <sub-title><![CDATA[Fish & chips]]></sub-title><desc>Rock & roll &hearts; caf&#xE9;</desc><category></category>
            </programme><programme channel="a&amp;b" start="20261224190000 +0000" stop="20261224200000 +0000"><title>Next</title></programme></tv>"#;
        let p = parse_xmltv(xml.as_bytes(), &HashSet::from(["a&b".to_string()]), 0, i64::MAX).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].title, "Tom & Jerry 's jul");
        assert_eq!(p[0].subtitle.as_deref(), Some("Fish & chips"));
        assert_eq!(p[0].descr.as_deref(), Some("Rock & roll &hearts; café"));
        assert_eq!(p[0].category, None);
        assert_eq!((p[1].title.as_str(), p[1].descr.as_deref()), ("Next", None));
    }

    #[test]
    fn catchup_links() {
        assert_eq!(stream_id("http://x.tv:8080/live/u/p/1234.ts"), Some(1234));
        assert_eq!(stream_id("http://x.tv/u/p/77"), Some(77));
        let src = Source {
            mode: "xtream".into(),
            m3u_url: None,
            xmltv_url: None,
            xtream_server: Some("x.tv:8080".into()),
            xtream_user: Some("u".into()),
            xtream_pass: Some("p".into()),
        };
        // 2026-12-20 20:00 UTC, provider one hour ahead.
        let url = xtream_timeshift(&src, 1234, 1_797_796_800, 65, 3600).unwrap();
        assert_eq!(
            url,
            "http://x.tv:8080/timeshift/u/p/65/2026-12-20:21-00/1234.ts"
        );
        let m = parse_m3u("#EXTM3U\n#EXTINF:-1 tvg-id=\"a\" catchup-days=\"3\",A\nhttp://x/1\n");
        assert_eq!(m[0].archive_days, 3);
    }

    #[test]
    fn xtream_links() {
        let s = Source {
            mode: "xtream".into(),
            m3u_url: None,
            xmltv_url: None,
            xtream_server: Some("line.example.com:8080/".into()),
            xtream_user: Some("me".into()),
            xtream_pass: Some("p&ss".into()),
        };
        let (m3u, xml) = s.links().unwrap();
        assert_eq!(
            m3u,
            "http://line.example.com:8080/get.php?username=me&password=p%26ss&type=m3u_plus&output=ts"
        );
        assert_eq!(
            xml.unwrap(),
            "http://line.example.com:8080/xmltv.php?username=me&password=p%26ss"
        );
    }
}

/// Fills in countries for channels saved before countries existed.
pub async fn backfill_countries(db: &SqlitePool) -> Result<(), sqlx::Error> {
    let rows: Vec<(i64, Option<String>, String)> =
        sqlx::query_as("SELECT id, group_name, name FROM channels WHERE country IS NULL")
            .fetch_all(db)
            .await?;
    for (id, group, name) in rows {
        sqlx::query("UPDATE channels SET country = ? WHERE id = ?")
            .bind(crate::countries::detect(group.as_deref(), &name))
            .bind(id)
            .execute(db)
            .await?;
    }
    Ok(())
}
