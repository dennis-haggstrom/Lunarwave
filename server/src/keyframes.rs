//! Where a film's key pictures are. A player that jumps to one shows it at
//! once; anywhere else it first has to decode everything after the last
//! one, up to 10 seconds of 4K in many films. MKV files list them in their
//! index (Cues), so only a few small pieces of the file are read.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, LazyLock, Mutex};

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::AppState;
use crate::auth::CurrentUser;
use crate::error::ApiError;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/{kind}/{id}/keyframes", get(keyframes))
}

type Times = Arc<Vec<f64>>;
static CACHE: LazyLock<Mutex<HashMap<String, (u64, Times)>>> = LazyLock::new(Default::default);

/// Seconds of every key picture, in order; empty when the file has no index.
async fn keyframes(
    State(s): State<AppState>,
    _user: CurrentUser,
    Path((kind, id)): Path<(String, i64)>,
) -> Result<Json<Times>, ApiError> {
    let sql = match kind.as_str() {
        "movies" => "SELECT path FROM movies WHERE id = ? AND missing = 0",
        "episodes" => "SELECT path FROM episodes WHERE id = ? AND missing = 0",
        _ => return Err(ApiError::NotFound),
    };
    let path: Option<(String,)> = sqlx::query_as(sql).bind(id).fetch_optional(&s.db).await?;
    let (path,) = path.ok_or(ApiError::NotFound)?;
    Ok(Json(times_of(path).await))
}

/// Reads what the player asks for first (tracks, key pictures) before Play
/// is pressed, so the film starts at once. Each file once per server run:
/// opening Home again shouldn't wake the disks.
pub fn warm(s: &AppState, kind: &'static str, ids: Vec<i64>) {
    static DONE: LazyLock<Mutex<std::collections::HashSet<(&'static str, i64)>>> = LazyLock::new(Default::default);
    let ids: Vec<i64> = {
        let mut done = DONE.lock().unwrap();
        ids.into_iter().filter(|id| done.insert((kind, *id))).collect()
    };
    if ids.is_empty() {
        return;
    }
    let (db, config) = (s.db.clone(), s.config.clone());
    tokio::spawn(async move {
        let mut ready = Vec::new();
        for id in ids {
            let sql = format!("SELECT path FROM {kind} WHERE id = ? AND missing = 0");
            let Ok(Some(path)) = sqlx::query_scalar::<_, String>(&sql).bind(id).fetch_optional(&db).await else { continue };
            tokio::join!(crate::media::probe_all(&path), times_of(path.clone()));
            ready.push(path);
        }
        // Then the subtitles, once every film can start.
        for path in ready {
            crate::media::read_ahead(&config, &path).await;
        }
    });
}

async fn times_of(path: String) -> Times {
    tokio::task::spawn_blocking(move || {
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if let Some((n, t)) = CACHE.lock().unwrap().get(&path) {
            if *n == size {
                return t.clone();
            }
        }
        let t: Times = Arc::new(File::open(&path).ok().and_then(|f| read(f, size)).unwrap_or_default());
        let mut c = CACHE.lock().unwrap();
        if c.len() > 100 {
            c.clear();
        }
        c.insert(path, (size, t.clone()));
        t
    })
    .await
    .unwrap_or_default()
}

const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CUES: u32 = 0x1C53_BB6B;
const CLUSTER: u32 = 0x1F43_B675;
/// No index is anywhere near this big.
const MAX_ELEMENT: u64 = 32 << 20;

/// An element's id and size at the start of `b`, and how long that header is.
fn header(b: &[u8]) -> Option<(u32, u64, usize)> {
    let first = *b.first()?;
    let n = first.leading_zeros() as usize + 1;
    if n > 4 || b.len() <= n {
        return None;
    }
    let id = b[..n].iter().fold(0u32, |a, x| a << 8 | u32::from(*x));
    let m = b[n].leading_zeros() as usize + 1;
    if m > 8 || b.len() < n + m {
        return None;
    }
    let mut size = u64::from(b[n]) & ((1u64 << (8 - m)) - 1);
    for x in &b[n + 1..n + m] {
        size = size << 8 | u64::from(*x);
    }
    // All ones: "unknown size" (a live recording).
    if size == (1u64 << (7 * m)) - 1 {
        size = u64::MAX;
    }
    Some((id, size, n + m))
}

/// The elements inside `b`.
fn children(mut b: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    std::iter::from_fn(move || {
        let (id, size, h) = header(b)?;
        let end = h.checked_add(usize::try_from(size).ok()?)?;
        let body = b.get(h..end)?;
        b = &b[end..];
        Some((id, body))
    })
}

fn child(b: &[u8], id: u32) -> Option<&[u8]> {
    children(b).find(|c| c.0 == id).map(|c| c.1)
}

fn uint(b: &[u8]) -> u64 {
    b.iter().take(8).fold(0, |a, x| a << 8 | u64::from(*x))
}

fn header_at(f: &mut File, at: u64) -> Option<(u32, u64, u64)> {
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = Vec::with_capacity(12);
    f.take(12).read_to_end(&mut b).ok()?;
    header(&b).map(|(id, size, h)| (id, size, at + h as u64))
}

fn body(f: &mut File, at: u64, size: u64) -> Option<Vec<u8>> {
    if size > MAX_ELEMENT {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0; size as usize];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// What the start of an MKV file says, and its index.
struct Index {
    /// Where the positions in the file are counted from.
    segment: u64,
    /// Nanoseconds in one unit of time.
    scale: u64,
    tracks: Vec<u8>,
    cues: Vec<u8>,
}

fn index(f: &mut File, len: u64) -> Option<Index> {
    let (id, size, at) = header_at(f, 0)?;
    if id != 0x1A45_DFA3 {
        return None;
    }
    let (id, _, segment) = header_at(f, at + size)?;
    if id != SEGMENT {
        return None;
    }
    let (mut scale, mut tracks, mut cues) = (1_000_000u64, None, None);
    let mut at = segment;
    // The parts before the film itself; the index is among them, or the
    // seek head says where it is.
    while at < len {
        let Some((id, size, start)) = header_at(f, at) else { break };
        match id {
            CLUSTER => break,
            SEEK_HEAD => {
                let b = body(f, start, size)?;
                for (_, seek) in children(&b).filter(|c| c.0 == 0x4DBB) {
                    if child(seek, 0x53AB).map(uint) == Some(u64::from(CUES)) {
                        cues = child(seek, 0x53AC).map(|p| segment + uint(p)).or(cues);
                    }
                }
            }
            INFO => {
                if let Some(s) = child(&body(f, start, size)?, 0x2A_D7B1) {
                    scale = uint(s);
                }
            }
            TRACKS => tracks = Some(body(f, start, size)?),
            CUES => cues = Some(at),
            _ => {}
        }
        at = start.checked_add(size)?;
    }
    let (tracks, (id, size, start)) = (tracks?, header_at(f, cues?)?);
    if id != CUES {
        return None;
    }
    Some(Index { segment, scale, tracks, cues: body(f, start, size)? })
}

/// Whether an MKV file has its list of places to skip to.
pub fn has_index(path: &str) -> bool {
    let look = || {
        let mut f = File::open(path).ok()?;
        let len = f.metadata().ok()?.len();
        read(f.try_clone().ok()?, len).filter(|t| !t.is_empty()).or_else(|| index(&mut f, len).map(|_| Vec::new()))
    };
    look().is_some()
}

/// The SRT lines of the film's `stream`th subtitle track (from 0), read from
/// where the index says each one is. A few small pieces instead of the whole
/// film. None when the file has no such index or the track isn't plain SRT.
pub fn subtitle_lines(path: &str, stream: usize) -> Option<Vec<crate::subfix::Cue>> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let x = index(&mut f, len)?;
    let (_, track) = children(&x.tracks).filter(|c| c.0 == 0xAE && child(c.1, 0x83).map(uint) == Some(17)).nth(stream)?;
    // Not plain text, or packed (ContentEncodings).
    if child(track, 0x86)?.strip_suffix(b"\0").unwrap_or(child(track, 0x86)?) != b"S_TEXT/UTF8" || child(track, 0x6D80).is_some() {
        return None;
    }
    let number = child(track, 0xD7).map(uint)?;
    let ms = |t: u64| (t as f64 * x.scale as f64 / 1e6).round() as i64;
    // Where each line is: when, its cluster, how far into it, how long.
    let mut places = Vec::new();
    for (_, point) in children(&x.cues).filter(|c| c.0 == 0xBB) {
        let start = child(point, 0xB3).map(uint)?;
        for (_, at) in children(point).filter(|(id, t)| *id == 0xB7 && child(t, 0xF7).map(uint) == Some(number)) {
            places.push((start, x.segment + child(at, 0xF1).map(uint)?, child(at, 0xF0).map(uint)?, child(at, 0xB2).map(uint)));
        }
    }
    let line = |f: &mut File, (start, cluster, inside, long): (u64, u64, u64, Option<u64>)| {
        let (id, _, body_at) = header_at(f, cluster)?;
        let (kind, size, from) = header_at(f, body_at.checked_add(inside)?)?;
        if id != CLUSTER || kind != 0xA0 || size > 1 << 20 {
            return None;
        }
        let group = body(f, from, size)?;
        let block = child(&group, 0xA1)?;
        // Track number, two bytes of time, flags, then the text.
        let skip = block.first()?.leading_zeros() as usize + 1 + 3;
        let text = String::from_utf8_lossy(block.get(skip..)?).trim_matches(['\0', '\n', '\r', ' ']).replace('\r', "");
        let long = child(&group, 0x9B).map(uint).or(long)?;
        Some(crate::subfix::Cue { start: ms(start), end: ms(start + long), text })
    };
    // A long film has a couple of thousand lines, spread over all of it. One
    // after the other that is half a minute on a hard disk; asked for many at
    // once, the disk takes them in the order they lie.
    let each = places.len().div_ceil(16).max(1);
    let parts: Option<Vec<Vec<_>>> = std::thread::scope(|s| {
        let work: Vec<_> = places
            .chunks(each)
            .map(|part| {
                s.spawn(|| {
                    let mut f = File::open(path).ok()?;
                    part.iter().map(|p| line(&mut f, *p)).collect::<Option<Vec<_>>>()
                })
            })
            .collect();
        work.into_iter().map(|w| w.join().ok().flatten()).collect()
    });
    let mut out: Vec<_> = parts?.into_iter().flatten().filter(|c| !c.text.is_empty()).collect();
    out.sort_by_key(|c| c.start);
    (!out.is_empty()).then_some(out)
}

fn read(mut f: File, len: u64) -> Option<Vec<f64>> {
    let Index { scale, tracks, cues, .. } = index(&mut f, len)?;
    let video = children(&tracks)
        .filter(|c| c.0 == 0xAE)
        .find(|t| child(t.1, 0x83).map(uint) == Some(1))
        .and_then(|t| child(t.1, 0xD7).map(uint))?;
    let mut times: Vec<f64> = children(&cues)
        .filter(|c| c.0 == 0xBB)
        .filter(|(_, p)| {
            children(p).any(|(id, t)| id == 0xB7 && child(t, 0xF7).map(uint) == Some(video))
        })
        .filter_map(|(_, p)| child(p, 0xB3).map(|t| uint(t) as f64 * scale as f64 / 1e9))
        .collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    Some(times)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_index_ffmpeg_writes() {
        let path = std::env::temp_dir().join(format!("palantiri-keys-{}.mkv", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=128x72:r=10:d=12", "-f", "lavfi", "-i", "sine=d=12"])
            .args(["-c:v", "libx264", "-g", "30", "-sc_threshold", "0", "-c:a", "aac"])
            .arg(&path)
            .status();
        // No ffmpeg on this machine: nothing to test.
        if !made.is_ok_and(|s| s.success()) {
            return;
        }
        let len = std::fs::metadata(&path).unwrap().len();
        let t = read(File::open(&path).unwrap(), len).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(t.len(), 4, "{t:?}");
        for (a, b) in t.iter().zip([0.0, 3.0, 6.0, 9.0]) {
            assert!((a - b).abs() < 0.1, "{t:?}");
        }
    }

    #[test]
    fn subtitles_come_from_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let (film, srt) = (dir.path().join("f.mkv"), dir.path().join("t.srt"));
        let lines: Vec<crate::subfix::Cue> = (0..12)
            .map(|i| crate::subfix::Cue { start: i * 1000 + 100, end: i * 1000 + 900, text: format!("Rad {i}\nåäö") })
            .collect();
        std::fs::write(&srt, crate::subfix::write_srt(&lines)).unwrap();
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=128x72:r=10:d=12", "-f", "lavfi", "-i", "sine=d=12", "-i"])
            .arg(&srt)
            .args(["-map", "0", "-map", "1", "-map", "2", "-map", "2", "-c:v", "libx264", "-c:a", "aac", "-c:s:0", "ass", "-c:s:1", "srt"])
            .arg(&film)
            .status();
        // No ffmpeg on this machine: nothing to test.
        if !made.is_ok_and(|s| s.success()) {
            return;
        }
        let film = film.to_string_lossy();
        let got = subtitle_lines(&film, 1).unwrap();
        assert_eq!(got.len(), 12);
        for (a, b) in got.iter().zip(&lines) {
            assert_eq!(a.text, b.text);
            assert!((a.start - b.start).abs() < 30 && (a.end - b.end).abs() < 30, "{a:?} {b:?}");
        }
        assert!(subtitle_lines(&film, 0).is_none(), "ASS isn't plain text");
        assert!(subtitle_lines(&film, 2).is_none());
    }

    #[test]
    fn nonsense_is_no_index() {
        assert!(header(&[]).is_none());
        assert!(header(&[0, 0, 0]).is_none());
        assert_eq!(children(&[0xB3, 0x84, 1]).count(), 0);
    }
}
