//! Fixes a video's subtitles so they follow the rules (see subcheck.rs):
//! one English and one Swedish track, no SDH, embedded and named
//! "English" / "Swedish" (forced ones too; they keep the forced flag).
//!
//! For each language, in this order:
//! 1. an embedded full track is kept as it is (only renamed),
//! 2. else a subtitle file next to the video is used,
//! 3. else an SDH track or file is cleaned (sound descriptions and
//!    speaker names taken out),
//! 4. else one is fetched from OpenSubtitles (never SDH, never machine
//!    translated; a match on the file's own hash first).
//!
//! Picture tracks (Blu-ray) can't be shown everywhere. Their text (from 2-4,
//! else read off the pictures, see ocr.rs) is saved as an SRT file next to
//! the video. That needs no new copy of the film, and the pictures stay in it.
//!
//! Anything that comes from outside the file is checked against the film
//! before it goes in: its lines must line up with the speech (or with the
//! other language's subtitles). An offset or a 25/23.976 fps drift is
//! corrected; a subtitle that doesn't line up at all is not used.
//!
//! The result is a subtitle-only remux into MKV. Video and audio are
//! copied, never encoded, and their stream hashes must match the original
//! before the new file replaces it. The original goes to the recycle bin.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::extract::{Path as AxPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::error::ApiError;
use crate::subcheck::{lang_code, sdh_title};
use crate::{AppState, auth::AdminUser, now};

static LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static STOP: AtomicBool = AtomicBool::new(false);
static ALL_RUNNING: AtomicBool = AtomicBool::new(false);
/// Set when OpenSubtitles says today's downloads are used up: the rest of
/// a Fix all still renames and embeds, it just doesn't fetch.
static NO_DOWNLOADS: AtomicBool = AtomicBool::new(false);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/subtitles/fixes", get(fixes))
        .route("/api/admin/subtitles/fix/{kind}/{id}", post(fix_one))
        .route("/api/admin/subtitles/fix-all", post(fix_all))
        .route("/api/admin/subtitles/fix-stop", post(fix_stop))
}

// ---------------------------------------------------------------- SRT

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start: i64,
    pub end: i64,
    pub text: String,
}

fn parse_time(t: &str) -> Option<i64> {
    let t = t.trim().replace(',', ".");
    let mut parts = t.split(':');
    let h: i64 = parts.next()?.trim().parse().ok()?;
    let m: i64 = parts.next()?.trim().parse().ok()?;
    let s: f64 = parts.next()?.trim().parse().ok()?;
    Some(h * 3_600_000 + m * 60_000 + (s * 1000.0).round() as i64)
}

pub fn parse_srt(text: &str) -> Vec<Cue> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block.lines().filter(|l| !l.trim().is_empty() || false).collect();
        let Some(ti) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let mut se = lines[ti].split("-->");
        let (Some(a), Some(b)) = (se.next(), se.next()) else {
            continue;
        };
        let b = b.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (parse_time(a), parse_time(b)) else {
            continue;
        };
        let body = lines[ti + 1..].join("\n");
        if end > start {
            out.push(Cue { start, end, text: body });
        }
    }
    out.sort_by_key(|c| c.start);
    out
}

fn fmt_time(ms: i64) -> String {
    let ms = ms.max(0);
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub fn write_srt(cues: &[Cue]) -> String {
    let mut s = String::new();
    for (i, c) in cues.iter().enumerate() {
        s.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            fmt_time(c.start),
            fmt_time(c.end),
            c.text.trim()
        ));
    }
    s
}

/// Takes the hearing-impaired extras out of an SDH subtitle: [door
/// creaks], (laughs), ♪ music lines and "JOHN:" speaker names.
pub fn clean_sdh(cues: &[Cue]) -> Vec<Cue> {
    static BRACKETS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\[[^\]]*\]|\([^)]*\)|\{\\[^}]*\}").unwrap());
    static SPEAKER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^(-\s*)?(<[^>]+>)?[A-ZÅÄÖ][A-ZÅÄÖ0-9 .'#&-]{1,30}:\s*").unwrap()
    });
    let mut out = Vec::new();
    for c in cues {
        let text = BRACKETS.replace_all(&c.text, "");
        let mut lines = Vec::new();
        for l in text.lines() {
            let l = SPEAKER.replace(l.trim(), "$1").to_string();
            let bare = l
                .replace(['♪', '♫', '#', '-', ' '], "")
                .replace("<i>", "")
                .replace("</i>", "");
            if bare.trim().is_empty() {
                continue;
            }
            lines.push(l.trim().to_string());
        }
        if !lines.is_empty() {
            out.push(Cue {
                start: c.start,
                end: c.end,
                text: lines.join("\n"),
            });
        }
    }
    out
}

// ---------------------------------------------------------------- sync

/// Frames of 100 ms.
const FRAME: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Sync {
    /// Shift to add, in ms (after scaling).
    pub offset: i64,
    pub scale: f64,
    /// How clearly the best fit stands out (standard deviations).
    pub score: f64,
}

/// A 0/1 signal per frame: is a subtitle showing?
pub fn cue_signal(cues: &[Cue], frames: usize) -> Vec<f32> {
    let mut v = vec![0f32; frames];
    for c in cues {
        let a = (c.start / FRAME).max(0) as usize;
        let b = ((c.end / FRAME).max(0) as usize).min(frames);
        for x in v.iter_mut().take(b).skip(a) {
            *x = 1.0;
        }
    }
    v
}

/// The best shift (±120 s) and frame-rate fix that lines `cues` up with
/// `reference` (speech or other subtitles, one value per 100 ms).
pub fn find_sync(cues: &[Cue], reference: &[f32]) -> Option<Sync> {
    if cues.len() < 20 || reference.len() < 600 {
        return None;
    }
    let mean = reference.iter().map(|&x| x as f64).sum::<f64>() / reference.len() as f64;
    let mut prefix = Vec::with_capacity(reference.len() + 1);
    prefix.push(0f64);
    for &x in reference {
        prefix.push(prefix.last().unwrap() + x as f64 - mean);
    }
    let n = reference.len() as i64;
    let at = |f: i64| prefix[f.clamp(0, n) as usize];
    let mut best: Option<Sync> = None;
    for scale in [1.0, 25.0 / 23.976, 23.976 / 25.0, 24.0 / 23.976, 23.976 / 24.0, 25.0 / 24.0, 24.0 / 25.0] {
        let starts: Vec<(f64, f64)> = cues
            .iter()
            .map(|c| (c.start as f64 * scale / FRAME as f64, c.end as f64 * scale / FRAME as f64))
            .collect();
        let mut scores = Vec::with_capacity(2401);
        for off in -1200i64..=1200 {
            let mut sum = 0.0;
            for &(a, b) in &starts {
                sum += at(a.round() as i64 + off) - at(b.round() as i64 + off);
            }
            scores.push(-sum);
        }
        let m = scores.iter().sum::<f64>() / scores.len() as f64;
        let sd = (scores.iter().map(|s| (s - m).powi(2)).sum::<f64>() / scores.len() as f64).sqrt();
        if sd <= 0.0 {
            continue;
        }
        let (i, top) = scores
            .iter()
            .enumerate()
            .fold((0, f64::MIN), |acc, (i, &s)| if s > acc.1 { (i, s) } else { acc });
        let z = (top - m) / sd;
        // A frame-rate fix must win clearly over keeping the speed.
        let z_cmp = if scale == 1.0 { z } else { z - 1.0 };
        if best.is_none_or(|b| z_cmp > b.score - if b.scale == 1.0 { 0.0 } else { 1.0 }) {
            best = Some(Sync {
                offset: (i as i64 - 1200) * FRAME,
                scale,
                score: z,
            });
        }
    }
    best
}

pub fn apply_sync(cues: &[Cue], s: Sync) -> Vec<Cue> {
    cues.iter()
        .map(|c| Cue {
            start: (c.start as f64 * s.scale).round() as i64 + s.offset,
            end: (c.end as f64 * s.scale).round() as i64 + s.offset,
            text: c.text.clone(),
        })
        .filter(|c| c.end > 0)
        .collect()
}

/// Below this the fit is no better than chance.
pub(crate) const MIN_SCORE: f64 = 5.0;

/// Speech activity per 100 ms: the centre channel of a surround track
/// (where dialogue lives), else the first track, band-passed to voice.
pub(crate) async fn speech_signal(path: &str) -> anyhow::Result<Vec<f32>> {
    let audio = crate::media::audio_streams(path).await.unwrap_or_default();
    let (idx, pan) = match audio.iter().position(|a| a.channels.unwrap_or(2) >= 6) {
        Some(i) => (i, "pan=mono|c0=FC,"),
        None => (0, ""),
    };
    let out = ffmpeg()
        .args(["-nostdin", "-v", "error", "-i", path, "-map"])
        .arg(format!("0:a:{idx}"))
        .args(["-vn", "-sn", "-af"])
        .arg(format!("{pan}highpass=f=250,lowpass=f=3500"))
        .args(["-ac", "1", "-ar", "8000", "-f", "s16le", "-"])
        .kill_on_drop(true)
        .output()
        .await?;
    anyhow::ensure!(!out.stdout.is_empty(), "ffmpeg read no sound");
    let per = (8000 * FRAME / 1000) as usize;
    let mut energy: Vec<f32> = out
        .stdout
        .chunks(per * 2)
        .map(|ch| {
            let mut e = 0f64;
            for s in ch.chunks_exact(2) {
                let v = i16::from_le_bytes([s[0], s[1]]) as f64;
                e += v * v;
            }
            ((e / (ch.len() / 2).max(1) as f64) + 1.0).log10() as f32
        })
        .collect();
    // 0 below the quiet 30 %, 1 above the loud 10 %, a ramp between.
    let mut sorted = energy.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let lo = sorted[sorted.len() * 3 / 10];
    let hi = sorted[sorted.len() * 9 / 10].max(lo + 0.01);
    for e in &mut energy {
        *e = ((*e - lo) / (hi - lo)).clamp(0.0, 1.0);
    }
    Ok(energy)
}

// ------------------------------------------------------- OpenSubtitles

struct Os {
    http: reqwest::Client,
    base: String,
    key: String,
    token: Option<String>,
}

#[derive(Deserialize, Debug)]
struct OsList {
    #[serde(default)]
    data: Vec<OsItem>,
}
#[derive(Deserialize, Debug)]
struct OsItem {
    attributes: OsAttr,
}
#[derive(Deserialize, Debug, Default)]
#[serde(default)]
struct OsAttr {
    language: Option<String>,
    hearing_impaired: bool,
    machine_translated: bool,
    ai_translated: bool,
    foreign_parts_only: bool,
    moviehash_match: bool,
    from_trusted: bool,
    download_count: i64,
    release: Option<String>,
    files: Vec<OsFile>,
}
#[derive(Deserialize, Debug)]
struct OsFile {
    file_id: i64,
}

/// A pretend OpenSubtitles.
#[cfg(test)]
pub(crate) static PRETEND_OS: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// One round of the daily search.
#[cfg(test)]
pub(crate) async fn search_once(s: &AppState) -> usize {
    search_missing(s, Os::from_env().unwrap()).await.unwrap()
}

pub struct Found {
    pub file_id: i64,
    pub release: String,
    pub hash_match: bool,
}

impl Os {
    fn from_env() -> Option<Os> {
        #[cfg(test)]
        if let Some(base) = PRETEND_OS.get() {
            return Some(Os { http: reqwest::Client::new(), base: base.clone(), key: "k".into(), token: Some("t".into()) });
        }
        let key = std::env::var("OPENSUBTITLES_API_KEY").ok().filter(|k| !k.trim().is_empty())?;
        let base = std::env::var("OPENSUBTITLES_API_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "https://api.opensubtitles.com/api/v1".into());
        Some(Os {
            http: reqwest::Client::builder()
                // The name the key was made for at OpenSubtitles: not changed.
                .user_agent("Palantiri v1.0")
                .timeout(std::time::Duration::from_secs(40))
                .build()
                .ok()?,
            base: base.trim_end_matches('/').into(),
            key: key.trim().into(),
            token: None,
        })
    }

    fn req(&self, m: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let r = self
            .http
            .request(m, format!("{}{path}", self.base))
            .header("Api-Key", &self.key)
            .header("Accept", "application/json");
        match &self.token {
            Some(t) => r.bearer_auth(t),
            None => r,
        }
    }

    /// Signing in gives more downloads a day (and is needed for any on
    /// some accounts). Without a login, the key alone is tried.
    async fn login(&mut self) -> anyhow::Result<String> {
        let env = |names: &[&str]| {
            names
                .iter()
                .find_map(|n| std::env::var(n).ok().filter(|v| !v.trim().is_empty()))
        };
        let user = env(&["OPENSUBTITLES_USER", "OPENSUBTITLES_USERNAME"]);
        let pass = env(&["OPENSUBTITLES_PASSWORD", "OPENSUBTITLES_PASS"]);
        let (Some(user), Some(pass)) = (user, pass) else {
            return Ok("Not signed in to OpenSubtitles (OPENSUBTITLES_USER / OPENSUBTITLES_PASSWORD not set): key-only downloads, 5 a day".into());
        };
        #[derive(Deserialize)]
        struct Login {
            token: String,
            base_url: Option<String>,
        }
        let r = self
            .req(reqwest::Method::POST, "/login")
            .json(&serde_json::json!({ "username": user.trim(), "password": pass }))
            .send()
            .await?;
        anyhow::ensure!(r.status().is_success(), "OpenSubtitles sign-in failed ({})", r.status());
        let l: Login = r.json().await?;
        self.token = Some(l.token);
        let vip = l.base_url.as_deref().is_some_and(|b| b.contains("vip"));
        // Paying accounts get their own API host.
        if let Some(b) = l.base_url.filter(|b| !b.is_empty() && !self.base.contains("127.0.0.1")) {
            let host = b.trim_start_matches("https://").trim_end_matches('/');
            self.base = format!("https://{host}/api/v1");
        }
        Ok(format!("Signed in to OpenSubtitles as {}{}", user.trim(), if vip { " (VIP)" } else { "" }))
    }

    /// How many downloads are left today, and how many a day has. None
    /// without a sign-in.
    async fn left(&self) -> Option<(i64, i64)> {
        #[derive(Deserialize)]
        struct Info {
            data: User,
        }
        #[derive(Deserialize)]
        struct User {
            allowed_downloads: i64,
            remaining_downloads: i64,
        }
        self.token.as_ref()?;
        let r = self.req(reqwest::Method::GET, "/infos/user").send().await.ok()?.error_for_status().ok()?;
        let i: Info = r.json().await.ok()?;
        Some((i.data.remaining_downloads, i.data.allowed_downloads))
    }

    /// Candidates for one film in one language, best first.
    async fn search_for(&self, path: &str, query: &[(&str, String)], lang: &str) -> anyhow::Result<Vec<Found>> {
        let mut q = query.to_vec();
        let p = PathBuf::from(path);
        if let Ok(Ok(h)) = tokio::task::spawn_blocking(move || movie_hash(&p)).await {
            q.push(("moviehash", h));
        }
        self.search(&q, lang).await
    }

    /// Candidates for one language, best first.
    async fn search(&self, q: &[(&str, String)], lang: &str) -> anyhow::Result<Vec<Found>> {
        // The API wants its parameters sorted and lower case.
        let mut q: Vec<(&str, String)> = q.to_vec();
        q.push(("languages", lang.into()));
        q.push(("hearing_impaired", "exclude".into()));
        q.push(("machine_translated", "exclude".into()));
        q.push(("ai_translated", "exclude".into()));
        q.push(("foreign_parts_only", "exclude".into()));
        q.sort_by(|a, b| a.0.cmp(b.0));
        let r = self.req(reqwest::Method::GET, "/subtitles").query(&q).send().await?;
        anyhow::ensure!(r.status().is_success(), "OpenSubtitles search failed ({})", r.status());
        let list: OsList = r.json().await?;
        let mut items: Vec<OsAttr> = list
            .data
            .into_iter()
            .map(|i| i.attributes)
            .filter(|a| {
                a.language.as_deref().and_then(lang_code) == Some(lang)
                    && !a.hearing_impaired
                    && !a.machine_translated
                    && !a.ai_translated
                    && !a.foreign_parts_only
                    && !a.files.is_empty()
                    && !a.release.as_deref().is_some_and(sdh_title)
            })
            .collect();
        items.sort_by_key(|a| {
            (
                std::cmp::Reverse(a.moviehash_match),
                std::cmp::Reverse(a.from_trusted),
                std::cmp::Reverse(a.download_count),
            )
        });
        Ok(items
            .into_iter()
            .map(|a| Found {
                file_id: a.files[0].file_id,
                release: a.release.unwrap_or_default(),
                hash_match: a.moviehash_match,
            })
            .collect())
    }

    /// Returns the SRT text and how many downloads are left today.
    async fn download(&self, file_id: i64) -> anyhow::Result<(String, Option<i64>)> {
        #[derive(Deserialize)]
        struct Dl {
            link: Option<String>,
            remaining: Option<i64>,
            message: Option<String>,
        }
        let r = self
            .req(reqwest::Method::POST, "/download")
            .json(&serde_json::json!({ "file_id": file_id, "sub_format": "srt" }))
            .send()
            .await?;
        let status = r.status();
        let d: Dl = r.json().await.unwrap_or(Dl {
            link: None,
            remaining: None,
            message: None,
        });
        if status.as_u16() == 406 || d.remaining.is_some_and(|n| n < 0) {
            anyhow::bail!(QUOTA);
        }
        let Some(link) = d.link else {
            anyhow::bail!(
                "OpenSubtitles download failed ({status}{})",
                d.message.map(|m| format!(": {m}")).unwrap_or_default()
            );
        };
        let bytes = self.http.get(&link).send().await?.error_for_status()?.bytes().await?;
        Ok((decode_text(&bytes), d.remaining))
    }
}

const QUOTA: &str = "OpenSubtitles download limit for today is used up";

/// UTF-8 or UTF-16, or Windows-1252 for old Swedish files.
fn decode_text(b: &[u8]) -> String {
    let wide = |b: &[u8], one: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&b.chunks_exact(2).map(|p| one([p[0], p[1]])).collect::<Vec<_>>())
    };
    match b {
        [0xEF, 0xBB, 0xBF, rest @ ..] => return decode_text(rest),
        [0xFF, 0xFE, rest @ ..] => return wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => return wide(rest, u16::from_be_bytes),
        _ => {}
    }
    // 0x80 to 0x9F; the rest is as in Latin-1.
    const MIDDLE: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
        '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b
            .iter()
            .map(|&c| if (0x80..0xA0).contains(&c) { MIDDLE[c as usize - 0x80] } else { c as char })
            .collect(),
    }
}

/// A subtitle file's bytes as UTF-8; pictures (VobSub) are left alone.
pub(crate) fn as_utf8(b: Vec<u8>) -> Vec<u8> {
    let wide = b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]);
    if !wide && (b.contains(&0) || std::str::from_utf8(&b).is_ok()) {
        return b;
    }
    decode_text(&b).into_bytes()
}

/// OpenSubtitles' file hash: size + the 64-bit words of the first and
/// last 64 KiB.
pub fn movie_hash(path: &Path) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let chunk = 65536u64.min(size);
    let mut hash = size;
    let mut buf = vec![0u8; chunk as usize];
    let add = |buf: &[u8], hash: &mut u64| {
        for w in buf.chunks_exact(8) {
            *hash = hash.wrapping_add(u64::from_le_bytes(w.try_into().unwrap()));
        }
    };
    f.read_exact(&mut buf)?;
    add(&buf, &mut hash);
    f.seek(SeekFrom::Start(size - chunk))?;
    f.read_exact(&mut buf)?;
    add(&buf, &mut hash);
    Ok(format!("{hash:016x}"))
}

// ---------------------------------------------------------------- fix

/// The fix's log; with a row, every line is saved at once so the web
/// page can show it while the fix runs.
struct Log(Vec<String>, Option<(sqlx::SqlitePool, i64)>);
impl Log {
    fn line(&mut self, s: impl Into<String>) {
        let s = s.into();
        tracing::info!("subtitles: {s}");
        self.0.push(s);
        if let Some((db, id)) = &self.1 {
            let (db, id, text) = (db.clone(), *id, self.0.join("\n"));
            tokio::spawn(async move {
                let _ = sqlx::query("UPDATE subtitle_fixes SET log = ? WHERE id = ? AND status = 'running'")
                    .bind(text)
                    .bind(id)
                    .execute(&db)
                    .await;
            });
        }
    }
}

/// One embedded subtitle stream.
struct Stream {
    sidx: usize,
    lang: Option<&'static str>,
    /// The file doesn't say which language it is.
    untagged: bool,
    forced: bool,
    sdh: bool,
    image: bool,
    /// Already SRT (subrip), which every device can show.
    srt: bool,
    /// Blu-ray pictures, which can be read as text (ocr.rs).
    pgs: bool,
    title: Option<String>,
}

async fn streams(path: &str) -> Vec<Stream> {
    crate::media::embedded_subtitles(path)
        .await
        .into_iter()
        .enumerate()
        .map(|(sidx, s)| {
            let title = s.tags.get("title").cloned();
            let lt = title.as_deref().map(str::to_ascii_lowercase);
            Stream {
                sidx,
                lang: s.tags.get("language").and_then(|l| lang_code(l)),
                untagged: s.tags.get("language").is_none_or(|l| matches!(l.trim(), "" | "und" | "unk")),
                forced: s.disposition.forced == 1 || lt.as_deref().is_some_and(|t| t.contains("forced")),
                sdh: s.disposition.hearing_impaired == 1 || title.as_deref().is_some_and(sdh_title),
                image: matches!(
                    s.codec_name.as_deref(),
                    Some("hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
                ),
                srt: s.codec_name.as_deref() == Some("subrip"),
                pgs: s.codec_name.as_deref() == Some("hdmv_pgs_subtitle"),
                title,
            }
        })
        .collect()
}

/// A text subtitle as SRT cues: an embedded stream or any file ffmpeg reads.
pub(crate) async fn read_subtitle(input: &str, sidx: Option<usize>) -> anyhow::Result<Vec<Cue>> {
    // ffmpeg leaves out every line it can't read as UTF-8: hand it a copy
    // that is.
    if sidx.is_none() {
        let raw = tokio::fs::read(input).await?;
        let text = as_utf8(raw.clone());
        if text != raw {
            let ext = Path::new(input).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "srt".into());
            let copy = std::env::temp_dir().join(format!("palantiri-read-{}.{ext}", crate::unique()));
            tokio::fs::write(&copy, text).await?;
            let cues = read_with_ffmpeg(&copy.to_string_lossy(), None).await;
            let _ = tokio::fs::remove_file(&copy).await;
            return cues;
        }
    }
    read_with_ffmpeg(input, sidx).await
}

async fn read_with_ffmpeg(input: &str, sidx: Option<usize>) -> anyhow::Result<Vec<Cue>> {
    let mut cmd = ffmpeg();
    cmd.args(["-nostdin", "-v", "error", "-i", input]);
    if let Some(i) = sidx {
        cmd.arg("-map").arg(format!("0:s:{i}"));
    }
    let out = cmd.args(["-f", "srt", "-"]).kill_on_drop(true).output().await?;
    anyhow::ensure!(out.status.success(), "ffmpeg couldn't read the subtitle");
    Ok(parse_srt(&decode_text(&out.stdout)))
}

/// What goes into the new file for one language.
enum Source {
    /// An embedded stream, kept as it is.
    Keep(usize),
    /// New text (from a file, a cleaned SDH track or OpenSubtitles).
    New(Vec<Cue>, String),
}

struct Want {
    code: &'static str,
    iso: &'static str,
    name: &'static str,
}
const LANGS: [Want; 2] = [
    Want { code: "en", iso: "eng", name: "English" },
    Want { code: "sv", iso: "swe", name: "Swedish" },
];

pub struct Outcome {
    pub status: &'static str,
    pub log: Vec<String>,
}

/// Fixes one video. Never touches video or audio.
pub async fn fix(s: &AppState, kind: &str, id: i64, row: Option<i64>) -> Outcome {
    let mut log = Log(Vec::new(), row.map(|r| (s.db.clone(), r)));
    let status = match fix_inner(s, kind, id, &mut log).await {
        Ok(st) => st,
        Err(e) => {
            log.line(format!("Failed: {e:#}"));
            "failed"
        }
    };
    Outcome { status, log: log.0 }
}

/// Where it is and what OpenSubtitles knows it as.
async fn item(s: &AppState, kind: &str, id: i64) -> anyhow::Result<(String, Vec<(&'static str, String)>)> {
    Ok(if kind == "movie" {
        let (path, tmdb): (String, Option<i64>) =
            sqlx::query_as("SELECT path, tmdb_id FROM movies WHERE id = ? AND missing = 0")
                .bind(id)
                .fetch_one(&s.db)
                .await?;
        (path, tmdb.map(|t| vec![("tmdb_id", t.to_string())]).unwrap_or_default())
    } else {
        let (path, tmdb, season, episode): (String, Option<i64>, i64, i64) = sqlx::query_as(
            "SELECT e.path, sh.tmdb_id, e.season, e.episode FROM episodes e JOIN shows sh ON sh.id = e.show_id \
             WHERE e.id = ? AND e.missing = 0",
        )
        .bind(id)
        .fetch_one(&s.db)
        .await?;
        (
            path,
            tmdb.map(|t| {
                vec![
                    ("parent_tmdb_id", t.to_string()),
                    ("season_number", season.to_string()),
                    ("episode_number", episode.to_string()),
                ]
            })
            .unwrap_or_default(),
        )
    })
}

async fn fix_inner(s: &AppState, kind: &str, id: i64, log: &mut Log) -> anyhow::Result<&'static str> {
    let (path, query) = item(s, kind, id).await?;
    log.line(format!("File: {path}"));
    let src = PathBuf::from(&path);
    if !src.extension().is_some_and(|e| e.eq_ignore_ascii_case("mkv")) {
        log.line("Only MKV files get subtitles embedded. Convert this one first (Processing).");
        return Ok("skipped");
    }
    let busy: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM jobs WHERE path = ? AND status IN ('running', 'queued') LIMIT 1")
            .bind(&path)
            .fetch_optional(&s.db)
            .await?;
    if busy.is_some() {
        log.line("Processing has this file in its queue: try again when it's done.");
        return Ok("skipped");
    }

    let before = crate::processing::stamp(&src).await;
    let mut embedded = streams(&path).await;
    // Tracks that don't say their language would be dropped as foreign:
    // read them and see.
    for e in embedded.iter_mut().filter(|e| e.untagged && !e.image) {
        if let Ok(c) = read_subtitle(&path, Some(e.sidx)).await {
            e.lang = crate::subquality::language(&c);
            if let Some(w) = LANGS.iter().find(|w| Some(w.code) == e.lang) {
                log.line(format!("Track {} doesn't say its language; its words are {}", e.sidx + 1, w.name));
            }
        }
    }
    let side = crate::subtitles::find(&src);
    let mut os: Option<Os> = None;
    let mut speech: Option<Vec<f32>> = None;
    let mut chosen: Vec<(&Want, bool, Source)> = Vec::new(); // (lang, forced, source)
    let mut used_files: Vec<PathBuf> = Vec::new();
    let mut changed = false;
    let mut missing = Vec::new();
    // Picture tracks: taken out of the film once, when first needed.
    // SDH ones only where their language has nothing else.
    let plain = |lang: Option<&str>| embedded.iter().any(|e| e.lang == lang && !e.sdh && !e.forced);
    let all_pictures: Vec<usize> = embedded.iter().filter(|e| e.pgs && e.lang.is_some() && (!e.sdh || !plain(e.lang))).map(|e| e.sidx).collect();
    let mut pictures: Option<crate::ocr::Pictures> = None;
    let mut unread = false;

    // The text of each kept embedded track, for the quality check.
    let mut texts: std::collections::HashMap<&str, Vec<Cue>> = std::collections::HashMap::new();
    for w in &LANGS {
        let of: Vec<&Stream> = embedded.iter().filter(|e| e.lang == Some(w.code)).collect();
        if let Some(f) = of.iter().find(|e| !e.forced && !e.sdh && !e.image) {
            if let Ok(c) = read_subtitle(&path, Some(f.sidx)).await {
                texts.insert(w.code, c);
            }
        }
    }

    // Kept tracks are synced too: English against the film's speech,
    // Swedish against the English lines (or the speech without them).
    let mut resynced: Vec<&str> = Vec::new();
    for code in ["en", "sv"] {
        let Some(c) = texts.get(code).cloned() else { continue };
        if c.len() < 20 {
            continue;
        }
        let name = if code == "en" { "English" } else { "Swedish" };
        let reference = match (code, texts.get("en")) {
            ("sv", Some(en)) if en.len() >= 50 => {
                let frames = (en.last().map(|c| c.end).unwrap_or(0) / FRAME + 1500) as usize;
                cue_signal(en, frames)
            }
            _ => {
                if speech.is_none() {
                    log.line(format!("{name}: reading the film's sound to check the embedded track's timing…"));
                    match speech_signal(&path).await {
                        Ok(v) => speech = Some(v),
                        Err(e) => log.line(format!("Couldn't read the sound for the timing check: {e:#}")),
                    }
                }
                speech.clone().unwrap_or_default()
            }
        };
        if reference.is_empty() {
            continue;
        }
        match find_sync(&c, &reference) {
            Some(sy) if sy.score >= MIN_SCORE && (sy.offset.abs() > 200 || sy.scale != 1.0) => {
                log.line(format!(
                    "{name}: the embedded track needed a {:+.1} s shift{} (fit {:.1}); synced",
                    sy.offset as f64 / 1000.0,
                    if sy.scale != 1.0 { format!(", speed ×{:.4}", sy.scale) } else { String::new() },
                    sy.score
                ));
                texts.insert(code, apply_sync(&c, sy));
                resynced.push(code);
            }
            Some(sy) if sy.score >= MIN_SCORE => log.line(format!("{name}: the embedded track is in sync (fit {:.1})", sy.score)),
            other => log.line(format!(
                "{name}: couldn't tell whether the embedded track is in sync (fit {:.1}); left as it is",
                other.map(|s| s.score).unwrap_or(0.0)
            )),
        }
    }

    for (code, c) in saved_lines(s, kind, id, &src, &side, &embedded).await? {
        texts.entry(code).or_insert(c);
    }

    // Pictures that are still to be read come first when the other language
    // isn't in the film: what is found for it is timed against their lines.
    let mut order: Vec<&Want> = LANGS.iter().collect();
    order.sort_by_key(|w| {
        let there = |code: &str, only_pictures: bool| embedded.iter().any(|e| e.lang == Some(code) && !e.forced && !e.sdh && (!only_pictures || e.pgs));
        !(there(w.code, true) && LANGS.iter().any(|o| o.code != w.code && !there(o.code, false)))
    });
    for w in order {
        let of: Vec<&Stream> = embedded.iter().filter(|e| e.lang == Some(w.code)).collect();
        // A kept embedded track that turned out bad: what to fall back to
        // if nothing clearly better is found (its cues, its quality, stream).
        let mut old: Option<(Vec<Cue>, crate::subquality::Quality, usize)> = None;
        // A picture track kept if no text one turns up.
        let mut image_fallback: Option<usize> = None;
        let full = of.iter().find(|e| !e.forced && !e.sdh && !e.image).or_else(|| of.iter().find(|e| !e.forced && !e.sdh));
        let forced = of.iter().find(|e| e.forced && !e.sdh);
        if of.len() > full.iter().len() + forced.iter().len() {
            log.line(format!("{}: {} extra embedded track(s) dropped (SDH or duplicates)", w.name, of.len() - full.iter().len() - forced.iter().len()));
            changed = true;
        }
        if let Some(f) = forced {
            chosen.push((w, true, Source::Keep(f.sidx)));
            if f.pgs && fresh_srt(&src, &side, w.code, true).is_none() {
                match read_pictures(&path, &all_pictures, &mut pictures, f.sidx, w, log).await {
                    Some(c) if !c.is_empty() => {
                        save_srt(s, &src, w, true, &c, log).await?;
                    }
                    _ => unread = true,
                }
            }
        } else if let Some(f) = side.iter().find(|x| x.forced && !x.sdh && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
            match read_subtitle(&f.path.to_string_lossy(), None).await {
                Ok(c) if !c.is_empty() => {
                    log.line(format!("{} (Forced): from {}", w.name, f.path.display()));
                    used_files.push(f.path.clone());
                    chosen.push((w, true, Source::New(c, "file".into())));
                    changed = true;
                }
                _ => log.line(format!("{} (Forced): couldn't read {}", w.name, f.path.display())),
            }
        }
        if let Some(f) = full {
            let text = if f.image { None } else { texts.get(w.code) };
            let mut fall_through = false;
            if let Some(c) = text {
                // Swedish is checked against the English lines; English is
                // the one from the disc as a rule.
                let other = if w.code == "sv" { texts.get("en").map(|v| v.as_slice()) } else { None };
                let q = crate::subquality::check(c, w.code, other).await;
                log.line(format!(
                    "{}: {} lines, {} with sound descriptions, {:.1}% of {} words misspelled{}{}",
                    w.name,
                    c.len(),
                    q.sdh_lines,
                    100.0 * q.spelling_ratio(),
                    q.words,
                    if q.examples.is_empty() { String::new() } else { format!(" ({})", q.examples.join(", ")) },
                    q.match_other.map(|m| format!(", {:.0}% of lines meet an English line", 100.0 * m)).unwrap_or_default(),
                ));
                if q.wrong_language(w.code) {
                    log.line(format!("{}: the embedded track isn't {} at all; finding a proper one", w.name, w.name));
                    changed = true;
                    fall_through = true;
                } else if q.badly_spelled() || q.poor_match() {
                    log.line(format!(
                        "{}: {}; looking for a clearly better one",
                        w.name,
                        if q.poor_match() { "the lines don't follow the English ones (another translation or cut)" } else { "many misspelled words" }
                    ));
                    old = Some((c.clone(), q, f.sidx));
                    fall_through = true;
                } else if q.sdh_lines > 0 {
                    log.line(format!("{}: sound descriptions and speaker names taken out of the embedded track", w.name));
                    chosen.push((w, false, Source::New(clean_sdh(c), "embedded track, cleaned".into())));
                    changed = true;
                    for x in side.iter().filter(|x| !x.forced && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
                        used_files.push(x.path.clone());
                        log.line(format!("{}: file {} is a duplicate of the embedded track", w.name, x.path.display()));
                    }
                    continue;
                }
            }
            // A picture track: look for a synced SRT first, and keep the
            // pictures only if there is none.
            if f.image && !fall_through {
                if let Some(x) = fresh_srt(&src, &side, w.code, false) {
                    log.line(format!("{}: the embedded track is pictures; {} is shown instead", w.name, x.display()));
                    chosen.push((w, false, Source::Keep(f.sidx)));
                    continue;
                }
                log.line(format!("{}: the embedded track is pictures; looking for a text one every device can show", w.name));
                image_fallback = Some(f.sidx);
                fall_through = true;
            }
            // Styled (ASS) and other text tracks become plain SRT.
            if let (false, Some(c), true) = (fall_through, text, !f.srt || resynced.contains(&w.code)) {
                log.line(format!("{}: embedded track {}", w.name, if f.srt { "rewritten with the new timing" } else { "turned into SRT" }));
                chosen.push((w, false, Source::New(c.clone(), "embedded track as SRT".into())));
                changed = true;
                continue;
            }
            if !fall_through {
            log.line(format!("{}: embedded track kept", w.name));
            chosen.push((w, false, Source::Keep(f.sidx)));
            // Files next to it are duplicates now.
            for x in side.iter().filter(|x| !x.forced && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
                used_files.push(x.path.clone());
                changed = true;
                log.line(format!("{}: file {} is a duplicate of the embedded track", w.name, x.path.display()));
            }
            continue;
            }
        }
        // Not embedded (or not good enough): candidates in order of preference.
        let mut candidates: Vec<(Vec<Cue>, String, bool, Option<PathBuf>)> = Vec::new(); // cues, from, trusted timing, file
        for x in side.iter().filter(|x| !x.forced && !x.sdh && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
            if let Ok(c) = read_subtitle(&x.path.to_string_lossy(), None).await {
                candidates.push((c, format!("file {}", x.path.display()), false, Some(x.path.clone())));
            }
        }
        // Reference for the sync check: the other language inside the file, else speech.
        let mut picked: Option<(Vec<Cue>, String, Option<PathBuf>)> = None;
        let try_one = |cues: Vec<Cue>, from: String, trusted: bool, file: Option<PathBuf>, reference: &[f32], log: &mut Log| -> Option<(Vec<Cue>, String, Option<PathBuf>)> {
            if cues.len() < 20 {
                log.line(format!("{}: {from} has too few lines", w.name));
                return None;
            }
            if trusted {
                return Some((cues, from, file));
            }
            match find_sync(&cues, reference) {
                Some(sy) if sy.score >= MIN_SCORE => {
                    if sy.offset.abs() <= 200 && sy.scale == 1.0 {
                        log.line(format!("{}: {from} is in sync (fit {:.1})", w.name, sy.score));
                        Some((cues, from, file))
                    } else {
                        log.line(format!(
                            "{}: {from} moved {:+.1} s{} (fit {:.1})",
                            w.name,
                            sy.offset as f64 / 1000.0,
                            if sy.scale != 1.0 { format!(", speed ×{:.4}", sy.scale) } else { String::new() },
                            sy.score
                        ));
                        Some((apply_sync(&cues, sy), from, file))
                    }
                }
                other => {
                    log.line(format!(
                        "{}: {from} doesn't line up with the film (fit {:.1}), not used",
                        w.name,
                        other.map(|s| s.score).unwrap_or(0.0)
                    ));
                    None
                }
            }
        };
        let need_ref = !candidates.iter().all(|c| c.2);
        let mut reference: Vec<f32> = Vec::new();
        let load_reference = async |speech: &mut Option<Vec<f32>>, log: &mut Log| -> Vec<f32> {
            // The other language's lines, also when they were read from
            // pictures: a much surer guide than the sound, above all in a
            // long film.
            for o in LANGS.iter().filter(|o| o.code != w.code) {
                if let Some(c) = texts.get(o.code).filter(|c| c.len() >= ENOUGH_LINES) {
                    let frames = (c.last().map(|c| c.end).unwrap_or(0) / FRAME + 1500) as usize;
                    log.line(format!("{}: timing checked against the {} lines", w.name, o.name));
                    return cue_signal(c, frames);
                }
            }
            // Text subtitles of another language inside the file.
            for e in embedded.iter().filter(|e| e.lang.is_some() && e.lang != Some(w.code) && !e.image && !e.forced) {
                if let Ok(c) = read_subtitle(&path, Some(e.sidx)).await {
                    if c.len() >= ENOUGH_LINES {
                        let frames = (c.last().map(|c| c.end).unwrap_or(0) / FRAME + 1500) as usize;
                        log.line(format!("{}: timing checked against the embedded {} track", w.name, e.lang.unwrap_or("?")));
                        return cue_signal(&c, frames);
                    }
                }
            }
            if speech.is_none() {
                log.line(format!("{}: reading the film's sound for the timing check…", w.name));
                match speech_signal(&path).await {
                    Ok(v) => *speech = Some(v),
                    Err(e) => log.line(format!("Couldn't read the sound for the timing check: {e:#}")),
                }
            }
            speech.clone().unwrap_or_default()
        };
        if need_ref {
            reference = load_reference(&mut speech, log).await;
        }
        for (cues, from, trusted, file) in candidates {
            if let Some(p) = try_one(cues, from, trusted, file, &reference, log) {
                picked = Some(p);
                break;
            }
        }
        if picked.is_none() && !query.is_empty() && NO_DOWNLOADS.load(Ordering::SeqCst) {
            log.line(format!("{}: today's OpenSubtitles downloads are used up, try again tomorrow", w.name));
        } else if picked.is_none() && !query.is_empty() {
            if os.is_none() {
                match Os::from_env() {
                    Some(mut o) => {
                        match o.login().await {
                            Ok(m) => log.line(m),
                            Err(e) => log.line(format!("{e:#}; trying with the key alone")),
                        }
                        os = Some(o);
                    }
                    None => log.line("OpenSubtitles isn't set up (OPENSUBTITLES_API_KEY)."),
                }
            }
            if let Some(o) = &os {
                let mut found = o.search_for(&path, &query, w.code).await?;
                log.line(format!("{}: OpenSubtitles has {} candidate(s)", w.name, found.len()));
                let all = found.len();
                let by_lines = has_lines(&texts, &embedded, w.code);
                let tried = tried_before(s, kind, id, before.as_deref(), by_lines).await?;
                found.retain(|f| !tried.contains(&f.file_id));
                if found.len() < all {
                    log.line(format!("{}: {} of them didn't fit before, so they aren't tried again", w.name, all - found.len()));
                }
                if reference.is_empty() && !found.is_empty() {
                    reference = load_reference(&mut speech, log).await;
                }
                for f in found.into_iter().take(4) {
                    let (text, left) = match o.download(f.file_id).await {
                        Ok(r) => r,
                        Err(e) if e.to_string() == QUOTA => {
                            NO_DOWNLOADS.store(true, Ordering::SeqCst);
                            log.line(format!("{}: {QUOTA}", w.name));
                            break;
                        }
                        Err(e) => return Err(e),
                    };
                    if left == Some(0) {
                        NO_DOWNLOADS.store(true, Ordering::SeqCst);
                    }
                    if let Some(n) = left {
                        log.line(format!("Downloaded \"{}\" ({n} downloads left today)", f.release));
                    }
                    let cues = parse_srt(&text);
                    let from = format!("OpenSubtitles \"{}\"{}", f.release, if f.hash_match { " (matches this file)" } else { "" });
                    if let Some(p) = try_one(cues, from, false, None, &reference, log) {
                        picked = Some(p);
                        break;
                    }
                    // (Without anything to check the timing against it may
                    // still be a good one.)
                    if let (Some(b), false) = (&before, reference.is_empty()) {
                        sqlx::query("INSERT OR IGNORE INTO subtitle_tried (kind, item_id, stamp, file_id) VALUES (?, ?, ?, ?)")
                            .bind(kind)
                            .bind(id)
                            .bind(if by_lines { format!("{b}{BY_LINES}") } else { b.clone() })
                            .bind(f.file_id)
                            .execute(&s.db)
                            .await?;
                    }
                }
            }
        } else if picked.is_none() {
            log.line(format!("{}: no TMDB id for this item, so OpenSubtitles can't be searched", w.name));
        }
        let mut sdh_pictures = None;
        // Last resort: an SDH subtitle with the sound descriptions and
        // speaker names taken out (a proper one from OpenSubtitles is better).
        if picked.is_none() {
            let mut sdh: Vec<(Vec<Cue>, String, bool, Option<PathBuf>)> = Vec::new();
            for x in side.iter().filter(|x| !x.forced && x.sdh && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
                if let Ok(c) = read_subtitle(&x.path.to_string_lossy(), None).await {
                    sdh.push((clean_sdh(&c), format!("cleaned SDH file {}", x.path.display()), false, Some(x.path.clone())));
                }
            }
            if let Some(e) = of.iter().find(|e| e.sdh && !e.image) {
                log.line(format!("{}: reading the embedded SDH track to clean it…", w.name));
                if let Ok(c) = read_subtitle(&path, Some(e.sidx)).await {
                    // From the file itself: its timing is right already.
                    sdh.push((clean_sdh(&c), "cleaned embedded SDH track".into(), true, None));
                }
            } else if let Some(e) = of.iter().find(|e| e.sdh && !e.forced && all_pictures.contains(&e.sidx)) {
                log.line(format!("{}: only SDH pictures in the film, so they are read and cleaned", w.name));
                let other = if w.code == "sv" { texts.get("en").map(|v| v.as_slice()) } else { None };
                match read_well(&path, &all_pictures, &mut pictures, e.sidx, w, other, log).await {
                    Some(c) => sdh.push((c, "cleaned embedded SDH pictures".into(), true, None)),
                    // Better than none at all.
                    None => sdh_pictures = Some(e.sidx),
                }
            }
            if reference.is_empty() && sdh.iter().any(|c| !c.2) {
                reference = load_reference(&mut speech, log).await;
            }
            for (cues, from, trusted, file) in sdh {
                if let Some(p) = try_one(cues, from, trusted, file, &reference, log) {
                    picked = Some(p);
                    break;
                }
            }
        }
        // A bad embedded track is only replaced by a clearly better one.
        if let Some((oc, oq, sidx)) = &old {
            let better = match &picked {
                Some((cues, from, _)) => {
                    let other = if w.code == "sv" { texts.get("en").map(|v| v.as_slice()) } else { None };
                    let nq = crate::subquality::check(&clean_sdh(cues), w.code, other).await;
                    // About as much text as before, too: a file in capitals or in
                    // another alphabet has few words to misspell.
                    let ok = !nq.wrong_language(w.code) && nq.words * 2 >= oq.words && nq.score() < oq.score() * 0.5;
                    log.line(format!(
                        "{}: {from} has {:.1}% misspelled{}: {}",
                        w.name,
                        100.0 * nq.spelling_ratio(),
                        nq.match_other.map(|m| format!(", {:.0}% meet English", 100.0 * m)).unwrap_or_default(),
                        if ok { "clearly better, swapping it in" } else { "not clearly better" }
                    ));
                    ok
                }
                None => false,
            };
            if better {
                // The old track goes to the recycle folder as a file.
                let keep = src.with_file_name(format!(
                    "{}.replaced.{}.srt",
                    src.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(),
                    w.code
                ));
                if tokio::fs::write(&keep, write_srt(oc)).await.is_ok() {
                    used_files.push(keep);
                }
                if let Some((cues, from, file)) = picked.take() {
                    picked = Some((clean_sdh(&cues), from, file));
                }
            } else {
                log.line(format!("{}: keeping the embedded track", w.name));
                for x in side.iter().filter(|x| !x.forced && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
                    if !used_files.contains(&x.path) {
                        used_files.push(x.path.clone());
                    }
                }
                if oq.sdh_lines > 0 || resynced.contains(&w.code) {
                    chosen.push((w, false, Source::New(clean_sdh(oc), "embedded track, cleaned".into())));
                    changed = true;
                } else {
                    chosen.push((w, false, Source::Keep(*sidx)));
                }
                continue;
            }
        }
        if let Some(i) = image_fallback {
            chosen.push((w, false, Source::Keep(i)));
            let text = match picked.take() {
                Some((cues, from, _)) => {
                    log.line(format!("{}: using {from}", w.name));
                    Some(cues)
                }
                None if embedded[i].pgs => {
                    log.line(format!("{}: no text subtitle found, so the pictures are read", w.name));
                    let other = if w.code == "sv" { texts.get("en").map(|v| v.as_slice()) } else { None };
                    read_well(&path, &all_pictures, &mut pictures, i, w, other, log).await
                }
                None => None,
            };
            match text {
                Some(c) => {
                    let saved = save_srt(s, &src, w, false, &c, log).await?;
                    // Older files of this language would be second copies.
                    for x in side.iter().filter(|x| !x.forced && x.path != saved && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
                        let _ = retire(s, &x.path, log).await;
                    }
                    texts.insert(w.code, c);
                }
                None => {
                    log.line(format!("{}: the pictures couldn't be read well enough, so they stay as they are", w.name));
                    unread = true;
                }
            }
            continue;
        }
        match picked {
            Some((cues, from, file)) => {
                if let Some(f) = file {
                    used_files.push(f);
                }
                // Other files of this language go too (duplicates).
                for x in side.iter().filter(|x| !x.forced && x.language.as_deref().and_then(lang_code) == Some(w.code)) {
                    if !used_files.contains(&x.path) {
                        used_files.push(x.path.clone());
                    }
                }
                log.line(format!("{}: using {from}", w.name));
                chosen.push((w, false, Source::New(cues, from)));
                changed = true;
            }
            None if sdh_pictures.is_some() => {
                log.line(format!("{}: the pictures couldn't be read well enough, so they stay as they are", w.name));
                chosen.extend(sdh_pictures.map(|i| (w, false, Source::Keep(i))));
                unread = true;
            }
            None => missing.push(w.name),
        }
    }

    // Titles and languages as they should be.
    for (w, _forced, src_) in &chosen {
        if let Source::Keep(i) = src_ {
            let want = w.name.to_string();
            if embedded[*i].title.as_deref() != Some(want.as_str()) {
                changed = true;
            }
        }
    }
    // Other languages inside the file are dropped (only English and Swedish stay).
    let others = embedded.iter().filter(|e| e.lang.is_none_or(|l| !LANGS.iter().any(|w| w.code == l))).count();
    if others > 0 {
        log.line(format!("{others} subtitle track(s) in other languages dropped"));
        changed = true;
    }
    if !changed {
        log.line(if all_pictures.is_empty() { "Nothing to change." } else { "Nothing to change in the film itself." });
        if !missing.is_empty() {
            log.line(format!("Still missing: {}", missing.join(", ")));
        }
        return Ok(if unread { "skipped" } else if missing.is_empty() { "done" } else { "missing" });
    }
    if chosen.is_empty() && embedded.is_empty() {
        log.line("Nothing found to add.");
        log.line(format!("Still missing: {}", missing.join(", ")));
        return Ok("missing");
    }

    // Two films' worth of room is needed: the new file, and the original
    // in the recycle bin when that is on another disk.
    let size = tokio::fs::metadata(&src).await.map(|m| m.len()).unwrap_or(0);
    room_for(s, &src, size).await?;

    // Write new subtitles next to the remux, then remux.
    let dir = src.parent().unwrap_or(Path::new("/"));
    let stem = src.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let tmp = dir.join(format!(".{stem}.subtitles.mkv"));
    let mut temps: Vec<PathBuf> = Vec::new();
    let mut args: Vec<String> = vec!["-nostdin".into(), "-v".into(), "error".into(), "-y".into(), "-i".into(), path.clone()];
    let mut maps: Vec<String> = vec!["-map".into(), "0:v".into(), "-map".into(), "0:a".into(), "-map".into(), "0:t?".into()];
    let mut meta: Vec<String> = Vec::new();
    // English full, English forced, Swedish full, Swedish forced.
    chosen.sort_by_key(|(w, forced, _)| (LANGS.iter().position(|x| x.code == w.code), *forced));
    let mut input = 1;
    for (out_i, (w, forced, source)) in chosen.iter().enumerate() {
        match source {
            Source::Keep(i) => {
                maps.push("-map".into());
                maps.push(format!("0:s:{i}"));
            }
            Source::New(cues, _) => {
                let f = std::env::temp_dir().join(format!("palantiri-sub-{}.srt", crate::unique()));
                tokio::fs::write(&f, write_srt(cues)).await?;
                args.push("-i".into());
                args.push(f.to_string_lossy().into());
                temps.push(f);
                maps.push("-map".into());
                maps.push(format!("{input}:0"));
                input += 1;
            }
        }
        let title = w.name.to_string();
        meta.extend([
            format!("-metadata:s:s:{out_i}"),
            format!("language={}", w.iso),
            format!("-metadata:s:s:{out_i}"),
            format!("title={title}"),
            format!("-disposition:s:{out_i}"),
            if *forced { "forced".into() } else { "0".into() },
        ]);
    }
    args.extend(maps);
    args.extend(["-map_metadata".into(), "0".into(), "-map_chapters".into(), "0".into(), "-c".into(), "copy".into()]);
    args.extend(meta);
    args.push(tmp.to_string_lossy().into());
    log.line("Writing the new file (subtitles only; video and audio copied)…");
    let out = ffmpeg().args(&args).kill_on_drop(true).output().await;
    for t in &temps {
        let _ = tokio::fs::remove_file(t).await;
    }
    let out = out?;
    if !out.status.success() {
        let _ = tokio::fs::remove_file(&tmp).await;
        anyhow::bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
    }
    log.line("Checking that video and audio are bit for bit the same…");
    let tmp_s = tmp.to_string_lossy().to_string();
    let (a, b) = tokio::join!(stream_hash(&path), stream_hash(&tmp_s));
    let (a, b) = (a?, b?);
    if a != b || a.is_empty() {
        let _ = tokio::fs::remove_file(&tmp).await;
        anyhow::bail!("video/audio hashes differ, the original was left alone");
    }
    log.line(format!("Hashes match ({} streams).", a.lines().count()));

    if crate::processing::stamp(&src).await != before {
        let _ = tokio::fs::remove_file(&tmp).await;
        anyhow::bail!("the film was replaced by another file meanwhile, so nothing was changed");
    }
    // Swap in. The original and the files that went in go to the recycle bin.
    let converted = crate::originals::conversion_of(s, kind, id, &path).await;
    let binned = retire(s, &src, log).await;
    if let Ok(Some(copy)) = &binned {
        crate::originals::note_copy(s, kind, id, copy, converted).await;
    }
    if let Err(e) = binned {
        // The original is still in place: don't leave a second film behind.
        if src.exists() {
            let _ = tokio::fs::remove_file(&tmp).await;
            for f in used_files.iter().filter(|f| f.to_string_lossy().contains(".replaced.")) {
                let _ = tokio::fs::remove_file(f).await;
            }
        }
        if is_full(&e) {
            FULL.store(true, Ordering::SeqCst);
            return Err(e.context("the recycle bin has no room for the original, so nothing was changed. Empty it first"));
        }
        return Err(e);
    }
    tokio::fs::rename(&tmp, &src).await?;
    for f in used_files {
        if f.exists() {
            let _ = retire(s, &f, log).await;
        }
    }
    crate::processing::mark_processed(s, &path).await;
    log.line("Saved.");
    if !missing.is_empty() {
        log.line(format!("Still missing: {}", missing.join(", ")));
        return Ok("missing");
    }
    Ok("done")
}

/// Above this share of misspelled words the pictures weren't read right.
/// (Clean subtitles with slang and made-up names come to about 3%.)
const BAD_READING: f64 = 0.06;

/// The text file that is shown instead of a picture track, unless the film
/// is newer than it (then its timing has to be checked again).
fn fresh_srt(src: &Path, side: &[crate::subtitles::Subtitle], code: &str, forced: bool) -> Option<PathBuf> {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let film = time(src)?;
    side.iter()
        .filter(|x| x.format == "srt" && x.forced == forced && !x.sdh && x.language.as_deref().and_then(lang_code) == Some(code))
        .find(|x| time(&x.path).is_some_and(|t| t >= film))
        .map(|x| x.path.clone())
}

/// Whether the fixer made this file itself, from the film's own pictures or
/// from a subtitle that lined up with the film.
async fn saved_here(s: &AppState, kind: &str, id: i64, file: &Path) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM subtitle_fixes WHERE kind = ? AND item_id = ? AND instr(log, 'saved as ' || ? || ' (') > 0)")
        .bind(kind)
        .bind(id)
        .bind(file.to_string_lossy().into_owned())
        .fetch_one(&s.db)
        .await
}

/// So many lines are needed to time another subtitle against them.
const ENOUGH_LINES: usize = 50;

/// After the stamp of what was tried against another language's lines.
const BY_LINES: &str = "|lines";

/// The text files that are shown instead of picture tracks, where the fixer
/// made them itself: only then is their timing known to be right.
async fn saved_lines(s: &AppState, kind: &str, id: i64, src: &Path, side: &[crate::subtitles::Subtitle], embedded: &[Stream]) -> sqlx::Result<std::collections::HashMap<&'static str, Vec<Cue>>> {
    let mut out = std::collections::HashMap::new();
    for w in LANGS.iter().filter(|w| embedded.iter().any(|e| e.lang == Some(w.code) && e.image && !e.forced && !e.sdh)) {
        let Some(f) = fresh_srt(src, side, w.code, false) else { continue };
        if saved_here(s, kind, id, &f).await? {
            if let Ok(c) = read_subtitle(&f.to_string_lossy(), None).await {
                out.insert(w.code, c);
            }
        }
    }
    Ok(out)
}

/// Whether there are lines of the other language to time this one against.
fn has_lines(texts: &std::collections::HashMap<&str, Vec<Cue>>, embedded: &[Stream], code: &str) -> bool {
    LANGS.iter().any(|o| o.code != code && texts.get(o.code).is_some_and(|c| c.len() >= ENOUGH_LINES))
        || embedded.iter().any(|e| e.lang.is_some_and(|l| l != code) && !e.image && !e.forced)
}

/// What was downloaded for this very file and didn't fit. What didn't fit
/// the sound may still fit another language's lines, once there are some.
async fn tried_before(s: &AppState, kind: &str, id: i64, stamp: Option<&str>, by_lines: bool) -> sqlx::Result<std::collections::HashSet<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT file_id FROM subtitle_tried WHERE kind = ?1 AND item_id = ?2 AND (stamp = ?3 || ?4 OR (NOT ?5 AND stamp = ?3))")
        .bind(kind)
        .bind(id)
        .bind(stamp)
        .bind(BY_LINES)
        .bind(by_lines)
        .fetch_all(&s.db)
        .await?;
    Ok(ids.into_iter().collect())
}

/// The text of a picture track; None (and why in the log) when it can't be read.
async fn read_pictures(path: &str, all: &[usize], taken: &mut Option<crate::ocr::Pictures>, track: usize, w: &Want, log: &mut Log) -> Option<Vec<Cue>> {
    if taken.is_none() {
        log.line("Taking the picture subtitles out of the film…");
        match crate::ocr::Pictures::take(path, all).await {
            Ok(p) => *taken = Some(p),
            Err(e) => {
                log.line(format!("{}: {e:#}", w.name));
                return None;
            }
        }
    }
    match taken.as_ref()?.read(track, w.code).await {
        Ok(c) => Some(c),
        Err(e) => {
            log.line(format!("{}: {e:#}", w.name));
            None
        }
    }
}

/// A whole picture track as clean text; None when it reads too badly.
async fn read_well(path: &str, all: &[usize], taken: &mut Option<crate::ocr::Pictures>, track: usize, w: &Want, other: Option<&[Cue]>, log: &mut Log) -> Option<Vec<Cue>> {
    let c = clean_sdh(&read_pictures(path, all, taken, track, w, log).await?);
    let q = crate::subquality::check(&c, w.code, other).await;
    log.line(format!(
        "{}: {} lines read, {:.1}% of {} words misspelled{}",
        w.name,
        c.len(),
        100.0 * q.spelling_ratio(),
        q.words,
        if q.examples.is_empty() { String::new() } else { format!(" ({})", q.examples.join(", ")) },
    ));
    (!c.is_empty() && !q.wrong_language(w.code) && q.spelling_ratio() <= BAD_READING).then_some(c)
}

/// Saves a subtitle next to the film: "Film.en.srt", "Film.sv.forced.srt".
async fn save_srt(s: &AppState, src: &Path, w: &Want, forced: bool, cues: &[Cue], log: &mut Log) -> anyhow::Result<PathBuf> {
    let stem = src.file_stem().unwrap_or_default().to_string_lossy();
    let f = src.with_file_name(format!("{stem}.{}{}.srt", w.code, if forced { ".forced" } else { "" }));
    // Another subtitle already has that name: it goes to the recycle bin.
    let text = write_srt(cues);
    if tokio::fs::read(&f).await.is_ok_and(|old| old != text.as_bytes()) {
        retire(s, &f, log).await?;
    }
    // Whole or not at all: a full disk must not leave half a subtitle.
    let part = src.with_file_name(format!(".{stem}.{}.part", w.code));
    let done = async {
        tokio::fs::write(&part, text).await?;
        tokio::fs::rename(&part, &f).await
    }
    .await;
    if let Err(e) = done {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(anyhow::Error::from(e).context(format!("couldn't save {}", f.display())));
    }
    log.line(format!("{}{}: saved as {} (the film itself is untouched)", w.name, if forced { " (Forced)" } else { "" }, f.display()));
    Ok(f)
}

/// Whether something failed because a disk (or an Unraid share) is full.
fn is_full(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull))
}

/// Set when a fix failed for lack of room: the run then only does what
/// needs no new copy of a film.
static FULL: AtomicBool = AtomicBool::new(false);

/// Room for the new file next to the film, and for the original in the
/// recycle bin when that is on another disk. Nothing is started otherwise.
async fn room_for(s: &AppState, src: &Path, size: u64) -> anyhow::Result<()> {
    if let Some(why) = crate::processing::no_room(s, src, size + 500_000_000).await {
        FULL.store(true, Ordering::SeqCst);
        anyhow::bail!("{why}");
    }
    Ok(())
}

/// Removes the second copies that failed fixes left next to their films
/// (".<film>.subtitles.mkv"), where the film itself is there and whole.
async fn clear_leftovers(s: &AppState) {
    let paths: Vec<(String,)> = sqlx::query_as("SELECT path FROM movies WHERE missing = 0 UNION SELECT path FROM episodes WHERE missing = 0")
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
    let (n, bytes) = tokio::task::spawn_blocking(move || {
        let (mut n, mut bytes) = (0, 0u64);
        for (path,) in paths {
            let p = Path::new(&path);
            let (Some(dir), Some(stem)) = (p.parent(), p.file_stem()) else { continue };
            let left = dir.join(format!(".{}.subtitles.mkv", stem.to_string_lossy()));
            let (Ok(l), Ok(film)) = (std::fs::metadata(&left), std::fs::metadata(p)) else { continue };
            // The same film but for its subtitles: about the same size.
            if film.len() as f64 > l.len() as f64 * 0.9 && std::fs::remove_file(&left).is_ok() {
                n += 1;
                bytes += l.len();
            }
        }
        (n, bytes)
    })
    .await
    .unwrap_or_default();
    if n > 0 {
        crate::activity::log(&s.db, "subtitles", format!("Removed {n} leftover copies from failed subtitle fixes ({:.0} GB).", bytes as f64 / 1e9)).await;
    }
}

/// MD5 of each video and audio stream's packets.
async fn stream_hash(path: &str) -> anyhow::Result<String> {
    let out = ffmpeg()
        .args(["-nostdin", "-v", "error", "-i", path, "-map", "0:v", "-map", "0:a", "-c", "copy", "-f", "streamhash", "-hash", "md5", "-"])
        .kill_on_drop(true)
        .output()
        .await?;
    anyhow::ensure!(out.status.success(), "ffmpeg couldn't hash {path}");
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// To the recycle bin, or deleted if there is none. Says where it is now.
async fn retire(s: &AppState, f: &Path, log: &mut Log) -> anyhow::Result<Option<PathBuf>> {
    let Some(bin) = &s.config.recycle_dir else {
        tokio::fs::remove_file(f).await?;
        log.line(format!("Deleted {} (no recycle bin set)", f.display()));
        return Ok(None);
    };
    tokio::fs::create_dir_all(bin).await?;
    let name = f.file_name().unwrap_or_default().to_string_lossy();
    let t = now().replace([':', '-'], "");
    let dest = bin.join(format!("{}.{name}", &t[..15.min(t.len())]));
    if tokio::fs::rename(f, &dest).await.is_err() {
        crate::processing::copy_whole(f, &dest).await?;
        tokio::fs::remove_file(f).await?;
    }
    log.line(format!("Moved {} to the recycle bin", f.display()));
    Ok(Some(dest))
}

// ---------------------------------------------------------------- API

async fn run_fix(s: &AppState, kind: &str, id: i64) -> &'static str {
    let _g = LOCK.lock().await;
    let path: Option<(String,)> = sqlx::query_as(if kind == "movie" {
        "SELECT path FROM movies WHERE id = ?"
    } else {
        "SELECT path FROM episodes WHERE id = ?"
    })
    .bind(id)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    let row = sqlx::query_scalar::<_, i64>(
        "INSERT INTO subtitle_fixes (kind, item_id, path, status, log, started_at) VALUES (?, ?, ?, 'running', '', ?) RETURNING id",
    )
    .bind(kind)
    .bind(id)
    .bind(path.as_ref().map(|p| p.0.clone()).unwrap_or_default())
    .bind(now())
    .fetch_one(&s.db)
    .await;
    let fixed_path = path.map(|p| p.0);
    let o = fix(s, kind, id, row.as_ref().ok().copied()).await;
    if let Ok(row) = row {
        let _ = sqlx::query("UPDATE subtitle_fixes SET status = ?, log = ?, finished_at = ? WHERE id = ?")
            .bind(o.status)
            .bind(o.log.join("\n"))
            .bind(now())
            .bind(row)
            .execute(&s.db)
            .await;
    }
    if let Some(p) = &fixed_path {
        let _ = crate::subcheck::check_one(s, kind, p, id).await;
        let name = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let what = match o.status {
            "done" => "Subtitles fixed in",
            "failed" => "Fixing subtitles failed for",
            _ => "",
        };
        if !what.is_empty() {
            crate::activity::log(&s.db, "subtitles", format!("{what} {name}.")).await;
        }
    }
    crate::activity::changed("subtitles");
    o.status
}

/// For a file that has just come into the library (prepare.rs).
pub(crate) async fn fix_new(s: &AppState, kind: &str, id: i64) -> &'static str {
    if !ALL_RUNNING.load(Ordering::SeqCst) {
        NO_DOWNLOADS.store(false, Ordering::SeqCst);
    }
    run_fix(s, kind, id).await
}

/// Once a day: is there something new on OpenSubtitles for the films and
/// episodes that still have no English or no Swedish subtitles?
pub async fn search_forever(s: AppState) {
    let mark = s.config.data_dir.join("subtitle-search");
    // The library and the subtitle check settle first.
    tokio::time::sleep(std::time::Duration::from_secs(10 * 60)).await;
    loop {
        // Kept on disk: a restart isn't a new day.
        let age = tokio::fs::metadata(&mark).await.and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        let due = age.is_none_or(|a| a >= std::time::Duration::from_secs(24 * 3600));
        if due && !ALL_RUNNING.load(Ordering::SeqCst) {
            if let Some(o) = Os::from_env() {
                match search_missing(&s, o).await {
                    Ok(n) => {
                        tracing::info!("daily subtitle search: {n} tried");
                        let _ = tokio::fs::write(&mark, b"").await;
                    }
                    // Again in an hour.
                    Err(e) => tracing::warn!("daily subtitle search: {e:#}"),
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

/// The languages an item lacks, from its check and its last fix.
fn lacking(problems: &str, log: Option<&str>) -> Vec<&'static Want> {
    let line = log.and_then(|l| l.lines().rev().find_map(|l| l.split_once("Still missing: "))).map(|x| x.1).unwrap_or_default();
    LANGS
        .iter()
        .filter(|w| line.contains(w.name) || problems.contains(&format!("No {} subtitle", w.name)) || problems.contains(&format!("Only an SDH {} subtitle", w.name)))
        .collect()
}

/// Looks for each of them, and runs the fix where there is one that wasn't
/// tried yet. Searching costs nothing; downloads are counted, and a fifth of
/// the day's is left for new films. Returns how many were run.
async fn search_missing(s: &AppState, mut o: Os) -> anyhow::Result<usize> {
    let rows: Vec<(String, i64, String, String, Option<String>)> = sqlx::query_as(
        "SELECT CASE c.kind WHEN 'movie' THEN 'movie' ELSE 'episode' END AS k, c.item_id, c.path, c.problems, \
           CASE f.status WHEN 'missing' THEN f.log END \
         FROM subtitle_checks c LEFT JOIN subtitle_fixes f ON f.id = \
           (SELECT MAX(x.id) FROM subtitle_fixes x WHERE x.path = c.path AND x.status IN ('done', 'missing')) \
         WHERE (c.status = 'missing' OR f.status = 'missing') AND lower(c.path) LIKE '%.mkv' \
           AND NOT EXISTS (SELECT 1 FROM preparing p WHERE p.item_id = c.item_id AND p.done = 0 \
             AND p.kind = CASE c.kind WHEN 'movie' THEN 'movie' ELSE 'episode' END) \
         ORDER BY c.item_id DESC",
    )
    .fetch_all(&s.db)
    .await?;
    if rows.is_empty() {
        return Ok(0);
    }
    if let Err(e) = o.login().await {
        tracing::warn!("daily subtitle search: {e:#}");
    }
    let mut run = 0;
    for (kind, id, path, problems, log) in rows {
        if ALL_RUNNING.load(Ordering::SeqCst) || crate::processing::is_waiting(s, &path).await? {
            continue;
        }
        let Ok((_, query)) = item(s, &kind, id).await else { continue };
        if query.is_empty() {
            continue;
        }
        let stamp = crate::processing::stamp(Path::new(&path)).await;
        let src = Path::new(&path);
        let embedded = streams(&path).await;
        let texts = saved_lines(s, &kind, id, src, &crate::subtitles::find(src), &embedded).await?;
        let mut new = false;
        for w in lacking(&problems, log.as_deref()) {
            let tried = tried_before(s, &kind, id, stamp.as_deref(), has_lines(&texts, &embedded, w.code)).await?;
            new |= o.search_for(&path, &query, w.code).await?.iter().any(|f| !tried.contains(&f.file_id));
            // They allow a handful of questions a second.
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
        if !new {
            continue;
        }
        match o.left().await {
            Some((left, day)) if left <= (day / 5).max(10) => break,
            // Unknown, so few: one film a day.
            None if run > 0 => break,
            _ => {}
        }
        fix_new(s, &kind, id).await;
        run += 1;
    }
    Ok(run)
}

async fn fix_one(
    State(s): State<AppState>,
    _: AdminUser,
    AxPath((kind, id)): AxPath<(String, i64)>,
) -> Result<StatusCode, ApiError> {
    let kind = if kind == "movie" { "movie" } else { "episode" };
    if !ALL_RUNNING.load(Ordering::SeqCst) {
        NO_DOWNLOADS.store(false, Ordering::SeqCst);
    }
    tokio::spawn(async move {
        run_fix(&s, kind, id).await;
    });
    Ok(StatusCode::ACCEPTED)
}

/// Every video the check flagged, one at a time.
#[derive(serde::Deserialize)]
struct AllQ {
    /// Also files that already follow the rules: their text is checked
    /// (sound descriptions, spelling, translation, SRT).
    #[serde(default)]
    all: bool,
}

async fn fix_all(State(s): State<AppState>, _: AdminUser, axum::extract::Query(q): axum::extract::Query<AllQ>) -> Result<StatusCode, ApiError> {
    start_all(s, q.all);
    Ok(StatusCode::ACCEPTED)
}

/// Kept while a "fix everything" run goes on ("all" or "some"), so a
/// restart (a Force update) carries on with it.
fn run_marker(s: &AppState) -> std::path::PathBuf {
    s.config.data_dir.join("subtitle-run")
}

/// Goes through every file (or only those that break the rules), one at a
/// time. Files cleaned in the last two days are skipped, so a run that was
/// stopped or restarted carries on where it was.
fn start_all(s: AppState, all: bool) {
    if ALL_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    FULL.store(false, Ordering::SeqCst);
    NO_DOWNLOADS.store(false, Ordering::SeqCst);
    let _ = std::fs::write(run_marker(&s), if all { "all" } else { "some" });
    tokio::spawn(async move {
        let since = (time::OffsetDateTime::now_utc() - time::Duration::days(2))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        let items: Vec<(String, i64, bool)> = sqlx::query_as(if all {
            "SELECT kind, item_id, problems LIKE '%is pictures, not text%' FROM subtitle_checks c \
             WHERE NOT EXISTS (SELECT 1 FROM subtitle_fixes f WHERE f.item_id = c.item_id \
               AND f.kind = CASE c.kind WHEN 'movie' THEN 'movie' ELSE 'episode' END \
               AND f.status IN ('done', 'skipped', 'missing') AND f.started_at >= ? \
               AND f.log NOT LIKE '%so the picture track stays%') \
             ORDER BY CASE status WHEN 'embed' THEN 0 WHEN 'problem' THEN 1 WHEN 'ok' THEN 3 ELSE 2 END, path"
        } else {
            "SELECT kind, item_id, problems LIKE '%is pictures, not text%' FROM subtitle_checks c WHERE status != 'ok' \
             AND NOT EXISTS (SELECT 1 FROM subtitle_fixes f WHERE f.item_id = c.item_id \
               AND f.kind = CASE c.kind WHEN 'movie' THEN 'movie' ELSE 'episode' END \
               AND f.status IN ('done', 'skipped', 'missing') AND f.started_at >= ? \
               AND f.log NOT LIKE '%so the picture track stays%') \
             ORDER BY CASE status WHEN 'embed' THEN 0 WHEN 'problem' THEN 1 ELSE 2 END, path"
        })
        .bind(&since)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
        let mut full = false;
        for (kind, id, pictures) in items {
            if STOP.load(Ordering::SeqCst) {
                break;
            }
            // Without room every new copy of a film fails the same way, but
            // pictures turned into text only need a small file.
            if full && !pictures {
                continue;
            }
            let kind = if kind == "movie" { "movie" } else { "episode" };
            run_fix(&s, kind, id).await;
            if FULL.swap(false, Ordering::SeqCst) && !full {
                full = true;
                crate::activity::alert(&s.db, "subtitles", "The recycle bin is full, so the subtitle run only does the films that need no new copy. Empty the recycle bin, then start it again.").await;
            }
        }
        let _ = std::fs::remove_file(run_marker(&s));
        ALL_RUNNING.store(false, Ordering::SeqCst);
    });
}

async fn fix_stop(State(s): State<AppState>, _: AdminUser) -> StatusCode {
    STOP.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_file(run_marker(&s));
    StatusCode::NO_CONTENT
}

#[derive(Serialize)]
struct FixRow {
    id: i64,
    kind: String,
    item_id: i64,
    path: String,
    status: String,
    log: String,
    started_at: String,
    finished_at: Option<String>,
}

#[derive(Serialize)]
struct Fixes {
    all_running: bool,
    opensubtitles: bool,
    items: Vec<FixRow>,
}

async fn fixes(State(s): State<AppState>, _: AdminUser) -> Result<Json<Fixes>, ApiError> {
    let rows: Vec<(i64, String, i64, String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, kind, item_id, path, status, log, started_at, finished_at FROM subtitle_fixes ORDER BY id DESC LIMIT 100",
    )
    .fetch_all(&s.db)
    .await?;
    Ok(Json(Fixes {
        all_running: ALL_RUNNING.load(Ordering::SeqCst),
        opensubtitles: std::env::var("OPENSUBTITLES_API_KEY").is_ok_and(|k| !k.trim().is_empty()),
        items: rows
            .into_iter()
            .map(|(id, kind, item_id, path, status, log, started_at, finished_at)| FixRow {
                id,
                kind,
                item_id,
                path,
                status,
                log,
                started_at,
                finished_at,
            })
            .collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(n: usize, seed: u64) -> Vec<Cue> {
        let mut x = seed;
        let mut t = 5000i64;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let gap = 500 + (x >> 33) as i64 % 6000;
                let len = 800 + (x >> 20) as i64 % 3500;
                t += gap;
                let c = Cue { start: t, end: t + len, text: "Hej".into() };
                t += len;
                c
            })
            .collect()
    }

    #[test]
    fn srt_round_trip() {
        let s = "\u{feff}1\r\n00:00:01,500 --> 00:00:03,000\r\nHello\r\nthere\r\n\r\n2\r\n00:01:00.000 --> 00:01:02,250 X1:0\r\n<i>Bye</i>\r\n";
        let c = parse_srt(s);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].start, 1500);
        assert_eq!(c[0].text, "Hello\nthere");
        assert_eq!(c[1].end, 62250);
        assert_eq!(parse_srt(&write_srt(&c)), c);
    }

    #[test]
    fn sdh_cleaned() {
        let c = vec![
            Cue { start: 0, end: 1, text: "[DOOR CREAKS]".into() },
            Cue { start: 1, end: 2, text: "JOHN: Where are you?\n(sighs) Here.".into() },
            Cue { start: 2, end: 3, text: "♪ La la la ♪".into() },
            Cue { start: 3, end: 4, text: "- MARY: Hi.\n- Hello.".into() },
        ];
        let o = clean_sdh(&c);
        assert_eq!(o.len(), 3);
        assert_eq!(o[0].text, "Where are you?\nHere.");
        assert_eq!(o[1].text, "♪ La la la ♪");
        assert_eq!(o[2].text, "- Hi.\n- Hello.");
    }

    #[test]
    fn sync_found() {
        let truth = cues(400, 7);
        let frames = (truth.last().unwrap().end / FRAME + 2000) as usize;
        // Speech that is noisy: the reference has holes and extra bits.
        let mut reference = cue_signal(&truth, frames);
        for (i, r) in reference.iter_mut().enumerate() {
            if i % 7 == 0 {
                *r = 1.0 - *r;
            }
        }
        // In sync.
        let s = find_sync(&truth, &reference).unwrap();
        assert!(s.offset.abs() <= 100 && s.scale == 1.0, "{s:?}");
        assert!(s.score > MIN_SCORE);
        // 3.4 s late.
        let late: Vec<Cue> = truth.iter().map(|c| Cue { start: c.start + 3400, end: c.end + 3400, text: c.text.clone() }).collect();
        let s = find_sync(&late, &reference).unwrap();
        assert!((s.offset + 3400).abs() <= 100, "{s:?}");
        // Made for 25 fps (PAL), running fast, and early.
        let pal: Vec<Cue> = truth
            .iter()
            .map(|c| Cue {
                start: (c.start as f64 * 23.976 / 25.0) as i64 - 1000,
                end: (c.end as f64 * 23.976 / 25.0) as i64 - 1000,
                text: c.text.clone(),
            })
            .collect();
        let s = find_sync(&pal, &reference).unwrap();
        assert!((s.scale - 25.0 / 23.976).abs() < 1e-6, "{s:?}");
        let fixed = apply_sync(&pal, s);
        assert!((fixed[200].start - truth[200].start).abs() <= 250, "{} vs {}", fixed[200].start, truth[200].start);
        // A subtitle for something else doesn't fit.
        let other = cues(400, 99);
        let s = find_sync(&other, &reference).unwrap();
        assert!(s.score < MIN_SCORE, "{s:?}");
    }
}

/// ffmpeg at low CPU and disk priority, so playback and the web page stay
/// quick while a fix reads a whole film.
pub(crate) fn ffmpeg() -> Command {
    static NICE: LazyLock<bool> = LazyLock::new(|| {
        std::process::Command::new("ionice").arg("--version").output().is_ok()
            && std::process::Command::new("nice").arg("--version").output().is_ok()
    });
    if *NICE {
        let mut c = Command::new("nice");
        c.args(["-n", "15", "ionice", "-c", "2", "-n", "7", "ffmpeg"]);
        c
    } else {
        Command::new("ffmpeg")
    }
}

/// A restart (e.g. a container update) stops a running fix: mark it as
/// interrupted, and remove its half-written file. The original was never
/// touched before the hash check, so nothing is lost.
pub async fn after_restart(s: &AppState) {
    clear_leftovers(s).await;
    // A run that a restart cut off goes on by itself (a minute later, once
    // the library and the subtitle check have settled).
    if let Ok(kind) = std::fs::read_to_string(run_marker(s)) {
        let s2 = s.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            // Stopped by the Admin in the meantime.
            if !run_marker(&s2).exists() {
                return;
            }
            tracing::info!("subtitle run: carrying on after the restart");
            start_all(s2, kind.trim() == "all");
        });
    }
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, path, log FROM subtitle_fixes WHERE status = 'running'")
            .fetch_all(&s.db)
            .await
            .unwrap_or_default();
    for (id, path, log) in rows {
        let p = Path::new(&path);
        if let (Some(dir), Some(stem)) = (p.parent(), p.file_stem()) {
            let tmp = dir.join(format!(".{}.subtitles.mkv", stem.to_string_lossy()));
            // Cut off between the original going to the recycle bin and the
            // checked new file taking its place: then it is the film.
            if log.contains("Hashes match") && matches!(tokio::fs::try_exists(p).await, Ok(false)) {
                let _ = tokio::fs::rename(&tmp, p).await;
            } else {
                let _ = tokio::fs::remove_file(&tmp).await;
            }
        }
        let _ = sqlx::query("UPDATE subtitle_fixes SET status = 'failed', log = ?, finished_at = ? WHERE id = ?")
            .bind(format!("{log}\nStopped: the server restarted. The file was left as it was; press Fix to run it again."))
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await;
    }
}
