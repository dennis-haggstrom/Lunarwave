//! Reads picture subtitles (Blu-ray PGS) as text, so they can be shown as
//! SRT on every device. The pictures are taken out of the film as they are,
//! drawn as black letters on white and read by Tesseract (English and
//! Swedish).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use tokio::process::Command;

use crate::subfix::Cue;

/// One picture of text and when it shows. A subtitle with lines at the top
/// and at the bottom of the screen has a picture for each.
struct Shown {
    start: i64,
    end: i64,
    pictures: Vec<Gray>,
}

/// Dark letters on white.
#[derive(Clone, PartialEq)]
struct Gray {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

/// White around the letters: Tesseract misses text that touches the edge.
const MARGIN: usize = 20;
/// How high a line of text is made before it's read.
const LINE: usize = 56;
/// Pictures handed to one Tesseract.
const BATCH: usize = 60;
/// Tesseracts at once.
const READERS: usize = 4;

fn u16be(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(*b.get(at)?) << 8 | usize::from(*b.get(at + 1)?))
}

/// The run-length code of a PGS picture as palette numbers.
fn unpack(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let (mut x, mut y, mut i) = (0, 0, 0);
    while i < data.len() && y < h {
        let (mut n, mut color) = (1, data[i]);
        i += 1;
        if color == 0 {
            let Some(&f) = data.get(i) else { break };
            i += 1;
            if f == 0 {
                x = 0;
                y += 1;
                continue;
            }
            n = usize::from(f & 0x3f);
            if f & 0x40 != 0 {
                let Some(&low) = data.get(i) else { break };
                n = n << 8 | usize::from(low);
                i += 1;
            }
            if f & 0x80 != 0 {
                let Some(&c) = data.get(i) else { break };
                color = c;
                i += 1;
            }
        }
        let to = (x + n).min(w);
        out[y * w + x.min(w)..y * w + to].fill(color);
        x = to;
    }
    out
}

struct Object {
    w: usize,
    h: usize,
    data: Vec<u8>,
}

/// The letters are bright and their outline dark: how bright a point is,
/// times how solid, is how much ink it gets.
fn draw(o: &Object, ink: &[u8; 256]) -> Option<Gray> {
    let px = unpack(&o.data, o.w, o.h);
    let most = px.iter().map(|p| ink[usize::from(*p)]).max().unwrap_or(0);
    if most < 40 {
        return None;
    }
    let (w, h) = (o.w + 2 * MARGIN, o.h + 2 * MARGIN);
    let mut g = Gray { w, h, px: vec![255; w * h] };
    for y in 0..o.h {
        for x in 0..o.w {
            let v = u32::from(ink[usize::from(px[y * o.w + x])]) * 255 / u32::from(most);
            g.px[(y + MARGIN) * w + x + MARGIN] = 255 - v as u8;
        }
    }
    Some(g)
}

/// The pictures of a .sup file, in order.
fn pictures(sup: &[u8]) -> Vec<Shown> {
    let mut out: Vec<Shown> = Vec::new();
    let mut palettes: HashMap<u8, [u8; 256]> = HashMap::new();
    let mut objects: HashMap<usize, Object> = HashMap::new();
    // The set being read: its time, palette and (object, height on screen).
    let mut set: Option<(i64, u8, Vec<(usize, usize)>)> = None;
    let mut at = 0;
    while at + 13 <= sup.len() && &sup[at..at + 2] == b"PG" {
        let pts = u32::from_be_bytes([sup[at + 2], sup[at + 3], sup[at + 4], sup[at + 5]]);
        let kind = sup[at + 10];
        let size = u16be(sup, at + 11).unwrap_or(0);
        let Some(b) = sup.get(at + 13..at + 13 + size) else { break };
        at += 13 + size;
        match kind {
            // What is on screen from now on.
            0x16 if b.len() >= 11 => {
                if b[7] & 0x80 != 0 {
                    objects.clear();
                    palettes.clear();
                }
                let mut on = Vec::new();
                let mut i = 11;
                for _ in 0..b[10] {
                    let (Some(id), Some(flags), Some(y)) = (u16be(b, i), b.get(i + 3), u16be(b, i + 6)) else { break };
                    on.push((id, y));
                    i += if flags & 0x80 != 0 { 16 } else { 8 };
                }
                on.sort_by_key(|o| o.1);
                set = Some((i64::from(pts) / 90, b[9], on));
            }
            // Colours: number, brightness, two for the hue, how solid.
            0x14 if b.len() >= 2 => {
                let p = palettes.entry(b[0]).or_insert([0; 256]);
                for e in b[2..].chunks_exact(5) {
                    let bright = (u32::from(e[1]).saturating_sub(16) * 255 / 219).min(255);
                    p[usize::from(e[0])] = (bright * u32::from(e[4]) / 255) as u8;
                }
            }
            // A picture, in one or more parts.
            0x15 if b.len() >= 4 => {
                let Some(id) = u16be(b, 0) else { continue };
                if b[3] & 0x80 != 0 {
                    if let (Some(w), Some(h)) = (u16be(b, 7), u16be(b, 9)) {
                        if w * h <= 4096 * 2304 {
                            objects.insert(id, Object { w, h, data: b[11..].to_vec() });
                        }
                    }
                } else if let Some(o) = objects.get_mut(&id) {
                    o.data.extend_from_slice(&b[4..]);
                }
            }
            // All of it is here.
            0x80 => {
                let Some((t, palette, on)) = set.take() else { continue };
                let ink = palettes.get(&palette).copied().unwrap_or([0; 256]);
                let now: Vec<Gray> = on.iter().filter_map(|(id, _)| draw(objects.get(id)?, &ink)).collect();
                if let Some(last) = out.last_mut().filter(|l| l.end == i64::MAX) {
                    // The same again (a disc repeats it so players can jump in).
                    if last.pictures == now {
                        continue;
                    }
                    last.end = t;
                }
                if !now.is_empty() {
                    out.push(Shown { start: t, end: i64::MAX, pictures: now });
                }
            }
            _ => {}
        }
    }
    if let Some(last) = out.last_mut().filter(|l| l.end == i64::MAX) {
        last.end = last.start + 4000;
    }
    out.retain(|s| s.end > s.start);
    out
}

/// Rows with letters in them, as (from, to), one for each line of text. Two
/// lines read together come out worse than each alone. `tall` is how high a
/// line is as a rule, once that is known.
fn rows(g: &Gray, tall: Option<usize>) -> Vec<(usize, usize)> {
    let ink: Vec<u32> = g.px.chunks_exact(g.w).map(|r| r.iter().map(|p| u32::from(255 - p)).sum()).collect();
    let mut parts: Vec<(usize, usize)> = Vec::new();
    let mut from = None;
    for (y, i) in ink.iter().chain(std::iter::once(&0)).enumerate() {
        match (from, *i > 200) {
            (None, true) => from = Some(y),
            (Some(f), false) => {
                parts.push((f, y));
                from = None;
            }
            _ => {}
        }
    }
    let most = tall.unwrap_or_else(|| parts.iter().map(|p| p.1 - p.0).max().unwrap_or(0));
    // The ring of an Å and the dots of an Ö belong to the letters below.
    let mut lines: Vec<(usize, usize)> = Vec::new();
    for p in parts {
        match lines.last_mut() {
            Some(l) if (l.1 - l.0) * 5 < most * 2 && (p.0 - l.1) * 4 < most => l.1 = p.1,
            Some(l) if (p.1 - p.0) * 5 < most * 2 && (p.0 - l.1) * 8 < most => l.1 = p.1,
            _ => lines.push(p),
        }
    }
    let Some(tall) = tall.filter(|t| *t > 0) else { return lines };
    // Lines so close that they touch: cut where there is least ink.
    lines
        .into_iter()
        .flat_map(|(a, b)| {
            let n = ((b - a) as f64 / tall as f64 / 1.05).round().max(1.0) as usize;
            let step = (b - a) / n;
            let mut cuts = vec![a];
            for k in 1..n {
                let mid = a + k * step;
                cuts.push((mid - step / 4..mid + step / 4).min_by_key(|y| ink[*y]).unwrap_or(mid));
            }
            cuts.push(b);
            cuts.windows(2).map(|c| (c[0], c[1])).collect::<Vec<_>>()
        })
        .collect()
}

/// One line of it, as big as Tesseract reads best, with white around it.
fn line_of(g: &Gray, (from, to): (usize, usize), scale: f64) -> Gray {
    let (w, h) = ((g.w as f64 * scale) as usize, ((to - from) as f64 * scale) as usize + 2 * MARGIN);
    let mut out = Gray { w, h, px: vec![255; w * h] };
    let at = |x: usize, y: usize| f64::from(g.px[(from + y).min(to - 1) * g.w + x.min(g.w - 1)]);
    // Bigger: between the four nearest points. Smaller: the mean of those that fit.
    let n = (1.0 / scale).ceil().max(1.0) as usize;
    for y in 0..h - 2 * MARGIN {
        for x in 0..w {
            let mut sum = 0.0;
            for sy in 0..n {
                for sx in 0..n {
                    let fx = ((x as f64 + (sx as f64 + 0.5) / n as f64) / scale - 0.5).max(0.0);
                    let fy = ((y as f64 + (sy as f64 + 0.5) / n as f64) / scale - 0.5).max(0.0);
                    let (x0, y0) = (fx as usize, fy as usize);
                    let (dx, dy) = (fx - x0 as f64, fy - y0 as f64);
                    sum += (at(x0, y0) * (1.0 - dx) + at(x0 + 1, y0) * dx) * (1.0 - dy) + (at(x0, y0 + 1) * (1.0 - dx) + at(x0 + 1, y0 + 1) * dx) * dy;
                }
            }
            out.px[(y + MARGIN) * w + x] = (sum / (n * n) as f64) as u8;
        }
    }
    out
}

/// Typical slips of the reader, put right.
fn tidy(text: &str, code: &str) -> String {
    static LONE_L: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(^|[\s\x22(\-])l($|[\s,.!?])").unwrap());
    static L_FOR_I: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\bl('(?:m|ll|ve|d)|[fnst])\b").unwrap());
    // Music notes come out as a lone sign or letter at either end of a line.
    static NOTE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[♪♫#$&£¢§*»«>~]+\s+|\s+[♪♫#$&£¢§*»«>~]+$").unwrap());
    // "1 told you", "1am", "lam I": the English I, first in a sentence.
    static ONE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(^|[.!?] |^- ?|\x22)[1l\]](,| ?am\b| (?:told|think|don't|didn't|can't|won't|have|haven't|had|was|wasn't|can|could|couldn't|know|knew|want|wanted|just|will|would|never|did|do|see|saw|need|said|say|love|like|hope|got|guess|mean|thought|really|should|must|swear|wish|feel|felt|heard|found)\b)").unwrap()
    });
    let text = text.replace(['‘', '’', '´', '`'], "'").replace(['“', '”', '„'], "\"").replace(['—', '–'], "-").replace('|', "I").replace('…', "...");
    let mut lines = Vec::new();
    for l in text.lines() {
        let l = NOTE.replace_all(l.trim(), "");
        // Twice: two in a row share the space between them.
        let l = LONE_L.replace_all(&l, "${1}I${2}");
        let l = LONE_L.replace_all(&l, "${1}I${2}");
        let l = if code == "en" {
            let l = ONE.replace_all(&l, |m: &regex::Captures| if &m[2] == "am" { format!("{}I am", &m[1]) } else { format!("{}I{}", &m[1], &m[2]) });
            L_FOR_I.replace_all(&l, "I$1").into_owned()
        } else {
            l.into_owned()
        };
        // Specks of dirt have no letter or number in them.
        if l.chars().any(char::is_alphanumeric) || l.trim_matches(['.', '!', '?', '-', ' ', '"']).is_empty() && l.contains(['.', '!', '?']) {
            lines.push(l);
        }
    }
    lines.join("\n")
}

/// A folder for the pictures that is gone when it's let go of.
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The picture tracks of one film, taken out as they are.
pub struct Pictures {
    dir: Scratch,
    lost: Vec<usize>,
}

impl Pictures {
    /// Takes the given subtitle tracks out in one go: the whole film has to
    /// be read for them.
    pub async fn take(path: &str, tracks: &[usize]) -> anyhow::Result<Pictures> {
        let dir = Scratch(std::env::temp_dir().join(format!("palantiri-ocr-{}", crate::unique())));
        tokio::fs::create_dir_all(&dir.0).await?;
        let mut cmd = crate::subfix::ffmpeg();
        cmd.args(["-nostdin", "-v", "error", "-y", "-i", path]);
        for t in tracks {
            cmd.args(["-map", &format!("0:s:{t}"), "-c", "copy", "-f", "sup"]).arg(dir.0.join(format!("{t}.sup")));
        }
        let out = cmd.kill_on_drop(true).output().await?;
        anyhow::ensure!(out.status.success(), "ffmpeg couldn't take the pictures out: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
        let lost = tracks.iter().copied().filter(|t| !dir.0.join(format!("{t}.sup")).exists()).collect();
        Ok(Pictures { dir, lost })
    }

    /// The text of one of them.
    pub async fn read(&self, track: usize, code: &str) -> anyhow::Result<Vec<Cue>> {
        anyhow::ensure!(!self.lost.contains(&track), "the track is empty");
        read_sup(&self.dir.0.join(format!("{track}.sup")), code).await
    }
}

pub(crate) async fn read_sup(sup: &Path, code: &str) -> anyhow::Result<Vec<Cue>> {
    let lang = match code {
        "en" => "eng",
        "sv" => "swe",
        _ => anyhow::bail!("no reader for {code}"),
    };
    let bytes = tokio::fs::read(sup).await?;
    let shown = tokio::task::spawn_blocking(move || pictures(&bytes)).await?;
    let (shown, all) = tokio::task::spawn_blocking(move || {
        // How high a line is as a rule in this film.
        let mut heights: Vec<usize> = shown.iter().flat_map(|s| &s.pictures).flat_map(|p| rows(p, None)).map(|r| r.1 - r.0).collect();
        heights.sort_unstable();
        let tall = heights.get(heights.len() / 2).copied().unwrap_or(LINE).max(8);
        let scale = LINE as f64 / tall as f64;
        let mut all: Vec<(usize, Gray)> = Vec::new();
        for (i, s) in shown.iter().enumerate() {
            for p in &s.pictures {
                all.extend(rows(p, Some(tall)).into_iter().map(|r| (i, line_of(p, r, scale))));
            }
        }
        (shown, all)
    })
    .await?;
    let mut texts: Vec<Vec<String>> = vec![Vec::new(); shown.len()];
    use futures_util::stream::StreamExt;
    let dir = Scratch(std::env::temp_dir().join(format!("palantiri-ocr-{}", crate::unique())));
    tokio::fs::create_dir_all(&dir.0).await?;
    let mut jobs = Vec::new();
    for (n, batch) in all.chunks(BATCH).enumerate() {
        jobs.push(read_batch(&dir.0, n, batch, lang));
    }
    // In order, so the top line of a picture stays above the bottom one.
    let mut jobs = futures_util::stream::iter(jobs).buffered(READERS);
    while let Some(done) = jobs.next().await {
        for (i, t) in done? {
            let t = tidy(&t, code);
            if !t.is_empty() {
                texts[i].push(t);
            }
        }
    }
    drop(jobs);
    let mut cues: Vec<Cue> = Vec::new();
    for (s, t) in shown.iter().zip(texts) {
        if t.is_empty() {
            continue;
        }
        let text = t.join("\n");
        // A line that fades in or out is many pictures of the same text.
        if let Some(last) = cues.last_mut().filter(|l| l.text == text && s.start - l.end < 100) {
            last.end = s.end;
            continue;
        }
        cues.push(Cue { start: s.start, end: s.end, text });
    }
    mend(&mut cues, code).await;
    Ok(cues)
}

/// Letters the reader takes for one another.
const ALIKE: &[(&str, &str)] = &[("l", "I"), ("I", "l"), ("1", "I"), ("1", "l"), ("a", "d"), ("t", "i"), ("rn", "m"), ("0", "O"), ("0", "o"), ("vv", "w")];

/// Words no dictionary knows that are one look-alike letter away from
/// exactly one known word: "bodae" was "bodde", "lan" was "Ian". A word that
/// comes back again and again is a name, and stays.
async fn mend(cues: &mut [Cue], code: &str) {
    static WORD: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[\p{L}\d]{3,}").unwrap());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for c in cues.iter() {
        for w in WORD.find_iter(&c.text).filter(|w| w.as_str().chars().any(char::is_alphabetic)) {
            *seen.entry(w.as_str().to_string()).or_default() += 1;
        }
    }
    let Ok(unknown) = crate::subquality::unknown(seen.keys().map(String::as_str), code).await else { return };
    let mut tries: Vec<(String, String)> = Vec::new();
    for w in unknown.iter().filter(|w| seen.get(*w).is_some_and(|n| *n <= 3)) {
        for (from, to) in ALIKE {
            for (i, _) in w.match_indices(from) {
                // A capital I only starts a word, or is among other capitals.
                if *to == "I" && i > 0 && !w[..i].chars().all(char::is_uppercase) {
                    continue;
                }
                tries.push((w.clone(), format!("{}{to}{}", &w[..i], &w[i + from.len()..])));
            }
        }
    }
    let Ok(wrong) = crate::subquality::unknown(tries.iter().map(|t| t.1.as_str()), code).await else { return };
    let mut right: HashMap<String, Option<String>> = HashMap::new();
    for (w, t) in tries.into_iter().filter(|t| !wrong.contains(&t.1)) {
        right.entry(w).and_modify(|r| if r.as_ref() != Some(&t) { *r = None }).or_insert(Some(t));
    }
    let mut ended = false;
    for c in cues.iter_mut() {
        c.text = WORD.replace_all(&c.text, |m: &regex::Captures| right.get(&m[0]).cloned().flatten().unwrap_or_else(|| m[0].to_string())).into_owned();
        // A small letter that looks like its capital, first in a sentence.
        if let Some(f) = c.text.chars().next().filter(|f| ended && "ckosuvwxz".contains(*f)) {
            c.text.replace_range(..1, &f.to_uppercase().to_string());
        }
        ended = c.text.ends_with(['.', '!', '?']) && !c.text.ends_with("...");
    }
}

async fn read_batch(dir: &Path, n: usize, batch: &[(usize, Gray)], lang: &str) -> anyhow::Result<Vec<(usize, String)>> {
    let mut list = String::new();
    let mut files = Vec::new();
    for (k, (_, g)) in batch.iter().enumerate() {
        let f = dir.join(format!("{n}-{k}.pgm"));
        let mut b = format!("P5\n{} {}\n255\n", g.w, g.h).into_bytes();
        b.extend_from_slice(&g.px);
        tokio::fs::write(&f, b).await?;
        list.push_str(&format!("{}\n", f.display()));
        files.push(f);
    }
    let names = dir.join(format!("{n}.txt"));
    tokio::fs::write(&names, list).await?;
    let out = Command::new("nice")
        .args(["-n", "10", "tesseract"])
        .arg(&names)
        .args(["stdout", "-l", lang, "--psm", "7", "--dpi", "150", "tsv"])
        .env("OMP_THREAD_LIMIT", "1")
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("tesseract: {e}"))?;
    for f in files {
        let _ = tokio::fs::remove_file(f).await;
    }
    anyhow::ensure!(out.status.success(), "tesseract isn't there or failed: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
    Ok(batch.iter().zip(pages(&String::from_utf8_lossy(&out.stdout), batch.len())).map(|((i, _), t)| (*i, t)).collect())
}

/// Tesseract's table as the text of each picture. (Its plain text leaves out
/// the mark between pictures when one is empty.) The columns: level, page,
/// block, paragraph, line, word, four for the place, how sure, the word.
fn pages(table: &str, n: usize) -> Vec<String> {
    let mut out = vec![String::new(); n];
    let mut line = "";
    for l in table.lines() {
        let c: Vec<&str> = l.splitn(12, '\t').collect();
        let (Some(&"5"), Some(page), Some(word)) = (c.first(), c.get(1).and_then(|p| p.parse::<usize>().ok()), c.get(11)) else { continue };
        let Some(text) = page.checked_sub(1).and_then(|p| out.get_mut(p)) else { continue };
        // Everything before the word's own number says which line it is on.
        let here = &l[..c[..5].iter().map(|x| x.len() + 1).sum()];
        if !text.is_empty() {
            text.push(if here == line { ' ' } else { '\n' });
        }
        text.push_str(word.trim());
        line = here;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(t: u32, kind: u8, body: &[u8]) -> Vec<u8> {
        let mut b = b"PG".to_vec();
        b.extend((t * 90).to_be_bytes());
        b.extend([0; 4]);
        b.push(kind);
        b.extend((body.len() as u16).to_be_bytes());
        b.extend(body);
        b
    }

    /// What is on screen: nothing, or picture 0.
    fn screen(t: u32, state: u8, on: bool) -> Vec<u8> {
        let mut b = vec![7, 128, 4, 56, 16, 0, 0, state, 0, 0, u8::from(on)];
        if on {
            b.extend([0, 0, 0, 0, 0, 100, 3, 132]);
        }
        part(t, 0x16, &b)
    }

    #[test]
    fn pictures_and_their_times() {
        let colors = part(1000, 0x14, &[0, 0, 1, 16, 128, 128, 255, 2, 235, 128, 128, 255]);
        // 4 × 2: a dark outline around two bright points; the picture comes
        // in two parts.
        let first = part(1000, 0x15, &[0, 0, 0, 0x80, 0, 0, 14, 0, 4, 0, 2, 1, 2, 2]);
        let last = part(1000, 0x15, &[0, 0, 0, 0x40, 1, 0, 0, 0, 0x84, 1, 0, 0]);
        let end = |t| part(t, 0x80, &[]);
        let one: Vec<u8> = [screen(1000, 0x80, true), colors.clone(), first.clone(), last.clone(), end(1000)].concat();
        // Repeated halfway, then taken away.
        let again = [screen(2000, 0x80, true), colors, first, last, end(2000)].concat();
        let sup = [one, again, screen(3500, 0, false), end(3500)].concat();
        let p = pictures(&sup);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].start, p[0].end), (1000, 3500));
        let g = &p[0].pictures[0];
        assert_eq!((g.w, g.h), (4 + 2 * MARGIN, 2 + 2 * MARGIN));
        let row = |y: usize| &g.px[(y + MARGIN) * g.w + MARGIN..][..4];
        assert_eq!(row(0), [255, 0, 0, 255]);
        assert_eq!(row(1), [255; 4]);
        // Cut off in the middle: no panic, and what came before is kept.
        for n in 0..sup.len() {
            pictures(&sup[..n]);
        }
    }

    #[test]
    fn slips_are_put_right() {
        assert_eq!(tidy("l'm here, and l know lf\n| do", "en"), "I'm here, and I know If\nI do");
        assert_eq!(tidy("♪ La la la ♪\n~", "en"), "La la la");
        assert_eq!(tidy("- “Ja”\n...", "sv"), "- \"Ja\"\n...");
        assert_eq!(tidy("l", "sv"), "I");
        assert_eq!(tidy("1am sure. 1 told you.\nAt 1 of them, 1am.", "en"), "I am sure. I told you.\nAt 1 of them, 1am.");
    }

    #[tokio::test]
    async fn words_are_mended() {
        let mut c: Vec<Cue> = ["Tell lan I said hello.", "Hagrid, he is ill.", "vell, no", "And so"].iter().map(|t| Cue { start: 0, end: 1, text: t.to_string() }).collect();
        // No hunspell on this machine: nothing to test.
        if crate::subquality::unknown(["hello"].into_iter(), "en").await.map_or(true, |u| !u.is_empty()) {
            return;
        }
        mend(&mut c, "en").await;
        assert_eq!(c[0].text, "Tell Ian I said hello.");
        assert_eq!(c[1].text, "Hagrid, he is ill.");
        assert_eq!(c[2].text, "Vell, no");
        assert_eq!(c[3].text, "And so");
    }

    #[test]
    fn a_table_becomes_lines() {
        let t = "level\tpage_num\n1\t1\t0\t0\t0\t0\t0\t0\t9\t9\t-1\t\n5\t2\t1\t1\t1\t1\t0\t0\t9\t9\t96.1\tOh,\n5\t2\t1\t1\t1\t2\t0\t0\t9\t9\t91\tno!\n5\t2\t1\t1\t2\t1\t0\t0\t9\t9\t90\tRun!\n";
        assert_eq!(pages(t, 3), ["", "Oh, no!\nRun!", ""]);
    }

    /// Reads real or drawn .sup files: OCR_SUPS=a.en.sup,b.sv.sup, and
    /// writes a.en.srt and so on next to them.
    #[tokio::test]
    #[ignore]
    async fn reads_files() {
        for f in std::env::var("OCR_SUPS").unwrap().split(',') {
            let code = if f.ends_with(".sv.sup") { "sv" } else { "en" };
            let t = std::time::Instant::now();
            let c = read_sup(Path::new(f), code).await.unwrap();
            println!("{f}: {} lines in {:.1} s", c.len(), t.elapsed().as_secs_f64());
            std::fs::write(f.replace(".sup", ".srt"), crate::subfix::write_srt(&c)).unwrap();
        }
    }
}
