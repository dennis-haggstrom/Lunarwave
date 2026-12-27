//! Listens to what is said on an audio track, so nobody has to: a few short
//! pieces of the film are turned into text (Whisper, on the CPU) and compared
//! with the film's own subtitles and with the other track.
//!
//! The film's track says what the subtitles say. A commentary says something
//! else, and talks about scenes, cameras and actors. Two mixes of the same
//! film (Atmos and an old stereo, say) differ a lot in loudness, but the words
//! are the same.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::subfix::Cue;

/// Length of one piece, in seconds. Whisper takes at most 30.
const PIECE: f64 = 25.0;
/// Pieces for telling two tracks apart, and for one that is probably fine.
pub const MANY: usize = 8;
pub const FEW: usize = 4;

/// From this share of the subtitles' word pairs heard, it is the film.
const FILM: f64 = 0.25;
/// Up to this share, it isn't. Unrelated English shares 1-4%, and a
/// commentary lets a line of the film through now and then.
const NOT_FILM: f64 = 0.12;
/// From this share of word pairs in common, two tracks say the same.
const SAME: f64 = 0.3;

/// From this share of four-word runs found anywhere in the subtitles, it is
/// the film. A commentary has next to none.
const ANYWHERE: f64 = 0.12;

/// Words people use about making a film, and seldom in one. ("Shot" and
/// "shooting" are left out: those are in every other film.)
const MAKING: &[&str] = &[
    "actor", "actors", "actress", "audience", "audiences", "camera", "cameras", "cgi", "cinematographer", "costume", "costumes",
    "director", "directors", "directing", "editing", "editor", "film", "films", "filmed", "filming", "footage", "improvised", "movie",
    "movies", "producer", "producers", "scene", "scenes", "screenplay", "script", "sequence", "sequences", "storyboard", "storyboards",
    "stunt", "stunts",
];

/// What was heard on one track, piece by piece.
#[derive(Debug, Clone, Default)]
pub struct Heard {
    pub pieces: Vec<Vec<String>>,
    pub language: String,
}

/// What a track turned out to be like.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Voice {
    pub words: usize,
    pub language: String,
    /// Share of the subtitles' word pairs that were heard. None when there
    /// are no subtitles in the track's language.
    pub film: Option<f64>,
    /// Words about making films.
    pub making: usize,
    /// Share of what was heard that the subtitles say at any time at all.
    #[serde(default)]
    pub anywhere: Option<f64>,
}

impl Voice {
    fn talks_about_the_film(&self) -> bool {
        self.words >= 150 && self.making >= 6 && self.making * 80 >= self.words
    }
    fn is_film(&self) -> bool {
        self.film.is_some_and(|f| f >= FILM)
    }
    /// Someone talks all the time, and not the film's lines.
    fn is_other(&self) -> bool {
        self.words >= 100 && self.film.is_some_and(|f| f <= NOT_FILM)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Both are the film.
    Same,
    /// This one (0 or 1) is the commentary and the other is the film.
    Commentary(usize),
    /// The film in two languages.
    Languages,
    Unclear,
}

/// Which of the two tracks is a commentary. Only says so when it is plain:
/// the answer changes the file.
pub fn decide(v: [&Voice; 2], alike: Option<f64>) -> Verdict {
    if alike.is_some_and(|x| x >= SAME) || v[0].is_film() && v[1].is_film() {
        return Verdict::Same;
    }
    for (other, film) in [(0, 1), (1, 0)] {
        let (o, f) = (v[other], v[film]);
        if o.is_other() && f.is_film() {
            return Verdict::Commentary(other);
        }
        // Without subtitles to go by (or a film in another language).
        if !o.is_film() && o.talks_about_the_film() && f.words > 0 && o.making * f.words >= 4 * f.making * o.words {
            return Verdict::Commentary(other);
        }
    }
    let known = v.iter().all(|x| x.words >= 40 && !x.language.is_empty());
    if known && v[0].language != v[1].language {
        return Verdict::Languages;
    }
    Verdict::Unclear
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Alone {
    Fine,
    /// It isn't the film's sound.
    NotTheFilm,
    /// It is, but the subtitles say it at another time.
    SubtitlesOff,
}

/// For the only sound there is.
pub fn alone(v: &Voice) -> Alone {
    if v.words < 150 || v.film.is_none_or(|f| f > 0.05) {
        Alone::Fine
    } else if v.anywhere.is_some_and(|f| f >= ANYWHERE) {
        Alone::SubtitlesOff
    } else {
        Alone::NotTheFilm
    }
}

/// Share of four words in a row in `heard` that are somewhere in `text`. Two
/// words turn up by chance in a whole film's lines; four hardly do.
fn anywhere(heard: &[Vec<String>], text: &[String]) -> Option<f64> {
    let known: std::collections::HashSet<&[String]> = text.windows(4).collect();
    let (mut hits, mut all) = (0, 0);
    for run in heard.iter().flat_map(|p| p.windows(4)) {
        all += 1;
        hits += known.contains(run) as usize;
    }
    (all >= 40).then(|| hits as f64 / all as f64)
}

/// Lower case words without punctuation: "Don't!" is "dont".
pub fn words(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut tag = false;
    for c in text.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if tag => {}
            '\'' | '\u{2019}' | '\u{2018}' => {}
            c if c.is_alphanumeric() => plain.extend(c.to_lowercase()),
            _ => plain.push(' '),
        }
    }
    plain.split_whitespace().map(str::to_string).collect()
}

/// How many neighbouring word pairs of `a` are in `b` as well, and how many
/// there are.
fn shared(a: &[String], b: &[String]) -> (usize, usize) {
    let mut left = std::collections::HashMap::new();
    for p in b.windows(2) {
        *left.entry(p).or_insert(0usize) += 1;
    }
    let mut hits = 0;
    for p in a.windows(2) {
        if let Some(n) = left.get_mut(p).filter(|n| **n > 0) {
            *n -= 1;
            hits += 1;
        }
    }
    (hits, a.len().saturating_sub(1))
}

/// Share of word pairs two tracks have in common, over the pieces where both
/// say something.
pub fn alike(a: &Heard, b: &Heard) -> Option<f64> {
    let (mut hits, mut all) = (0, 0);
    for (x, y) in a.pieces.iter().zip(&b.pieces) {
        if x.len() < 8 || y.len() < 8 {
            continue;
        }
        let (short, long) = if x.len() <= y.len() { (x, y) } else { (y, x) };
        let (h, n) = shared(short, long);
        hits += h;
        all += n;
    }
    (all >= 40).then(|| hits as f64 / all as f64)
}

/// The film's lines, for comparing: English first, else Swedish.
#[derive(Debug, Clone, Default)]
pub struct Lines {
    pub cues: Vec<Cue>,
    pub language: &'static str,
}

/// Reads them from a subtitle file or the film. Without `deep`, only when
/// that doesn't mean reading the whole film.
pub async fn lines(path: &str, deep: bool) -> Option<Lines> {
    let list = crate::media::subtitle_list(path).await;
    for (code, names) in [("en", ["en", "eng", "english"]), ("sv", ["sv", "swe", "swedish"])] {
        let ours = list.iter().filter(|x| {
            !x.forced && x.burn.is_none() && x.language.as_deref().is_some_and(|l| names.contains(&l.to_lowercase().as_str()))
        });
        for sub in ours {
            let cues = match sub.stream.filter(|_| sub.embedded) {
                None => crate::subfix::read_subtitle(&sub.path.to_string_lossy(), None).await.unwrap_or_default(),
                Some(n) => {
                    let p = path.to_string();
                    match tokio::task::spawn_blocking(move || crate::keyframes::subtitle_lines(&p, n)).await.ok().flatten() {
                        Some(c) => c,
                        None if deep => crate::subfix::read_subtitle(path, Some(n)).await.unwrap_or_default(),
                        None => continue,
                    }
                }
            };
            // A track can be named wrong; then its words are no measure.
            if cues.len() > 50 && crate::subquality::language(&cues).is_some_and(|l| l == code) {
                return Some(Lines { cues: crate::subfix::clean_sdh(&cues), language: code });
            }
        }
    }
    None
}

/// The words of the lines that are wholly inside a piece.
fn lines_in(l: &Lines, at: f64) -> Vec<String> {
    let (from, to) = ((at * 1000.0) as i64, ((at + PIECE) * 1000.0) as i64);
    l.cues.iter().filter(|c| c.start >= from && c.end <= to).flat_map(|c| words(&c.text)).collect()
}

/// Where to listen: spread over the film, where the most is said.
pub fn places(duration: f64, lines: Option<&Lines>, n: usize) -> Vec<f64> {
    if duration < PIECE * 2.0 {
        return vec![0.0];
    }
    let (from, to) = (duration * 0.06, (duration * 0.9 - PIECE).max(duration * 0.06));
    let part = (to - from) / n as f64;
    (0..n)
        .map(|i| {
            let (a, b) = (from + part * i as f64, from + part * (i + 1) as f64);
            lines
                .into_iter()
                .flat_map(|l| &l.cues)
                .map(|c| (c.start as f64 / 1000.0 - 0.5).max(0.0))
                .filter(|at| (a..b).contains(at))
                .map(|at| (lines_in(lines.unwrap(), at).len(), at))
                .max_by_key(|(n, _)| *n)
                .map_or((a + b) / 2.0, |(_, at)| at)
        })
        .collect()
}

/// Where the speech recognition is. The image has it; None elsewhere, or
/// when only the server was updated and not the image around it.
pub fn installed() -> Option<PathBuf> {
    let dir = crate::config::own("SPEECH").map_or_else(|| PathBuf::from("/opt/lunarwave-speech"), PathBuf::from);
    ["sherpa-onnx-offline", "encoder.onnx", "decoder.onnx", "tokens.txt"].iter().all(|f| dir.join(f).is_file()).then_some(dir)
}

/// An audio track: its number (0-based) and how many channels it has.
#[derive(Debug, Clone, Copy)]
pub struct Track {
    pub n: usize,
    pub channels: u32,
}

impl Track {
    pub fn of(audio: &[&super::probe::Stream], n: usize) -> Track {
        Track { n, channels: audio[n].channels.unwrap_or(2) }
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Deserialize)]
struct Said {
    #[serde(default)]
    lang: String,
    #[serde(default)]
    text: String,
}

/// Turns pieces of one audio track (0-based) into words.
pub async fn hear(path: &str, track: Track, places: &[f64]) -> anyhow::Result<Heard> {
    let dir = installed().ok_or_else(|| anyhow::anyhow!("the speech recognition isn't installed"))?;
    let scratch = Scratch(std::env::temp_dir().join(format!("lunarwave-listen-{}", crate::unique())));
    tokio::fs::create_dir_all(&scratch.0).await?;
    let mut files = Vec::new();
    for (i, at) in places.iter().enumerate() {
        let f = scratch.0.join(format!("{i}.wav"));
        let cut = |mix: &'static [&'static str]| {
            Command::new("nice")
                .args(["-n", "15", "ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-ss"])
                .arg(format!("{at:.2}"))
                .arg("-i")
                .arg(path)
                .args(["-t", &format!("{PIECE}"), "-map", &format!("0:a:{}", track.n)])
                .args(mix)
                .args(["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-f", "wav"])
                .arg(&f)
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .output()
        };
        // In surround the voices are in the middle and the noise around them.
        let mut out = cut(if matches!(track.channels, 6 | 8) { &["-af", "pan=mono|c0=FC+0.4*FL+0.4*FR"] } else { &[] }).await?;
        if !out.status.success() {
            // Six channels without a middle one.
            out = cut(&[]).await?;
        }
        anyhow::ensure!(out.status.success(), "ffmpeg: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("no message"));
        files.push(f);
    }
    recognize(&dir, &files).await
}

async fn recognize(dir: &Path, files: &[PathBuf]) -> anyhow::Result<Heard> {
    Ok(heard(said(dir, files).await?))
}

/// What is said in each of these sound files (30 seconds at most, 16 kHz
/// mono), and in which language.
pub async fn write_down(files: &[PathBuf]) -> anyhow::Result<Vec<(String, String)>> {
    let dir = installed().ok_or_else(|| anyhow::anyhow!("the speech recognition isn't installed"))?;
    Ok(said(&dir, files).await?.into_iter().map(|s| (s.text, s.lang)).collect())
}

async fn said(dir: &Path, files: &[PathBuf]) -> anyhow::Result<Vec<Said>> {
    // One at a time on the whole server, on two cores, behind everything else.
    static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _one = ONE.acquire().await?;
    let file = |n: &str| dir.join(n).display().to_string();
    let run = Command::new("nice")
        .args(["-n", "19"])
        .arg(dir.join("sherpa-onnx-offline"))
        .arg(format!("--whisper-encoder={}", file("encoder.onnx")))
        .arg(format!("--whisper-decoder={}", file("decoder.onnx")))
        .arg(format!("--tokens={}", file("tokens.txt")))
        .arg("--num-threads=2")
        .args(files)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(std::time::Duration::from_secs(15 * 60), run)
        .await
        .map_err(|_| anyhow::anyhow!("listening took too long"))??;
    anyhow::ensure!(
        out.status.success(),
        "listening failed ({}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("no message")
    );
    let said = read_said(&String::from_utf8_lossy(&out.stdout));
    anyhow::ensure!(said.len() == files.len(), "listening gave {} answers for {} pieces", said.len(), files.len());
    Ok(said)
}

/// One line of JSON for each piece, in order.
fn read_said(out: &str) -> Vec<Said> {
    out.lines().filter(|l| l.starts_with('{')).filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn heard(said: Vec<Said>) -> Heard {
    let pieces: Vec<Vec<String>> = said.iter().map(|s| words(&s.text)).collect();
    // The language most words are in: a quiet piece is often guessed wrong.
    let mut by: std::collections::BTreeMap<&str, usize> = Default::default();
    for (s, p) in said.iter().zip(&pieces) {
        *by.entry(s.lang.as_str()).or_default() += p.len();
    }
    let language = by.into_iter().max_by_key(|(_, n)| *n).filter(|(_, n)| *n > 0).map(|(l, _)| l.to_string()).unwrap_or_default();
    Heard { pieces, language }
}

pub fn voice(h: &Heard, places: &[f64], lines: Option<&Lines>) -> Voice {
    let (mut hits, mut all) = (0, 0);
    let ours = lines.filter(|l| l.language == h.language);
    if let Some(l) = ours {
        for (at, p) in places.iter().zip(&h.pieces) {
            let (n, m) = shared(&lines_in(l, *at), p);
            hits += n;
            all += m;
        }
    }
    Voice {
        words: h.pieces.iter().map(Vec::len).sum(),
        language: h.language.clone(),
        film: (all >= 40).then(|| hits as f64 / all as f64),
        anywhere: ours.and_then(|l| anywhere(&h.pieces, &l.cues.iter().flat_map(|c| words(&c.text)).collect::<Vec<_>>())),
        making: h.pieces.iter().flatten().filter(|w| MAKING.contains(&w.as_str())).count(),
    }
}

/// Listens to two tracks at the same places.
pub async fn compare(path: &str, a: Track, b: Track, duration: f64) -> anyhow::Result<(Verdict, Vec<Voice>)> {
    let l = lines(path, true).await;
    let at = places(duration, l.as_ref(), MANY);
    let (ha, hb) = (hear(path, a, &at).await?, hear(path, b, &at).await?);
    let (va, vb) = (voice(&ha, &at, l.as_ref()), voice(&hb, &at, l.as_ref()));
    Ok((decide([&va, &vb], alike(&ha, &hb)), vec![va, vb]))
}

/// Is this track the film? None when there is nothing to compare
/// with. Listens longer when the first pieces don't sound like it.
pub async fn verify(path: &str, track: Track, duration: f64) -> anyhow::Result<Option<Voice>> {
    let Some(l) = lines(path, false).await else { return Ok(None) };
    let mut v = Voice::default();
    for n in [FEW, MANY] {
        let at = places(duration, Some(&l), n);
        v = voice(&hear(path, track, &at).await?, &at, Some(&l));
        if v.is_film() {
            break;
        }
    }
    Ok(Some(v))
}

#[cfg(test)]
#[path = "listen_tests.rs"]
mod tests;
