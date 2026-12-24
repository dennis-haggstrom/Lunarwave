//! Finds files where the audio tracks don't carry the same sound: an
//! old flow made the "English" surround track from whatever was the
//! second track, which on some releases was the commentary.
//!
//! The surround and stereo tracks are both decoded at three points of
//! the film (mono, 4 kHz), turned into loudness curves and compared. Made
//! from the same source they move together (similarity above ~90%);
//! a commentary track does not.

use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::{AppState, now};

/// Below this the two tracks count as different.
pub const LIMIT: f64 = 0.75;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Detail {
    /// The tracks compared (1-based), with a description.
    pub tracks: Vec<(usize, String)>,
    pub similarity: Option<f64>,
    /// The track (1-based) that is the commentary, when the check could
    /// tell: it keeps talking where the other track goes quiet.
    #[serde(default)]
    pub commentary: Option<usize>,
    /// How often each compared track is loud while the other is quiet.
    #[serde(default)]
    pub talk_over: Vec<f64>,
}

fn db(v: &[f64]) -> Vec<f64> {
    v.iter().map(|x| 20.0 * (x + 1.0).log10()).collect()
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[((s.len() - 1) as f64 * p) as usize]
}

/// Share of moments where `a` is clearly sounding while `b` is at its
/// quietest. A commentary keeps talking through the film's quiet parts;
/// the film track goes quiet there too, so it scores low against it.
pub fn talks_over(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    if n < 20 {
        return 0.0;
    }
    let (a, b) = (db(&a[..n]), db(&b[..n]));
    let (bq, am) = (pct(&b, 0.25), pct(&a, 0.5));
    let hits = (0..n).filter(|&i| b[i] <= bq && a[i] > am).count();
    hits as f64 / n as f64
}

/// Which of the two (0 or 1) is the commentary, if it is clear.
pub fn pick_commentary(over_a: f64, over_b: f64) -> Option<usize> {
    let (hi, lo, i) = if over_a >= over_b { (over_a, over_b, 0) } else { (over_b, over_a, 1) };
    (hi >= 0.08 && hi >= 2.5 * lo.max(0.01)).then_some(i)
}

fn named_commentary(t: Option<&str>) -> bool {
    t.is_some_and(|t| {
        let t = t.to_lowercase();
        t.contains("commentary") || t.contains("kommentar")
    })
}

async fn envelope(path: &str, track: usize, at: f64, secs: f64) -> anyhow::Result<Vec<f64>> {
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!("{at:.2}"))
        .arg("-i")
        .arg(path)
        .args(["-t", &format!("{secs}"), "-map", &format!("0:a:{track}")])
        .args(["-ac", "1", "-ar", "4000", "-f", "s16le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut raw = Vec::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_end(&mut raw)
        .await?;
    child.wait().await?;
    let samples: Vec<f64> = raw
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f64)
        .collect();
    // Loudness every 50 ms.
    Ok(samples
        .chunks(200)
        .map(|c| (c.iter().map(|x| x * x).sum::<f64>() / c.len() as f64).sqrt())
        .collect())
}

pub fn similarity(a: &[f64], b: &[f64]) -> Option<f64> {
    let n = a.len().min(b.len());
    if n < 20 {
        return None;
    }
    let (a, b) = (&a[..n], &b[..n]);
    let ma = a.iter().sum::<f64>() / n as f64;
    let mb = b.iter().sum::<f64>() / n as f64;
    let (mut cov, mut va, mut vb) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (x, y) = (a[i] - ma, b[i] - mb);
        cov += x * y;
        va += x * x;
        vb += y * y;
    }
    if va <= 0.0 || vb <= 0.0 {
        return None;
    }
    Some(cov / (va.sqrt() * vb.sqrt()))
}

/// Compares the first surround track with the first stereo track.
pub async fn check_file(path: &str) -> anyhow::Result<(String, Detail)> {
    let p = super::probe::probe(path).await?;
    let audio = p.audio();
    let surround = audio.iter().position(|a| a.channels.unwrap_or(2) > 2);
    let stereo = audio.iter().position(|a| a.channels.unwrap_or(2) <= 2);
    let (Some(a), Some(b)) = (surround, stereo) else {
        return Ok((
            "single".into(),
            Detail {
                tracks: audio
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (i + 1, s.describe()))
                    .collect(),
                similarity: None,
                commentary: audio.iter().position(|a| named_commentary(a.title())).map(|i| i + 1),
                talk_over: Vec::new(),
            },
        ));
    };
    let dur = p.duration().unwrap_or(0.0);
    let (ea, eb) = curves(path, a, b, dur).await?;
    let sim = similarity(&ea, &eb);
    let (oa, ob) = (talks_over(&ea, &eb), talks_over(&eb, &ea));
    let named = audio.iter().position(|t| named_commentary(t.title()));
    let commentary = match (named, sim) {
        (Some(i), _) => Some(i + 1),
        (None, Some(v)) if v < LIMIT => pick_commentary(oa, ob).map(|i| if i == 0 { a + 1 } else { b + 1 }),
        _ => None,
    };
    let status = match sim {
        _ if named.is_some() => "mismatch",
        Some(v) if v < LIMIT => "mismatch",
        Some(_) => "ok",
        None => "unknown",
    };
    Ok((
        status.into(),
        Detail {
            tracks: vec![(a + 1, audio[a].describe()), (b + 1, audio[b].describe())],
            similarity: sim,
            commentary,
            talk_over: vec![oa, ob],
        },
    ))
}

/// Loudness curves of two audio tracks (0-based) at points spread over
/// the film.
async fn curves(path: &str, a: usize, b: usize, dur: f64) -> anyhow::Result<(Vec<f64>, Vec<f64>)> {
    let points: Vec<f64> = if dur > 400.0 {
        vec![dur * 0.15, dur * 0.3, dur * 0.45, dur * 0.6, dur * 0.75, dur * 0.9]
    } else {
        vec![dur * 0.1]
    };
    let (mut ea, mut eb) = (Vec::new(), Vec::new());
    for at in points {
        let (x, y) = tokio::join!(envelope(path, a, at, 30.0), envelope(path, b, at, 30.0));
        let (x, y) = (x?, y?);
        let n = x.len().min(y.len());
        ea.extend_from_slice(&x[..n]);
        eb.extend_from_slice(&y[..n]);
    }
    Ok((ea, eb))
}

/// Before a convert: when the file has more than one track that could be
/// the main one (same language, not marked as commentary), make sure the
/// one with most channels really is the film and not an unmarked
/// commentary. Marks a commentary it finds so it is never used. Errors when
/// the tracks differ and it can't tell which is which.
pub async fn guard_main(p: &mut super::probe::Probe, path: &str, language: &str, log: &mut Vec<String>) -> anyhow::Result<()> {
    let Some(main) = super::flows::main_audio(p, language) else { return Ok(()) };
    let audio = p.audio();
    let lang_of = |i: usize| audio[i].language().map(str::to_ascii_lowercase);
    let others: Vec<usize> = (0..audio.len())
        .filter(|&i| i != main && !super::flows::is_commentary(audio[i]) && lang_of(i) == lang_of(main))
        .collect();
    drop(audio);
    if others.is_empty() {
        return Ok(());
    }
    let dur = p.duration().unwrap_or(0.0);
    for o in others {
        let (em, eo) = curves(path, main, o, dur).await?;
        let sim = similarity(&em, &eo);
        if sim.is_some_and(|v| v >= LIMIT) {
            continue;
        }
        let (om, oo) = (talks_over(&em, &eo), talks_over(&eo, &em));
        log.push(format!(
            "audio {} and {} sound different ({}%): talk-over {:.0}% / {:.0}%",
            main + 1,
            o + 1,
            sim.map(|v| (v.max(0.0) * 100.0).round()).unwrap_or(0.0),
            om * 100.0,
            oo * 100.0
        ));
        let bad = match pick_commentary(om, oo) {
            Some(0) => main,
            Some(_) => o,
            None => anyhow::bail!(
                "audio tracks {} and {} sound different and it isn't clear which is the commentary; see Processing › Commentary check",
                main + 1,
                o + 1
            ),
        };
        log.push(format!("audio {} is a commentary (not marked as one); it won't be used", bad + 1));
        if let Some(s) = p.streams.iter_mut().filter(|s| s.codec_type.as_deref() == Some("audio")).nth(bad) {
            s.disposition.comment = 1;
        }
        if bad == main {
            // The next best track becomes the main one; check it as well.
            return Box::pin(guard_main(p, path, language, log)).await;
        }
    }
    Ok(())
}

pub(super) fn stamp(path: &str) -> String {
    std::fs::metadata(path)
        .map(|m| super::stamp_of(&m))
        .unwrap_or_default()
}

/// Checks every film and episode whose file changed since its last check.
pub async fn run(s: &AppState, force: bool) -> anyhow::Result<usize> {
    let _guard = s.audiocheck_lock.lock().await;
    let videos: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT 'movie', path, id FROM movies WHERE missing = 0 \
         UNION ALL SELECT 'episode', path, id FROM episodes WHERE missing = 0",
    )
    .fetch_all(&s.db)
    .await?;
    let mut n = 0;
    for (kind, path, id) in videos {
        let st = stamp(&path);
        if !force {
            let known: Option<(String,)> =
                sqlx::query_as("SELECT stamp FROM audio_checks WHERE path = ?")
                    .bind(&path)
                    .fetch_optional(&s.db)
                    .await?;
            if known.is_some_and(|k| k.0 == st) {
                continue;
            }
        }
        let (status, detail) = match check_file(&path).await {
            Ok(r) => r,
            Err(e) => (
                "unknown".to_string(),
                Detail {
                    tracks: vec![(0, format!("{e:#}"))],
                    similarity: None,
                    commentary: None,
                    talk_over: Vec::new(),
                },
            ),
        };
        sqlx::query(
            "INSERT INTO audio_checks (path, kind, item_id, stamp, status, detail, checked_at) VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(path) DO UPDATE SET kind = excluded.kind, item_id = excluded.item_id, stamp = excluded.stamp, \
             status = excluded.status, detail = excluded.detail, checked_at = excluded.checked_at",
        )
        .bind(&path)
        .bind(&kind)
        .bind(id)
        .bind(&st)
        .bind(&status)
        .bind(serde_json::to_string(&detail)?)
        .bind(now())
        .execute(&s.db)
        .await?;
        // The stereo track is the commentary and the surround is the film:
        // make the stereo again from the surround, on its own.
        if let (Some(c), [(su, _), (st, _)]) = (detail.commentary, detail.tracks.as_slice()) {
            if c == *st && *su > 0 {
                let action = format!("rebuild_stereo:{}:{}", st - 1, su - 1);
                let busy: Option<(i64,)> = sqlx::query_as(
                    "SELECT id FROM jobs WHERE path = ? AND action = ? AND status IN ('queued', 'running', 'done')",
                )
                .bind(&path)
                .bind(&action)
                .fetch_optional(&s.db)
                .await?;
                if busy.is_none() {
                    sqlx::query("INSERT INTO jobs (action, path, created_at) VALUES (?, ?, ?)")
                        .bind(&action)
                        .bind(&path)
                        .bind(now())
                        .execute(&s.db)
                        .await?;
                    s.processing.wake.notify_one();
                    tracing::info!("audio check: stereo of {path} is a commentary, rebuilding it");
                }
            }
        }
        n += 1;
    }
    sqlx::query(
        "DELETE FROM audio_checks WHERE path NOT IN \
         (SELECT path FROM movies WHERE missing = 0 UNION SELECT path FROM episodes WHERE missing = 0)",
    )
    .execute(&s.db)
    .await?;
    tracing::info!("audio check: {n} files checked");
    Ok(n)
}

pub fn spawn(s: &AppState, force: bool) {
    let s = s.clone();
    tokio::spawn(async move {
        if let Err(e) = run(&s, force).await {
            tracing::warn!("audio check failed: {e:#}");
        }
    });
}

#[cfg(test)]
mod tests {
    /// PALANTIRI_AUDIO_FILES="a.mkv b.mkv" cargo test -- --ignored audio_files
    #[tokio::test]
    #[ignore]
    async fn audio_files() {
        for f in std::env::var("PALANTIRI_AUDIO_FILES").unwrap_or_default().split_whitespace() {
            let (status, d) = super::check_file(f).await.unwrap();
            println!("{f}: {status} sim={:?} over={:?} commentary={:?}", d.similarity, d.talk_over, d.commentary);
        }
    }
}

#[cfg(test)]
mod guard_tests {
    /// PALANTIRI_GUARD_FILE=x.mkv cargo test -- --ignored guard_file
    #[tokio::test]
    #[ignore]
    async fn guard_file() {
        let f = std::env::var("PALANTIRI_GUARD_FILE").unwrap();
        let mut p = super::super::probe::probe(&f).await.unwrap();
        let before = super::super::flows::main_audio(&p, "eng");
        let mut log = Vec::new();
        let r = super::guard_main(&mut p, &f, "eng", &mut log).await;
        println!("before={before:?} after={:?} result={r:?} log={log:?}", super::super::flows::main_audio(&p, "eng"));
    }
}
