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
    pictures(src, stop, |units| {
        let at = *order.get(n).context("more pictures than the file says it has")?;
        n += 1;
        let rpu = units.iter().find(|u| kind(u) == Some(RPU));
        let rpu = rpu.with_context(|| format!("picture {n} has no Dolby Vision data"))?;
        found[at] = for_new_picture(body(rpu)).with_context(|| format!("the Dolby Vision data of picture {n}"))?;
        Ok(())
    })?;
    ensure!(n == order.len(), "{n} pictures were read, the file says {}", order.len());
    times.sort_by(f64::total_cmp);
    Ok(Rpus { data: found, times })
}

/// Whose data each picture of the new file gets, both in the order they are
/// shown. A few pictures of the original may be missing: where a film was
/// joined, or its file is damaged, some can't be decoded, by a player either.
fn whose(rpus: &[f64], made: &[f64], frame: f64) -> anyhow::Result<Vec<usize>> {
    let (had, has) = (rpus.len(), made.len());
    if had == has {
        return Ok((0..has).collect());
    }
    ensure!(
        has < had && has > 0 && had - has <= (had / 1000).max(24),
        "the new picture has {has} frames, the original {had}: the Dolby Vision data doesn't fit"
    );
    // The new file may count its time from another start. One of its ends is
    // sure to be there, or both start at the same time.
    let starts = [0.0, rpus[0] - made[0], rpus[had - 1] - made[has - 1]];
    starts
        .iter()
        .find_map(|shift| {
            let mut from = 0;
            made.iter()
                .map(|t| {
                    let t = t + shift;
                    let at = from + rpus[from..].iter().position(|r| *r > t - frame * 0.4)?;
                    from = at + 1;
                    ((rpus[at] - t).abs() < frame * 0.4).then_some(at)
                })
                .collect::<Option<Vec<_>>>()
        })
        .with_context(|| format!("{} of the original's pictures can't be read, and the times of the others don't match", had - has))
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
/// How many of the original's pictures `made` doesn't have.
pub fn put_back(made: &Path, rpus: &Rpus, fps: &str, out: &Path, stop: Stop) -> anyhow::Result<usize> {
    let bare = made.with_extension("hevc");
    let result = (|| {
        let times = times(made, stop)?;
        let order = ranks(&times);
        let mut shown = times.clone();
        shown.sort_by(f64::total_cmp);
        let whose = whose(&rpus.times, &shown, frame_time(fps)?)?;
        let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(&bare)?);
        let mut n = 0;
        pictures(made, stop, |units| {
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
        Ok(rpus.len() - shown.len())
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
    let Some(first) = shown.first() else { return Vec::new() };
    let on: Vec<f64> = shown.iter().map(|t| first + ((t - first) / frame).round() * frame).collect();
    // Not a steady film: as they are.
    if on.iter().zip(shown).all(|(a, b)| (a - b).abs() < 0.003) { on } else { shown.to_vec() }
}

fn tempfile_beside(out: &Path) -> std::path::PathBuf {
    out.with_extension("mkvmerge.txt")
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

/// Hands over the film's pictures one by one, each as its NAL units (start
/// codes included). ffmpeg puts a delimiter before every picture.
fn pictures(path: &Path, stop: Stop, mut each: impl FnMut(&[&[u8]]) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut child = Killed(
        Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-map", "0:V:0", "-c", "copy", "-bsf:v", "hevc_mp4toannexb,hevc_metadata=aud=insert", "-f", "hevc", "pipe:1"])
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

/// Cuts a bare HEVC stream into pictures.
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
                if (b[3] >> 1) & 0x3f == DELIMITER && !self.starts.is_empty() {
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
mod tests;
