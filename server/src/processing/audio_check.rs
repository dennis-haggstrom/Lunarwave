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
            },
        ));
    };
    let dur = p.duration().unwrap_or(0.0);
    let points: Vec<f64> = if dur > 400.0 {
        vec![dur * 0.2, dur * 0.5, dur * 0.8]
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
    let sim = similarity(&ea, &eb);
    let status = match sim {
        Some(v) if v < LIMIT => "mismatch",
        Some(_) => "ok",
        None => "unknown",
    };
    Ok((
        status.into(),
        Detail {
            tracks: vec![(a + 1, audio[a].describe()), (b + 1, audio[b].describe())],
            similarity: sim,
        },
    ))
}

fn stamp(path: &str) -> String {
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
