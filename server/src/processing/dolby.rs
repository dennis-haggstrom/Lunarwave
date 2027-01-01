//! Dolby Vision through the graphics card. Intel's encoder makes the picture
//! smaller but drops the Dolby Vision data (one RPU per picture), so that is
//! read from the original first and put into the new HEVC afterwards.
//! mkvmerge then makes the file: it writes the note that tells players it is
//! Dolby Vision, and works out the times of a bare HEVC stream.
//!
//! Disc copies are profile 7, with a second picture layer that most TVs
//! ignore and that no longer fits a new picture. They become profile 8.1.

use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use anyhow::{Context, bail, ensure};
use dolby_vision::rpu::ConversionMode;
use dolby_vision::rpu::dovi_rpu::DoviRpu;

const RPU: u8 = 62;
const ENHANCEMENT: u8 = 63;
const DELIMITER: u8 = 35;

/// The Dolby Vision data of a film, in the order the pictures are shown,
/// and when each one is.
pub struct Rpus {
    data: Vec<Vec<u8>>,
    times: Vec<f64>,
    /// Where the film starts: ffmpeg takes that off all times. The sound may
    /// start before the picture.
    start: f64,
}

impl Rpus {
    pub fn len(&self) -> usize {
        self.data.len()
    }
}

/// Told to stop (the Admin pressed Stop).
pub type Stop<'a> = &'a dyn Fn() -> bool;

const STOPPED: &str = "stopped by the Admin";

/// A child that doesn't outlive an early return.
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A file that is only needed until here.
struct Gone(std::path::PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Reads the Dolby Vision data of every picture in `src`.
pub fn read(src: &Path, stop: Stop) -> anyhow::Result<Rpus> {
    let mut times = times(src, stop)?;
    let order = ranks(&times);
    let mut found: Vec<Vec<u8>> = vec![Vec::new(); order.len()];
    let mut n = 0;
    pictures(src, SOURCE, stop, |units| {
        let at = *order.get(n).context("more pictures than the file says it has")?;
        n += 1;
        let rpu = units.iter().find(|u| kind(u) == Some(RPU));
        let rpu = rpu.with_context(|| format!("picture {n} has no Dolby Vision data"))?;
        found[at] = for_new_picture(body(rpu)).with_context(|| format!("the Dolby Vision data of picture {n}"))?;
        Ok(())
    })?;
    ensure!(n == order.len(), "{n} pictures were read, the file says {}", order.len());
    times.sort_by(f64::total_cmp);
    Ok(Rpus { data: found, times, start: start(src)? })
}

/// Where ffmpeg notes the pictures it gives the encoder of `made`.
pub fn notes(made: &Path) -> std::path::PathBuf {
    made.with_extension("pictures.txt")
}

/// What makes ffmpeg note, for every picture the encoder of `made` gets, the
/// time it has in the original (which the encoder then rounds).
pub fn note_pictures(made: &Path) -> [String; 4] {
    ["-stats_enc_pre:v:0".into(), notes(made).to_string_lossy().into(), "-stats_enc_pre_fmt:v:0".into(), "{ptsi} {tbi} {pts}".into()]
}

/// The same as `whose`, but known: from ffmpeg's notes on `made`, which has
/// `made` pictures.
/// Also how much later its times are than the original's.
fn noted(notes: &str, rpus: &[f64], start: f64, made: usize) -> anyhow::Result<(Vec<usize>, f64)> {
    let mut given: Vec<(i64, f64)> = Vec::with_capacity(made);
    for line in notes.lines() {
        let read = || {
            let mut w = line.split(' ');
            let (at, unit, out) = (w.next()?.parse::<i64>().ok()?, w.next()?.split_once('/')?, w.next()?.parse().ok()?);
            // Unknown is the largest number there is.
            let t = at as f64 * unit.0.parse::<f64>().ok()? / unit.1.parse::<f64>().ok()?;
            (at != i64::MAX && t.is_finite()).then_some((out, t))
        };
        given.push(read().with_context(|| format!("can't read \"{line}\""))?);
    }
    ensure!(given.len() == made && made > 0, "it names {} pictures, the new file has {made}", given.len());
    // As the new file shows them.
    given.sort_by_key(|g| g.0);
    ensure!(made <= rpus.len(), "it names {made} pictures, the original has {}", rpus.len());
    // ffmpeg took the film's start off. If that isn't it: whichever picture
    // of the original the first one is, all others have to fit exactly.
    let mut furthest = 0;
    let mut why = String::new();
    let others = (0..=rpus.len() - made).map(|first| rpus[first] - given[0].1);
    for shift in [start, 0.0].into_iter().chain(others) {
        let mut taken = vec![false; rpus.len()];
        let mut at = Vec::with_capacity(made);
        for (_, t) in &given {
            // Whole milliseconds on both sides.
            let from = rpus.partition_point(|r| *r < t + shift - 0.0016);
            let mut same = (from..rpus.len()).take_while(|i| rpus[*i] < t + shift + 0.0016);
            let Some(i) = same.find(|i| !taken[*i]) else {
                if at.len() >= furthest {
                    furthest = at.len();
                    why = format!("the original has no picture at {:.3} s (its first is at {:.3} s, the new file's at {:.3} s)", t + shift, rpus[0], given[0].1);
                }
                break;
            };
            taken[i] = true;
            at.push(i);
        }
        if at.len() == made {
            return Ok((at, -shift));
        }
    }
    bail!(why)
}

/// Whose data each picture of the new file gets, both in the order they are
/// shown, worked out from their times. A few pictures of the original may be missing: where a film was
/// joined, or its file is damaged, some can't be decoded, by a player either.
///
/// The encoder rounds a picture's time to whole pictures, and at a join the
/// original's times may jump by part of one. So a time alone can be nearly as
/// close to the picture beside it: what counts is where the new file has a
/// hole the original doesn't have.
fn whose(rpus: &[f64], start: f64, made: &[f64], frame: f64) -> anyhow::Result<Vec<usize>> {
    let (had, has) = (rpus.len(), made.len());
    if had == has {
        return Ok((0..has).collect());
    }
    ensure!(
        has < had && has > 0 && had - has <= (had / 1000).clamp(24, 200),
        "the new picture has {has} frames, the original {had}: the Dolby Vision data doesn't fit"
    );
    // The new file may count its time from another start. One of its ends is
    // sure to be there, or both start at the same time.
    let mut best: Option<(f64, usize, Vec<usize>)> = None;
    for shift in [start, 0.0, rpus[0] - made[0], rpus[had - 1] - made[has - 1]] {
        let at = line_up(rpus, made, frame, shift);
        let off = |n: usize| ((made[n] + shift - rpus[at[n]]) / frame).abs();
        let n = (0..has).max_by(|a, b| off(*a).total_cmp(&off(*b))).expect("at least one");
        if off(n) <= 0.8 {
            return Ok(at);
        }
        if best.as_ref().is_none_or(|b| off(n) < b.0) {
            best = Some((off(n), n, at));
        }
    }
    let (off, n, at) = best.expect("four tries");
    // A little beside it at a join: nobody sees that. Another film: no.
    ensure!(
        off <= 3.0,
        "{} of the original's pictures can't be read, and picture {n} of the new file ({:.3} s) is {off:.1} pictures away from its own ({:.3} s)",
        had - has,
        made[n],
        rpus[at[n]]
    );
    Ok(at)
}

/// The best way to skip the pictures `made` doesn't have.
fn line_up(rpus: &[f64], made: &[f64], frame: f64, shift: f64) -> Vec<usize> {
    let lost = rpus.len() - made.len();
    let away = |n: usize, k: usize| (made[n] + shift - rpus[n + k]).abs();
    // cost[k]: the pictures so far, with k of the original's skipped.
    let mut cost: Vec<f64> = (0..=lost).map(|k| away(0, k)).collect();
    // Where something was skipped: per picture, how many were before it.
    let mut skips: Vec<(usize, Vec<usize>)> = Vec::new();
    // Up to here the original's own steps are looked at for holes.
    let uneven: Vec<usize> = (1..rpus.len()).filter(|i| ((rpus[*i] - rpus[*i - 1]) / frame - 1.0).abs() > 0.3).collect();
    let mut next_uneven = 0;
    for n in 1..made.len() {
        let step = made[n] - made[n - 1];
        while uneven.get(next_uneven).is_some_and(|u| *u < n) {
            next_uneven += 1;
        }
        let hole = step > frame * 1.3 || uneven.get(next_uneven).is_some_and(|u| *u <= n + lost);
        // Rounding is at most half a picture, and a bit for the milliseconds.
        let far = |k: usize| (away(n, k) - frame * 0.53).max(0.0);
        let one = |k: usize, before: usize| (step - (rpus[n + k] - rpus[n - 1 + before])).abs() + far(k);
        if !hole {
            // Nothing is skipped here. Its step says nothing either: summed
            // over a film, the rounding would weigh more than the holes.
            for (k, c) in cost.iter_mut().enumerate() {
                *c += far(k);
            }
            continue;
        }
        let mut from = vec![0; lost + 1];
        let new = (0..=lost)
            .map(|k| {
                let (c, before) = (0..=k).rev().map(|b| (cost[b] + one(k, b), b)).min_by(|a, b| a.0.total_cmp(&b.0)).expect("k is one of them");
                from[k] = before;
                c
            })
            .collect();
        cost = new;
        skips.push((n, from));
    }
    let mut k = (0..=lost).min_by(|a, b| cost[*a].total_cmp(&cost[*b])).expect("at least one");
    let mut at = vec![0; made.len()];
    let mut end = made.len();
    for (n, from) in skips.into_iter().rev() {
        for i in n..end {
            at[i] = i + k;
        }
        end = n;
        k = from[k];
    }
    for (i, a) in at.iter_mut().enumerate().take(end) {
        *a = i + k;
    }
    at
}

/// Seconds per picture, from "24000/1001".
fn frame_time(fps: &str) -> anyhow::Result<f64> {
    let (n, d) = fps.split_once('/').unwrap_or((fps, "1"));
    let t = d.parse::<f64>()? / n.parse::<f64>()?;
    ensure!(t.is_finite() && t > 0.0, "the film doesn't say how many pictures it has a second");
    Ok(t)
}

/// The same data, as profile 8 (which has no second layer).
fn for_new_picture(nal: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut rpu = DoviRpu::parse_unspec62_nalu(nal)?;
    match rpu.dovi_profile {
        8 => return Ok(nal.to_vec()),
        7 => rpu.convert_with_mode(ConversionMode::To81)?,
        p => bail!("profile {p} can't be kept"),
    }
    rpu.write_hevc_unspec62_nalu()
}

/// Puts `rpus` into the pictures of `made` (same film, new encode) and saves
/// that as `out`, with everything else `made` has. `fps` is "24000/1001".
/// How many of the original's pictures `made` doesn't have, and why its
/// pictures had to be told apart by their times, if so.
pub fn put_back(made: &Path, rpus: &Rpus, fps: &str, out: &Path, stop: Stop) -> anyhow::Result<(usize, Option<String>)> {
    let bare = made.with_extension("hevc");
    let notes = Gone(notes(made));
    let result = (|| {
        let times = times(made, stop)?;
        let order = ranks(&times);
        let mut shown = times.clone();
        shown.sort_by(f64::total_cmp);
        let frame = frame_time(fps)?;
        let known = std::fs::read_to_string(&notes.0).context("no notes").and_then(|n| noted(&n, &rpus.times, rpus.start, shown.len()));
        let (whose, shift, unknown) = match known {
            Ok((w, shift)) => (w, shift, None),
            Err(e) => {
                let w = whose(&rpus.times, rpus.start, &shown, frame)?;
                let mut off: Vec<f64> = w.iter().zip(&shown).map(|(i, t)| t - rpus.times[*i]).collect();
                let furthest = off.iter().fold(0.0f64, |a, b| a.max(b.abs()));
                off.sort_by(f64::total_cmp);
                let shift = off[off.len() / 2];
                // The middle of what is only rounding: no shift.
                let shift = if shift.abs() < frame * 0.6 { 0.0 } else { shift };
                (w, shift, Some(format!("{e:#}; at most {furthest:.3} s apart")))
            }
        };
        // The original's own times, which the encoder rounded.
        let mut shown: Vec<f64> = whose.iter().map(|i| (rpus.times[*i] + shift).max(0.0)).collect();
        // Two at once, where a join overlaps: one after the other.
        for i in 1..shown.len() {
            shown[i] = shown[i].max(shown[i - 1] + frame / 2.0);
        }
        let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(&bare)?);
        let mut n = 0;
        pictures(made, MADE, stop, |units| {
            let at = *order.get(n).context("more pictures than the file says it has")?;
            n += 1;
            for u in units.iter().filter(|u| !matches!(kind(u), Some(RPU | ENHANCEMENT))) {
                w.write_all(u)?;
            }
            // Last in its picture, as the standard says.
            w.write_all(&[0, 0, 0, 1])?;
            w.write_all(&rpus.data[whose[at]])?;
            Ok(())
        })?;
        ensure!(n == order.len(), "{n} pictures were written, expected {}", order.len());
        w.flush()?;
        drop(w);
        merge(&bare, made, fps, &shown, out, stop)?;
        // Every picture where it was?
        let mut is = self::times(out, stop)?;
        is.sort_by(f64::total_cmp);
        ensure!(
            shown.len() == is.len() && shown.iter().zip(&is).all(|(a, b)| (a - b).abs() < 0.03),
            "the pictures of the new file don't come when they should"
        );
        Ok((rpus.len() - shown.len(), unknown))
    })();
    let _ = std::fs::remove_file(&bare);
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

fn merge(bare: &Path, rest: &Path, fps: &str, shown: &[f64], out: &Path, stop: Stop) -> anyhow::Result<()> {
    let said = tempfile_beside(out);
    // A bare stream has no times: one line per picture, as they are shown.
    let list = out.with_extension("times.txt");
    let mut lines = String::from("# timestamp format v2\n");
    for t in exact(shown, frame_time(fps)?) {
        lines.push_str(&format!("{:.6}\n", t * 1000.0));
    }
    std::fs::write(&list, lines)?;
    let _list = Gone(list.clone());
    let mut child = Killed(
        Command::new("mkvmerge")
            .args(["--quiet", "--output"])
            .arg(out)
            .args(["--default-duration", &format!("0:{fps}p")])
            .args(["--timestamps", &format!("0:{}", list.display())])
            .arg(bare)
            .arg("--no-video")
            .arg(rest)
            .stdin(Stdio::null())
            .stdout(std::fs::File::create(&said)?)
            .stderr(Stdio::null())
            .spawn()
            .context("could not start mkvmerge")?,
    );
    let status = loop {
        if let Some(s) = child.0.try_wait()? {
            break s;
        }
        if stop() {
            let _ = std::fs::remove_file(&said);
            bail!(STOPPED);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let words = std::fs::read_to_string(&said).unwrap_or_default();
    let _ = std::fs::remove_file(&said);
    // 1 = done, with warnings.
    ensure!(matches!(status.code(), Some(0 | 1)), "mkvmerge failed: {}", words.lines().last().unwrap_or("no message"));
    Ok(())
}

/// The times without the rounding to whole milliseconds they have in a file:
/// mkvmerge works out the pictures per second from them.
fn exact(shown: &[f64], frame: f64) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(shown.len());
    for t in shown {
        let on = out.last().map(|last| last + ((t - last) / frame).round().max(1.0) * frame);
        // After a jump: from there on.
        out.push(on.filter(|on| (on - t).abs() < 0.002).unwrap_or(*t));
    }
    out
}

fn tempfile_beside(out: &Path) -> std::path::PathBuf {
    out.with_extension("mkvmerge.txt")
}

/// Where the file starts, picture or sound.
fn start(path: &Path) -> anyhow::Result<f64> {
    let said = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=start_time", "-of", "csv=p=0"])
        .arg(path)
        .stdin(Stdio::null())
        .output()?;
    // Some don't say.
    Ok(String::from_utf8_lossy(&said.stdout).trim().parse().unwrap_or(0.0))
}

/// When each picture is shown, in the order they lie in the file.
fn times(path: &Path, stop: Stop) -> anyhow::Result<Vec<f64>> {
    let mut child = Killed(
        Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "V:0", "-show_entries", "packet=pts_time", "-of", "csv=p=0"])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut out = Vec::new();
    for line in std::io::BufRead::lines(std::io::BufReader::new(child.0.stdout.take().expect("stdout"))) {
        let line = line?;
        let t = line.trim().trim_end_matches(',');
        if t.is_empty() {
            continue;
        }
        out.push(t.parse::<f64>().with_context(|| format!("a picture without a time ({t})"))?);
        if out.len() % 1000 == 0 && stop() {
            bail!(STOPPED);
        }
    }
    ensure!(child.0.wait()?.success(), "ffprobe could not read the pictures");
    ensure!(!out.is_empty(), "no pictures");
    Ok(out)
}

/// The place of each picture among all, by the time it is shown.
fn ranks(times: &[f64]) -> Vec<usize> {
    let mut by: Vec<usize> = (0..times.len()).collect();
    by.sort_by(|a, b| times[*a].total_cmp(&times[*b]));
    let mut out = vec![0; times.len()];
    for (rank, i) in by.into_iter().enumerate() {
        out[i] = rank;
    }
    out
}

/// ffmpeg's filters for a file made here: a delimiter before every picture.
const MADE: &str = "hevc_mp4toannexb,hevc_metadata=aud=insert";

/// The same for an original, of which only the Dolby Vision data is used. Its
/// "end of sequence" and "end of stream" marks (36, 37) go first: Harry Potter
/// and the Half-Blood Prince ends with one that is cut short, and ffmpeg then
/// drops the whole last picture with it.
const SOURCE: &str = "filter_units=remove_types=36|37,hevc_mp4toannexb,hevc_metadata=aud=insert";

/// Hands over the film's pictures one by one, each as its NAL units (start
/// codes included), cut at the delimiters that `filters` put there.
fn pictures(path: &Path, filters: &str, stop: Stop, mut each: impl FnMut(&[&[u8]]) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut child = Killed(
        Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-map", "0:V:0", "-c", "copy", "-bsf:v", filters, "-f", "hevc", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut from = child.0.stdout.take().expect("stdout");
    let mut split = Splitter::default();
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        if stop() {
            bail!(STOPPED);
        }
        let n = from.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        split.add(&chunk[..n], &mut each)?;
    }
    ensure!(child.0.wait()?.success(), "ffmpeg could not read the picture");
    split.end(&mut each)
}

/// Cuts a bare HEVC stream into pictures: at the delimiter after each.
#[derive(Default)]
struct Splitter {
    buf: Vec<u8>,
    /// Where the units found so far in `buf` start.
    starts: Vec<usize>,
    /// Up to here `buf` has been searched.
    seen: usize,
}

impl Splitter {
    fn add(&mut self, data: &[u8], each: &mut impl FnMut(&[&[u8]]) -> anyhow::Result<()>) -> anyhow::Result<()> {
        self.buf.extend_from_slice(data);
        // The byte after a start code says what the unit is.
        while self.seen + 3 < self.buf.len() {
            let b = &self.buf[self.seen..];
            if b[2] > 1 {
                self.seen += 3;
                continue;
            }
            if b[0] == 0 && b[1] == 0 && b[2] == 1 {
                let at = self.seen;
                if (b[3] >> 1) & 0x3f == DELIMITER && self.has_picture() {
                    self.give(at, each)?;
                    self.buf.drain(..at);
                    self.seen = 0;
                }
                self.starts.push(self.seen);
                self.seen += 3;
            } else {
                self.seen += 1;
            }
        }
        Ok(())
    }

    /// Whether `buf` holds (a part of) the picture itself yet. Some films,
    /// such as Avengers: Age of Ultron, have two delimiters before each: the
    /// second one starts nothing new.
    fn has_picture(&self) -> bool {
        self.starts.iter().any(|s| kind(&self.buf[*s..]).is_some_and(|k| k < 32))
    }

    fn give(&mut self, end: usize, each: &mut impl FnMut(&[&[u8]]) -> anyhow::Result<()>) -> anyhow::Result<()> {
        let ends = self.starts.iter().skip(1).copied().chain([end]);
        let units: Vec<&[u8]> = self.starts.iter().zip(ends).map(|(a, b)| &self.buf[*a..b]).collect();
        each(&units)?;
        self.starts.clear();
        Ok(())
    }

    fn end(mut self, each: &mut impl FnMut(&[&[u8]]) -> anyhow::Result<()>) -> anyhow::Result<()> {
        if !self.starts.is_empty() {
            self.give(self.buf.len(), each)?;
        }
        Ok(())
    }
}

/// What a unit (with its three-byte start code) is.
fn kind(unit: &[u8]) -> Option<u8> {
    unit.get(3).map(|b| (b >> 1) & 0x3f)
}

/// The unit without its start code and the zeros after it.
fn body(unit: &[u8]) -> &[u8] {
    let b = &unit[3..];
    &b[..b.len() - b.iter().rev().take_while(|x| **x == 0).count()]
}

#[cfg(test)]
#[path = "dolby_tests.rs"]
pub(super) mod tests;
