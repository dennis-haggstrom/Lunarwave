//! FFmpeg Builder's boxes for subtitles: read from pictures, moved into step,
//! translated, and written down from what is said.

use std::path::PathBuf;

use anyhow::{Context, bail, ensure};
use serde_json::json;

use super::super::probe::Stream;
use super::super::{flows, listen};
use super::build::{Match, Model, Sort, Track, model, must_encode};
use super::files::{Go, Set, name_of};
use super::text;
use crate::subfix::{self, Cue};

/// Which subtitle of the file this track is (0-based).
fn nth(b: &Set<'_, '_>, t: &Track) -> Option<usize> {
    b.r.probe.as_ref()?.subtitles().iter().position(|s| s.index == t.s.index).filter(|_| t.file == 0)
}

async fn cues_of(b: &mut Set<'_, '_>, t: &Track) -> anyhow::Result<Vec<Cue>> {
    if t.file > 0 {
        let f = model(b.r)?.files[t.file].clone();
        return subfix::read_subtitle(&f, None).await;
    }
    let n = nth(b, t).context("the subtitle isn't in the file any more")?;
    subfix::read_subtitle(&b.r.work.to_string_lossy(), Some(n)).await
}

/// Puts a text subtitle in the list: a file of its own until the film is made.
async fn add(b: &mut Set<'_, '_>, cues: &[Cue], language: &str, title: &str, like: Option<&Track>) -> anyhow::Result<Track> {
    let at = b.r.fresh_named("subtitle.srt").await?;
    if !b.r.dry {
        tokio::fs::write(&at, subfix::write_srt(cues)).await?;
    }
    let m = model(b.r)?;
    m.files.push(at.to_string_lossy().into());
    let s = Stream { index: 0, codec_type: Some("subtitle".into()), codec_name: Some("subrip".into()), ..Stream::default() };
    Ok(Track {
        file: m.files.len() - 1,
        sort: Sort::Sub,
        off: false,
        made: None,
        filters: Vec::new(),
        flags: like.map(|t| t.flags.clone()).unwrap_or_default(),
        language: Some(text::code3(language)),
        title: Some(title.to_string()),
        s,
    })
}

fn name_for(language: &str) -> String {
    flows::track_title(Some(&text::code3(language)), "", "")
}

/// Reads a picture subtitle. English and Swedish are the languages the server
/// can read.
async fn from_pictures(b: &mut Set<'_, '_>, t: &Track) -> anyhow::Result<Option<Vec<Cue>>> {
    let code = text::code2(t.language());
    let Some(n) = nth(b, t).filter(|_| matches!(code.as_str(), "en" | "sv")) else {
        b.r.log.line(format!("{} can't be read: only English and Swedish pictures can", t.describe()));
        return Ok(None);
    };
    if b.r.dry {
        return Ok(Some(Vec::new()));
    }
    let taken = crate::ocr::Pictures::take(&b.r.work.to_string_lossy(), &[n]).await?;
    let cues = taken.read(n, &code).await?;
    Ok(Some(cues).filter(|c| !c.is_empty()))
}

/// Translates with a LibreTranslate server.
async fn translate(b: &Set<'_, '_>, cues: &[Cue], from: &str, to: &str) -> anyhow::Result<Vec<Cue>> {
    let server = b.text("service");
    ensure!(!server.is_empty(), "the box needs the address of a LibreTranslate server");
    let http = super::web::client(120)?;
    let key = b.text("api_key");
    let mut out = Vec::with_capacity(cues.len());
    for part in cues.chunks(40) {
        b.r.stopped()?;
        let q: Vec<&str> = part.iter().map(|c| c.text.as_str()).collect();
        let mut body = json!({"q": q, "source": text::code2(from), "target": text::code2(to), "format": "text"});
        if !key.is_empty() {
            body["api_key"] = json!(key);
        }
        let v: serde_json::Value = super::web::sent(http.post(format!("{}/translate", server.trim_end_matches('/'))).json(&body), "LibreTranslate").await?.json().await?;
        let t = v["translatedText"].as_array().context("LibreTranslate gave no translation")?;
        ensure!(t.len() == part.len(), "LibreTranslate gave {} lines for {}", t.len(), part.len());
        out.extend(part.iter().zip(t).map(|(c, t)| Cue { start: c.start, end: c.end, text: t.as_str().unwrap_or_default().into() }));
    }
    Ok(out)
}

/// Pieces of sound with something in them, at most 14 seconds each, cut where
/// it is quiet.
fn pieces(said: &str, long: f64) -> Vec<(f64, f64)> {
    let find = regex::Regex::new(r"silence_(start|end): (-?[\d.]+)").expect("a pattern");
    let (mut at, mut loud, mut out) = (0.0f64, true, Vec::new());
    let mut take = |a: f64, z: f64| {
        let n = ((z - a) / 14.0).ceil().max(1.0);
        let step = (z - a) / n;
        out.extend((0..n as usize).map(|i| (a + step * i as f64, a + step * (i + 1) as f64)).filter(|(a, z)| z - a > 0.25));
    };
    for c in find.captures_iter(said) {
        let t: f64 = c[2].parse::<f64>().unwrap_or(0.0).max(0.0);
        if &c[1] == "start" {
            if loud {
                take((at - 0.15).max(0.0), t + 0.15);
            }
            loud = false;
        } else {
            (at, loud) = (t, true);
        }
    }
    if loud && long > at {
        take((at - 0.15).max(0.0), long);
    }
    out
}

/// Whisper's words for a piece as lines of a readable length, in turn.
fn lines(said: &str, from: f64, to: f64) -> Vec<Cue> {
    let said = said.split_whitespace().collect::<Vec<_>>();
    let (mut parts, mut now) = (Vec::new(), String::new());
    for w in said {
        let full = now.chars().count() + w.chars().count() > 76;
        let sentence = now.ends_with(['.', '?', '!']) && now.chars().count() > 30;
        if !now.is_empty() && (full || sentence) {
            parts.push(std::mem::take(&mut now));
        }
        if !now.is_empty() {
            now.push(' ');
        }
        now.push_str(w);
    }
    if now.chars().any(char::is_alphanumeric) {
        parts.push(now);
    }
    let all: usize = parts.iter().map(|p| p.chars().count()).sum::<usize>().max(1);
    let mut at = from;
    parts
        .into_iter()
        .map(|p| {
            let start = at;
            at += (to - from) * p.chars().count() as f64 / all as f64;
            // Two rows when it is long.
            let text = match p.char_indices().filter(|(_, c)| *c == ' ').min_by_key(|(i, _)| i.abs_diff(p.len() / 2)) {
                Some((i, _)) if p.chars().count() > 42 => format!("{}\n{}", &p[..i], &p[i + 1..]),
                _ => p,
            };
            Cue { start: (start * 1000.0) as i64, end: (at * 1000.0) as i64, text }
        })
        .collect()
}

/// Writes down what is said on the film's main sound track. Whisper hears
/// which language it is.
async fn write_down(b: &mut Set<'_, '_>, language: &str) -> anyhow::Result<(Vec<Cue>, String)> {
    let p = b.r.probe.clone().context("there is no sound")?;
    let n = flows::main_audio(&p, &text::code3(language)).context("there is no sound to listen to")?;
    let audio = p.audio();
    let spoken = text::code3(audio[n].language().unwrap_or_default());
    if b.r.dry {
        return Ok((Vec::new(), spoken));
    }
    super::super::set_live(b.r.s, b.r.job.id, |l| l.step = "Listening to what is said".into()).await;
    let wav = b.r.fresh_named("sound.wav").await?;
    let middle = if matches!(audio[n].channels.unwrap_or(2), 6 | 8) { "pan=mono|c0=FC+0.4*FL+0.4*FR," } else { "" };
    let args = ["-i", &b.r.work.to_string_lossy(), "-map", &format!("0:{}", audio[n].index), "-af", &format!("{middle}silencedetect=noise=-38dB:d=0.35"), "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-y", &wav.to_string_lossy()].map(String::from);
    // What silencedetect says and the sound itself, in one go.
    let out = subfix::ffmpeg().args(["-hide_banner", "-nostdin"]).args(&args).kill_on_drop(true).output().await?;
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    ensure!(out.status.success(), "ffmpeg: {}", said.lines().last().unwrap_or("no message"));
    let parts = pieces(&said, p.duration().unwrap_or(0.0));
    let dir = wav.parent().context("no folder")?.to_path_buf();
    let mut cues = Vec::new();
    let mut heard: std::collections::HashMap<String, usize> = Default::default();
    for (i, batch) in parts.chunks(60).enumerate() {
        b.r.stopped()?;
        let (from, to, list) = (wav.clone(), dir.clone(), batch.to_vec());
        let files = tokio::task::spawn_blocking(move || slices(&from, &to, &list)).await??;
        for ((text, l), (a, z)) in listen::write_down(&files).await?.into_iter().zip(batch) {
            // Whisper makes up a line now and then where there is only music.
            if !text.trim_start().starts_with(['[', '(', '♪']) {
                *heard.entry(l).or_default() += text.len();
                cues.extend(lines(&text, *a, *z));
            }
        }
        let done = ((i + 1) * 60).min(parts.len());
        super::super::set_live(b.r.s, b.r.job.id, |l| l.percent = 100.0 * done as f64 / parts.len() as f64).await;
    }
    ensure!(!cues.is_empty(), "nothing was heard");
    let l = heard.into_iter().max_by_key(|x| x.1).map(|x| text::code3(&x.0)).unwrap_or_default();
    Ok((cues, if l.is_empty() { spoken } else { l }))
}

/// Cuts a 16 kHz mono WAV into pieces of its own.
fn slices(wav: &std::path::Path, dir: &std::path::Path, parts: &[(f64, f64)]) -> anyhow::Result<Vec<PathBuf>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(wav)?;
    let mut head = [0u8; 4096];
    let n = f.read(&mut head)?;
    let data = head[..n].windows(4).position(|w| w == b"data").context("not a WAV file")? as u64 + 8;
    let mut out = Vec::new();
    for (i, (a, z)) in parts.iter().enumerate() {
        let at = |t: f64| (t * 16000.0) as u64 * 2;
        f.seek(SeekFrom::Start(data + at(*a)))?;
        let mut sound = Vec::new();
        (&mut f).take(at(*z) - at(*a)).read_to_end(&mut sound)?;
        let size = sound.len() as u32;
        let mut w = Vec::with_capacity(sound.len() + 44);
        w.extend(b"RIFF");
        w.extend((36 + size).to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        w.extend(16000u32.to_le_bytes());
        w.extend(32000u32.to_le_bytes());
        w.extend(b"\x02\0\x10\0data");
        w.extend(size.to_le_bytes());
        w.extend(sound);
        let to = dir.join(format!("{i}.wav"));
        std::fs::write(&to, w)?;
        out.push(to);
    }
    Ok(out)
}

/// The tracks that are left in a language, whole ones before forced ones.
fn in_language(m: &Model, l: &str) -> Vec<usize> {
    let mut v: Vec<usize> = m.on(Sort::Sub).into_iter().filter(|&i| text::same_language(m.tracks[i].language(), l)).collect();
    v.sort_by_key(|&i| {
        let t = &m.tracks[i];
        (t.flags.forced == 1, !t.is_text(), t.flags.hearing_impaired == 1 || crate::subcheck::sdh_title(t.title()))
    });
    v
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    model(b.r)?;
    let pick = Match::of(b);
    match b.m.kind.clone().as_str() {
        "b_image_subtitle_converter" => {
            let replace = b.yes("remove_others");
            let mut did = Vec::new();
            for i in model(b.r)?.on(Sort::Sub) {
                let t = model(b.r)?.tracks[i].clone();
                if t.is_text() {
                    continue;
                }
                let Some(cues) = from_pictures(b, &t).await? else { continue };
                let title = if t.title().is_empty() { name_for(t.language()) } else { t.title().to_string() };
                let new = add(b, &cues, t.language(), &title, Some(&t)).await?;
                did.push(format!("read a picture subtitle into text ({})", t.describe()));
                let m = model(b.r)?;
                if replace {
                    m.tracks[i] = new;
                } else {
                    m.tracks.push(new);
                }
            }
            b.changed(did)
        }
        "b_subtitle_burn_in" => {
            let Some(&i) = pick.pick(model(b.r)?, Sort::Sub).first() else { return Ok(Go::Out(1)) };
            let t = model(b.r)?.tracks[i].clone();
            must_encode(b.r)?;
            if t.is_text() {
                // A plain name, as filters read some signs as their own.
                let at = std::env::temp_dir().join(format!("lunarwave-burn-{}.srt", crate::unique()));
                if !b.r.dry {
                    let cues = cues_of(b, &t).await?;
                    ensure!(!cues.is_empty(), "the subtitle is empty");
                    tokio::fs::write(&at, subfix::write_srt(&cues)).await?;
                    b.r.temps.push(at.clone());
                }
                model(b.r)?.filters.push(format!("subtitles={}", at.display()));
            } else {
                ensure!(t.file == 0, "a picture subtitle from another file can't be burnt in");
                model(b.r)?.burn = Some(t.s.index);
            }
            model(b.r)?.tracks[i].off = true;
            b.did(format!("burn in the subtitle ({})", t.describe()))
        }
        "b_subtitle_detect_language" => {
            let force = b.yes("force");
            let mut did = Vec::new();
            for i in model(b.r)?.on(Sort::Sub) {
                let t = model(b.r)?.tracks[i].clone();
                if !t.is_text() || (!t.language().is_empty() && !force) {
                    continue;
                }
                let Some(l) = crate::subquality::language(&cues_of(b, &t).await?) else { continue };
                if !text::same_language(l, t.language()) {
                    did.push(format!("a subtitle is in {} ({})", name_for(l), t.describe()));
                    model(b.r)?.tracks[i].language = Some(text::code3(l));
                }
            }
            b.changed(did)
        }
        "b_subtitle_format_remover" => {
            let f = b.list("formats");
            let m = model(b.r)?;
            let mut did = Vec::new();
            for i in m.on(Sort::Sub) {
                if f.iter().any(|f| text::matches(m.tracks[i].codec(), f)) {
                    m.tracks[i].off = true;
                    did.push(format!("remove subtitle ({})", m.tracks[i].describe()));
                }
            }
            b.changed(did)
        }
        "b_subtitle_generator" => {
            let l = b.text("language");
            if !b.yes("force") && !in_language(model(b.r)?, &l).is_empty() {
                return Ok(Go::Out(1));
            }
            let (cues, heard) = write_down(b, &l).await?;
            let t = add(b, &cues, &heard, &name_for(&heard), None).await?;
            model(b.r)?.tracks.push(t);
            b.did(format!("write a subtitle from what is said ({})", name_for(&heard)))
        }
        "b_subtitle_translator" => {
            let (from, to) = (b.text("from_code"), b.text("to_code"));
            let m = model(b.r)?;
            if !in_language(m, &to).is_empty() {
                return Ok(Go::Out(1));
            }
            let Some(&i) = in_language(m, &from).iter().find(|&&i| m.tracks[i].is_text() && m.tracks[i].flags.forced != 1) else { return Ok(Go::Out(1)) };
            let t = m.tracks[i].clone();
            let cues = if b.r.dry { Vec::new() } else { let c = cues_of(b, &t).await?; translate(b, &c, &from, &to).await? };
            let new = add(b, &cues, &to, &name_for(&to), None).await?;
            model(b.r)?.tracks.push(new);
            b.did(format!("translate a subtitle: {} → {}", name_for(&from), name_for(&to)))
        }
        "b_subtitle_resolver" => resolve(b).await,
        "b_subtitle_sync" => {
            let tracks: Vec<usize> = pick.pick(model(b.r)?, Sort::Sub).into_iter().filter(|&i| b.r.model.as_ref().is_some_and(|m| m.tracks[i].is_text() && m.tracks[i].flags.forced != 1)).collect();
            if tracks.is_empty() {
                return Ok(Go::Out(1));
            }
            let speech = subfix::speech_signal(&b.r.work.to_string_lossy()).await?;
            let mut did = Vec::new();
            for i in tracks {
                let t = model(b.r)?.tracks[i].clone();
                let cues = cues_of(b, &t).await?;
                let Some(s) = subfix::find_sync(&cues, &speech).filter(|s| s.score >= subfix::MIN_SCORE) else { continue };
                if s.offset.abs() < 150 && (s.scale - 1.0).abs() < 1e-4 {
                    continue;
                }
                did.push(format!("move a subtitle {:+.1} s ({})", s.offset as f64 / 1000.0, t.describe()));
                let title = t.title().to_string();
                let new = add(b, &subfix::apply_sync(&cues, s), t.language(), &title, Some(&t)).await?;
                model(b.r)?.tracks[i] = new;
            }
            b.changed(did)
        }
        "b_subtitle_track_merge" => {
            let want = b.list("languages");
            let delete = b.yes("delete_original");
            let orig = b.r.orig.clone();
            let stem = orig.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
            let mut files: Vec<PathBuf> = std::fs::read_dir(orig.parent().context("no folder")?)?.filter_map(Result::ok).map(|e| e.path()).collect();
            files.sort();
            let mut did = Vec::new();
            for f in files {
                let name = name_of(&f).to_lowercase();
                let ext = f.extension().unwrap_or_default().to_string_lossy().to_lowercase();
                let Some(rest) = name.strip_prefix(&stem).filter(|r| r.starts_with('.') && matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt")) else { continue };
                // "Film.sv.forced.srt": what stands between says the language.
                let marks: Vec<&str> = rest.split('.').filter(|x| !x.is_empty() && *x != ext).collect();
                let l = marks.iter().map(|m| text::code3(m)).find(|c| text::code2(c) != *c).unwrap_or_default();
                if !want.is_empty() && !want.iter().any(|w| text::same_language(w, &l)) {
                    continue;
                }
                let codec = match ext.as_str() {
                    "ass" | "ssa" => "ass",
                    "vtt" => "webvtt",
                    _ => "subrip",
                };
                did.push(format!("put in {}", name_of(&f)));
                // Read as UTF-8, whatever it was saved in.
                let at = b.r.fresh_named(&format!("subtitle.{ext}")).await?;
                if !b.r.dry {
                    tokio::fs::write(&at, subfix::as_utf8(tokio::fs::read(&f).await?)).await?;
                }
                let m = model(b.r)?;
                m.files.push(at.to_string_lossy().into());
                let mut s = Stream { index: 0, codec_type: Some("subtitle".into()), codec_name: Some(codec.into()), ..Stream::default() };
                s.disposition = Default::default();
                let mut flags = s.disposition.clone();
                flags.forced = i32::from(marks.contains(&"forced"));
                flags.hearing_impaired = i32::from(marks.contains(&"sdh") || marks.contains(&"hi"));
                let title = if l.is_empty() { None } else { Some(name_for(&l)) };
                m.tracks.push(Track { file: m.files.len() - 1, sort: Sort::Sub, s, off: false, made: None, filters: Vec::new(), language: Some(l).filter(|l| !l.is_empty()), title, flags });
                if delete {
                    b.r.used.push(f);
                }
            }
            b.changed(did)
        }
        other => bail!("nothing knows how to run the box {other}"),
    }
}

/// Sees to that there is one subtitle in each language: one that is there,
/// one read from pictures, one translated, or one written from the sound.
async fn resolve(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let langs = b.list("languages");
    ensure!(!langs.is_empty(), "the box has no languages filled in");
    let mut did = Vec::new();
    let mut order: Vec<usize> = Vec::new();
    let mut heard: Option<(Vec<Cue>, String)> = None;
    for l in &langs {
        let have = in_language(model(b.r)?, l);
        order.extend(have.iter().filter(|&&i| b.r.model.as_ref().is_some_and(|m| m.tracks[i].flags.forced == 1)));
        let whole = have.iter().copied().find(|&i| b.r.model.as_ref().is_some_and(|m| m.tracks[i].flags.forced != 1));
        if let Some(i) = whole {
            let t = model(b.r)?.tracks[i].clone();
            let read = if t.is_text() || !b.yes("convert_pictures") { None } else { from_pictures(b, &t).await? };
            if let Some(cues) = read {
                did.push(format!("read a picture subtitle into text ({})", t.describe()));
                let new = add(b, &cues, l, &name_for(l), Some(&t)).await?;
                model(b.r)?.tracks[i] = new;
            }
            order.push(i);
            continue;
        }
        // Another language to translate from: English before others.
        let m = model(b.r)?;
        let mut from: Vec<usize> = m.on(Sort::Sub).into_iter().filter(|&i| m.tracks[i].is_text() && m.tracks[i].flags.forced != 1 && !m.tracks[i].language().is_empty()).collect();
        from.sort_by_key(|&i| !text::same_language(m.tracks[i].language(), "eng"));
        let can = !b.text("service").is_empty();
        let (cues, source) = if let Some(&i) = from.first().filter(|_| can) {
            let t = model(b.r)?.tracks[i].clone();
            (if b.r.dry { Vec::new() } else { cues_of(b, &t).await? }, t.language().to_string())
        } else if b.yes("generate") && listen::installed().is_some() {
            if heard.is_none() {
                heard = Some(write_down(b, l).await?);
            }
            heard.clone().expect("just heard")
        } else {
            b.r.log.line(format!("There is nothing to make a subtitle in {} from.", name_for(l)));
            continue;
        };
        let cues = if text::same_language(&source, l) {
            did.push(format!("write a subtitle from what is said ({})", name_for(l)));
            cues
        } else if can {
            did.push(format!("translate a subtitle: {} → {}", name_for(&source), name_for(l)));
            if b.r.dry { cues } else { translate(b, &cues, &source, l).await? }
        } else {
            b.r.log.line(format!("The film is in {}, and there is no server to translate with.", name_for(&source)));
            continue;
        };
        let t = add(b, &cues, l, &name_for(l), None).await?;
        let m = model(b.r)?;
        m.tracks.push(t);
        order.push(m.tracks.len() - 1);
    }
    let others = b.yes("remove_others");
    let m = model(b.r)?;
    let on = m.on(Sort::Sub);
    if others {
        for &i in on.iter().filter(|i| !order.contains(i)) {
            m.tracks[i].off = true;
            did.push(format!("remove subtitle ({})", m.tracks[i].describe()));
        }
    }
    // In the order of the languages, the rest after them.
    let mut seen = std::collections::HashSet::new();
    order.retain(|i| seen.insert(*i));
    order.extend(on.iter().filter(|i| !seen.contains(i)));
    let sorted: Vec<Track> = order.iter().map(|&i| m.tracks[i].clone()).collect();
    if order != on {
        did.push("put the subtitles in order".into());
        for (i, t) in on.into_iter().zip(sorted) {
            m.tracks[i] = t;
        }
    }
    b.changed(did)
}
