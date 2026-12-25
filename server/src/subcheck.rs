//! The subtitle rules, checked per video:
//!
//! 1. exactly one English and one Swedish subtitle (not counting forced),
//! 2. no SDH,
//! 3. a language that is embedded gets no extra file next to it,
//! 4. (synced and spelled right: checked in a later step),
//! 5. in the end everything is embedded and named "English" / "Swedish",
//! 6. (video and audio are never re-encoded: the remux step's job).
//!
//! Checks run after each library scan, only for videos whose file or
//! subtitle files changed since the last check.

use std::path::Path;

use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::{AppState, auth::AdminUser, now};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/subtitles", get(list))
        .route("/api/admin/subtitles/check", post(check_all))
}

/// The two languages every video needs.
const WANTED: [(&str, &str); 2] = [("en", "English"), ("sv", "Swedish")];

/// "eng", "en", "English", "en-US" … → "en"; Swedish → "sv"; else None.
pub fn lang_code(tag: &str) -> Option<&'static str> {
    let t = tag.trim().to_ascii_lowercase();
    let t = t.split(['-', '_']).next().unwrap_or_default();
    match t {
        "en" | "eng" | "english" => Some("en"),
        "sv" | "swe" | "swedish" | "svenska" => Some("sv"),
        _ => None,
    }
}

/// Track titles that mean SDH: "English SDH", "Hearing Impaired", "CC".
pub fn sdh_title(title: &str) -> bool {
    let t = title.to_ascii_lowercase();
    t.contains("sdh")
        || t.contains("hearing")
        || t.contains("deaf")
        || t.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "cc" || w == "hi")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Track {
    /// "en", "sv", or the tag as found ("fre", "und" …).
    pub language: Option<String>,
    pub forced: bool,
    pub sdh: bool,
    pub embedded: bool,
    /// A picture track (PGS, VobSub): can only become text through OCR.
    pub image: bool,
    /// SRT, what every device can show. (False in checks from before this.)
    #[serde(default)]
    pub srt: bool,
    pub title: Option<String>,
    /// File name for side files.
    pub file: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Verdict {
    pub status: &'static str,
    pub problems: Vec<String>,
}

/// Applies the rules to one video's tracks.
pub fn judge(tracks: &[Track]) -> Verdict {
    let mut missing = Vec::new();
    let mut problems = Vec::new();
    let mut embed = Vec::new();
    for (code, name) in WANTED {
        let of_lang: Vec<&Track> = tracks
            .iter()
            .filter(|t| t.language.as_deref().and_then(lang_code) == Some(code))
            .collect();
        let full: Vec<&&Track> = of_lang.iter().filter(|t| !t.forced && !t.sdh).collect();
        let sdh: Vec<&&Track> = of_lang.iter().filter(|t| t.sdh).collect();
        let inside: Vec<&&Track> = full.iter().filter(|t| t.embedded).copied().collect();
        let outside: Vec<&&Track> = full.iter().filter(|t| !t.embedded).copied().collect();
        if full.is_empty() {
            missing.push(if sdh.is_empty() {
                format!("No {name} subtitle")
            } else {
                format!("Only an SDH {name} subtitle")
            });
        }
        if !sdh.is_empty() {
            problems.push(format!("SDH {name} subtitle to remove or clean"));
        }
        // A picture track with an SRT file next to it is as it should be:
        // the text is shown, and the film needed no new copy.
        let pictures = !inside.is_empty() && inside.iter().all(|t| t.image);
        if pictures {
            if !outside.iter().any(|t| t.srt) {
                embed.push(format!("Embedded {name} track is pictures, not text"));
            }
        }
        let styled = inside.iter().any(|t| !t.image && !t.srt);
        if styled {
            embed.push(format!("Embedded {name} track isn't SRT"));
        }
        if of_lang.iter().any(|t| t.embedded && t.forced && !t.sdh && t.image) && !of_lang.iter().any(|t| !t.embedded && t.forced && t.srt) {
            embed.push(format!("Embedded forced {name} track is pictures, not text"));
        }
        if !inside.is_empty() && !outside.is_empty() && !pictures {
            problems.push(format!("{name} file next to an embedded {name} track"));
        } else if inside.len() > 1 {
            problems.push(format!("{} embedded {name} tracks", inside.len()));
        } else if outside.len() > 1 {
            problems.push(format!("{} {name} files", outside.len()));
        }
        if inside.is_empty() && !outside.is_empty() {
            embed.push(format!("{name} is a file, not embedded yet"));
        }
        for t in inside.iter().chain(
            of_lang
                .iter()
                .filter(|t| t.embedded && t.forced && !t.sdh)
                .collect::<Vec<_>>()
                .iter(),
        ) {
            // Forced ones too: only ever "English" or "Swedish".
            let want = name.to_string();
            if t.title.as_deref() != Some(want.as_str()) {
                embed.push(format!(
                    "Embedded {name} track is named {:?}, not {want:?}",
                    t.title.as_deref().unwrap_or("")
                ));
            }
        }
    }
    let status = if !missing.is_empty() {
        "missing"
    } else if !problems.is_empty() {
        "problem"
    } else if !embed.is_empty() {
        "embed"
    } else {
        "ok"
    };
    let mut all = missing;
    all.extend(problems);
    all.extend(embed);
    Verdict {
        status,
        problems: all,
    }
}

/// The tracks of one video: in the file, then side files.
pub async fn tracks_of(path: &str) -> Vec<Track> {
    let mut out: Vec<Track> = crate::media::embedded_subtitles(path)
        .await
        .into_iter()
        .map(|s| {
            let title = s.tags.get("title").cloned();
            let lt = title.as_deref().map(str::to_ascii_lowercase);
            Track {
                language: s.tags.get("language").map(|l| {
                    lang_code(l)
                        .map(str::to_string)
                        .unwrap_or_else(|| l.clone())
                }),
                forced: s.disposition.forced == 1
                    || lt.as_deref().is_some_and(|t| t.contains("forced")),
                sdh: s.disposition.hearing_impaired == 1 || title.as_deref().is_some_and(sdh_title),
                embedded: true,
                image: matches!(
                    s.codec_name.as_deref(),
                    Some("hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
                ),
                srt: s.codec_name.as_deref() == Some("subrip"),
                title,
                file: None,
            }
        })
        .collect();
    for s in crate::subtitles::find(Path::new(path)) {
        out.push(Track {
            language: s
                .language
                .map(|l| lang_code(&l).map(str::to_string).unwrap_or(l)),
            forced: s.forced,
            sdh: s.sdh,
            embedded: false,
            image: matches!(s.format.as_str(), "sub" | "idx" | "sup"),
            srt: s.format == "srt",
            title: None,
            file: s.path.file_name().map(|n| n.to_string_lossy().into_owned()),
        });
    }
    out
}

/// Modification times of the video and its side files: when this
/// changes, the video is checked again.
fn stamp(path: &str) -> String {
    let mtime = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    };
    // The number goes up when the rules change, so everything is checked again.
    let mut parts = vec!["2".to_string(), format!("{}", mtime(Path::new(path)))];
    for s in crate::subtitles::find(Path::new(path)) {
        parts.push(format!(
            "{}:{}",
            s.path.file_name().unwrap_or_default().to_string_lossy(),
            mtime(&s.path)
        ));
    }
    parts.join("|")
}

/// Checks every video that is new or changed (or all, with `force`).
/// One at a time, so it never competes with playback for the disks.
pub async fn run(s: &AppState, force: bool) -> anyhow::Result<usize> {
    let _guard = s.subcheck_lock.lock().await;
    let videos: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT 'movie', path, id FROM movies WHERE missing = 0 \
         UNION ALL SELECT 'episode', path, id FROM episodes WHERE missing = 0",
    )
    .fetch_all(&s.db)
    .await?;
    let known: std::collections::HashMap<String, String> =
        sqlx::query_as::<_, (String, String)>("SELECT path, stamp FROM subtitle_checks")
            .fetch_all(&s.db)
            .await?
            .into_iter()
            .collect();
    let mut checked = 0;
    for (kind, path, id) in &videos {
        let p = path.clone();
        let st = tokio::task::spawn_blocking(move || stamp(&p)).await?;
        if !force && known.get(path) == Some(&st) {
            continue;
        }
        save_check(s, kind, path, *id, &st).await?;
        checked += 1;
    }
    // Videos that are gone.
    sqlx::query(
        "DELETE FROM subtitle_checks WHERE path NOT IN \
         (SELECT path FROM movies WHERE missing = 0 UNION SELECT path FROM episodes WHERE missing = 0)",
    )
    .execute(&s.db)
    .await?;
    if checked > 0 {
        tracing::info!("subtitle check: {checked} videos checked");
    }
    Ok(checked)
}

/// Checks one video again (after its subtitles were fixed).
pub async fn check_one(s: &AppState, kind: &str, path: &str, id: i64) -> anyhow::Result<()> {
    let p = path.to_string();
    let st = tokio::task::spawn_blocking(move || stamp(&p)).await?;
    save_check(s, kind, path, id, &st).await
}

async fn save_check(s: &AppState, kind: &str, path: &str, id: i64, st: &str) -> anyhow::Result<()> {
        let tracks = tracks_of(path).await;
        let v = judge(&tracks);
        sqlx::query(
            "INSERT INTO subtitle_checks (path, kind, item_id, stamp, checked_at, status, problems, tracks) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(path) DO UPDATE SET kind = excluded.kind, \
             item_id = excluded.item_id, stamp = excluded.stamp, checked_at = excluded.checked_at, \
             status = excluded.status, problems = excluded.problems, tracks = excluded.tracks",
        )
        .bind(path)
        .bind(kind)
        .bind(id)
        .bind(&st)
        .bind(now())
        .bind(v.status)
        .bind(serde_json::to_string(&v.problems)?)
        .bind(serde_json::to_string(&tracks)?)
        .execute(&s.db)
        .await?;
    Ok(())
}

/// Starts a check in the background (after a scan or on request).
pub fn spawn(s: &AppState, force: bool) {
    let s = s.clone();
    tokio::spawn(async move {
        if let Err(e) = run(&s, force).await {
            tracing::warn!("subtitle check failed: {e:#}");
        }
    });
}

#[derive(Serialize, Default)]
struct Counts {
    ok: i64,
    embed: i64,
    missing: i64,
    problem: i64,
    /// Videos not checked yet.
    waiting: i64,
}

#[derive(Serialize)]
struct Item {
    kind: String,
    id: i64,
    title: String,
    status: String,
    problems: Vec<String>,
    tracks: Vec<Track>,
    checked_at: String,
    poster_url: Option<String>,
}

#[derive(Serialize)]
struct Overview {
    counts: Counts,
    running: bool,
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct ListQuery {
    status: Option<String>,
}

async fn list(
    State(s): State<AppState>,
    _: AdminUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<Overview>, ApiError> {
    let mut counts = Counts::default();
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, COUNT(*) FROM subtitle_checks GROUP BY status")
            .fetch_all(&s.db)
            .await?;
    for (st, n) in rows {
        match st.as_str() {
            "ok" => counts.ok = n,
            "embed" => counts.embed = n,
            "missing" => counts.missing = n,
            _ => counts.problem += n,
        }
    }
    let (total,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM movies WHERE missing = 0) + (SELECT COUNT(*) FROM episodes WHERE missing = 0)",
    )
    .fetch_one(&s.db)
    .await?;
    counts.waiting = (total - counts.ok - counts.embed - counts.missing - counts.problem).max(0);
    let want = q.status.unwrap_or_else(|| "attention".into());
    let filter = match want.as_str() {
        "ok" => "c.status = 'ok'",
        "embed" => "c.status = 'embed'",
        "missing" => "c.status = 'missing'",
        "problem" => "c.status = 'problem'",
        _ => "c.status != 'ok'",
    };
    let rows: Vec<(String, i64, String, String, String, String, String, Option<String>)> = sqlx::query_as(&format!(
        "SELECT c.kind, c.item_id, \
           CASE c.kind WHEN 'movie' THEN (SELECT m.title || COALESCE(' (' || m.year || ')', '') FROM movies m WHERE m.id = c.item_id) \
             ELSE (SELECT sh.title || ' · S' || printf('%02d', e.season) || 'E' || printf('%02d', e.episode) \
                   FROM episodes e JOIN shows sh ON sh.id = e.show_id WHERE e.id = c.item_id) END, \
           c.status, c.problems, c.tracks, c.checked_at, \
           CASE c.kind WHEN 'movie' THEN (SELECT m.poster FROM movies m WHERE m.id = c.item_id) \
             ELSE (SELECT sh.poster FROM episodes e JOIN shows sh ON sh.id = e.show_id WHERE e.id = c.item_id) END \
         FROM subtitle_checks c WHERE {filter} \
         ORDER BY CASE c.status WHEN 'missing' THEN 0 WHEN 'problem' THEN 1 WHEN 'embed' THEN 2 ELSE 3 END, 3 \
         LIMIT 500"
    ))
    .fetch_all(&s.db)
    .await?;
    let items = rows
        .into_iter()
        .map(
            |(kind, id, title, status, problems, tracks, checked_at, poster)| Item {
                poster_url: poster.map(|p| crate::sized::url(&p)),
                kind,
                id,
                title,
                status,
                problems: serde_json::from_str(&problems).unwrap_or_default(),
                tracks: serde_json::from_str(&tracks).unwrap_or_default(),
                checked_at,
            },
        )
        .collect();
    Ok(Json(Overview {
        counts,
        running: s.subcheck_lock.try_lock().is_err(),
        items,
    }))
}

async fn check_all(
    State(s): State<AppState>,
    _: AdminUser,
) -> Result<axum::http::StatusCode, ApiError> {
    spawn(&s, true);
    Ok(axum::http::StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(lang: &str, embedded: bool, title: Option<&str>) -> Track {
        Track {
            language: Some(lang.into()),
            forced: false,
            sdh: false,
            embedded,
            image: false,
            srt: true,
            title: title.map(str::to_string),
            file: None,
        }
    }

    #[test]
    fn languages() {
        assert_eq!(lang_code("eng"), Some("en"));
        assert_eq!(lang_code("sv-SE"), Some("sv"));
        assert_eq!(lang_code("fre"), None);
        assert!(sdh_title("English SDH"));
        assert!(sdh_title("English (CC)"));
        assert!(!sdh_title("English"));
        assert!(!sdh_title("Chinese"));
    }

    #[test]
    fn rules() {
        let good = [
            t("en", true, Some("English")),
            t("sv", true, Some("Swedish")),
        ];
        assert_eq!(judge(&good).status, "ok");

        let files = [t("en", false, None), t("sv", false, None)];
        assert_eq!(judge(&files).status, "embed");

        let no_sv = [t("en", true, Some("English"))];
        let v = judge(&no_sv);
        assert_eq!(v.status, "missing");
        assert_eq!(v.problems, vec!["No Swedish subtitle"]);

        let both = [
            t("en", true, Some("English")),
            t("en", false, None),
            t("sv", true, Some("Swedish")),
        ];
        assert_eq!(judge(&both).status, "problem");

        let mut sdh = t("en", true, Some("English SDH"));
        sdh.sdh = true;
        let v = judge(&[sdh, t("en", false, None), t("sv", true, Some("Swedish"))]);
        assert_eq!(v.status, "problem");

        // Pictures want an SRT file next to them, and are fine with one.
        let pics = || {
            let mut p = t("en", true, Some("English"));
            (p.image, p.srt) = (true, false);
            p
        };
        let sv = || t("sv", true, Some("Swedish"));
        let v = judge(&[pics(), sv()]);
        assert_eq!(v.status, "embed");
        assert_eq!(v.problems, vec!["Embedded English track is pictures, not text"]);
        assert_eq!(judge(&[pics(), sv(), t("en", false, None)]).status, "ok");
        let mut ass = sv();
        ass.srt = false;
        assert_eq!(judge(&[t("en", true, Some("English")), ass]).problems, vec!["Embedded Swedish track isn't SRT"]);

        let named = [t("en", true, Some("eng")), t("sv", true, Some("Swedish"))];
        assert_eq!(judge(&named).status, "embed");

        let mut forced = t("en", true, Some("English"));
        forced.forced = true;
        assert_eq!(
            judge(&[
                forced,
                t("en", true, Some("English")),
                t("sv", true, Some("Swedish"))
            ])
            .status,
            "ok"
        );
    }
}
