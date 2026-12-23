//! Finds where each episode's intro and end credits are, so the apps can
//! offer "Skip intro" and "Next episode" at the right moment.
//!
//! Like Jellyfin's intro skipper: the sound of the first minutes (and of
//! the last minutes) of the episodes of a season is turned into an audio
//! fingerprint (ffmpeg's chromaprint), and episodes of the same season are
//! compared. The longest stretch they share near the start is the intro;
//! near the end, the credits. Only the sound is decoded; one episode at a
//! time, in the background.

use std::process::Stdio;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::processing::probe;
use crate::{AppState, now};

/// Seconds of sound one fingerprint value covers (chromaprint's default
/// algorithm: 4096 samples at 11025 Hz, stepping by a third).
const POINT: f64 = 4096.0 / 11025.0 / 3.0;
/// Where to look: the first 10 minutes, the last 6.
const INTRO_WINDOW: f64 = 600.0;
const CREDITS_WINDOW: f64 = 360.0;
/// Two values match when at most this many of their 32 bits differ.
const MAX_BITS: u32 = 6;
/// A shared stretch may have gaps this long (seconds) and still count.
const MAX_GAP: f64 = 3.5;
const MIN_INTRO: f64 = 15.0;
const MAX_INTRO: f64 = 150.0;
const MIN_CREDITS: f64 = 15.0;
/// Bump to look at every episode again after the method changes.
pub const VERSION: i64 = 1;

/// The fingerprint of `secs` seconds of sound, from the start or from
/// the end of the file.
async fn fingerprint(path: &str, secs: f64, from_end: bool) -> anyhow::Result<Vec<u32>> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if from_end {
        cmd.arg("-sseof").arg(format!("-{secs}"));
    }
    cmd.arg("-i").arg(path);
    if !from_end {
        cmd.arg("-t").arg(format!("{secs}"));
    }
    let mut child = cmd
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "2"])
        .args(["-f", "chromaprint", "-fp_format", "raw", "pipe:1"])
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
    Ok(raw
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}

/// The longest stretch two fingerprints share: (start in a, start in b,
/// length), in seconds.
pub fn shared(a: &[u32], b: &[u32]) -> Option<(f64, f64, f64)> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let gap = (MAX_GAP / POINT).round() as usize;
    let mut best: Option<(usize, usize, usize)> = None;
    // Try every way of laying b over a; for each, find the longest run of
    // matching values (small gaps allowed).
    let (n, m) = (a.len() as isize, b.len() as isize);
    for shift in -(m - 1)..n {
        let lo = shift.max(0) as usize;
        let hi = (n.min(m + shift)) as usize;
        if hi <= lo || hi - lo < (MIN_INTRO.min(MIN_CREDITS) / POINT) as usize {
            continue;
        }
        let mut run_start: Option<usize> = None;
        let mut last = 0usize;
        for i in lo..hi {
            let j = (i as isize - shift) as usize;
            if (a[i] ^ b[j]).count_ones() <= MAX_BITS {
                match run_start {
                    Some(_) if i - last <= gap => {}
                    _ => run_start = Some(i),
                }
                last = i;
                let s = run_start.unwrap_or(i);
                let len = last + 1 - s;
                if best.is_none_or(|(_, _, l)| len > l) {
                    best = Some((s, (s as isize - shift) as usize, len));
                }
            } else if run_start.is_some() && i - last > gap {
                run_start = None;
            }
        }
    }
    best.map(|(i, j, len)| (i as f64 * POINT, j as f64 * POINT, len as f64 * POINT))
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub intro: Option<(f64, f64)>,
    pub credits_start: Option<f64>,
}

struct Ep {
    id: i64,
    path: String,
    duration: Option<f64>,
    head: Vec<u32>,
    tail: Vec<u32>,
}

/// Works out intros and credits for one season's episodes, comparing each
/// with the episode after it (and the last one with the one before).
fn compare(eps: &[Ep]) -> Vec<Found> {
    let mut found = vec![Found::default(); eps.len()];
    for k in 0..eps.len() {
        let others: Vec<usize> = [k + 1, k.wrapping_sub(1), k + 2]
            .into_iter()
            .filter(|&o| o < eps.len() && o != k)
            .take(2)
            .collect();
        for o in others {
            if found[k].intro.is_none() {
                if let Some((s, _, len)) = shared(&eps[k].head, &eps[o].head) {
                    if (MIN_INTRO..=MAX_INTRO).contains(&len) {
                        found[k].intro = Some((s, s + len));
                    }
                }
            }
            if found[k].credits_start.is_none() {
                if let (Some(dur), Some((s, _, len))) =
                    (eps[k].duration, shared(&eps[k].tail, &eps[o].tail))
                {
                    if len >= MIN_CREDITS {
                        let window = eps[k].tail.len() as f64 * POINT;
                        found[k].credits_start = Some(dur - window + s);
                    }
                }
            }
        }
        // An intro right at the start of the file is skipped from 0.
        if let Some((s, e)) = found[k].intro {
            if s < 3.0 {
                found[k].intro = Some((0.0, e));
            }
        }
    }
    found
}

/// One pass: every season with an episode not yet looked at.
pub async fn run(s: &AppState) -> anyhow::Result<usize> {
    let seasons: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT e.show_id, e.season FROM episodes e LEFT JOIN episode_markers m ON m.episode_id = e.id \
         WHERE e.missing = 0 AND (m.episode_id IS NULL OR m.version < ?) \
         GROUP BY e.show_id, e.season ORDER BY MAX(e.added_at) DESC",
    )
    .bind(VERSION)
    .fetch_all(&s.db)
    .await?;
    let mut done = 0;
    for (show, season) in seasons {
        let rows: Vec<(i64, String, Option<i64>)> = sqlx::query_as(
            "SELECT e.id, e.path, m.version FROM episodes e LEFT JOIN episode_markers m ON m.episode_id = e.id \
             WHERE e.show_id = ? AND e.season = ? AND e.missing = 0 ORDER BY e.episode",
        )
        .bind(show)
        .bind(season)
        .fetch_all(&s.db)
        .await?;
        if rows.len() < 2 {
            // Nothing to compare with yet; look again when another arrives.
            continue;
        }
        // The episodes to (re)do, plus their neighbours to compare with.
        let todo: Vec<usize> = (0..rows.len())
            .filter(|&i| rows[i].2.is_none_or(|v| v < VERSION))
            .collect();
        let mut need: Vec<usize> = todo
            .iter()
            .flat_map(|&i| {
                [
                    i.saturating_sub(1),
                    i,
                    (i + 1).min(rows.len() - 1),
                    (i + 2).min(rows.len() - 1),
                ]
            })
            .collect();
        need.sort();
        need.dedup();
        let mut eps = Vec::new();
        for &i in &need {
            let (id, path, _) = &rows[i];
            let duration = probe::probe(path).await.ok().and_then(|p| p.duration());
            let head = fingerprint(path, INTRO_WINDOW, false)
                .await
                .unwrap_or_default();
            let tail = match duration {
                Some(d) if d > CREDITS_WINDOW * 2.0 => fingerprint(path, CREDITS_WINDOW, true)
                    .await
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            eps.push(Ep {
                id: *id,
                path: path.clone(),
                duration,
                head,
                tail,
            });
        }
        let found = compare(&eps);
        for (ep, f) in eps.iter().zip(found) {
            if !todo.iter().any(|&i| rows[i].0 == ep.id) {
                continue;
            }
            tracing::debug!("markers for {}: {:?}", ep.path, f);
            sqlx::query(
                "INSERT INTO episode_markers (episode_id, intro_start, intro_end, credits_start, version, checked_at) \
                 VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(episode_id) DO UPDATE SET intro_start = excluded.intro_start, \
                 intro_end = excluded.intro_end, credits_start = excluded.credits_start, version = excluded.version, \
                 checked_at = excluded.checked_at",
            )
            .bind(ep.id)
            .bind(f.intro.map(|i| i.0))
            .bind(f.intro.map(|i| i.1))
            .bind(f.credits_start)
            .bind(VERSION)
            .bind(now())
            .execute(&s.db)
            .await?;
            done += 1;
        }
    }
    Ok(done)
}

/// In the background: shortly after start, then every 30 minutes.
pub async fn run_forever(s: AppState) {
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;
    loop {
        match run(&s).await {
            Ok(0) => {}
            Ok(n) => tracing::info!("intro and credits found for {n} episodes"),
            Err(e) => tracing::warn!("intro and credits: {e:#}"),
        }
        // After the intros, as a recap ends where the intro starts.
        match crate::recap::run(&s).await {
            Ok(0) => {}
            Ok(n) => tracing::info!("recaps found in {n} episodes"),
            Err(e) => tracing::warn!("recaps: {e:#}"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(30 * 60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: u32, n: usize) -> Vec<u32> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x
            })
            .collect()
    }

    #[test]
    fn finds_the_shared_intro() {
        // Episode A: 20 s of its own, then a 40 s intro, then its own story.
        // Episode B: 5 s cold open, the same intro, then its own story.
        let intro = noise(7, (40.0 / POINT) as usize);
        let a: Vec<u32> = [
            noise(1, (20.0 / POINT) as usize),
            intro.clone(),
            noise(2, 2000),
        ]
        .concat();
        let b: Vec<u32> = [noise(3, (5.0 / POINT) as usize), intro, noise(4, 2000)].concat();
        let (sa, sb, len) = shared(&a, &b).unwrap();
        assert!((sa - 20.0).abs() < 0.5, "{sa}");
        assert!((sb - 5.0).abs() < 0.5, "{sb}");
        assert!((len - 40.0).abs() < 0.5, "{len}");
    }

    #[test]
    fn nothing_shared_is_no_intro() {
        let eps: Vec<Ep> = (0..3)
            .map(|i| Ep {
                id: i,
                path: String::new(),
                duration: Some(2400.0),
                head: noise(10 + i as u32, 4000),
                tail: noise(20 + i as u32, 2000),
            })
            .collect();
        assert!(compare(&eps).iter().all(|f| *f == Found::default()));
    }
}
