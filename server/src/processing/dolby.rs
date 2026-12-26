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

/// The Dolby Vision data of a film, in the order the pictures are shown.
pub struct Rpus(Vec<Vec<u8>>);

impl Rpus {
    pub fn len(&self) -> usize {
        self.0.len()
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

/// Reads the Dolby Vision data of every picture in `src`.
pub fn read(src: &Path, stop: Stop) -> anyhow::Result<Rpus> {
    let order = shown_order(src, stop)?;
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
    Ok(Rpus(found))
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
pub fn put_back(made: &Path, rpus: &Rpus, fps: &str, out: &Path, stop: Stop) -> anyhow::Result<()> {
    let bare = made.with_extension("hevc");
    let result = (|| {
        let times = times(made, stop)?;
        let order = ranks(&times);
        ensure!(
            order.len() == rpus.len(),
            "the new picture has {} frames, the original {}: the Dolby Vision data doesn't fit",
            order.len(),
            rpus.len()
        );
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
            w.write_all(&rpus.0[at])?;
            Ok(())
        })?;
        ensure!(n == order.len(), "{n} pictures were written, expected {}", order.len());
        w.flush()?;
        drop(w);
        let first = times.iter().copied().fold(f64::INFINITY, f64::min);
        merge(&bare, made, fps, first, out, stop)?;
        // The times were worked out anew: every picture where it was?
        let (mut was, mut is) = (times.clone(), self::times(out, stop)?);
        was.sort_by(f64::total_cmp);
        is.sort_by(f64::total_cmp);
        ensure!(
            was.len() == is.len() && was.iter().zip(&is).all(|(a, b)| (a - b).abs() < 0.03),
            "the pictures don't come at a steady pace, so the new file would drift from the sound"
        );
        Ok(())
    })();
    let _ = std::fs::remove_file(&bare);
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

fn merge(bare: &Path, rest: &Path, fps: &str, first: f64, out: &Path, stop: Stop) -> anyhow::Result<()> {
    let said = tempfile_beside(out);
    let mut child = Killed(
        Command::new("mkvmerge")
            .args(["--quiet", "--output"])
            .arg(out)
            .args(["--default-duration", &format!("0:{fps}p")])
            .args(["--sync", &format!("0:{}", (first * 1000.0).round() as i64)])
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

fn shown_order(path: &Path, stop: Stop) -> anyhow::Result<Vec<usize>> {
    Ok(ranks(&times(path, stop)?))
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
