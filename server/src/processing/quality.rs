//! Does a converted film still look like the original?
//!
//! Before a film is converted, short clips of it are, at several qualities,
//! and the smallest that looks good enough is used for the whole film
//! (`settle`). The finished film is measured too (`finished`): only if it is
//! good enough may its original be deleted.
//!
//! What is measured, on the evenest parts of a picture, where the eye sees it
//! (the way the first Harry Potter film was, when converting it left smooth,
//! reddish patches where there had been fine grain):
//! - how much of the fine grain in the brightness is left,
//! - how far off the colour of 8x8 patches is.
//!
//! Each becomes 0 to 100, and a picture is worth the lower of the two. A film
//! is worth the mean of its worst half.

use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use super::flows::{Plan, VideoOut};
use super::probe::Probe;
use super::{Log, card_args, picture_args, save_log, set_live, set_stage};
use crate::AppState;

/// Qualities tried, smallest film first.
const LADDER: [u32; 7] = [22, 20, 18, 16, 14, 12, 10];
/// Used when the clips can't be measured.
pub const UNTESTED: u32 = 14;
const CLIPS: usize = 8;
const CLIP_SECS: f64 = 4.0;
/// The finished film is looked at in other places than the clips.
const SLACK: f64 = 5.0;
/// Grain finer than this (in steps of 10-bit colour) nobody sees.
const UNSEEN: f64 = 0.5;
/// Colour this far off counts as nothing left.
const COLOUR_OFF: f64 = 1.5;
/// Black in 10-bit video, and a little.
const BLACK: f32 = 72.0;

pub const NOT_GOOD: &str = "the new film doesn't look good enough";
pub const STAGE: &str = "Test the picture";

// ---------- measuring pictures ----------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    w: usize,
    h: usize,
}

impl Shape {
    fn plane(self, n: usize) -> Shape {
        if n == 0 { self } else { Shape { w: self.w.div_ceil(2), h: self.h.div_ceil(2) } }
    }
    /// Bytes of one yuv420p10le picture.
    fn bytes(self) -> usize {
        let c = self.plane(1);
        (self.w * self.h + 2 * c.w * c.h) * 2
    }
}

/// The three planes of a picture, without black bars.
struct Picture {
    planes: [(Shape, Vec<f32>); 3],
}

impl Picture {
    /// `rows`: where the picture is between its black bars.
    fn read(raw: &[u8], shape: Shape, rows: (usize, usize)) -> Picture {
        let mut from = 0;
        let planes = [0, 1, 2].map(|n| {
            let p = shape.plane(n);
            let part = &raw[from..from + p.w * p.h * 2];
            from += p.w * p.h * 2;
            let (top, end) = if n == 0 { rows } else { (rows.0 / 2, (rows.1 / 2).min(p.h)) };
            let px = part[top * p.w * 2..end * p.w * 2].chunks_exact(2).map(|b| f32::from(u16::from_le_bytes([b[0], b[1]]))).collect();
            (Shape { w: p.w, h: end - top }, px)
        });
        Picture { planes }
    }

    /// Every fourth dot of the brightness: to find the same picture again.
    fn small(&self) -> Vec<f32> {
        let (s, px) = &self.planes[0];
        (0..s.h).step_by(4).flat_map(|y| px[y * s.w..(y + 1) * s.w].iter().step_by(4).copied()).collect()
    }
}

/// A Gauss blur; the edge dots go on outside the picture.
fn blur(src: &[f32], s: Shape, sigma: f32) -> Vec<f32> {
    let r = (sigma * 4.0).round() as usize;
    let mut k: Vec<f32> = (0..=2 * r).map(|i| (-((i as f32 - r as f32) / sigma).powi(2) / 2.0).exp()).collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|x| *x /= sum);
    let mut down = vec![0f32; src.len()];
    for (y, row) in down.chunks_exact_mut(s.w).enumerate() {
        for (i, k) in k.iter().enumerate() {
            let from = (y + i).saturating_sub(r).min(s.h - 1);
            row.iter_mut().zip(&src[from * s.w..(from + 1) * s.w]).for_each(|(o, v)| *o += k * v);
        }
    }
    let mut wide = vec![0f32; s.w + 2 * r];
    for row in down.chunks_exact_mut(s.w) {
        wide[..r].fill(row[0]);
        wide[r..r + s.w].copy_from_slice(row);
        wide[r + s.w..].fill(row[s.w - 1]);
        row.fill(0.0);
        for (i, k) in k.iter().enumerate() {
            row.iter_mut().zip(&wide[i..]).for_each(|(o, v)| *o += k * v);
        }
    }
    down
}

/// The mean of every 8x8 block.
fn blocks(px: &[f32], s: Shape) -> (Shape, Vec<f32>) {
    let b = Shape { w: s.w / 8, h: s.h / 8 };
    let mut out = vec![0f32; b.w * b.h];
    for (y, row) in px.chunks_exact(s.w).take(b.h * 8).enumerate() {
        for (o, part) in out[y / 8 * b.w..].iter_mut().zip(row.chunks_exact(8)) {
            *o += part.iter().sum::<f32>() / 64.0;
        }
    }
    (b, out)
}

/// The 30% of the blocks with the least going on around them.
fn even_parts(b: &[f32], s: Shape) -> Vec<bool> {
    let b = blur(b, s, 1.0);
    let spread: Vec<f32> = (0..s.h * s.w)
        .map(|i| {
            let (y, x) = (i / s.w, i % s.w);
            let (mut n, mut sum, mut sq) = (0.0, 0f64, 0f64);
            for yy in y.saturating_sub(2)..(y + 3).min(s.h) {
                for v in &b[yy * s.w + x.saturating_sub(2)..yy * s.w + (x + 3).min(s.w)] {
                    let v = f64::from(*v);
                    (n, sum, sq) = (n + 1.0, sum + v, sq + v * v);
                }
            }
            (sq / n - (sum / n).powi(2)).max(0.0) as f32
        })
        .collect();
    let mut sorted = spread.clone();
    let at = sorted.len().saturating_sub(1) * 3 / 10;
    let limit = *sorted.select_nth_unstable_by(at, f32::total_cmp).1;
    spread.iter().map(|v| *v <= limit).collect()
}

/// How strong the fine grain is in those parts.
fn grain(px: &[f32], s: Shape, even: &[bool]) -> f64 {
    let soft = blur(px, s, 1.5);
    let fine: Vec<f32> = px.iter().zip(&soft).map(|(a, b)| (a - b).powi(2)).collect();
    let (_, b) = blocks(&fine, s);
    let on: Vec<f64> = b.iter().zip(even).filter(|x| *x.1).map(|x| f64::from(*x.0)).collect();
    (on.iter().sum::<f64>() / on.len().max(1) as f64).sqrt()
}

/// What is remembered of a picture of the original.
struct Original {
    small: Vec<f32>,
    grain: f64,
    even: Vec<bool>,
    /// Block means of the two colour planes, and their even parts.
    colour: Vec<(Vec<f32>, Vec<bool>)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Worth {
    grain: f64,
    colour: f64,
}

impl Worth {
    fn score(self) -> f64 {
        self.grain.min(self.colour)
    }
}

impl Original {
    fn of(p: &Picture) -> Original {
        let (s, px) = &p.planes[0];
        let (bs, b) = blocks(px, *s);
        let even = even_parts(&b, bs);
        let colour = p.planes[1..]
            .iter()
            .map(|(s, px)| {
                let (bs, b) = blocks(px, *s);
                let even = even_parts(&b, bs);
                (b, even)
            })
            .collect();
        Original { small: p.small(), grain: grain(px, *s, &even), even, colour }
    }

    /// Which of these is the same picture: the nearest one. None when even
    /// that is another one.
    fn find<'a>(&self, among: &'a [Picture]) -> Option<&'a Picture> {
        let off = |p: &Picture| {
            let small = p.small();
            self.small.iter().zip(&small).map(|(a, b)| f64::from(a - b).powi(2)).sum::<f64>() / small.len().max(1) as f64
        };
        let (d, p) = among.iter().map(|p| (off(p), p)).min_by(|a, b| a.0.total_cmp(&b.0))?;
        // 30 dB in 10-bit.
        (d < 1046.0).then_some(p)
    }

    fn worth(&self, new: &Picture) -> Worth {
        let (s, px) = &new.planes[0];
        let left = (grain(px, *s, &self.even) + UNSEEN) / (self.grain + UNSEEN);
        let off = new.planes[1..].iter().zip(&self.colour).map(|((s, px), (was, even))| {
            let (_, b) = blocks(px, *s);
            let d: Vec<f64> = b.iter().zip(was).zip(even).filter(|x| *x.1).map(|((a, b), _)| f64::from(a - b)).collect();
            (d.iter().map(|x| x * x).sum::<f64>() / d.len().max(1) as f64).sqrt()
        });
        let off = off.fold(0.0, f64::max);
        Worth { grain: 100.0 * left.min(1.0), colour: 100.0 * (1.0 - off / COLOUR_OFF).max(0.0) }
    }
}

/// What a film is worth: the mean of its worst half.
fn together(all: &[Worth]) -> f64 {
    let mut s: Vec<f64> = all.iter().map(|w| w.score()).collect();
    s.sort_by(f64::total_cmp);
    s.truncate(s.len().div_ceil(2));
    s.iter().sum::<f64>() / s.len().max(1) as f64
}

// ---------- choosing ----------

/// Goes through the qualities in halves: each one that is good enough lets a
/// smaller film be tried, each one that isn't a bigger one.
struct Search {
    ladder: Vec<u32>,
    low: usize,
    high: usize,
}

impl Search {
    /// `finest`: the best quality (the biggest film) that may be used.
    fn new(finest: u32) -> Search {
        let mut ladder: Vec<u32> = LADDER.into_iter().filter(|q| *q > finest).collect();
        ladder.push(finest);
        Search { low: 0, high: ladder.len(), ladder }
    }
    fn next(&self) -> Option<u32> {
        (self.low < self.high).then(|| self.ladder[(self.low + self.high) / 2])
    }
    fn was(&mut self, good: bool) {
        let at = (self.low + self.high) / 2;
        if good { self.high = at } else { self.low = at + 1 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Tried {
    quality: u32,
    score: f64,
    kbps: f64,
}

/// The smallest that is good enough, else the best looking one.
fn pick(tried: &[Tried], limit: f64) -> Option<Tried> {
    let good = tried.iter().filter(|t| t.score >= limit).max_by_key(|t| t.quality);
    let best = tried.iter().map(|t| t.score).fold(0.0, f64::max);
    // A point more or less can't be seen: then the smaller one of them.
    good.or_else(|| tried.iter().filter(|t| t.score >= best - 1.0).max_by_key(|t| t.quality)).copied()
}

/// One picture from a place in the film.
#[derive(Debug, Clone, Copy)]
struct Seen {
    at: f64,
    light: f64,
    grain: f64,
}

/// Where the clips are taken: spread over the film, and then its darkest and
/// its grainiest places, where converting shows first.
fn spots(seen: &[Seen], n: usize) -> Vec<f64> {
    // Fades and black pictures say nothing.
    let mut left: Vec<Seen> = seen.iter().filter(|s| s.light > f64::from(BLACK) + 8.0).copied().collect();
    if left.is_empty() {
        left = seen.to_vec();
    }
    let mut out = Vec::new();
    let spread = n.div_ceil(3).min(left.len());
    let every = left.len() as f64 / spread.max(1) as f64;
    for i in (0..spread).rev() {
        out.push(left.remove(((i as f64 + 0.5) * every) as usize).at);
    }
    left.sort_by(|a, b| a.light.total_cmp(&b.light));
    let dark = ((n - out.len()) / 2).min(left.len());
    out.extend(left.drain(..dark).map(|s| s.at));
    left.sort_by(|a, b| b.grain.total_cmp(&a.grain));
    out.extend(left.iter().take(n - out.len()).map(|s| s.at));
    out.sort_by(f64::total_cmp);
    out
}

/// `n` places in a film, not in its first moments nor in the end credits.
fn places(secs: f64, n: usize) -> Vec<f64> {
    let (from, to) = (secs * 0.04, (secs * 0.92 - CLIP_SECS).max(secs * 0.04));
    let n = n.min((((to - from) / CLIP_SECS) as usize).max(1));
    (0..n).map(|i| from + (to - from) * (i as f64 + 0.5) / n as f64).collect()
}

// ---------- with ffmpeg ----------

/// Runs ffmpeg to its end and gives what it writes. Stops with the job.
async fn ffmpeg(s: &AppState, id: i64, args: Vec<String>) -> anyhow::Result<Vec<u8>> {
    let run = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-y", "-loglevel", "error"])
        .args(&args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let stop = async {
        for _ in 0..600 {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            if s.processing.stopping(id) {
                return "stopped by the Admin";
            }
        }
        "ffmpeg took more than 10 minutes for a few seconds of film"
    };
    let out = tokio::select! {
        out = run => out?,
        why = stop => anyhow::bail!("{why}"),
    };
    let said = String::from_utf8_lossy(&out.stderr);
    anyhow::ensure!(out.status.success(), "ffmpeg: {}", said.lines().last().unwrap_or("no message"));
    Ok(out.stdout)
}

/// Pictures as they are in a file, from `at` on: those `which` says (an
/// ffmpeg "select"), at most `n`.
async fn grab(s: &AppState, id: i64, file: &Path, stream: u32, at: f64, which: &str, n: usize, before: &[&str]) -> anyhow::Result<Vec<u8>> {
    let mut a: Vec<String> = before.iter().map(|x| x.to_string()).collect();
    a.extend(["-ss".into(), format!("{at:.4}"), "-i".into(), file.to_string_lossy().into(), "-map".into(), format!("0:{stream}")]);
    if !which.is_empty() {
        a.extend(["-vf".into(), format!("select='{which}'")]);
    }
    a.extend(["-frames:v", &n.to_string(), "-fps_mode", "passthrough", "-pix_fmt", "yuv420p10le", "-f", "rawvideo", "pipe:1"].map(String::from));
    ffmpeg(s, id, a).await
}

/// A film, and what has to be known to measure it.
struct Film<'a> {
    s: &'a AppState,
    id: i64,
    src: &'a Path,
    p: &'a Probe,
    stream: u32,
    shape: Shape,
    fps: f64,
    secs: f64,
}

impl<'a> Film<'a> {
    fn new(s: &'a AppState, id: i64, src: &'a Path, p: &'a Probe) -> anyhow::Result<Film<'a>> {
        let v = p.video().ok_or_else(|| anyhow::anyhow!("no video"))?;
        let shape = Shape { w: v.width.unwrap_or(0) as usize, h: v.height.unwrap_or(0) as usize };
        anyhow::ensure!(shape.w >= 128 && shape.h >= 128, "the picture is too small to measure");
        let secs = p.duration().unwrap_or(0.0);
        anyhow::ensure!(secs >= 2.0, "the film is too short to measure");
        Ok(Film { s, id, src, p, stream: v.index, shape, fps: v.fps().unwrap_or(24.0), secs })
    }

    /// Looks through the film: where it is how dark and grainy, and between
    /// which rows its picture is.
    async fn look(&self) -> anyhow::Result<(Vec<Seen>, (usize, usize))> {
        let shape = self.shape;
        let mut seen = Vec::new();
        let mut rows = vec![0f32; shape.h];
        for at in places(self.secs, 40) {
            // Only the key picture before it: quick.
            let raw = grab(self.s, self.id, self.src, self.stream, at, "", 1, &["-skip_frame", "nokey", "-noaccurate_seek"]).await?;
            if raw.len() < shape.bytes() {
                continue;
            }
            let (one, light) = tokio::task::spawn_blocking(move || {
                let p = Picture::read(&raw, shape, (0, shape.h));
                let (s, px) = &p.planes[0];
                let light: Vec<f32> = px.chunks_exact(s.w).map(|r| r.iter().sum::<f32>() / s.w as f32).collect();
                (Seen { at, light: f64::from(light.iter().sum::<f32>()) / s.h as f64, grain: Original::of(&p).grain }, light)
            })
            .await?;
            rows.iter_mut().zip(&light).for_each(|(a, b)| *a = a.max(*b));
            seen.push(one);
        }
        anyhow::ensure!(!seen.is_empty(), "no picture of it can be read");
        Ok((seen, picture_rows(&rows)))
    }

    /// The original's pictures at one place: the numbers in `at` of a clip.
    async fn originals(&self, from: f64, at: &[u64], rows: (usize, usize)) -> anyhow::Result<Vec<Original>> {
        let which: Vec<String> = at.iter().map(|n| format!("eq(n,{n})")).collect();
        let raw = grab(self.s, self.id, self.src, self.stream, from, &which.join("+"), at.len(), &[]).await?;
        let shape = self.shape;
        Ok(tokio::task::spawn_blocking(move || raw.chunks_exact(shape.bytes()).map(|r| Original::of(&Picture::read(r, shape, rows))).collect()).await?)
    }

    /// Converts one clip as the film would be, and measures it.
    async fn clip(&self, video: &VideoOut, clip: &Clip, rows: (usize, usize), to: &Path) -> anyhow::Result<(Vec<Worth>, f64)> {
        // A clip needs no Dolby Vision data.
        let mut video = video.clone();
        if let VideoOut::Hevc { dolby, .. } = &mut video {
            *dolby = false;
        }
        let mut a = card_args(self.s, &video);
        a.extend(["-ss".into(), format!("{:.4}", clip.from), "-i".into(), self.src.to_string_lossy().into(), "-t".into(), CLIP_SECS.to_string()]);
        a.extend(["-map".into(), format!("0:{}", self.stream), "-map_chapters".into(), "-1".into()]);
        a.extend(picture_args(self.p, &video, to));
        a.extend(["-f".into(), "matroska".into(), to.to_string_lossy().into()]);
        ffmpeg(self.s, self.id, a).await?;
        let size = tokio::fs::metadata(to).await?.len();
        let mut worth = Vec::new();
        for (n, o) in &clip.pictures {
            let raw = grab(self.s, self.id, to, 0, 0.0, &format!("between(n,{},{})", n - 1, n + 1), 3, &[]).await?;
            worth.extend(self.compare(o.clone(), raw, rows).await?);
        }
        let secs = CLIP_SECS.min(self.secs - clip.from);
        Ok((worth, size as f64 * 8.0 / 1000.0 / secs))
    }

    async fn compare(&self, o: std::sync::Arc<Original>, raw: Vec<u8>, rows: (usize, usize)) -> anyhow::Result<Option<Worth>> {
        let shape = self.shape;
        Ok(tokio::task::spawn_blocking(move || {
            let new: Vec<Picture> = raw.chunks_exact(shape.bytes()).map(|r| Picture::read(r, shape, rows)).collect();
            o.find(&new).map(|p| o.worth(p))
        })
        .await?)
    }
}

/// Between which rows the picture is, from the lightest each row gets.
fn picture_rows(light: &[f32]) -> (usize, usize) {
    let on = |l: &&f32| **l > BLACK;
    let top = light.iter().take_while(|l| !on(l)).count();
    let end = light.len() - light.iter().rev().take_while(|l| !on(l)).count();
    // Whole blocks, in the colour planes too, and off the soft edge.
    let (top, end) = (if top > 0 { (top + 16).next_multiple_of(16) } else { 0 }, if end < light.len() { end.saturating_sub(8) / 16 * 16 } else { end });
    if end < top + 64 { (0, light.len()) } else { (top, end) }
}

struct Clip {
    from: f64,
    pictures: Vec<(u64, std::sync::Arc<Original>)>,
}

/// Finds the quality for a film whose flow asks for a test, and puts it in the
/// plan. An error only when the Admin stops the job.
pub(super) async fn settle(s: &AppState, id: i64, src: &Path, p: &Probe, plan: &mut Plan, log: &mut Log) -> anyhow::Result<()> {
    let VideoOut::Hevc { keep: Some(limit), quality, kbps, .. } = plan.video.clone() else { return Ok(()) };
    let limit = f64::from(limit);
    let finest = quality.unwrap_or(LADDER[LADDER.len() - 1]);
    set_stage(s, id, STAGE).await;
    set_live(s, id, |l| l.step = "Testing the picture on short clips".into()).await;
    let to = super::temp_path(&src.with_file_name(format!("{}.test.mkv", src.file_stem().unwrap_or_default().to_string_lossy())));
    let tested = test(s, id, src, p, plan, finest, limit, &to, log).await;
    let _ = tokio::fs::remove_file(&to).await;
    let (quality, words) = match tested {
        Ok(t) => {
            let good = t.score >= limit;
            log.line(if good {
                format!("Quality {} is the smallest film that looks good enough ({:.0} of 100, at least {limit:.0}), about {:.0} kbit/s", t.quality, t.score, t.kbps)
            } else {
                format!("No quality reaches {limit:.0} of 100. Quality {} came nearest ({:.0}), about {:.0} kbit/s", t.quality, t.score, t.kbps)
            });
            // `kbps` is the film's own when that is below the ceiling: then
            // converting would only make it worse, not smaller.
            let own = f64::from(p.video_kbps().unwrap_or(u32::MAX));
            if p.video().is_some_and(|v| v.is_codec("hevc")) && f64::from(kbps) >= own && t.kbps > own * 0.9 {
                log.line(format!("Converted it would not be smaller than now ({own:.0} kbit/s), so the picture stays as it is"));
                plan.video = VideoOut::Copy;
                plan.changes.retain(|c| !c.starts_with("video "));
                return Ok(());
            }
            (t.quality, format!("quality {} by test ({:.0} of 100, at least {limit:.0})", t.quality, t.score))
        }
        Err(e) if s.processing.stopping(id) => return Err(e),
        Err(e) => {
            let q = UNTESTED.max(finest);
            log.line(format!("The picture could not be tested ({e:#}), so quality {q} is used"));
            (q, format!("quality {q}, not tested"))
        }
    };
    if let VideoOut::Hevc { quality: q, .. } = &mut plan.video {
        *q = Some(quality);
    }
    for c in plan.changes.iter_mut().filter(|c| c.starts_with("video ")) {
        *c = c.replace(super::flows::BY_TEST, &words);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn test(s: &AppState, id: i64, src: &Path, p: &Probe, plan: &Plan, finest: u32, limit: f64, to: &Path, log: &mut Log) -> anyhow::Result<Tried> {
    let film = Film::new(s, id, src, p)?;
    let (seen, rows) = film.look().await?;
    let total = (CLIP_SECS.min(film.secs) * film.fps) as u64;
    let numbers = [total / 4, total * 3 / 4].map(|n| n.max(1));
    let mut clips = Vec::new();
    for from in spots(&seen, CLIPS) {
        let o = film.originals(from, &numbers, rows).await?;
        clips.push(Clip { from, pictures: numbers.into_iter().zip(o.into_iter().map(std::sync::Arc::new)).collect() });
    }
    log.line(format!("Testing the picture on {} clips, at {}", clips.len(), clips.iter().map(|c| clock(c.from)).collect::<Vec<_>>().join(", ")));
    let mut search = Search::new(finest);
    let mut tried: Vec<Tried> = Vec::new();
    while let Some(q) = search.next() {
        let mut video = plan.video.clone();
        if let VideoOut::Hevc { quality, .. } = &mut video {
            *quality = Some(q);
        }
        let (mut worth, mut kbps) = (Vec::new(), 0.0);
        for (n, c) in clips.iter().enumerate() {
            set_live(s, id, |l| {
                l.step = format!("Testing quality {q}");
                l.percent = 100.0 * n as f64 / clips.len() as f64;
            })
            .await;
            let (w, k) = film.clip(&video, c, rows, to).await?;
            worth.extend(w);
            kbps += k / clips.len() as f64;
        }
        anyhow::ensure!(worth.len() >= clips.len(), "the clips can't be compared with the film");
        let score = together(&worth);
        let mean = |f: fn(&Worth) -> f64| worth.iter().map(f).sum::<f64>() / worth.len() as f64;
        log.line(format!("  quality {q}: {score:.0} of 100 (grain {:.0}, colour {:.0}), about {kbps:.0} kbit/s", mean(|w| w.grain), mean(|w| w.colour)));
        save_log(s, id, log).await;
        search.was(score >= limit);
        tried.push(Tried { quality: q, score, kbps });
    }
    set_live(s, id, |l| l.percent = 0.0).await;
    pick(&tried, limit).ok_or_else(|| anyhow::anyhow!("nothing was tested"))
}

/// "1:02:03"
fn clock(secs: f64) -> String {
    let t = secs as u64;
    format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// Measures the finished film. None: it looks good enough. Else why its
/// original should stay. An error only when the Admin stops the job.
pub(super) async fn finished(s: &AppState, id: i64, src: &Path, p: &Probe, new: &Path, limit: u32, log: &mut Log) -> anyhow::Result<Option<String>> {
    set_live(s, id, |l| l.step = "Comparing the picture with the original".into()).await;
    let limit = f64::from(limit);
    match measure(s, id, src, p, new).await {
        Ok(score) => {
            log.line(format!("The finished film looks {score:.0} of 100 like the original (at least {limit:.0})"));
            Ok((score < limit - SLACK).then(|| format!("the picture reached {score:.0} of 100, and {limit:.0} is the limit")))
        }
        Err(e) if s.processing.stopping(id) => Err(e),
        Err(e) => {
            log.line(format!("The finished film could not be compared with the original: {e:#}"));
            Ok(Some("the picture could not be compared with it".into()))
        }
    }
}

async fn measure(s: &AppState, id: i64, src: &Path, p: &Probe, new: &Path) -> anyhow::Result<f64> {
    const AROUND: usize = 3;
    let film = Film::new(s, id, src, p)?;
    let made = super::probe::probe(&new.to_string_lossy()).await?;
    let v = made.video().ok_or_else(|| anyhow::anyhow!("no video"))?;
    anyhow::ensure!((v.width, v.height) == p.video().map_or((None, None), |v| (v.width, v.height)), "it has another shape");
    let (seen, rows) = film.look().await?;
    // Between the places the clips were chosen from.
    let step = seen.get(1).map_or(0.0, |b| (b.at - seen[0].at) / 2.0);
    let light: Vec<&Seen> = seen.iter().filter(|x| x.light > f64::from(BLACK) + 8.0).collect();
    let some: Vec<f64> = (0..12.min(light.len())).map(|i| light[i * light.len() / 12.min(light.len())].at + step).collect();
    anyhow::ensure!(!some.is_empty(), "every picture looked at is black");
    let mut worth = Vec::new();
    for at in &some {
        let Some(o) = film.originals(*at, &[0], rows).await?.pop() else { continue };
        // The times in the two files can be a little apart.
        let from = (at - (AROUND as f64 + 0.5) / film.fps).max(0.0);
        let raw = grab(s, id, new, v.index, from, "", 2 * AROUND + 2, &[]).await?;
        worth.extend(film.compare(std::sync::Arc::new(o), raw, rows).await?);
    }
    anyhow::ensure!(worth.len() * 2 >= some.len(), "too few of its pictures are found again");
    Ok(together(&worth))
}

#[cfg(test)]
#[path = "quality_tests.rs"]
mod tests;
