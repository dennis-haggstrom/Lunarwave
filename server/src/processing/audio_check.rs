//! Finds files where the audio tracks don't carry the same sound: an
//! old flow made the "English" surround track from whatever was the
//! second track, which on some releases was the commentary.
//!
//! The surround and stereo tracks are both decoded at three points of
//! the film (mono, 4 kHz), turned into loudness curves and compared. Made
//! from the same source they move together (similarity above ~90%);
//! a commentary track does not.
//!
//! Loudness alone can't tell a commentary from another mix of the film, so
//! where the curves differ the server listens to both (listen.rs) and
//! compares the words. It then fixes the file by itself.

use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Mutex;

use super::listen::{self, Track, Verdict};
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
    /// How it was checked: LISTENED, or 0 for loudness only. Files checked
    /// the old way are checked again once the server can listen.
    #[serde(default)]
    pub method: u8,
    /// Why it is as it is: "same", "commentary", "languages", "unclear",
    /// "tried", "wrong_sound", "subtitles_off" or empty. ("not_film" is from the
    /// first version, which mistook late subtitles for a commentary: checked
    /// once more.)
    #[serde(default)]
    pub why: String,
    /// What was heard on each compared track.
    #[serde(default)]
    pub heard: Vec<listen::Voice>,
}

pub const LISTENED: u8 = 2;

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

/// The surround and the stereo track that should carry the same sound: in the
/// same language, and neither marked as a commentary (players skip those).
fn pair(audio: &[&super::probe::Stream]) -> Option<(usize, usize)> {
    let of = |surround: bool| {
        (0..audio.len()).filter(move |&i| (audio[i].channels.unwrap_or(2) > 2) == surround && !super::flows::is_commentary(audio[i]))
    };
    let lang = |i: usize| audio[i].language().map(str::to_ascii_lowercase);
    of(true).find_map(|a| of(false).find(|&b| lang(a) == lang(b)).map(|b| (a, b)))
}

/// Compares the first surround track with the first stereo track in the same
/// language, and makes sure that what is left is the film.
pub async fn check_file(path: &str) -> anyhow::Result<(String, Detail)> {
    let p = super::probe::probe(path).await?;
    let audio = p.audio();
    let dur = p.duration().unwrap_or(0.0);
    let can_listen = listen::installed().is_some();
    let name = |i: usize| (i + 1, audio[i].describe());
    let mut d = Detail {
        tracks: Vec::new(),
        similarity: None,
        commentary: None,
        talk_over: Vec::new(),
        method: if can_listen { LISTENED } else { 0 },
        why: String::new(),
        heard: Vec::new(),
    };
    let Some((a, b)) = pair(&audio) else {
        d.tracks = (0..audio.len()).map(name).collect();
        let main = super::flows::main_audio(&p, "eng");
        return Ok((film_or_not(path, main.map(|n| Track::of(&audio, n)), dur, "single", &mut d).await.into(), d));
    };
    d.tracks = vec![name(a), name(b)];
    let (ea, eb) = curves(path, a, b, dur).await?;
    d.similarity = similarity(&ea, &eb);
    let (oa, ob) = (talks_over(&ea, &eb), talks_over(&eb, &ea));
    d.talk_over = vec![oa, ob];
    if d.similarity.is_some_and(|v| v >= LIMIT) {
        return Ok((film_or_not(path, Some(Track::of(&audio, b)), dur, "ok", &mut d).await.into(), d));
    }
    if !can_listen {
        d.commentary = d.similarity.and_then(|_| pick_commentary(oa, ob)).map(|i| [a, b][i] + 1);
        return Ok((if d.similarity.is_some() { "mismatch" } else { "unknown" }.into(), d));
    }
    let verdict = match listen::compare(path, Track::of(&audio, a), Track::of(&audio, b), dur).await {
        Ok((v, heard)) => {
            d.heard = heard;
            v
        }
        Err(e) => {
            tracing::warn!("audio check: listening to {path}: {e:#}");
            Verdict::Unclear
        }
    };
    let (status, why) = match verdict {
        Verdict::Same => ("ok", "same"),
        Verdict::Commentary(i) => {
            d.commentary = Some([a, b][i] + 1);
            ("mismatch", "commentary")
        }
        Verdict::Languages => ("mismatch", "languages"),
        Verdict::Unclear => ("mismatch", "unclear"),
    };
    d.why = why.into();
    Ok((status.into(), d))
}

/// Two tracks that agree can still both be the commentary, and so can the
/// only one: is what is said the film? `fine` is the answer unless it plainly
/// isn't.
async fn film_or_not(path: &str, track: Option<Track>, dur: f64, fine: &'static str, d: &mut Detail) -> &'static str {
    let Some(track) = track.filter(|_| d.method == LISTENED) else { return fine };
    match listen::verify(path, track, dur).await {
        Ok(Some(v)) => {
            let why = match listen::alone(&v) {
                listen::Alone::Fine => "",
                listen::Alone::NotTheFilm => "wrong_sound",
                listen::Alone::SubtitlesOff => "subtitles_off",
            };
            d.heard = vec![v];
            if !why.is_empty() {
                d.why = why.into();
                return "mismatch";
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!("audio check: listening to {path}: {e:#}"),
    }
    fine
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
        // Listening knows; loudness is a guess, for when it can't be done.
        let pick = if listen::installed().is_some() {
            match listen::compare(path, Track::of(&p.audio(), main), Track::of(&p.audio(), o), dur).await {
                Ok((verdict, v)) => {
                    log.push(format!("listened to audio {} and {}: {verdict:?} {v:?}", main + 1, o + 1));
                    match verdict {
                        // The film in another mix or language: nothing to avoid.
                        Verdict::Same | Verdict::Languages => continue,
                        Verdict::Commentary(i) => Some(i),
                        Verdict::Unclear => None,
                    }
                }
                Err(e) => {
                    log.push(format!("could not listen to audio {} and {}: {e:#}", main + 1, o + 1));
                    None
                }
            }
        } else {
            pick_commentary(om, oo)
        };
        let bad = match pick {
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

/// The job that puts a file right. A commentary for stereo is made again from
/// the surround. A commentary for surround is taken out: the film's own
/// surround is gone from the file, so its stereo is what is left to play. The
/// original goes to the recycle bin either way.
pub fn fix_for(d: &Detail) -> Option<String> {
    let c = d.commentary?;
    let [(surround, _), (stereo, _)] = d.tracks.as_slice() else { return None };
    if c == *stereo {
        Some(format!("rebuild_stereo:{}:{}", stereo - 1, surround - 1))
    } else if c == *surround && d.method == LISTENED {
        // Only when the words say so: loudness alone doesn't take sound away.
        Some(format!("drop_audio:{}", surround - 1))
    } else {
        None
    }
}

/// Is this very file what came out of that same fix?
async fn fixed_before(db: &sqlx::SqlitePool, path: &str, action: &str, stamp: &str) -> sqlx::Result<bool> {
    let hit: Option<(i64,)> = sqlx::query_as(
        "SELECT 1 FROM jobs j JOIN processed p ON p.path = ?1 WHERE COALESCE(j.output, j.path) = ?1 AND j.action = ?2 \
         AND (j.status = 'done' OR (j.status IN ('failed', 'cancelled') AND j.path = ?1)) AND p.stamp = ?3 LIMIT 1",
    )
    .bind(path)
    .bind(action)
    .bind(stamp)
    .fetch_optional(db)
    .await?;
    Ok(hit.is_some())
}

async fn busy(db: &sqlx::SqlitePool, path: &str) -> sqlx::Result<bool> {
    let hit: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM jobs WHERE path = ? AND status IN ('queued', 'running') LIMIT 1")
        .bind(path)
        .fetch_optional(db)
        .await?;
    Ok(hit.is_some())
}

/// Has the file changed since its last check (or could it not be listened to
/// then)?
async fn needs(s: &AppState, path: &str, force: bool) -> sqlx::Result<bool> {
    // A file being converted is about to be another one.
    if busy(&s.db, path).await? {
        return Ok(false);
    }
    if force {
        return Ok(true);
    }
    let known: Option<(String, i64)> =
        sqlx::query_as("SELECT stamp, CASE WHEN json_extract(detail, '$.why') = 'not_film' THEN 0 ELSE COALESCE(json_extract(detail, '$.method'), 0) END \
             FROM audio_checks WHERE path = ?")
            .bind(path)
            .fetch_optional(&s.db)
            .await?;
    let enough = if listen::installed().is_some() { LISTENED as i64 } else { 0 };
    Ok(!known.is_some_and(|k| k.0 == stamp(path) && k.1 >= enough))
}

/// Checks one film or episode if it needs it. Whether a fix for it was put in
/// the queue.
pub(crate) async fn check_one(s: &AppState, kind: &str, path: &str, id: i64, force: bool) -> anyhow::Result<bool> {
    if !needs(s, path, force).await? {
        return Ok(false);
    }
    let st = stamp(path);
    let (status, mut detail) = match check_file(path).await {
        Ok(r) => r,
        Err(e) => (
            "unknown".to_string(),
            Detail {
                tracks: vec![(0, format!("{e:#}"))],
                similarity: None,
                commentary: None,
                talk_over: Vec::new(),
                method: LISTENED,
                why: String::new(),
                heard: Vec::new(),
            },
        ),
    };
    // Sound is only taken out when the original can be put back.
    let fix = fix_for(&detail).filter(|f| !f.starts_with("drop_audio") || s.config.recycle_dir.is_some());
    // Its own fix didn't help: leave it to a person, or it would go on
    // for ever.
    let tried = match &fix {
        Some(action) => fixed_before(&s.db, path, action, &st).await?,
        None => false,
    };
    if tried {
        detail.why = "tried".into();
    }
    sqlx::query(
        "INSERT INTO audio_checks (path, kind, item_id, stamp, status, detail, checked_at) VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(path) DO UPDATE SET kind = excluded.kind, item_id = excluded.item_id, stamp = excluded.stamp, \
         status = excluded.status, detail = excluded.detail, checked_at = excluded.checked_at",
    )
    .bind(path)
    .bind(kind)
    .bind(id)
    .bind(&st)
    .bind(&status)
    .bind(serde_json::to_string(&detail)?)
    .bind(now())
    .execute(&s.db)
    .await?;
    let mut queued = false;
    if let Some(action) = fix.filter(|_| !tried) {
        queued = super::queue(&s.db, None, None, &action, path).await?;
        if queued {
            s.processing.wake.notify_one();
            tracing::info!("audio check: track {:?} of {path} is a commentary: {action}", detail.commentary);
        }
    }
    Ok(queued)
}

/// Checks every film and episode whose file changed since its last check, and
/// queues the fix for those with a commentary in the film's place.
pub async fn run(s: &AppState, force: bool) -> anyhow::Result<usize> {
    let _guard = s.audiocheck_lock.lock().await;
    let videos: Vec<(String, String, i64)> = sqlx::query_as(
        // What just came in is checked in prepare.rs.
        "SELECT 'movie', path, id FROM movies WHERE missing = 0 AND id NOT IN (SELECT item_id FROM preparing WHERE kind = 'movie' AND done = 0) \
         UNION ALL SELECT 'episode', path, id FROM episodes WHERE missing = 0 AND id NOT IN (SELECT item_id FROM preparing WHERE kind = 'episode' AND done = 0)",
    )
    .fetch_all(&s.db)
    .await?;
    let mut n = 0;
    for (kind, path, id) in videos {
        if needs(s, &path, force).await? {
            check_one(s, &kind, &path, id, force).await?;
            n += 1;
        }
    }
    sqlx::query(
        "DELETE FROM audio_checks WHERE path NOT IN \
         (SELECT path FROM movies WHERE missing = 0 UNION SELECT path FROM episodes WHERE missing = 0)",
    )
    .execute(&s.db)
    .await?;
    if n > 0 {
        tracing::info!("audio check: {n} files checked");
    }
    Ok(n)
}

/// After a library scan: what is new or was changed. When a check runs
/// already, it goes round once more at the end, so a file that was just fixed
/// is looked at again.
pub fn after_scan(s: &AppState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static AGAIN: AtomicBool = AtomicBool::new(false);
    AGAIN.store(true, Ordering::SeqCst);
    let s = s.clone();
    tokio::spawn(async move {
        static ONE: Mutex<()> = Mutex::const_new(());
        let Ok(_one) = ONE.try_lock() else { return };
        while AGAIN.swap(false, Ordering::SeqCst) {
            if let Err(e) = run(&s, false).await {
                tracing::warn!("audio check failed: {e:#}");
            }
        }
    });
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
            println!("{f}: {status} {} sim={:?} over={:?} commentary={:?} heard={:?}", d.why, d.similarity, d.talk_over, d.commentary, d.heard);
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
