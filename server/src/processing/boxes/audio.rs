//! Boxes for sound files, and the Audio Builder.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use super::super::probe::{Probe, Stream};
use super::super::run_ffmpeg;
use super::build::measure;
use super::files::{Go, Run, Set, name_of};
use super::{script, text, video, web};

/// What the Audio Builder has been told so far.
#[derive(Default)]
pub struct Builder {
    codec: Option<String>,
    channels: Option<u32>,
    kbps: Option<u32>,
    rate: Option<u32>,
    trim: Option<f64>,
    loudness: Option<f64>,
    keep_tags: Option<Vec<String>>,
    bare: bool,
}

/// The kind of file a codec lies in.
pub fn ending(codec: &str) -> &'static str {
    match codec {
        "aac" | "alac" => "m4a",
        "mp3" => "mp3",
        "flac" => "flac",
        "vorbis" => "ogg",
        "opus" => "opus",
        "pcm" => "wav",
        "ac3" => "ac3",
        "eac3" => "eac3",
        _ => "mka",
    }
}

/// How to make a sound track in this codec. 0 kbit/s is what is usual.
pub fn codec_args(a: &mut Vec<String>, codec: &str, channels: u32, kbps: u32, copy: bool, rate: Option<u32>) {
    let mut add = |x: &[&str]| a.extend(x.iter().map(|x| x.to_string()));
    if copy {
        return add(&["-c:a", "copy"]);
    }
    let per = |stereo: u32| format!("{}k", if kbps > 0 { kbps } else { stereo * channels.max(1) / 2 });
    match codec {
        "aac" => add(&["-c:a", "aac", "-b:a", &per(192)]),
        "alac" => add(&["-c:a", "alac"]),
        // MP3 is never more than stereo.
        "mp3" => add(&["-c:a", "libmp3lame", "-b:a", &format!("{}k", if kbps > 0 { kbps.min(320) } else { 256 })]),
        "flac" => add(&["-c:a", "flac"]),
        "vorbis" => add(&["-c:a", "libvorbis", "-b:a", &per(192)]),
        "opus" => add(&["-c:a", "libopus", "-b:a", &per(128)]),
        "pcm" => add(&["-c:a", "pcm_s16le"]),
        "ac3" => add(&["-c:a", "ac3", "-b:a", &format!("{}k", if kbps > 0 { kbps.min(640) } else { 224 * channels.max(1) / 2 }.min(640))]),
        "eac3" => add(&["-c:a", "eac3", "-b:a", &format!("{}k", if kbps > 0 { kbps } else { 213 * channels.max(1) / 2 })]),
        other => add(&["-c:a", other]),
    }
    if codec == "opus" {
        add(&["-ar", "48000"]);
    } else if let Some(r) = rate.filter(|r| *r > 0) {
        add(&["-ar", &r.to_string()]);
    }
}

/// The filter that gives a track this loudness, from what it measures as:
/// the same change all the way, so quiet and loud keep their distance.
pub async fn loudness(path: &str, stream: u32, want: f64) -> anyhow::Result<Option<(String, f64)>> {
    let base = format!("loudnorm=I={want}:TP=-1.5:LRA=11");
    let said = measure(&["-i", path, "-map", &format!("0:{stream}"), "-af", &format!("{base}:print_format=json")].map(String::from)).await?;
    let v: serde_json::Value = said.rfind('{').and_then(|a| Some((a, a + said[a..].find('}')?))).and_then(|(a, z)| serde_json::from_str(&said[a..=z]).ok()).context("the loudness couldn't be measured")?;
    let n = |k: &str| v[k].as_str().and_then(|x| x.parse::<f64>().ok()).filter(|x| x.is_finite());
    // Silence has no loudness.
    let (Some(i), Some(tp), Some(lra), Some(th), Some(off)) = (n("input_i"), n("input_tp"), n("input_lra"), n("input_thresh"), n("target_offset")) else { return Ok(None) };
    Ok(Some((format!("{base}:measured_I={i}:measured_TP={tp}:measured_LRA={lra}:measured_thresh={th}:offset={off}:linear=true"), i)))
}

/// Where the sound starts and ends, when it is quiet for `least` seconds there.
pub async fn quiet_ends(path: &str, long: f64, least: f64) -> anyhow::Result<(f64, Option<f64>)> {
    let said = measure(&["-i", path, "-map", "0:a:0", "-af", &format!("silencedetect=noise=-50dB:d={}", least.max(0.1))].map(String::from)).await?;
    let find = regex::Regex::new(r"silence_(start|end): (-?[\d.]+)").expect("a pattern");
    let mut quiet: Vec<(f64, f64)> = Vec::new();
    for c in find.captures_iter(&said) {
        let t: f64 = c[2].parse().unwrap_or(0.0);
        if &c[1] == "start" {
            quiet.push((t, long));
        } else if let Some(q) = quiet.last_mut() {
            q.1 = t;
        }
    }
    let from = quiet.first().filter(|q| q.0 <= 0.1).map_or(0.0, |q| q.1);
    let until = quiet.last().filter(|q| q.1 >= long - 0.3 && q.0 > from).map(|q| q.0);
    // All of it is quiet: leave it.
    Ok(if from >= long - 0.5 { (0.0, None) } else { (from, until) })
}

/// Where a box saves a file: what it says, or next to the original with the
/// original's name.
pub(super) fn own_file(b: &Set<'_, '_>, k: &str, ext: &str) -> anyhow::Result<PathBuf> {
    if b.text(k).is_empty() { Ok(b.r.orig.with_extension(ext)) } else { b.path(k) }
}

fn cover(p: &Probe) -> Option<&Stream> {
    p.streams.iter().find(|s| s.codec_type.as_deref() == Some("video"))
}

/// The tags of a sound file. OGG has them on the track.
pub(super) fn tags(p: &Probe) -> std::collections::BTreeMap<String, String> {
    let mut t: std::collections::BTreeMap<String, String> = p.audio().first().map(|a| a.tags.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect()).unwrap_or_default();
    t.extend(p.format.tags.iter().map(|(k, v)| (k.to_lowercase(), v.clone())));
    t.retain(|k, _| !matches!(k.as_str(), "encoder" | "major_brand" | "minor_version" | "compatible_brands" | "language" | "handler_name" | "vendor_id"));
    t
}

/// How one sound file becomes another.
#[derive(Default)]
struct Change {
    codec: Option<String>,
    kbps: u32,
    channels: Option<u32>,
    rate: Option<u32>,
    filters: Vec<String>,
    from: f64,
    until: Option<f64>,
    /// None: all of them are kept.
    tags: Option<Vec<(String, String)>>,
    bare: bool,
    cover: Option<PathBuf>,
}

fn sound_of(r: &Run<'_>) -> anyhow::Result<(Probe, Stream)> {
    let p = r.probe.clone().context("this isn't a sound file")?;
    let a = (*p.audio().first().context("there is no sound in the file")?).clone();
    Ok((p, a))
}

/// Whether ffmpeg can put a cover in this kind of file.
fn holds_cover(ext: &str) -> bool {
    matches!(ext, "mp3" | "flac" | "m4a" | "m4b" | "mka")
}

async fn make(r: &mut Run<'_>, c: Change) -> anyhow::Result<()> {
    let (p, a) = sound_of(r)?;
    let old = r.work.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let ext = match &c.codec {
        // The same codec stays in the kind of file it is in.
        Some(k) if !a.is_codec(k) || c.codec.as_deref() == Some("pcm") => ending(k).to_string(),
        _ => old.clone(),
    };
    let touched = !c.filters.is_empty() || c.channels.is_some_and(|n| Some(n) != a.channels) || c.rate.is_some() || c.from > 0.0 || c.until.is_some();
    let own = a.codec_name.clone().unwrap_or_default();
    let codec = c.codec.clone().unwrap_or_else(|| if own.starts_with("pcm") { "pcm".into() } else { own.clone() });
    let copy = !touched && c.kbps == 0 && a.is_codec(&codec);
    let channels = c.channels.or(a.channels).unwrap_or(2);
    let channels = if codec == "mp3" { channels.min(2) } else { channels };
    // The same bitrate as it has, when it is only touched.
    let kbps = if c.kbps == 0 && a.is_codec(&codec) { a.bps().or(p.format.bit_rate.as_deref().and_then(|b| b.parse().ok())).map_or(0, |b| (b / 1000) as u32) } else { c.kbps };
    let out = r.fresh(&ext).await?;
    let mut x: Vec<String> = ["-y", "-loglevel", "warning", "-progress", "pipe:1"].map(String::from).to_vec();
    x.extend(["-i".into(), r.work.display().to_string()]);
    if let Some(p) = &c.cover {
        x.extend(["-i".into(), p.display().to_string()]);
    }
    x.extend(["-map".into(), format!("0:{}", a.index)]);
    if let Some(c) = &c.cover {
        ensure!(holds_cover(&ext), "a .{ext} file can't have a cover ({})", name_of(c));
        x.extend(["-map", "1:v:0"].map(String::from));
    } else if let Some(v) = cover(&p).filter(|_| !c.bare && holds_cover(&ext)) {
        x.extend(["-map".into(), format!("0:{}", v.index)]);
    }
    let mut f = Vec::new();
    if c.from > 0.0 || c.until.is_some() {
        f.push(format!("atrim=start={:.3}{},asetpts=PTS-STARTPTS", c.from, c.until.map(|u| format!(":end={u:.3}")).unwrap_or_default()));
    }
    f.extend(c.filters);
    if !f.is_empty() {
        x.extend(["-af".into(), f.join(",")]);
        // loudnorm works in 192 kHz.
        if c.rate.is_none() {
            x.extend(["-ar".into(), a.sample_rate().unwrap_or(48000).to_string()]);
        }
    }
    codec_args(&mut x, &codec, channels, kbps, copy, c.rate);
    if !copy && Some(channels) != a.channels {
        x.extend(["-ac".into(), channels.to_string()]);
    }
    if x.iter().any(|a| a == "1:v:0") || (cover(&p).is_some() && !c.bare && holds_cover(&ext)) {
        x.extend(["-c:v", if ext == "mp3" || c.cover.is_some() { "mjpeg" } else { "copy" }, "-disposition:v:0", "attached_pic"].map(String::from));
    }
    match (&c.tags, c.bare) {
        (_, true) => x.extend(["-map_metadata", "-1"].map(String::from)),
        (Some(t), _) => {
            x.extend(["-map_metadata", "-1"].map(String::from));
            t.iter().for_each(|(k, v)| x.extend(["-metadata".into(), format!("{k}={v}")]));
        }
        // OGG keeps the tags on the track, the others on the file.
        _ => tags(&p).iter().for_each(|(k, v)| x.extend(["-metadata".into(), format!("{k}={v}")])),
    }
    if ext == "mp3" {
        x.extend(["-id3v2_version", "3"].map(String::from));
    }
    x.push(out.display().to_string());
    let long = p.duration().unwrap_or(0.0);
    run_ffmpeg(r.s, r.job.id, &x, long, 0.0, r.log).await?;
    let new = super::super::probe::probe(&out.to_string_lossy()).await?;
    let want = c.until.unwrap_or(long) - c.from;
    let got = new.duration().unwrap_or(0.0);
    ensure!((got - want).abs() < 2.0 + want * 0.02, "the new file is {got:.0} seconds long, not {want:.0}");
    r.set_work(out).await;
    Ok(())
}

/// Makes what the Audio Builder has been told. True if there was anything.
pub(super) async fn finish(r: &mut Run<'_>) -> anyhow::Result<bool> {
    let Some(b) = r.sound.take() else { return Ok(false) };
    let (p, a) = sound_of(r)?;
    let mut c = Change { kbps: 0, channels: b.channels, rate: b.rate.filter(|n| a.sample_rate() != Some(*n)), bare: b.bare, ..Default::default() };
    let mut any = b.bare || c.rate.is_some() || b.channels.is_some_and(|n| Some(n) != a.channels);
    if let Some(k) = b.codec {
        any |= !a.is_codec(&k);
        c.codec = Some(k);
    }
    if let Some(k) = b.kbps {
        // Near enough is the same.
        if any || a.bps().is_none_or(|n| (n as f64 / 1000.0 - f64::from(k)).abs() > f64::from(k) * 0.1) {
            (c.kbps, any) = (k, true);
        }
    }
    let path = r.work.to_string_lossy().to_string();
    if !r.dry {
        if let Some(least) = b.trim {
            (c.from, c.until) = quiet_ends(&path, p.duration().unwrap_or(0.0), least).await?;
            any |= c.from > 0.0 || c.until.is_some();
        }
        if let Some(w) = b.loudness {
            if let Some((f, now)) = loudness(&path, a.index, w).await?.filter(|(_, now)| (now - w).abs() > 0.5) {
                r.log.line(format!("Loudness {now:.1} LUFS"));
                c.filters.push(f);
                any = true;
            }
        }
    }
    if let Some(keep) = b.keep_tags {
        let have = tags(&p);
        let kept: Vec<_> = have.clone().into_iter().filter(|(k, _)| keep.contains(k)).collect();
        if kept.len() != have.len() {
            (c.tags, any) = (Some(kept), true);
        }
    }
    if !any {
        return Ok(b.trim.is_some() && r.dry);
    }
    if r.would("change the sound file".into()) {
        return Ok(true);
    }
    make(r, c).await?;
    Ok(true)
}

/// A cover for an album, from MusicBrainz and the Cover Art Archive.
async fn find_cover(artist: &str, album: &str) -> anyhow::Result<Option<Vec<u8>>> {
    let http = web::client(30)?;
    let clean = |t: &str| t.replace(['"', '\\'], " ");
    let q = format!("artist:\"{}\" AND release:\"{}\"", clean(artist), clean(album));
    let v: serde_json::Value = web::sent(http.get("https://musicbrainz.org/ws/2/release/").query(&[("query", q.as_str()), ("fmt", "json"), ("limit", "5")]), "MusicBrainz").await?.json().await?;
    for r in v["releases"].as_array().into_iter().flatten().filter(|r| r["score"].as_i64().unwrap_or(0) >= 90) {
        let Some(id) = r["id"].as_str() else { continue };
        let res = http.get(format!("https://coverartarchive.org/release/{id}/front-500")).send().await?;
        if res.status().is_success() {
            return Ok(Some(web::body(res, 20 << 20).await?));
        }
    }
    Ok(None)
}

fn sound_files(d: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut f: Vec<PathBuf> = std::fs::read_dir(d)
        .with_context(|| format!("could not read {}", d.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| super::AUDIO_EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str())))
        .collect();
    // "2" comes before "10".
    let digits = regex::Regex::new(r"\d+").expect("a pattern");
    f.sort_by_cached_key(|p| digits.replace_all(&name_of(p).to_lowercase(), |c: &regex::Captures| format!("{:0>8}", &c[0])).to_string());
    Ok(f)
}

async fn audio_book(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let d = b.path("folder")?;
    let files = sound_files(&d)?;
    ensure!(!files.is_empty(), "there are no sound files in {}", d.display());
    ensure!(!files.iter().any(|f| f.extension().is_some_and(|e| e == "m4b")), "there is an audio book in the folder already");
    if b.r.would(format!("make an audio book of {} files", files.len())) {
        return Ok(Go::Out(0));
    }
    let (kbps, mut parts, mut chapters, mut at, mut meta) = (b.int("audio_kbps", 96), Vec::new(), String::from(";FFMETADATA1\n"), 0.0, None);
    for f in &files {
        b.r.stopped()?;
        let p = super::super::probe::probe(&f.to_string_lossy()).await?;
        let part = b.r.fresh_named("part.m4a").await?;
        // All in the same shape, or they can't follow each other.
        let a = ["-y", "-loglevel", "warning", "-progress", "pipe:1", "-i", &f.to_string_lossy(), "-map", "0:a:0", "-map_metadata", "-1", "-c:a", "aac", "-b:a", &format!("{kbps}k"), "-ac", "2", "-ar", "44100", &part.to_string_lossy()].map(String::from);
        run_ffmpeg(b.r.s, b.r.job.id, &a, p.duration().unwrap_or(0.0), 0.0, b.r.log).await?;
        let long = super::super::probe::probe(&part.to_string_lossy()).await?.duration().unwrap_or(0.0);
        let t = tags(&p);
        let name = t.get("title").cloned().unwrap_or_else(|| f.file_stem().unwrap_or_default().to_string_lossy().into());
        let name: String = name.chars().flat_map(|c| if "=;#\\\n".contains(c) { vec!['\\', c] } else { vec![c] }).collect();
        chapters += &format!("[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={name}\n", (at * 1000.0) as i64, ((at + long) * 1000.0) as i64);
        at += long;
        meta.get_or_insert(t);
        parts.push(part);
    }
    let meta = meta.unwrap_or_default();
    let list = b.r.fresh_named("chapters.txt").await?;
    tokio::fs::write(&list, chapters).await?;
    let name = meta.get("album").map(|a| text::file_name(a)).filter(|a| !a.is_empty()).unwrap_or_else(|| name_of(&d));
    let whole = b.r.fresh_named("whole.m4a").await?;
    video::join(b, &parts, &whole, &["-c", "copy"], at).await?;
    let out = b.r.fresh_named(&format!("{name}.m4b")).await?;
    let mut a: Vec<String> = ["-y", "-v", "error", "-i", &whole.to_string_lossy(), "-i", &list.to_string_lossy(), "-map", "0:a", "-map_metadata", "-1", "-map_chapters", "1", "-c", "copy"].map(String::from).to_vec();
    for (to, from) in [("title", "album"), ("album", "album"), ("artist", "artist"), ("album_artist", "album_artist"), ("date", "date")] {
        if let Some(v) = meta.get(from) {
            a.extend(["-metadata".into(), format!("{to}={v}")]);
        }
    }
    a.extend(["-metadata".into(), "genre=Audiobook".into(), "-f".into(), "mp4".into(), out.display().to_string()]);
    script::tool("ffmpeg", &a, 3600, b.r).await?;
    for p in parts {
        let _ = tokio::fs::remove_file(p).await;
    }
    let to = d.join(format!("{name}.m4b"));
    b.r.save_beside(&out, &to).await?;
    b.r.set_work(to).await;
    Ok(Go::Out(0))
}

/// The boxes that make another codec.
async fn convert(b: &mut Set<'_, '_>, codec: &str) -> anyhow::Result<Go> {
    let (p, a) = sound_of(b.r)?;
    let want = b.int("channels", 0);
    // A film is made into a sound file even when the codec is the same.
    let film = p.video().is_some();
    let same = a.is_codec(codec) && (want == 0 || Some(want) == a.channels) && !film;
    if same && !b.yes("force") {
        return Ok(Go::Out(1));
    }
    let kbps = b.int("audio_kbps", 0);
    let from = a.codec_name.clone().unwrap_or_default();
    if b.r.would(format!("sound {from} → {}", codec.to_uppercase())) {
        return Ok(Go::Out(0));
    }
    make(b.r, Change { codec: Some(codec.into()), kbps, channels: (want > 0).then_some(want), ..Default::default() }).await?;
    Ok(Go::Out(0))
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let next = Ok(Go::Out(0));
    let kind = b.m.kind.clone();
    if kind.starts_with("ab_") {
        return builder(b, &kind).await;
    }
    finish(b.r).await?;
    match kind.as_str() {
        "convert_audio" => {
            let c = b.text("audio_codec");
            return convert(b, &c).await;
        }
        "convert_to_aac" => return convert(b, "aac").await,
        "convert_to_alac" => return convert(b, "alac").await,
        "convert_to_flac" => return convert(b, "flac").await,
        "convert_to_mp3" => return convert(b, "mp3").await,
        "convert_to_ogg" => return convert(b, "vorbis").await,
        "convert_to_wav" => return convert(b, "pcm").await,
        "create_audio_book" => return audio_book(b).await,
        "audio_bitrate_matches" => {
            let (p, a) = sound_of(b.r)?;
            let bps = a.bps().or(p.format.bit_rate.as_deref().and_then(|x| x.parse().ok())).unwrap_or(0);
            return b.yn(text::compare((bps as f64 / 1000.0).round(), &b.text("compare")));
        }
        "audio_duration_compare" => {
            let long = |p: &Option<Probe>| p.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
            let (new, old) = (long(&b.r.probe), long(&b.r.first));
            return b.yn(old > 0.0 && (new - old).abs() * 100.0 / old <= b.num("percent").unwrap_or(1.0));
        }
        "audio_is_codec" => {
            let (_, a) = sound_of(b.r)?;
            let c = b.text("codec_name");
            return b.yn(c.split(',').any(|c| a.is_codec(c.trim()) || text::matches(a.codec_name.as_deref().unwrap_or_default(), c.trim())));
        }
        "audio_file_normalization" => {
            let (_, a) = sound_of(b.r)?;
            let want = b.num("loudness").unwrap_or(-16.0).clamp(-70.0, -5.0);
            if b.r.would(format!("even loudness, {want} LUFS")) {
                return next;
            }
            let Some((f, now)) = loudness(&b.r.work.to_string_lossy(), a.index, want).await? else { return next };
            b.r.log.line(format!("Loudness {now:.1} LUFS"));
            make(b.r, Change { filters: vec![f], ..Default::default() }).await?;
        }
        "audio_tagger" => {
            let (p, _) = sound_of(b.r)?;
            let mut t = tags(&p);
            for (tag, k) in [("title", "title"), ("artist", "artist"), ("album", "album"), ("date", "year"), ("genre", "genre"), ("track", "number")] {
                let v = b.text(k);
                if !v.is_empty() && !v.contains('{') {
                    t.insert(tag.into(), v);
                }
            }
            if t == tags(&p) || b.r.would("write the tags".into()) {
                return next;
            }
            make(b.r, Change { tags: Some(t.into_iter().collect()), ..Default::default() }).await?;
        }
        "tag_normalizer" => {
            let (p, _) = sound_of(b.r)?;
            let keep: Vec<String> = b.list("keep_tags").iter().map(|t| t.to_lowercase()).collect();
            let have = tags(&p);
            let t: Vec<_> = have.clone().into_iter().filter(|(k, _)| keep.contains(k)).collect();
            if t.len() == have.len() || b.r.would(format!("remove {} tags", have.len() - t.len())) {
                return next;
            }
            make(b.r, Change { tags: Some(t), ..Default::default() }).await?;
        }
        "embed_artwork" => {
            let c = b.path("image")?;
            ensure!(c.is_file(), "there is no picture at {}", c.display());
            if b.r.would("put in the cover".into()) {
                return next;
            }
            make(b.r, Change { cover: Some(c), ..Default::default() }).await?;
        }
        "album_art_embedder" => {
            let (p, _) = sound_of(b.r)?;
            if cover(&p).is_some() {
                return next;
            }
            let d = b.r.orig.parent().unwrap_or(Path::new("/")).to_path_buf();
            let near = std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).find(|p| {
                let n = name_of(p).to_lowercase();
                n.rsplit_once('.').is_some_and(|(s, e)| matches!(s, "cover" | "folder" | "front" | "album") && matches!(e, "jpg" | "jpeg" | "png"))
            });
            let c = match near {
                Some(c) => c,
                None => {
                    let t = tags(&p);
                    let get = |k: &str| t.get(k).cloned().unwrap_or_default();
                    let artist = Some(get("album_artist")).filter(|a| !a.is_empty()).unwrap_or(get("artist"));
                    if artist.is_empty() || get("album").is_empty() {
                        return Ok(Go::Out(1));
                    }
                    let Some(c) = find_cover(&artist, &get("album")).await? else { return Ok(Go::Out(1)) };
                    if b.r.would("put in the cover".into()) {
                        return next;
                    }
                    let f = b.r.fresh_named("cover.jpg").await?;
                    tokio::fs::write(&f, c).await?;
                    make(b.r, Change { cover: Some(f), ..Default::default() }).await?;
                    return next;
                }
            };
            if b.r.would("put in the cover".into()) {
                return next;
            }
            make(b.r, Change { cover: Some(c), ..Default::default() }).await?;
        }
        other => bail!("nothing knows how to run the box {other}"),
    }
    next
}

async fn builder(b: &mut Set<'_, '_>, kind: &str) -> anyhow::Result<Go> {
    if kind == "ab_executor" {
        let any = finish(b.r).await?;
        return Ok(Go::Out(usize::from(!any)));
    }
    let (p, a) = sound_of(b.r)?;
    let mut s = b.r.sound.take().unwrap_or_default();
    let mut out = 0;
    match kind {
        "ab_start" => s = Builder::default(),
        "ab_codec" => {
            let c = b.text("audio_codec");
            out = usize::from(a.is_codec(&c) && p.video().is_none());
            s.codec = Some(c);
        }
        "ab_channels" => s.channels = Some(b.int("channels", 0)).filter(|n| *n > 0),
        "ab_bitrate" => s.kbps = Some(b.int("audio_kbps", 0)).filter(|n| *n > 0),
        "ab_sample_rate" => s.rate = Some(b.int("sample_rate", 0)).filter(|n| *n > 0),
        "ab_trim_silence" => s.trim = Some(b.num("seconds").unwrap_or(1.0)),
        "ab_normalize" => s.loudness = Some(b.num("loudness").unwrap_or(-16.0).clamp(-70.0, -5.0)),
        "ab_normalize_tags" => s.keep_tags = Some(b.list("keep_tags").iter().map(|t| t.to_lowercase()).collect()),
        "ab_remove_metadata" => s.bare = true,
        other => bail!("nothing knows how to run the box {other}"),
    }
    b.r.sound = Some(s);
    Ok(Go::Out(out))
}
