//! Finds "Previously on…" at the start of an episode, for "Skip recap".
//!
//! A recap repeats lines people said in earlier episodes. So the subtitle
//! lines of an episode's first minutes are looked up in the subtitles of
//! the episodes before it: a cluster of lines that were all said before is
//! the recap, and the first new line is where the episode really starts.
//! Works in any language, and without the words "previously on".

use std::collections::HashSet;
use std::path::PathBuf;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::auth::CurrentUser;
use crate::error::ApiError;
use crate::subfix::Cue;
use crate::{AppState, now};

/// Bump to look at every episode again after the method changes.
const VERSION: i64 = 1;
/// A recap is over by here (ms), and has begun by here.
const WINDOW: i64 = 5 * 60_000;
const LATEST_START: i64 = 100_000;
/// Two repeated lines further apart than this aren't one recap (ms).
const MAX_GAP: i64 = 25_000;
const MIN_LINES: usize = 4;
const MIN_LEN: i64 = 15_000;
const MAX_LEN: i64 = 200_000;
/// How many episodes back a recap may reach.
const BACK: i64 = 30;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/episodes/{id}/recap", get(recap))
}

/// `{start, end}` in seconds, or null.
async fn recap(
    State(s): State<AppState>,
    _user: CurrentUser,
    Path(id): Path<i64>,
) -> Result<Json<Option<serde_json::Value>>, ApiError> {
    let r: Option<(f64, f64)> = sqlx::query_as(
        "SELECT start_s, end_s FROM episode_recaps WHERE episode_id = ? AND start_s IS NOT NULL AND end_s IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?;
    Ok(Json(r.map(|(a, b)| serde_json::json!({ "start": a, "end": b }))))
}

/// The words of a line, plain; empty for songs.
fn words(text: &str) -> Vec<String> {
    if text.contains(['♪', '♫', '#']) {
        return Vec::new();
    }
    let mut plain = String::new();
    let mut tag = false;
    for c in text.chars() {
        match c {
            '<' | '{' => tag = true,
            '>' | '}' => tag = false,
            _ if tag => {}
            '\'' | '’' => {}
            c if c.is_alphanumeric() => plain.extend(c.to_lowercase()),
            _ => plain.push(' '),
        }
    }
    plain.split_whitespace().map(str::to_string).collect()
}

/// Every run of four words, as a number (FNV-1a: the same on every run, as
/// these are kept on disk).
fn runs(words: &[String]) -> Vec<u32> {
    words
        .windows(4)
        .map(|w| {
            let mut h: u32 = 0x811c_9dc5;
            for b in w.iter().flat_map(|w| w.bytes().chain([b' '])) {
                h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
            }
            h
        })
        .collect()
}

/// All runs of an episode. Lines run on into each other, as a sentence may
/// be split differently in the recap.
fn all_runs(cues: &[Cue]) -> Vec<u32> {
    let w: Vec<String> = cues.iter().flat_map(|c| words(&c.text)).collect();
    runs(&w)
}

/// The recap in `cues`, given everything said before: (start, end of the
/// last repeated line, start of the first new line), in ms.
fn find(cues: &[Cue], before: &HashSet<u32>) -> Option<(i64, i64, i64)> {
    // Per line: Some(said before), None when too short to tell.
    let open: Vec<(&Cue, Option<bool>)> = cues
        .iter()
        .take_while(|c| c.start < WINDOW)
        .map(|c| {
            let r = runs(&words(&c.text));
            let known = r.iter().filter(|h| before.contains(h)).count();
            (c, (!r.is_empty()).then(|| known * 2 >= r.len()))
        })
        .collect();
    let mut best: Option<(usize, usize, usize)> = None;
    for first in 0..open.len() {
        if open[first].1 != Some(true) || open[first].0.start > LATEST_START {
            continue;
        }
        let (mut last, mut old, mut new) = (first, 1usize, 0usize);
        // New lines since the last repeated one: one may be a stray.
        let mut stray = 0;
        for (i, (c, said)) in open.iter().enumerate().skip(first + 1) {
            if c.start - open[last].0.end > MAX_GAP {
                break;
            }
            match said {
                Some(true) => {
                    old += 1;
                    new += stray;
                    stray = 0;
                    last = i;
                }
                Some(false) => {
                    stray += 1;
                    if stray > 2 {
                        break;
                    }
                }
                None => {}
            }
        }
        if old >= MIN_LINES && old >= new * 3 && best.is_none_or(|(_, _, o)| old > o) {
            best = Some((first, last, old));
        }
    }
    let (first, last, _) = best?;
    // "Previously on…" itself is usually the line before the first match.
    let mut start = open[first].0.start;
    if let Some((c, _)) = first.checked_sub(1).map(|i| open[i]) {
        if start - c.end < 6_000 {
            start = c.start;
        }
    }
    let start = if start < 20_000 { 0 } else { start - 1_000 };
    let end = open[last].0.end;
    let next = cues.iter().map(|c| c.start).find(|&t| t >= end).unwrap_or(i64::MAX);
    (MIN_LEN..=MAX_LEN).contains(&(end - start)).then_some((start, end, next))
}

/// The episode's dialogue: English if it has it, else Swedish.
async fn dialogue(path: &str) -> Option<Vec<Cue>> {
    let list = crate::media::subtitle_list(path).await;
    for lang in [["en", "eng", "english"], ["sv", "swe", "swedish"]] {
        let sub = list.iter().find(|x| {
            !x.forced && x.burn.is_none() && x.language.as_deref().is_some_and(|l| lang.contains(&l.to_lowercase().as_str()))
        });
        let Some(sub) = sub else { continue };
        let input = if sub.embedded { path.to_string() } else { sub.path.to_string_lossy().into_owned() };
        match crate::subfix::read_subtitle(&input, sub.stream.filter(|_| sub.embedded)).await {
            Ok(c) if c.len() > 20 => return Some(c),
            _ => {}
        }
    }
    None
}

fn file(s: &AppState, id: i64) -> PathBuf {
    s.config.data_dir.join("said").join(format!("{id}.bin"))
}

/// What was said in an episode, from disk or worked out now.
async fn said(s: &AppState, id: i64, path: &str) -> Vec<u32> {
    if let Ok(raw) = tokio::fs::read(file(s, id)).await {
        return raw.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    }
    let r = dialogue(path).await.map(|c| all_runs(&c)).unwrap_or_default();
    // Nothing found may just mean the subtitles aren't there yet.
    if !r.is_empty() {
        keep(s, id, &r).await;
    }
    r
}

async fn keep(s: &AppState, id: i64, runs: &[u32]) {
    let f = file(s, id);
    if let Some(dir) = f.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    let raw: Vec<u8> = runs.iter().flat_map(|h| h.to_le_bytes()).collect();
    if let Err(e) = tokio::fs::write(&f, raw).await {
        tracing::debug!("{}: {e}", f.display());
    }
}

/// The first black moment in this stretch (seconds): where the recap fades out.
async fn fade(path: &str, from: f64, to: f64) -> Option<f64> {
    let out = tokio::process::Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-ss", &format!("{from:.2}"), "-t", &format!("{:.2}", to - from), "-i", path])
        .args(["-map", "0:v:0", "-vf", "scale=320:-2,blackdetect=d=0.15:pix_th=0.10", "-an", "-sn", "-f", "null", "-"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    let log = String::from_utf8_lossy(&out.stderr);
    let end = log.split("black_end:").nth(1)?.split_whitespace().next()?;
    end.parse::<f64>().ok().map(|t| from + t)
}

/// One pass: every episode not looked at yet that has one before it.
///
/// Episodes without subtitles get version 0 and another look a week later.
pub async fn run(s: &AppState) -> anyhow::Result<usize> {
    let week_ago = (time::OffsetDateTime::now_utc() - time::Duration::days(7))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    let todo: Vec<(i64, String, i64, i64, i64, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT e.id, e.path, e.show_id, e.season, e.episode, m.intro_start, m.intro_end FROM episodes e \
         LEFT JOIN episode_recaps r ON r.episode_id = e.id LEFT JOIN episode_markers m ON m.episode_id = e.id \
         WHERE e.missing = 0 AND e.season > 0 AND (r.episode_id IS NULL OR (r.version < ? AND r.checked_at < ?)) \
         AND EXISTS (SELECT 1 FROM episodes b WHERE b.show_id = e.show_id AND b.missing = 0 AND b.season > 0 \
                     AND (b.season < e.season OR (b.season = e.season AND b.episode < e.episode))) \
         ORDER BY e.show_id, e.season, e.episode",
    )
    .bind(VERSION)
    .bind(week_ago)
    .fetch_all(&s.db)
    .await?;
    let mut done = 0;
    for (id, path, show, season, episode, intro, intro_end) in todo {
        let mut hit = None;
        let mut version = 0;
        if let Some(cues) = dialogue(&path).await {
            version = VERSION;
            keep(s, id, &all_runs(&cues)).await;
            let earlier: Vec<(i64, String)> = sqlx::query_as(
                "SELECT id, path FROM episodes WHERE show_id = ? AND missing = 0 AND season > 0 \
                 AND (season < ? OR (season = ? AND episode < ?)) ORDER BY season DESC, episode DESC LIMIT ?",
            )
            .bind(show)
            .bind(season)
            .bind(season)
            .bind(episode)
            .bind(BACK)
            .fetch_all(&s.db)
            .await?;
            let mut before = HashSet::new();
            for (e, p) in earlier {
                before.extend(said(s, e, &p).await);
            }
            if let Some((start, end, next)) = find(&cues, &before) {
                let (start, end) = (start as f64 / 1000.0, end as f64 / 1000.0);
                // The recap runs on a little after its last line: up to
                // the fade, but never into the next line or the intro.
                let mut limit = (next as f64 / 1000.0 - 0.4).min(end + 12.0);
                if let Some(i) = intro.filter(|&i| i > start + 10.0) {
                    limit = limit.min(i);
                }
                let end = if limit <= end + 0.3 { limit } else { fade(&path, end, limit).await.unwrap_or(end + 0.8).min(limit) };
                // Inside the intro: sung lines, not a recap.
                let sung = matches!((intro, intro_end), (Some(a), Some(b)) if a <= start + 10.0 && b > start + 5.0);
                if end - start >= 10.0 && !sung {
                    hit = Some((start, end));
                }
            }
        }
        sqlx::query(
            "INSERT INTO episode_recaps (episode_id, start_s, end_s, version, checked_at) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT(episode_id) DO UPDATE SET start_s = excluded.start_s, end_s = excluded.end_s, \
             version = excluded.version, checked_at = excluded.checked_at",
        )
        .bind(id)
        .bind(hit.map(|h| h.0))
        .bind(hit.map(|h| h.1))
        .bind(version)
        .bind(now())
        .execute(&s.db)
        .await?;
        done += usize::from(hit.is_some());
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(lines: &[(i64, &str)]) -> Vec<Cue> {
        lines.iter().map(|&(t, x)| Cue { start: t * 1000, end: t * 1000 + 2500, text: x.into() }).collect()
    }

    #[test]
    fn finds_lines_said_before() {
        let old = cues(&[
            (100, "I never told you what happened that night."),
            (200, "She was working for them all along."),
            (300, "You have to get out\nof the city before dawn."),
            (400, "If he finds the ledger we are all finished."),
            (500, "Then we make sure he never finds it."),
        ]);
        let before: HashSet<u32> = all_runs(&old).into_iter().collect();
        let new = cues(&[
            (4, "Previously on The Harbour..."),
            (8, "I never told you what happened that night."),
            (14, "<i>She was working for them all along.</i>"),
            (20, "You have to get out of the city"),
            (23, "before dawn."),
            (30, "If he finds the ledger we are all finished."),
            (48, "Good morning, did you sleep at all?"),
            (52, "Not really, the storm kept me awake."),
            (56, "There is coffee in the kitchen if you want."),
        ]);
        assert_eq!(find(&new, &before), Some((0, 32_500, 48_000)));
        // The same episode without its recap has none.
        assert_eq!(find(&new[6..], &before), None);
        // Nor does a song that opens every episode.
        let song = cues(&[(5, "♪ We are sailing over the water tonight ♪"); 5]);
        assert!(all_runs(&song).is_empty());
    }
}
