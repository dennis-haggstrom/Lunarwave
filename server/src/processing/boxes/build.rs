//! FFmpeg Builder: boxes that note changes to the film's tracks, and the one
//! ffmpeg run that makes them all. Lunarwave's own boxes (Video to HEVC, Audio
//! to Opus …) note theirs in the same list, so the two kinds go together.


use anyhow::{Context, bail, ensure};

use super::super::flows::{self, AudioOut, Kind, Plan, VideoOut};
use super::super::probe::{Disposition, Probe, Stream};
use super::super::{NO_DOLBY, dolby, dolby_work, quality, run_ffmpeg, set_live};
use super::files::{Go, Run, Set};
use super::text;

/// A mark in the files flows have made, for "Video already processed".
pub const MARK: &str = "LUNARWAVE_FLOW";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sort {
    Video,
    Audio,
    Sub,
}

impl Sort {
    fn letter(self) -> char {
        match self {
            Sort::Video => 'v',
            Sort::Audio => 'a',
            Sort::Sub => 's',
        }
    }
    pub fn named(n: &str) -> Option<Sort> {
        match n {
            "video" => Some(Sort::Video),
            "audio" => Some(Sort::Audio),
            "subtitle" => Some(Sort::Sub),
            _ => None,
        }
    }
}

/// One track of the new file.
#[derive(Debug, Clone)]
pub struct Track {
    pub file: usize,
    pub sort: Sort,
    /// What it is in its own file.
    pub s: Stream,
    pub off: bool,
    /// What makes it: [codec, more parameters]. None: copied.
    pub made: Option<Vec<String>>,
    pub filters: Vec<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub flags: Disposition,
}

impl Track {
    pub fn language(&self) -> &str {
        self.language.as_deref().or(self.s.language()).unwrap_or_default()
    }
    pub fn title(&self) -> &str {
        self.title.as_deref().or(self.s.title()).unwrap_or_default()
    }
    pub fn codec(&self) -> &str {
        self.s.codec_name.as_deref().unwrap_or_default()
    }
    pub fn channels(&self) -> u32 {
        self.s.channels.unwrap_or(2)
    }
    pub fn describe(&self) -> String {
        self.s.describe()
    }
    pub fn is_text(&self) -> bool {
        !["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"].contains(&self.codec())
    }
}

/// How the picture is made.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    Copy,
    /// By one of Lunarwave's own boxes.
    Own(VideoOut),
    Encode(Encode),
    /// Exactly as somebody wrote it.
    Manual { codec: String, args: Vec<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Encode {
    /// hevc, h264, av1, vp9
    pub codec: String,
    pub ten: bool,
    /// qsv, vaapi, nvenc, cpu
    pub encoder: String,
    pub quality: Option<f64>,
    pub kbps: Option<u32>,
    pub speed: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Model {
    pub files: Vec<String>,
    pub tracks: Vec<Track>,
    pub ext: String,
    pub picture: Picture,
    pub filters: Vec<String>,
    /// A picture on top: file, place, width in %, how visible in %.
    pub mark: Option<(String, String, f64, f64)>,
    /// A picture subtitle that is burnt in: its stream.
    pub burn: Option<u32>,
    pub args: Vec<String>,
    /// JavaScript that changes the command.
    pub scripts: Vec<String>,
    pub swaps: Vec<(String, String)>,
    pub attachments: bool,
    pub clean: Vec<&'static str>,
    pub from: f64,
    pub until: Option<f64>,
    pub chapters: Option<Vec<(f64, f64, String)>>,
    pub unmarked: bool,
    pub one_sub_each: bool,
    /// Dolby Vision: taken out, or made 8.1 without a new picture.
    pub strip: bool,
    pub dv8: bool,
    /// The number of pictures changes.
    pub retimed: bool,
    pub decode: bool,
    pub profile: Option<String>,
    pub tag: Option<String>,
    pub pools: Option<String>,
    pub kbps: Option<u32>,
    pub changed: bool,
}

impl Model {
    pub fn new(path: String, p: &Probe, ext: String) -> Model {
        Model {
            files: vec![path],
            tracks: tracks(0, p),
            ext,
            picture: Picture::Copy,
            filters: Vec::new(),
            mark: None,
            burn: None,
            args: Vec::new(),
            scripts: Vec::new(),
            swaps: Vec::new(),
            attachments: true,
            clean: Vec::new(),
            from: 0.0,
            until: None,
            chapters: None,
            unmarked: false,
            one_sub_each: false,
            strip: false,
            dv8: false,
            retimed: false,
            decode: false,
            profile: None,
            tag: None,
            pools: None,
            kbps: None,
            changed: false,
        }
    }
    /// The tracks of a sort that are still in, and where in the list they are.
    pub fn on(&self, sort: Sort) -> Vec<usize> {
        (0..self.tracks.len()).filter(|&i| self.tracks[i].sort == sort && !self.tracks[i].off).collect()
    }
    fn video(&self) -> Option<&Track> {
        self.on(Sort::Video).first().map(|&i| &self.tracks[i])
    }
}

fn tracks(file: usize, p: &Probe) -> Vec<Track> {
    let main = p.video().map(|v| v.index);
    p.streams
        .iter()
        .filter_map(|s| {
            let sort = Sort::named(s.codec_type.as_deref()?)?;
            // Covers aren't the film.
            if sort == Sort::Video && Some(s.index) != main {
                return None;
            }
            Some(Track { file, sort, flags: s.disposition.clone(), s: s.clone(), off: false, made: None, filters: Vec::new(), language: None, title: None })
        })
        .collect()
}

/// Boxes outside the builder that don't need the finished file: the changes
/// noted so far can go on waiting.
pub fn can_wait(kind: &str) -> bool {
    matches!(
        super::spec(kind).map(|s| s.group_name()),
        Some("logic" | "notify" | "start")
    ) && !matches!(kind, "folder_iterator" | "list_iterator" | "output_path")
        || kind.ends_with("_lookup")
        || kind.starts_with("disable_")
        || kind.ends_with("_original_language")
        || kind.ends_with("_chapters")
        || matches!(
            kind,
            "genre_matches" | "movie_keyword_matches" | "media_segment_detector" | "can_use_hardware_encoding" | "is_from_library" | "file_property_exists" | "file_property_matches"
        )
}

/// The list of changes; begun if there is none.
pub(super) fn model<'x>(r: &'x mut Run<'_>) -> anyhow::Result<&'x mut Model> {
    if r.model.is_none() {
        let p = r.probe.as_ref().filter(|p| p.video().is_some() || !p.audio().is_empty()).context("this isn't a video or sound file")?;
        // Lunarwave's own boxes always make MKV; the builder keeps what it is.
        let ext = r.work.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| container(e).is_some()).unwrap_or("mkv".into());
        r.model = Some(Model::new(r.work.to_string_lossy().to_string(), p, ext));
    }
    Ok(r.model.as_mut().expect("just made"))
}

fn container(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mkv" => "matroska",
        "mp4" | "m4v" => "mp4",
        "mov" => "mov",
        "mxf" => "mxf",
        "ts" => "mpegts",
        "webm" => "webm",
        _ => return None,
    })
}

/// One of Lunarwave's own boxes: decided as in a flow of only those, then
/// noted in the list.
pub(super) fn own_box(r: &mut Run<'_>, kind: &Kind) -> anyhow::Result<()> {
    let Some(p) = r.probe.clone() else { return Ok(()) };
    let mut plan = Plan { audio: (0..p.audio().len()).map(|i| AudioOut::Copy { input: i }).collect(), subs: (0..p.subtitles().len()).collect(), ..Plan::default() };
    flows::change(&mut plan, &p, kind);
    let m = model(r)?;
    m.ext = "mkv".into();
    match kind {
        Kind::VideoAv1 { .. } | Kind::VideoHevc { .. } => {
            if plan.video != VideoOut::Copy {
                m.picture = Picture::Own(plan.video.clone());
            }
        }
        Kind::AudioOpus { .. } | Kind::AudioDolby { .. } => {
            let old: Vec<Track> = m.on(Sort::Audio).into_iter().map(|i| m.tracks[i].clone()).filter(|t| t.file == 0).collect();
            let nth = p.audio().iter().map(|s| s.index).collect::<Vec<_>>();
            let mut new = Vec::new();
            for o in &plan.audio {
                let (input, made) = match o {
                    AudioOut::Copy { input } => (*input, None),
                    AudioOut::Opus { input, kbps, stereo, channels, language, title } => (*input, Some(("opus", *kbps, if *stereo { 2 } else { *channels }, language, title))),
                    AudioOut::DolbyStereo { input, kbps, language, title } => (*input, Some(("ac3", *kbps, 2, language, title))),
                    AudioOut::Dolby { input, kbps, language, title } => (*input, Some(("eac3", *kbps, 6, language, title))),
                };
                // A track another box has taken out stays out.
                let Some(mut t) = old.iter().find(|t| t.s.index == nth[input]).cloned() else { continue };
                if let Some((codec, kbps, channels, language, title)) = made {
                    t = Track { language: Some(language.clone()), title: Some(title.clone()), ..t };
                    convert_track(&mut t, codec, channels, kbps);
                }
                new.push(t);
            }
            m.tracks.retain(|t| t.sort != Sort::Audio || t.file != 0);
            m.tracks.extend(new);
        }
        _ => {
            let subs = p.subtitles();
            let left: Vec<u32> = plan.subs.iter().map(|&i| subs[i].index).collect();
            for t in m.tracks.iter_mut().filter(|t| t.sort == Sort::Sub && t.file == 0) {
                t.off |= !left.contains(&t.s.index);
            }
            m.one_sub_each |= plan.one_sub_each;
        }
    }
    m.changed |= !plan.changes.is_empty() || m.one_sub_each;
    r.plan.changes.extend(plan.changes);
    Ok(())
}

/// kbit/s that sound good, for a codec and a number of channels.
fn usual_kbps(codec: &str, channels: u32) -> u32 {
    let each = match codec {
        "opus" => 64,
        "aac" | "vorbis" => 80,
        "mp3" => 128,
        "ac3" => 107,
        _ => 112,
    };
    match (codec, channels) {
        ("ac3", 3..) => 640,
        ("eac3", 3..) => 640,
        _ => (each * channels).clamp(64, 768),
    }
}

/// The parameters that make a sound track, and the filters it needs.
pub fn sound(codec: &str, channels: u32, kbps: u32) -> (Vec<String>, Vec<String>) {
    // As many channels as the codec takes.
    let most = match codec {
        "mp3" => 2,
        "ac3" | "eac3" => 6,
        _ => 8,
    };
    let n = channels.clamp(1, most);
    let layout = match n {
        1 => "mono",
        2 => "stereo",
        3 => "2.1",
        4 => "quad",
        5 => "5.0",
        6 => "5.1",
        7 => "6.1",
        _ => "7.1",
    };
    let name = match codec {
        "opus" => "libopus",
        "mp3" => "libmp3lame",
        "vorbis" => "libvorbis",
        "pcm" => "pcm_s16le",
        c => c,
    };
    let mut a = vec![name.to_string()];
    if !matches!(codec, "flac" | "alac" | "pcm") {
        let kbps = if kbps == 0 { usual_kbps(codec, n) } else { kbps };
        let kbps = if matches!(codec, "ac3") { kbps.min(640) } else if codec == "mp3" { kbps.min(320) } else { kbps };
        a.extend(["-b:{}".into(), format!("{kbps}k")]);
    }
    if codec == "opus" && n > 2 {
        a.extend(["-mapping_family:{}".into(), "1".into()]);
    }
    (a, vec![format!("aformat=channel_layouts={layout}")])
}

fn convert_track(t: &mut Track, codec: &str, channels: u32, kbps: u32) {
    let (made, layout) = sound(codec, if channels == 0 { t.channels() } else { channels }, kbps);
    t.made = Some(made);
    t.filters.retain(|f| !f.starts_with("aformat="));
    t.filters.extend(layout);
}

/// The settings that say which tracks a box means.
pub struct Match {
    codec: String,
    language: String,
    title: String,
    channels: String,
    index: String,
    kbps: String,
    not: bool,
}

impl Match {
    pub(super) fn of(b: &Set<'_, '_>) -> Match {
        let t = |k: &str| b.text(k);
        Match { codec: t("m_codec"), language: t("m_language"), title: t("m_title"), channels: t("m_channels"), index: t("m_index"), kbps: t("m_kbps"), not: b.yes("m_not") }
    }
    fn fits(&self, t: &Track, n: usize) -> bool {
        let lang = |w: &str| match w.strip_prefix('!') {
            Some(w) => !text::same_language(w, t.language()),
            None => w.split(',').any(|w| text::same_language(w, t.language())) || text::matches(t.language(), w),
        };
        let all = text::matches(t.codec(), &self.codec)
            && (self.language.is_empty() || lang(&self.language))
            && text::matches(t.title(), &self.title)
            && text::matches(&t.channels().to_string(), &self.channels)
            && text::matches(&n.to_string(), &self.index)
            && (self.kbps.is_empty() || t.s.bps().is_some_and(|b| text::matches(&(b / 1000).to_string(), &self.kbps)));
        all != self.not
    }
    pub fn pick(&self, m: &Model, sort: Sort) -> Vec<usize> {
        m.on(sort).into_iter().enumerate().filter(|(n, i)| self.fits(&m.tracks[*i], *n)).map(|(_, i)| i).collect()
    }
}

/// Which encoder to use for a codec, when the box says automatic: the GPU if
/// there is one, unless a Disable box says no.
pub(super) fn encoder(r: &Run<'_>, wanted: &str) -> String {
    let broken = super::super::QSV_BROKEN.load(std::sync::atomic::Ordering::SeqCst);
    let gpu = std::path::Path::new(&r.device).exists();
    let works = |e: &str| match e {
        "qsv" => gpu && !broken && !r.no_gpu.contains("qsv"),
        "vaapi" => gpu && !r.no_gpu.contains("vaapi"),
        "nvenc" => std::path::Path::new("/dev/nvidia0").exists() && !r.no_gpu.contains("nvidia"),
        _ => true,
    };
    let list = if wanted.is_empty() || wanted == "auto" { vec!["qsv", "vaapi", "nvenc"] } else { vec![wanted, "vaapi"] };
    list.into_iter().find(|e| works(e)).unwrap_or("cpu").to_string()
}

/// "hevc10" is HEVC in 10-bit.
fn codec_of(setting: &str) -> (String, bool) {
    match setting.strip_suffix("10") {
        Some(c) => (c.into(), true),
        None => (setting.into(), false),
    }
}

pub fn is_h26(codec: &str, name: &str) -> bool {
    codec == name || (codec == "h264" && name == "avc")
}

/// What ffmpeg gets for a picture: before the inputs, the end of the filter
/// chain, and the encoder's own.
fn encode_args(e: &Encode, device: &str, m: &Model) -> (Vec<String>, Vec<String>, Vec<String>) {
    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    // H.264 on graphics cards has no 10-bit.
    let ten = e.ten && (e.codec != "h264" || e.encoder == "cpu");
    let surface = if ten { "format=p010le" } else { "format=nv12" };
    let va = format!("vaapi=va:{device}");
    let (before, end) = match e.encoder.as_str() {
        "qsv" => (s(&["-init_hw_device", &va, "-init_hw_device", "qsv=qs@va", "-filter_hw_device", "qs"]), s(&[surface, "hwupload=extra_hw_frames=64"])),
        "vaapi" => (s(&["-init_hw_device", &va, "-filter_hw_device", "va"]), s(&[surface, "hwupload"])),
        "nvenc" => (Vec::new(), s(&[surface])),
        _ => (Vec::new(), s(&[if ten { "format=yuv420p10le" } else { "format=yuv420p" }])),
    };
    let name = match (e.codec.as_str(), e.encoder.as_str()) {
        ("hevc", "cpu") => "libx265".into(),
        ("h264", "cpu") => "libx264".into(),
        ("av1", "cpu") => "libsvtav1".into(),
        ("vp9", "cpu" | "nvenc") => "libvpx-vp9".into(),
        (c, x) => format!("{c}_{x}"),
    };
    let mut a = vec![name.clone()];
    if let Some(p) = &m.profile {
        a.extend(["-profile:v".into(), p.clone()]);
    } else if ten && e.codec == "hevc" && e.encoder != "cpu" {
        a.extend(s(&["-profile:v", "main10"]));
    }
    let speed = match (name.as_str(), e.speed.as_str()) {
        ("libsvtav1", "slow") => "4",
        ("libsvtav1", "fast") => "10",
        ("libsvtav1", _) => "7",
        ("libvpx-vp9", _) => "",
        (n, "slow") if n.ends_with("nvenc") => "p6",
        (n, "fast") if n.ends_with("nvenc") => "p3",
        (n, _) if n.ends_with("nvenc") => "p5",
        (n, _) if n.ends_with("vaapi") => "",
        (n, s) if n.ends_with("qsv") && flows::SPEEDS.contains(&s) => s,
        (_, "slow") => "slow",
        (_, "fast") => "fast",
        _ => "medium",
    };
    if !speed.is_empty() {
        a.extend(["-preset".into(), speed.into()]);
    }
    let q = e.quality.map(|q| q.to_string());
    // AV1's and VP9's numbers go to 63: the same likeness is a higher number.
    let wide = |q: f64| (q * 1.25).round().to_string();
    if let (Some(q), Some(n)) = (&q, e.quality) {
        match (name.as_str(), e.encoder.as_str()) {
            ("libx265" | "libx264", _) => a.extend(["-crf".into(), q.clone()]),
            ("libsvtav1", _) => a.extend(["-crf".into(), wide(n)]),
            ("libvpx-vp9", _) => a.extend(["-crf".into(), wide(n), "-b:v".into(), "0".into(), "-row-mt".into(), "1".into()]),
            (_, "qsv") => a.extend(["-global_quality:v".into(), if e.codec == "av1" { wide(n) } else { q.clone() }]),
            (_, "nvenc") => a.extend(["-rc".into(), "vbr".into(), "-cq".into(), q.clone(), "-b:v".into(), "0".into()]),
            _ => a.extend(["-rc_mode".into(), "CQP".into(), "-qp".into(), if e.codec == "av1" { (n * 5.0).round().to_string() } else { q.clone() }]),
        }
    }
    if let Some(k) = m.kbps.or(e.kbps) {
        match e.quality {
            // Quick Sync forgets the quality unless it has the ceiling as -b:v too.
            Some(_) if e.encoder == "qsv" && e.codec != "av1" => a.extend(["-b:v".into(), format!("{k}k"), "-maxrate".into(), format!("{}k", k * 3 / 2), "-bufsize".into(), format!("{}k", k * 2)]),
            // A ceiling beside the quality; fixed-quality VA-API takes none.
            Some(_) if e.encoder != "vaapi" && name != "libsvtav1" => a.extend(["-maxrate".into(), format!("{k}k"), "-bufsize".into(), format!("{}k", k * 2)]),
            Some(_) => {}
            None if name == "libsvtav1" => a.extend(["-b:v".into(), format!("{k}k")]),
            None => a.extend(["-b:v".into(), format!("{k}k"), "-maxrate".into(), format!("{}k", k * 3 / 2), "-bufsize".into(), format!("{}k", k * 2)]),
        }
    }
    if name == "libx265" {
        let pools = m.pools.as_ref().map(|p| format!(":pools={p}")).unwrap_or_default();
        a.extend(["-x265-params".into(), format!("log-level=error{pools}")]);
    }
    a.extend(e.args.iter().cloned());
    a.extend(["-g".into(), "96".into()]);
    (before, end, a)
}

/// The whole ffmpeg command for the list, without the file it makes.
pub(super) fn command(m: &Model, p: &Probe, device: &str, tmp: &std::path::Path, dolby: bool) -> anyhow::Result<Vec<String>> {
    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let mut a = s(&["-hide_banner", "-nostdin", "-y", "-loglevel", "warning", "-nostats", "-progress", "pipe:1"]);
    let encodes = m.picture != Picture::Copy;
    let (before, end, video) = match &m.picture {
        Picture::Copy => (Vec::new(), Vec::new(), s(&["copy"])),
        Picture::Manual { codec, args } => {
            let e = Encode {
                codec: String::new(),
                ten: p.video().is_some_and(|v| v.bits() > 8) && !codec.starts_with("h264"),
                encoder: codec.rsplit('_').next().filter(|x| matches!(*x, "qsv" | "vaapi" | "nvenc")).unwrap_or("cpu").into(),
                quality: None,
                kbps: None,
                speed: String::new(),
                args: Vec::new(),
            };
            let (before, mut end, _) = encode_args(&e, device, m);
            if e.encoder == "cpu" {
                // The encoder takes the pictures as they are.
                end.clear();
            }
            (before, end, [vec![codec.clone()], args.clone()].concat())
        }
        Picture::Encode(e) => encode_args(e, device, m),
        Picture::Own(v) => {
            let (encoder, kbps, quality, speed, codec) = match v {
                VideoOut::Hevc { encoder, kbps, quality, speed, .. } => (encoder, kbps, quality.map(f64::from), speed.clone(), "hevc"),
                VideoOut::Av1 { encoder, kbps } => (encoder, kbps, None, String::new(), "av1"),
                VideoOut::Copy => bail!("nothing to encode"),
            };
            encode_args(&Encode { codec: codec.into(), ten: true, encoder: encoder.clone(), quality, kbps: Some(*kbps), speed, args: Vec::new() }, device, m)
        }
    };
    a.extend(before);
    if m.decode && encodes && !dolby {
        a.extend(s(&["-hwaccel", "auto"]));
    }
    for f in &m.files {
        if m.from > 0.0 {
            a.extend(["-ss".into(), format!("{:.3}", m.from)]);
        }
        a.extend(["-i".into(), f.clone()]);
    }
    let mark = m.mark.as_ref().map(|(f, ..)| {
        a.extend(["-i".into(), f.clone()]);
        m.files.len()
    });
    let chapters = tmp.with_extension("chapters.txt");
    let chapter_file = m.chapters.as_ref().map(|_| {
        a.extend(["-f".into(), "ffmetadata".into(), "-i".into(), chapters.display().to_string()]);
        m.files.len() + usize::from(mark.is_some())
    });

    let mut filters: Vec<String> = m.filters.clone();
    let v = m.video();
    ensure!(filters.is_empty() && m.mark.is_none() && m.burn.is_none() || encodes, "the picture is changed but not encoded");
    if let Some(v) = v {
        let from = format!("{}:{}", v.file, v.s.index);
        if mark.is_some() || m.burn.is_some() {
            let chain = |f: &[String]| if f.is_empty() { "null".to_string() } else { f.join(",") };
            let mut g = String::new();
            let mut last = format!("[{from}]");
            if let Some(b) = m.burn {
                g.push_str(&format!("{last}[0:{b}]overlay=eof_action=pass[burnt];"));
                last = "[burnt]".into();
            }
            g.push_str(&format!("{last}{}[pic]", chain(&filters)));
            last = "[pic]".into();
            if let (Some(n), Some((_, corner, width, seen))) = (mark, &m.mark) {
                let (x, y) = match corner.as_str() {
                    "tl" => ("W*0.02", "H*0.02"),
                    "tr" => ("W-w-W*0.02", "H*0.02"),
                    "bl" => ("W*0.02", "H-h-H*0.02"),
                    "c" => ("(W-w)/2", "(H-h)/2"),
                    _ => ("W-w-W*0.02", "H-h-H*0.02"),
                };
                let w = (f64::from(v.s.width.unwrap_or(1920)) * width / 100.0).max(8.0) as u32;
                g.push_str(&format!(";[{n}:v]scale={w}:-1,format=rgba,colorchannelmixer=aa={:.2}[mark];{last}[mark]overlay={x}:{y}[marked]", seen / 100.0));
                last = "[marked]".into();
            }
            g.push_str(&format!(";{last}{}[out]", chain(&end)));
            a.extend(["-filter_complex".into(), g, "-map".into(), "[out]".into()]);
        } else {
            a.extend(["-map".into(), from]);
            filters.extend(end);
            if !filters.is_empty() {
                a.extend(["-filter:v".into(), filters.join(",")]);
            }
        }
        a.push("-c:v".into());
        a.extend(video);
        if encodes {
            for (flag, val) in [("-color_primaries", &v.s.color_primaries), ("-color_trc", &v.s.color_transfer), ("-colorspace", &v.s.color_space)] {
                // Tone-mapped pictures say themselves what they are.
                if let Some(val) = val.as_deref().filter(|x| !matches!(*x, "" | "unknown" | "reserved") && !m.filters.iter().any(|f| f.contains("tonemap"))) {
                    a.extend([flag.into(), val.into()]);
                }
            }
        }
        if dolby {
            a.extend(s(&["-fps_mode", "passthrough"]));
            if encodes {
                a.extend(dolby::note_pictures(tmp));
            }
        }
        if m.ext == "mxf" && !encodes && m.video().is_some_and(|v| v.codec() == "h264") {
            // MXF has it as it is sent on TV, not as MKV keeps it.
            a.extend(s(&["-bsf:v", "h264_mp4toannexb"]));
        }
        if m.strip && !encodes {
            a.extend(s(&["-bsf:v", "dovi_rpu=strip=1"]));
        }
        // Only these have such tags, and only for the codec they belong to.
        let hevc = match &m.picture {
            Picture::Encode(e) => e.codec == "hevc",
            Picture::Own(v) => matches!(v, VideoOut::Hevc { .. }),
            _ => m.video().is_some_and(|v| v.codec() == "hevc"),
        };
        if let Some(t) = m.tag.as_ref().filter(|t| matches!(m.ext.as_str(), "mp4" | "m4v" | "mov") && (t.starts_with("h") || t.starts_with("dvh")) == hevc) {
            a.extend(["-tag:v".into(), t.clone()]);
        }
    }

    let mp4 = matches!(m.ext.as_str(), "mp4" | "m4v" | "mov");
    let mut nth = [0usize; 2];
    for &i in m.on(Sort::Audio).iter().chain(&m.on(Sort::Sub)) {
        let t = &m.tracks[i];
        let k = usize::from(t.sort == Sort::Sub);
        let me = format!("{}:{}", t.sort.letter(), nth[k]);
        nth[k] += 1;
        a.extend(["-map".into(), format!("{}:{}", t.file, t.s.index)]);
        a.push(format!("-c:{me}"));
        let filters = t.filters.clone();
        if t.sort == Sort::Audio {
            match &t.made {
                Some(made) => a.extend(made.iter().map(|x| x.replace("{}", &me))),
                // A filter needs new sound; the codec stays if it can be made.
                None if !filters.is_empty() => a.extend(sound(again(t.codec()), t.channels(), 0).0.iter().map(|x| x.replace("{}", &me))),
                None => a.push("copy".into()),
            }
            if !filters.is_empty() {
                a.extend([format!("-filter:{me}"), filters.join(",")]);
            }
        } else {
            let own = t.codec();
            a.push(match (m.ext.as_str(), own) {
                _ if t.made.is_some() => t.made.as_ref().expect("just looked")[0].clone(),
                ("webm", _) => "webvtt".into(),
                (_, _) if mp4 => if own == "mov_text" { "copy" } else { "mov_text" }.into(),
                (_, "mov_text" | "tx3g") => "srt".into(),
                _ => "copy".into(),
            });
        }
        for (key, new, old) in [("language", &t.language, t.s.language()), ("title", &t.title, t.s.title())] {
            if let Some(new) = new.as_deref().or(old.filter(|_| t.made.is_some())) {
                a.extend([format!("-metadata:s:{me}"), format!("{key}={new}")]);
            }
        }
        if t.flags != t.s.disposition {
            let f = [("default", t.flags.default), ("forced", t.flags.forced), ("comment", t.flags.comment), ("hearing_impaired", t.flags.hearing_impaired)];
            let on: Vec<&str> = f.iter().filter(|x| x.1 == 1).map(|x| x.0).collect();
            a.extend([format!("-disposition:{me}"), if on.is_empty() { "0".into() } else { on.join("+") }]);
        }
    }
    if m.attachments && m.ext == "mkv" {
        a.extend(s(&["-map", "0:t?", "-c:t", "copy"]));
    }
    a.extend(["-map_metadata".into(), if m.clean.contains(&"extra") { "-1".into() } else { "0".into() }]);
    a.extend(["-map_chapters".into(), chapter_file.map_or("0".into(), |n| n.to_string())]);
    if m.clean.contains(&"titles") {
        a.extend(s(&["-metadata", "title=", "-metadata:s:v", "title="]));
        for (k, n) in [('a', nth[0]), ('s', nth[1])] {
            (0..n).for_each(|i| a.extend([format!("-metadata:s:{k}:{i}"), "title=".into()]));
        }
    }
    if m.clean.contains(&"languages") {
        for (k, n) in [('a', nth[0]), ('s', nth[1])] {
            (0..n).for_each(|i| a.extend([format!("-metadata:s:{k}:{i}"), "language=".into()]));
        }
    }
    if matches!(m.picture, Picture::Own(VideoOut::Hevc { .. })) {
        a.extend(["-metadata".into(), format!("{}=1", flows::PICTURE_MARK)]);
    }
    if !m.unmarked {
        a.extend(["-metadata".into(), format!("{MARK}=1")]);
        if mp4 {
            // MP4 keeps names of its own only when told to.
            a.extend(s(&["-metadata", "comment=Lunarwave"]));
        }
    }
    if m.from > 0.0 {
        // Copied sound from before the cut would push the picture later.
        a.extend(s(&["-copypriorss:a", "0", "-avoid_negative_ts", "disabled"]));
    }
    if let Some(u) = m.until {
        a.extend(["-t".into(), format!("{:.3}", (u - m.from).max(0.1))]);
    }
    a.extend(["-f".into(), container(&m.ext).unwrap_or("matroska").into()]);
    a.extend(s(&["-max_muxing_queue_size", "9999"]));
    a.extend(m.args.iter().cloned());
    if mp4 {
        a.extend(s(&["-movflags", "+faststart", "-strict", "-2"]));
    }
    if m.swaps.is_empty() {
        return Ok(a);
    }
    let new: Vec<String> = a.iter().map(|w| m.swaps.iter().fold(w.clone(), |w, (find, put)| w.replace(find.as_str(), put))).collect();
    safe_changes(&a, &new)?;
    Ok(new)
}

/// A codec ffmpeg can make, for sound that is changed but should stay as it is.
fn again(codec: &str) -> &str {
    match codec {
        "opus" | "aac" | "mp3" | "vorbis" | "ac3" | "eac3" | "flac" | "alac" => codec,
        "truehd" | "dts" => "eac3",
        c if c.starts_with("pcm") => "pcm",
        _ => "aac",
    }
}

/// Settings written by hand may not read or write files outside the ones the
/// box is about, nor be the name of another file to make.
pub fn safe_args(args: &[String]) -> anyhow::Result<()> {
    let mut value = false;
    for x in args {
        if x.starts_with('-') && x.len() > 1 && !x[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            let name = x[1..].split(':').next().unwrap_or_default();
            ensure!(
                !matches!(name, "i" | "f" | "y" | "progress" | "report" | "dump_attachment" | "attach" | "passlogfile" | "vstats_file" | "vstats" | "filter_script" | "filter_complex_script" | "/filter_complex" | "/filter" | "/vf" | "/af")
                    && !name.starts_with('/')
                    && !name.starts_with("stats_"),
                "the parameter {x} can't be used here"
            );
            // These stand alone: what follows would be a file to write.
            value = !matches!(name, "an" | "vn" | "sn" | "dn" | "shortest" | "autorotate" | "copyts" | "start_at_zero" | "accurate_seek" | "hide_banner" | "nostdin" | "stats" | "nostats" | "bitexact" | "ignore_unknown" | "copy_unknown");
            continue;
        }
        ensure!(value, "{x} has no parameter before it");
        value = false;
        safe_filter(x)?;
    }
    Ok(())
}

/// ffmpeg's settings after a script or a box has changed them: which files are
/// used stays as it was, and what is new is looked at like the rest.
pub fn safe_changes(old: &[String], new: &[String]) -> anyhow::Result<()> {
    let files = |a: &[String]| a.windows(2).filter(|w| w[0] == "-i").map(|w| w[1].clone()).collect::<Vec<_>>();
    ensure!(files(old) == files(new), "which files ffmpeg uses can't be changed");
    let mut added = Vec::new();
    for (i, a) in new.iter().enumerate().filter(|(_, a)| !old.contains(a)) {
        // A new value is looked at together with what it is for.
        if let Some(name) = i.checked_sub(1).map(|n| &new[n]).filter(|n| !a.starts_with('-') && n.starts_with('-')) {
            added.push(name.clone());
        }
        added.push(a.clone());
    }
    safe_args(&added)
}

/// Filters that open files of their own are left out.
pub fn safe_filter(f: &str) -> anyhow::Result<()> {
    // ffmpeg reads "mo'v'ie" as "movie".
    let low = f.to_lowercase().replace(['\\', '\'', '"'], "");
    // "file:/x" and "../x" are files too.
    let protocol = low.split_once(':').is_some_and(|(p, _)| matches!(p, "file" | "pipe" | "fd" | "unix" | "tcp" | "udp" | "tls" | "http" | "https" | "ftp" | "sftp" | "concat" | "subfile" | "crypto" | "cache" | "async" | "tee" | "data"));
    ensure!(!protocol && !low.split(['/', '=', ':', '|']).any(|x| x == ".."), "{f}: files can't be named here");
    ensure!(!["movie=", "subtitles=", "ass=", "lut3d=", "lut1d="].iter().any(|x| low.contains(x)) && !low.contains("filename") && !low.contains("file=") && !low.contains("://") && !low.starts_with('/'), "{f}: files can't be named here");
    Ok(())
}

/// Makes the changes that are waiting, if there are any.
pub(super) async fn finish(r: &mut Run<'_>) -> anyhow::Result<bool> {
    let Some(mut m) = r.model.take() else { return Ok(false) };
    if m.one_sub_each {
        one_of_each(r, &mut m).await?;
    }
    let ext = r.work.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !m.changed {
        return Ok(false);
    }
    if ext != m.ext && !r.plan.changes.iter().any(|c| c.ends_with(&m.ext.to_uppercase())) {
        let to = m.ext.to_uppercase();
        r.plan.changes.push(format!("pack it as {to}"));
    }
    let p = r.probe.clone().context("this isn't a video or sound file")?;
    fits_container(&mut m, r)?;
    let source = p.video().cloned();
    // The quality for this film, by test clips. Only of the picture as it is:
    // else there is nothing to compare with.
    let mut limit = None;
    if let Picture::Own(VideoOut::Hevc { keep: Some(k), quality, .. }) = &mut m.picture {
        let as_it_is = m.filters.is_empty() && m.mark.is_none() && m.burn.is_none() && !m.retimed && m.from == 0.0 && m.until.is_none();
        limit = Some(*k);
        if r.dry {
        } else if as_it_is {
            r.plan.video = std::mem::take(match &mut m.picture {
                Picture::Own(v) => v,
                _ => unreachable!("just looked"),
            });
            let settled = quality::settle(r.s, r.job.id, &r.work, &p, &mut r.plan, r.log).await;
            m.picture = match std::mem::take(&mut r.plan.video) {
                VideoOut::Copy => Picture::Copy,
                v => Picture::Own(v),
            };
            settled?;
            if m.picture == Picture::Copy {
                limit = None;
            }
        } else {
            *quality = Some(quality.unwrap_or(0).max(quality::UNTESTED));
            r.log.line("Other boxes change the picture too, so it can't be tested against the original");
        }
    }
    // Dolby Vision goes along when it can.
    let has = source.as_ref().and_then(|v| v.dolby_vision());
    let hevc10 = match &m.picture {
        Picture::Own(VideoOut::Hevc { .. }) => true,
        Picture::Encode(e) => e.codec == "hevc" && e.ten,
        _ => false,
    };
    let encodes = m.picture != Picture::Copy;
    let toned = m.filters.iter().any(|f| f.contains("tonemap"));
    let mut dolby = false;
    if let Some(profile) = has.filter(|_| !m.strip && !toned) {
        if encodes {
            let cut = m.retimed || m.from > 0.0 || m.until.is_some();
            let reshaped = m.filters.iter().any(|f| f.starts_with("crop=") || f.starts_with("scale=") || f.starts_with("pad="));
            ensure!(profile != 5, "{NO_DOLBY}: this is profile 5, whose colours are wrong without it. Use HDR format to make it SDR, or leave the picture as it is");
            ensure!(
                hevc10 && !cut && !reshaped && m.ext == "mkv",
                "{NO_DOLBY} with these changes: it needs HEVC 10-bit in an MKV, uncut and in the same shape. Put a Strip Dolby Vision box first to go on without it"
            );
            dolby = true;
        } else if m.dv8 {
            ensure!(m.ext == "mkv" && m.from == 0.0 && m.until.is_none(), "{NO_DOLBY}: standardizing it needs an uncut MKV");
            dolby = true;
        }
    }
    if r.dry {
        return Ok(true);
    }
    ensure!(m.on(Sort::Video).len() + m.on(Sort::Audio).len() > 0, "the flow has removed every track");
    ensure!(m.from == 0.0 || !m.filters.iter().any(|f| f.starts_with("subtitles=")), "cut the film and burn in the subtitle in two steps, with an executor box between them");
    if m.strip && !encodes {
        ensure!(has_filter("bsfs", "dovi_rpu").await, "this server's ffmpeg can't take Dolby Vision out. Update the server in Unraid");
    }

    // Room for the new file, and for the halves when Dolby Vision is put back.
    let size = tokio::fs::metadata(&r.work).await.map(|x| x.len()).unwrap_or(0);
    if let Some(why) = super::super::no_room(r.s, &r.orig, size * if dolby { 3 } else { 1 } + 200_000_000).await {
        bail!("{why}");
    }
    let from = r.work.clone();
    let rpus = if dolby {
        set_live(r.s, r.job.id, |l| l.step = "Reading the Dolby Vision data".into()).await;
        let f = from.clone();
        Some(dolby_work(r.s, r.job.id, move |stop| dolby::read(&f, stop)).await?)
    } else {
        None
    };
    let total = p.duration().unwrap_or(0.0);
    let long = expected(&m, total);
    let mut out;
    loop {
        out = r.fresh(&m.ext).await?;
        if let Some(c) = &m.chapters {
            let t: String = c
                .iter()
                .map(|(a, b, name)| {
                    let name = name.replace('\\', "\\\\").replace('=', "\\=").replace(';', "\\;").replace('#', "\\#");
                    format!("[CHAPTER]\nTIMEBASE=1/1000\nSTART={:.0}\nEND={:.0}\ntitle={name}\n", a * 1000.0, b * 1000.0)
                })
                .collect();
            tokio::fs::write(out.with_extension("chapters.txt"), format!(";FFMETADATA1\n{t}")).await?;
        }
        let mut args = command(&m, &p, &r.device, &out, dolby)?;
        for code in &m.scripts {
            args = super::script::change_args(code, args, r).await?;
        }
        args.push(out.to_string_lossy().into());
        r.log.line(format!("ffmpeg {}", args.join(" ")));
        set_live(r.s, r.job.id, |l| l.step = "Converting".into()).await;
        super::super::set_stage(r.s, r.job.id, "Convert").await;
        let fps = source.as_ref().and_then(|v| v.fps()).unwrap_or(0.0);
        let made = run_ffmpeg(r.s, r.job.id, &args, long, fps, r.log).await;
        let Err(e) = made else { break };
        let _ = tokio::fs::remove_file(&out).await;
        let _ = tokio::fs::remove_file(dolby::notes(&out)).await;
        // The next encoder, as in the flows of Lunarwave's own boxes.
        let next = |now: &str| match now {
            "qsv" => Some("vaapi"),
            "vaapi" | "nvenc" => Some("cpu"),
            _ => None,
        };
        let why = format!("{e:#}");
        if why.contains("stopped by the Admin") || why.contains(super::super::DISK_FULL) {
            return Err(e);
        }
        let new = match &mut m.picture {
            Picture::Encode(x) => next(&x.encoder).map(|n| x.encoder = n.into()),
            Picture::Own(v) => match v.encoder().and_then(next) {
                Some(n) => Some(v.set_encoder(n)),
                None => None,
            },
            _ => None,
        };
        if new.is_none() {
            return Err(e);
        }
        r.log.line(format!("{why}. Trying again with another encoder"));
    }
    if let Some(rpus) = rpus {
        set_live(r.s, r.job.id, |l| l.step = "Putting the Dolby Vision data back".into()).await;
        let fps = source.as_ref().and_then(|v| v.avg_frame_rate.clone()).unwrap_or_default();
        let whole = r.fresh("mkv").await?;
        let (a, b) = (out.clone(), whole.clone());
        dolby_work(r.s, r.job.id, move |stop| dolby::put_back(&a, &rpus, &fps, &b, stop)).await?;
        let _ = tokio::fs::remove_file(&out).await;
        out = whole;
    }

    // Is it what was asked for?
    super::super::set_stage(r.s, r.job.id, "Check the new file").await;
    let new = super::super::probe::probe(&out.to_string_lossy()).await?;
    ensure!(new.video().is_some() == m.video().is_some(), "the new file has no video");
    ensure!(new.audio().len() == m.on(Sort::Audio).len(), "the new file has {} audio tracks, expected {}", new.audio().len(), m.on(Sort::Audio).len());
    ensure!(new.subtitles().len() == m.on(Sort::Sub).len(), "the new file has {} subtitles, expected {}", new.subtitles().len(), m.on(Sort::Sub).len());
    let d = new.duration().unwrap_or(0.0);
    ensure!(m.retimed || long <= 0.0 || (d - long).abs() <= (long * 0.005).max(2.0), "the new file is {d:.0} s long, it should be {long:.0} s");
    ensure!(!dolby || new.video().and_then(|v| v.dolby_vision()) == Some(8), "{NO_DOLBY}: the new file doesn't say it has it");
    if encodes {
        let at = if long > 0.0 { long * 0.2 } else { 30.0 };
        let rows = crate::media::green_rows(&out.to_string_lossy(), at).await.unwrap_or(0);
        if rows > 0 {
            let old = crate::media::green_rows(&from.to_string_lossy(), at + m.from).await.unwrap_or(0);
            ensure!(rows <= old, "the new file has a green strip at the bottom ({rows} rows)");
        }
    }
    r.log.line("The new file checks out.");
    if let Some(k) = limit {
        if r.doubt.is_none() {
            r.doubt = quality::finished(r.s, r.job.id, &from, &p, &out, k, r.log).await?;
        }
        if let (Some(why), None) = (&r.doubt, &r.s.config.recycle_dir) {
            bail!("{}: {why}. There is no recycle bin to keep the original in, so it was left as it is", quality::NOT_GOOD);
        }
    }
    r.set_work(out).await;
    Ok(true)
}

/// How long the new file should be.
fn expected(m: &Model, total: f64) -> f64 {
    let end = m.until.map_or(total, |u| u.min(total.max(u.min(total))));
    (end - m.from).max(0.0)
}

/// What the container can't hold is made into something it can, or left out.
fn fits_container(m: &mut Model, r: &mut Run<'_>) -> anyhow::Result<()> {
    let ext = m.ext.clone();
    let mp4 = matches!(ext.as_str(), "mp4" | "m4v" | "mov");
    if ext == "mkv" {
        return Ok(());
    }
    for t in m.tracks.iter_mut().filter(|t| !t.off) {
        let codec = t.codec().to_string();
        match t.sort {
            Sort::Sub if ext == "mxf" || ext == "ts" || !t.is_text() => {
                t.off = true;
                r.plan.changes.push(format!("leave out a subtitle that {} can't hold ({})", ext.to_uppercase(), t.describe()));
            }
            Sort::Audio if t.made.is_none() => {
                let ok = match ext.as_str() {
                    "webm" => matches!(codec.as_str(), "opus" | "vorbis"),
                    "mxf" => codec.starts_with("pcm") && t.s.sample_rate() == Some(48000),
                    "ts" => matches!(codec.as_str(), "aac" | "ac3" | "eac3" | "mp3" | "dts" | "opus"),
                    _ if mp4 => matches!(codec.as_str(), "aac" | "ac3" | "eac3" | "mp3" | "opus" | "flac" | "alac" | "dts" | "truehd"),
                    _ => true,
                };
                if !ok {
                    let to = match ext.as_str() {
                        "webm" => "opus",
                        "mxf" => "pcm",
                        _ => "aac",
                    };
                    convert_track(t, to, 0, 0);
                    r.plan.changes.push(format!("audio {} → {to}, for {}", codec, ext.to_uppercase()));
                }
            }
            _ => {}
        }
        // MXF knows no other rate.
        if let Some(made) = t.made.as_mut().filter(|_| ext == "mxf" && t.sort == Sort::Audio) {
            made.extend(["-ar:{}".into(), "48000".into()]);
        }
    }
    if ext == "webm" && m.picture == Picture::Copy && m.video().is_some_and(|v| !matches!(v.codec(), "vp8" | "vp9" | "av1")) {
        bail!("a WEBM file holds VP9 or AV1. Encode the video to one of them first");
    }
    Ok(())
}

/// One subtitle of each language, chosen as in Lunarwave's own flows.
async fn one_of_each(r: &mut Run<'_>, m: &mut Model) -> anyhow::Result<()> {
    let Some(p) = r.probe.clone() else { return Ok(()) };
    let subs = p.subtitles();
    let on: Vec<u32> = m.tracks.iter().filter(|t| t.sort == Sort::Sub && !t.off && t.file == 0).map(|t| t.s.index).collect();
    let mut plan = Plan { subs: (0..subs.len()).filter(|&i| on.contains(&subs[i].index)).collect(), one_sub_each: true, ..Plan::default() };
    super::super::choose_subtitles(&mut plan, &p, &r.work.to_string_lossy()).await;
    let left: Vec<u32> = plan.subs.iter().map(|&i| subs[i].index).collect();
    for t in m.tracks.iter_mut().filter(|t| t.sort == Sort::Sub && t.file == 0 && !t.off) {
        t.off = !left.contains(&t.s.index);
        match crate::subcheck::lang_code(t.language()) {
            Some("en") if t.title.is_none() => t.title = Some("English".into()),
            Some("sv") if t.title.is_none() => t.title = Some("Swedish".into()),
            _ => {}
        }
    }
    r.plan.changes.extend(plan.changes);
    Ok(())
}

/// Whether ffmpeg has a filter ("filters") or such ("bsfs").
pub async fn has_filter(list: &str, name: &str) -> bool {
    let out = crate::subfix::ffmpeg().args(["-hide_banner", &format!("-{list}")]).output().await;
    out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l.split_whitespace().any(|w| w == name)))
}

/// Runs ffmpeg for its messages: what a filter has measured.
pub async fn measure(args: &[String]) -> anyhow::Result<String> {
    let out = crate::subfix::ffmpeg().args(["-hide_banner", "-nostdin"]).args(args).args(["-f", "null", "-"]).kill_on_drop(true).output().await?;
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    ensure!(out.status.success(), "ffmpeg: {}", said.lines().last().unwrap_or("no message"));
    Ok(said)
}

/// The picture without black bars: width, height, left, top. Looks at pieces
/// of the film; with `most`, what most of them say, else what holds in all.
pub async fn bars(path: &str, p: &Probe, pieces: u32, most: bool) -> anyhow::Result<Option<(u32, u32, u32, u32)>> {
    let v = p.video().context("there is no picture")?;
    let (w, h) = (v.width.unwrap_or(0), v.height.unwrap_or(0));
    let long = p.duration().unwrap_or(0.0);
    let limit = if v.bits() > 8 { "0.12" } else { "0.09" };
    let find = regex::Regex::new(r"crop=(\d+):(\d+):(\d+):(\d+)").expect("a pattern");
    let mut seen = Vec::new();
    for i in 0..pieces.clamp(3, 60) {
        let at = long * (0.08 + 0.84 * f64::from(i) / f64::from(pieces.clamp(3, 60)));
        let args = ["-ss", &format!("{at:.2}"), "-i", path, "-map", &format!("0:{}", v.index), "-t", "2", "-vf", &format!("cropdetect=limit={limit}:round=2:reset=0")].map(String::from);
        let said = measure(&args).await?;
        if let Some(c) = find.captures_iter(&said).last() {
            let n = |i: usize| c[i].parse::<u32>().unwrap_or(0);
            // A dark scene says little: less than half the picture doesn't count.
            if n(1) * 2 > w && n(2) * 2 > h {
                seen.push((n(1), n(2), n(3), n(4)));
            }
        }
    }
    if seen.is_empty() {
        return Ok(None);
    }
    if most {
        let mut by: std::collections::HashMap<_, usize> = Default::default();
        for s in &seen {
            // A pixel or two up or down is the same bar.
            *by.entry((s.0 / 8, s.1 / 8, s.2 / 8, s.3 / 8)).or_default() += 1;
        }
        let best = by.into_iter().max_by_key(|x| x.1).map(|x| x.0);
        seen.retain(|s| Some((s.0 / 8, s.1 / 8, s.2 / 8, s.3 / 8)) == best);
    }
    let left = seen.iter().map(|s| s.2).min().unwrap_or(0);
    let top = seen.iter().map(|s| s.3).min().unwrap_or(0);
    let right = seen.iter().map(|s| s.2 + s.0).max().unwrap_or(w);
    let bottom = seen.iter().map(|s| s.3 + s.1).max().unwrap_or(h);
    Ok(Some((right - left, bottom - top, left, top)))
}

fn even(n: f64) -> u32 {
    ((n / 2.0).round() * 2.0).max(2.0) as u32
}

/// A filter means a new picture: if no box has said how, one that looks the
/// same in the codec it has.
pub(super) fn must_encode(r: &mut Run<'_>) -> anyhow::Result<()> {
    let enc = encoder(r, "auto");
    let m = model(r)?;
    m.changed = true;
    if m.picture != Picture::Copy {
        return Ok(());
    }
    let v = m.video().context("there is no picture to change")?;
    let codec = match v.codec() {
        "h264" => "h264",
        "av1" => "av1",
        "vp9" => "vp9",
        _ => "hevc",
    };
    let ten = v.s.bits() > 8;
    m.picture = Picture::Encode(Encode { codec: codec.into(), ten, encoder: enc, quality: Some(20.0), kbps: None, speed: "medium".into(), args: Vec::new() });
    Ok(())
}

impl<'r, 'a> Set<'r, 'a> {
    /// Notes a change in words, and that there is one.
    pub fn did(&mut self, what: String) -> anyhow::Result<Go> {
        self.r.plan.changes.push(what);
        model(self.r)?.changed = true;
        Ok(Go::Out(0))
    }
    /// What a box did to tracks: "changed" if it did anything.
    pub fn changed(&mut self, what: Vec<String>) -> anyhow::Result<Go> {
        if what.is_empty() {
            return Ok(Go::Out(1));
        }
        self.r.plan.changes.extend(what);
        model(self.r)?.changed = true;
        Ok(Go::Out(0))
    }
    pub fn filter(&mut self, f: String, what: String) -> anyhow::Result<Go> {
        must_encode(self.r)?;
        model(self.r)?.filters.push(f);
        self.did(what)
    }
    fn sorts(&self, k: &str) -> Vec<Sort> {
        Sort::named(&self.text(k)).map_or(vec![Sort::Audio, Sort::Sub, Sort::Video], |s| vec![s])
    }
    fn encode(&mut self, quality: Option<f64>, kbps: Option<u32>, args: Vec<String>) -> anyhow::Result<Go> {
        let (codec, ten) = codec_of(&self.text("video_codec"));
        let enc = encoder(self.r, &self.text("encoder_any"));
        let speed = self.text("speed");
        let force = self.yes("force");
        // Never more bits than the film has.
        let source = self.r.probe.as_ref().and_then(|p| p.video_kbps());
        let m = model(self.r)?;
        let Some(v) = m.video() else { return Ok(Go::Out(1)) };
        let same = is_h26(v.codec(), &codec) && (!ten || v.s.bits() > 8);
        // Already in the codec, and small enough when there is a limit.
        let small = kbps.is_none_or(|k| source.is_none_or(|n| n <= k * 115 / 100));
        if same && !force && (quality.is_some() || small) {
            return Ok(Go::Out(1));
        }
        let from = v.codec().to_string();
        let kbps = kbps.map(|k| if quality.is_none() { source.map_or(k, |s| s.min(k)).max(300) } else { k });
        let m = model(self.r)?;
        m.picture = Picture::Encode(Encode { codec: codec.clone(), ten, encoder: enc.clone(), quality, kbps, speed, args });
        let how = quality.map(|q| format!("quality {q}")).into_iter().chain(kbps.map(|k| format!("{k}k"))).collect::<Vec<_>>().join(", ");
        self.did(format!("video {from} → {}{} {how} ({enc})", codec.to_uppercase(), if ten { " 10-bit" } else { "" }))
    }
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let next = Ok(Go::Out(0));
    let kind = b.m.kind.clone();
    if kind != "b_start" {
        model(b.r)?;
    }
    match kind.as_str() {
        "b_start" => {
            // What was noted before belongs to the run before.
            finish(b.r).await?;
            model(b.r)?;
        }
        "b_executor" => {
            model(b.r)?.decode = b.text("hw_decode") == "auto";
            let did = finish(b.r).await?;
            return Ok(Go::Out(usize::from(!did)));
        }
        // ---------- the picture ----------
        "b_aspect_ratio" => {
            let ratio = b.text("ratio");
            let (x, y) = ratio.split_once([':', '/']).and_then(|(x, y)| Some((text::number(x)?, text::number(y)?))).filter(|(x, y)| *x > 0.0 && *y > 0.0).context("write the ratio as 16:9")?;
            let v = model(b.r)?.video().context("there is no picture")?.s.clone();
            let (w, h) = (f64::from(v.width.unwrap_or(1920)), f64::from(v.height.unwrap_or(1080)));
            let (now, want) = (w / h, x / y);
            if (now - want).abs() < 0.01 {
                return Ok(Go::Out(1));
            }
            let f = match b.text("ratio_how").as_str() {
                "stretch" => format!("scale={}:{},setsar=1", even(h * want), even(h)),
                "crop" if now > want => format!("crop={}:{},setsar=1", even(h * want), even(h)),
                "crop" => format!("crop={}:{},setsar=1", even(w), even(w / want)),
                _ if now > want => format!("pad={}:{}:(ow-iw)/2:(oh-ih)/2,setsar=1", even(w), even(w / want)),
                _ => format!("pad={}:{}:(ow-iw)/2:(oh-ih)/2,setsar=1", even(h * want), even(h)),
            };
            return b.filter(f, format!("make the picture {ratio}"));
        }
        "b_crop_black_bars" | "b_crop_black_bars_clustered" => {
            let most = kind.ends_with("clustered");
            let p = b.r.probe.clone().context("there is no picture")?;
            let path = b.r.work.to_string_lossy().to_string();
            let pieces = if most { b.int("samples", 30) } else { 12 };
            let least = b.int("threshold", 20);
            let v = p.video().context("there is no picture")?;
            let (w, h) = (v.width.unwrap_or(0), v.height.unwrap_or(0));
            match bars(&path, &p, pieces, most).await? {
                Some((cw, ch, x, y)) if w - cw >= least.max(2) || h - ch >= least.max(2) => return b.filter(format!("crop={cw}:{ch}:{x}:{y}"), format!("cut off black bars: {w}x{h} → {cw}x{ch}")),
                _ => return Ok(Go::Out(1)),
            }
        }
        "b_custom_video_filter" => {
            let f = b.text("filter");
            ensure!(!f.is_empty(), "the box has no filter filled in");
            safe_filter(&f)?;
            model(b.r)?.retimed |= f.contains("fps") || f.contains("setpts") || f.contains("select");
            return b.filter(f.clone(), format!("filter: {f}"));
        }
        "b_deinterlace" => {
            let p = b.r.probe.clone().context("there is no picture")?;
            if !b.yes("force") && !super::checks::interlaced(&b.r.work.to_string_lossy(), &p).await? {
                return Ok(Go::Out(1));
            }
            return b.filter("bwdif=mode=send_frame".into(), "deinterlace".into());
        }
        "b_denoise" => {
            let f = match b.text("strength").as_str() {
                "strong" => "hqdn3d=8:6:12:9",
                "medium" => "hqdn3d=4:3:6:4.5",
                _ => "hqdn3d=2:1.5:3:2.25",
            };
            return b.filter(f.into(), "take away noise".into());
        }
        "b_gpu_selector" | "b_set_device" => {
            let d = b.text("device");
            ensure!(d.starts_with("/dev/dri/") && !d.contains(".."), "a GPU is /dev/dri/renderD128 or such");
            b.r.device = d;
        }
        "b_hdr_to_sdr" => {
            if !b.r.probe.as_ref().is_some_and(flows::is_hdr) {
                return Ok(Go::Out(1));
            }
            return to_sdr(b).await;
        }
        "b_hdr_format" => {
            let v = model(b.r)?.video().context("there is no picture")?.s.clone();
            let hdr = b.r.probe.as_ref().is_some_and(flows::is_hdr);
            return match (b.text("hdr_target").as_str(), v.dolby_vision()) {
                ("sdr", None) if !hdr => Ok(Go::Out(1)),
                ("sdr", _) => to_sdr(b).await,
                ("hdr", Some(5)) => bail!("Dolby Vision profile 5 has no HDR picture under it. Make it SDR instead"),
                ("hdr", Some(_)) => {
                    model(b.r)?.strip = true;
                    b.did("take the Dolby Vision out, keep the HDR".into())
                }
                ("dv8", Some(7)) => {
                    let m = model(b.r)?;
                    (m.dv8, m.ext) = (true, "mkv".into());
                    b.did("Dolby Vision 7 → 8.1".into())
                }
                ("dv8", Some(5)) => bail!("Dolby Vision profile 5 can't become 8.1 with the right colours. Make it SDR instead"),
                _ => Ok(Go::Out(1)),
            };
        }
        "b_standardize_dolby_vision" => {
            let v = model(b.r)?.video().context("there is no picture")?.s.clone();
            return match v.dolby_vision() {
                Some(7) if v.is_codec("hevc") => {
                    let m = model(b.r)?;
                    (m.dv8, m.ext) = (true, "mkv".into());
                    b.did("Dolby Vision 7 → 8.1".into())
                }
                Some(5) => {
                    b.r.log.line("Dolby Vision profile 5 is left as it is: as 8.1 its colours would be wrong.");
                    Ok(Go::Out(1))
                }
                _ => Ok(Go::Out(1)),
            };
        }
        "b_strip_dovi" => {
            let v = model(b.r)?.video().context("there is no picture")?.s.clone();
            match v.dolby_vision() {
                None => return Ok(Go::Out(1)),
                Some(5) => bail!("Dolby Vision profile 5 has no HDR picture under it: without it the colours are wrong"),
                Some(_) => {
                    model(b.r)?.strip = true;
                    return b.did("take the Dolby Vision out".into());
                }
            }
        }
        "b_prores" => {
            let args = ["-profile:v", "3", "-pix_fmt", "yuv422p10le", "-vendor", "apl0"].map(String::from).to_vec();
            let m = model(b.r)?;
            m.picture = Picture::Manual { codec: "prores_ks".into(), args };
            if !matches!(m.ext.as_str(), "mov" | "mkv" | "mxf") {
                m.ext = "mov".into();
            }
            return b.did("video → ProRes 422 HQ".into());
        }
        "b_set_fps" => {
            let f = b.text("fps");
            let exact = match f.as_str() {
                "23.976" | "23.98" => "24000/1001".to_string(),
                "29.97" => "30000/1001".to_string(),
                "59.94" => "60000/1001".to_string(),
                _ => f.clone(),
            };
            let n = exact.split_once('/').and_then(|(a, b)| Some(text::number(a)? / text::number(b)?)).or(text::number(&exact)).filter(|n| (1.0..=240.0).contains(n)).context("the number of pictures per second isn't right")?;
            let now = model(b.r)?.video().and_then(|v| v.s.fps()).unwrap_or(0.0);
            if (now - n).abs() < 0.01 {
                return Ok(Go::Out(1));
            }
            model(b.r)?.retimed = true;
            return b.filter(format!("fps={exact}"), format!("{now:.3} → {n:.3} pictures per second"));
        }
        "b_video_bitrate" => {
            let k = b.int("kbps", 8000).max(100);
            must_encode(b.r)?;
            let m = model(b.r)?;
            m.kbps = Some(k);
            if let Picture::Encode(e) = &mut m.picture {
                e.quality = None;
            }
            return b.did(format!("video at {k}k"));
        }
        "b_video_codec" | "b_video_encode_manual" => {
            let codec = b.text("v_codec");
            ensure!(!codec.is_empty() && codec.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')), "write the encoder's name, such as hevc_qsv");
            let args = text::words(&b.text("parameters"));
            safe_args(&args)?;
            let made = plain_codec(&codec);
            if kind == "b_video_codec" && model(b.r)?.video().is_some_and(|v| is_h26(v.codec(), &made)) {
                return Ok(Go::Out(1));
            }
            model(b.r)?.picture = Picture::Manual { codec: codec.clone(), args };
            return b.did(format!("video → {codec}"));
        }
        "b_video_encode" => return b.encode(b.num("quality").or(Some(24.0)), None, Vec::new()),
        "b_video_encode_advanced" => {
            let args = text::words(&b.text("parameters"));
            safe_args(&args)?;
            return b.encode(b.num("quality").or(Some(24.0)), b.num("kbps").filter(|k| *k > 0.0).map(|k| k as u32), args);
        }
        "b_bitrate_encode" => return b.encode(None, Some(b.int("kbps", 8000).max(100)), Vec::new()),
        "b_video_encode_optimized" | "b_video_encode_optimized_manual" => return super::video::optimized(b).await,
        "b_video_profile" => {
            let p = b.text("profile");
            ensure!(p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')), "{p} isn't a profile");
            model(b.r)?.profile = Some(p).filter(|p| !p.is_empty());
        }
        "b_video_scaler" => {
            let want = f64::from(b.int("size", 1080));
            let v = model(b.r)?.video().context("there is no picture")?.s.clone();
            let (w, h) = (f64::from(v.width.unwrap_or(0)), f64::from(v.height.unwrap_or(0)));
            // A wide film in 4K has fewer rows: its width says how big it is.
            let now = h.max(w * 9.0 / 16.0);
            if (now - want).abs() < 9.0 || (b.yes("only_smaller") && now < want) {
                return Ok(Go::Out(1));
            }
            let k = want / now;
            let (nw, nh) = (even(w * k), even(h * k));
            return b.filter(format!("scale={nw}:{nh}:flags=lanczos"), format!("{w}x{h} → {nw}x{nh}"));
        }
        "b_video_tag" => {
            let t = b.text("tag");
            ensure!(t.len() == 4 && t.is_ascii(), "a tag is four letters, such as hvc1");
            model(b.r)?.tag = Some(t.clone());
            return b.did(format!("mark the video {t}"));
        }
        "b_watermark" => {
            let p = b.path("image")?;
            ensure!(p.is_file(), "there is no picture at {}", p.display());
            must_encode(b.r)?;
            let (corner, w, seen) = (b.text("corner"), b.num("width_percent").unwrap_or(10.0).clamp(1.0, 100.0), b.num("opacity").unwrap_or(60.0).clamp(1.0, 100.0));
            model(b.r)?.mark = Some((p.display().to_string(), corner, w, seen));
            return b.did("put a watermark on".into());
        }
        "b_x265_pools" => {
            let p = b.text("pools");
            ensure!(p.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '+' | '-' | '*')), "{p} isn't a number of threads");
            model(b.r)?.pools = Some(p).filter(|p| !p.is_empty());
        }
        // ---------- sound ----------
        "b_audio_add_track" => {
            let (codec, ch, kbps, lang, title) = (b.text("audio_codec"), b.int("channels", 0), b.int("audio_kbps", 0), b.text("language"), b.text("track_title"));
            let at = b.int("place", 0) as usize;
            let m = model(b.r)?;
            let Some(from) = best_audio(m, &lang, 0) else { return Ok(Go::Out(1)) };
            let mut t = m.tracks[from].clone();
            if t.codec() == codec && (ch == 0 || t.channels() == ch) {
                t.made = None;
            } else {
                convert_track(&mut t, &codec, ch, kbps);
            }
            t.flags = Disposition::default();
            t.title = Some(if title.is_empty() { flows::track_title(t.s.language(), "eng", "English") } else { title });
            insert(m, t, at);
            return b.did(format!("add an audio track in {codec}"));
        }
        "b_audio_adjust_volume" => {
            let v = b.num("volume").unwrap_or(100.0).clamp(1.0, 1000.0);
            if (v - 100.0).abs() < 0.5 {
                return Ok(Go::Out(1));
            }
            let pick = Match::of(b);
            let m = model(b.r)?;
            let did = pick.pick(m, Sort::Audio).into_iter().map(|i| {
                m.tracks[i].filters.push(format!("volume={:.3}", v / 100.0));
                format!("volume {v}% on {}", m.tracks[i].describe())
            });
            let did = did.collect();
            return b.changed(did);
        }
        "b_audio_convert" | "b_audio_converter" => {
            let (codec, ch, kbps) = (b.text("audio_codec"), b.int("channels", 0), b.int("audio_kbps", 0));
            let pick = Match::of(b);
            let m = model(b.r)?;
            let mut did = Vec::new();
            for i in pick.pick(m, Sort::Audio) {
                let t = &mut m.tracks[i];
                let raw = codec == "pcm" && t.codec().starts_with("pcm");
                if (t.codec() == codec || raw) && t.made.is_none() && (ch == 0 || t.channels() == ch) {
                    continue;
                }
                did.push(format!("audio {} → {codec}", t.describe()));
                convert_track(t, &codec, ch, kbps);
            }
            return b.changed(did);
        }
        "b_audio_detect_language" => {
            let force = b.yes("force");
            let path = b.r.work.to_string_lossy().to_string();
            let p = b.r.probe.clone().context("there is no sound")?;
            let long = p.duration().unwrap_or(0.0);
            let audio = p.audio();
            let mut did = Vec::new();
            for i in model(b.r)?.on(Sort::Audio) {
                let t = model(b.r)?.tracks[i].clone();
                if t.file != 0 || (!t.language().is_empty() && !force) {
                    continue;
                }
                let Some(n) = audio.iter().position(|s| s.index == t.s.index) else { continue };
                let heard = super::super::listen::hear(&path, super::super::listen::Track::of(&audio, n), &super::super::listen::places(long, None, 4)).await?;
                let l = text::code3(&heard.language);
                if !l.is_empty() && !text::same_language(&l, t.language()) {
                    did.push(format!("audio {}: the language is {l}", n + 1));
                    model(b.r)?.tracks[i].language = Some(l);
                }
            }
            return b.changed(did);
        }
        "b_audio_language_converter" => {
            let (codec, ch, each, others) = (b.text("audio_codec"), b.int("channels", 0), b.int("channel_kbps", 0), b.yes("remove_others"));
            let langs = b.list("languages");
            let m = model(b.r)?;
            let old = m.on(Sort::Audio);
            let mut new = Vec::new();
            for l in &langs {
                let Some(i) = best_audio(m, l, ch).filter(|&i| text::same_language(m.tracks[i].language(), l)) else { continue };
                let mut t = m.tracks[i].clone();
                let n = if ch == 0 { t.channels() } else { ch };
                if t.channels() < n {
                    continue;
                }
                // A track that is right already is copied, not made again.
                if t.codec() == codec && t.channels() == n {
                    if !others {
                        continue;
                    }
                    t.made = None;
                } else {
                    convert_track(&mut t, &codec, n, each * n);
                }
                new.push((i, t));
            }
            let did: Vec<String> = new.iter().map(|(_, t)| format!("an audio track in {codec} from {}", t.describe())).collect();
            if !new.is_empty() && others {
                old.iter().for_each(|&i| m.tracks[i].off = true);
            }
            for (i, t) in new.into_iter().rev() {
                m.tracks.insert(i + 1, t);
            }
            return b.changed(did);
        }
        "b_audio_normalization" => {
            let want = b.num("loudness").unwrap_or(-24.0).clamp(-70.0, -5.0);
            let pick = Match::of(b);
            let path = b.r.work.to_string_lossy().to_string();
            let mut did = Vec::new();
            for i in pick.pick(model(b.r)?, Sort::Audio) {
                let t = model(b.r)?.tracks[i].clone();
                if t.file != 0 {
                    continue;
                }
                let Some((f, now)) = super::audio::loudness(&path, t.s.index, want).await? else { continue };
                let rate = t.s.sample_rate().unwrap_or(48000);
                let m = model(b.r)?;
                m.tracks[i].filters.push(format!("{f},aresample={rate}"));
                did.push(format!("loudness {now:.1} → {want:.1} LUFS on {}", t.describe()));
            }
            return b.changed(did);
        }
        // ---------- tracks and the file ----------
        "b_add_input_file" => {
            let p = b.path("path")?;
            ensure!(p.is_file(), "there is no file at {}", p.display());
            b.r.allowed(&p).await?;
            let other = super::super::probe::probe(&p.to_string_lossy()).await?;
            let which = Sort::named(&b.text("track_all"));
            let m = model(b.r)?;
            m.files.push(p.display().to_string());
            let have = m.video().is_some();
            // One picture is enough.
            let new = tracks(m.files.len() - 1, &other).into_iter().filter(|t| which.is_none_or(|w| w == t.sort) && !(have && t.sort == Sort::Video));
            m.tracks.extend(new);
            return b.did(format!("add the tracks of {}", super::files::name_of(&p)));
        }
        "b_auto_chapters" => {
            let p = b.r.probe.clone().context("there is no picture")?;
            if !p.chapters.is_empty() || model(b.r)?.chapters.is_some() {
                return Ok(Go::Out(1));
            }
            let long = p.duration().unwrap_or(0.0);
            let (least, every) = (b.num("min_chapter").unwrap_or(300.0).max(10.0), b.num("every_chapter").unwrap_or(10.0) * 60.0);
            let v = p.video().context("there is no picture")?;
            // Black pictures and hard cuts between key pictures: quick to find.
            let args = ["-skip_frame", "nokey", "-i", &b.r.work.to_string_lossy(), "-map", &format!("0:{}", v.index), "-vf", "scale=320:-2,select='gt(scene,0.4)',showinfo"].map(String::from);
            let said = measure(&args).await?;
            let time = regex::Regex::new(r"pts_time:([\d.]+)").expect("a pattern");
            let mut at = vec![0.0];
            for c in time.captures_iter(&said) {
                let t: f64 = c[1].parse().unwrap_or(0.0);
                if t - at.last().copied().unwrap_or(0.0) >= least && long - t >= least / 2.0 {
                    at.push(t);
                }
            }
            if at.len() < 2 && every > 0.0 {
                at = (0..).map(|i| f64::from(i) * every).take_while(|t| *t < long - least / 2.0).collect();
            }
            if at.len() < 2 {
                return Ok(Go::Out(1));
            }
            let c = (0..at.len()).map(|i| (at[i], *at.get(i + 1).unwrap_or(&long), format!("Chapter {}", i + 1))).collect::<Vec<_>>();
            let n = c.len();
            model(b.r)?.chapters = Some(c);
            return b.did(format!("add {n} chapters"));
        }
        "b_change_language_code" => {
            let (from, to) = (b.text("from_code"), b.text("to_code"));
            ensure!(!to.is_empty(), "the box has no language code to change to");
            let m = model(b.r)?;
            let mut did = Vec::new();
            for t in m.tracks.iter_mut().filter(|t| !t.off && t.sort != Sort::Video && t.language().eq_ignore_ascii_case(&from)) {
                did.push(format!("language {from} → {to} on {}", t.describe()));
                t.language = Some(to.clone());
            }
            return b.changed(did);
        }
        "b_comskip_chapters" => {
            let ads = super::video::adverts(b).await?;
            let long = b.r.probe.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
            if ads.is_empty() {
                return Ok(Go::Out(1));
            }
            let mut c = Vec::new();
            let (mut at, mut n) = (0.0, 0);
            for &(x, y) in &ads {
                if x - at > 1.0 {
                    n += 1;
                    c.push((at, x, format!("Part {n}")));
                }
                c.push((x, y, "Advertisement".to_string()));
                at = y;
            }
            if long - at > 1.0 {
                c.push((at, long, format!("Part {}", n + 1)));
            }
            model(b.r)?.chapters = Some(c);
            return b.did(format!("chapters around {} advert breaks", ads.len()));
        }
        "b_custom_parameters" => {
            let a = text::words(&b.text("parameters"));
            ensure!(!a.is_empty(), "the box has no parameters filled in");
            safe_args(&a)?;
            model(b.r)?.args.extend(a.clone());
            return b.did(format!("ffmpeg parameters: {}", a.join(" ")));
        }
        "b_default_original_language" => {
            let l = original_language(b)?;
            let sort = Sort::named(&b.text("track")).unwrap_or(Sort::Audio);
            let m = model(b.r)?;
            let first = m.on(sort).into_iter().find(|&i| text::same_language(m.tracks[i].language(), &l) && m.tracks[i].flags.comment == 0);
            let did = first.map(|i| make_default(m, sort, i)).unwrap_or_default();
            return b.changed(did);
        }
        "b_disable_metadata" => model(b.r)?.unmarked = true,
        "b_duration_start" | "b_trim" => {
            let long = b.r.probe.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
            let from = text::seconds(&b.text("start_at")).unwrap_or(0.0);
            let until = if kind == "b_trim" { text::seconds(&b.text("end_cut")).map(|e| long - e) } else { text::seconds(&b.text("length")).map(|l| from + l) };
            let until = until.filter(|u| *u < long - 0.05);
            if from <= 0.0 && until.is_none() {
                return Ok(Go::Out(usize::from(kind == "b_trim")));
            }
            return cut(b, from, until, long);
        }
        "b_has_audio" | "b_has_subtitles" => {
            let pick = Match::of(b);
            let sort = if kind == "b_has_audio" { Sort::Audio } else { Sort::Sub };
            let any = !pick.pick(model(b.r)?, sort).is_empty();
            return b.yn(any);
        }
        "b_keep_original_language" | "b_language_remover" | "b_track_remover" | "b_track_remover_obsolete" => {
            let sort = Sort::named(&b.text("track")).unwrap_or(Sort::Audio);
            let langs = b.list("languages");
            let not = b.yes("m_not");
            let gone: Vec<usize> = match kind.as_str() {
                "b_keep_original_language" => {
                    let l = original_language(b)?;
                    let m = model(b.r)?;
                    m.on(sort).into_iter().filter(|&i| !langs.iter().chain([&l]).any(|x| text::same_language(x, m.tracks[i].language()))).collect()
                }
                "b_language_remover" => {
                    ensure!(!langs.is_empty(), "the box has no languages filled in");
                    let m = model(b.r)?;
                    m.on(sort).into_iter().filter(|&i| langs.iter().any(|x| text::same_language(x, m.tracks[i].language())) != not).collect()
                }
                "b_track_remover_obsolete" => {
                    let w = b.text("pattern");
                    ensure!(!w.is_empty(), "the box has nothing to match filled in");
                    let m = model(b.r)?;
                    m.on(sort).into_iter().filter(|&i| (text::matches(m.tracks[i].title(), &w) || text::same_language(m.tracks[i].language(), &w)) != not).collect()
                }
                _ => {
                    let pick = Match::of(b);
                    pick.pick(model(b.r)?, sort)
                }
            };
            let m = model(b.r)?;
            // A film without any sound is never what somebody meant.
            if sort != Sort::Sub && gone.len() == m.on(sort).len() && !gone.is_empty() && kind != "b_track_remover" {
                b.r.log.line("That would remove every track, so all of them stay.");
                return Ok(Go::Out(1));
            }
            let word = if sort == Sort::Sub { "subtitle" } else if sort == Sort::Audio { "audio track" } else { "video track" };
            let did = gone.into_iter().map(|i| {
                m.tracks[i].off = true;
                format!("remove {word} ({})", m.tracks[i].describe())
            });
            let did = did.collect();
            return b.changed(did);
        }
        "b_metadata_remover" => {
            let mut c = Vec::new();
            for (k, n) in [("remove_titles", "titles"), ("remove_languages", "languages"), ("remove_pictures", "pictures"), ("remove_extra", "extra")] {
                if b.yes(k) {
                    c.push(n);
                }
            }
            model(b.r)?.clean = c.clone();
            return b.did(format!("remove information: {}", c.join(", ")));
        }
        "b_parameter_replacer" => {
            let w = text::arrows(&b.raw("replacements"));
            let w: Vec<_> = w.into_iter().map(|(a, z)| (a, b.r.vars.fill(&z))).filter(|(a, _)| !a.is_empty()).collect();
            for (_, z) in &w {
                safe_filter(z)?;
            }
            model(b.r)?.swaps.extend(w);
        }
        "b_pre_execute" => {
            let code = b.raw("code");
            model(b.r)?.scripts.push(code);
        }
        "b_remove_attachments" => {
            let any = b.r.probe.as_ref().is_some_and(|p| p.streams.iter().any(|s| s.codec_type.as_deref() == Some("attachment")));
            model(b.r)?.attachments = false;
            return if any { b.did("remove attached files".into()) } else { Ok(Go::Out(1)) };
        }
        k if k.starts_with("b_remux_") => {
            let to = &k["b_remux_".len()..];
            if model(b.r)?.ext == to && b.r.work.extension().is_some_and(|e| e.eq_ignore_ascii_case(to)) {
                return Ok(Go::Out(1));
            }
            model(b.r)?.ext = to.into();
            return b.did(format!("pack it as {}", to.to_uppercase()));
        }
        "b_set_default_track" => {
            let sort = Sort::named(&b.text("track")).unwrap_or(Sort::Audio);
            let pick = Match::of(b);
            let m = model(b.r)?;
            let did = pick.pick(m, sort).first().map(|&i| make_default(m, sort, i)).unwrap_or_default();
            return b.changed(did);
        }
        "b_set_forced" => {
            let pick = Match::of(b);
            let m = model(b.r)?;
            let mut did = Vec::new();
            for i in pick.pick(m, Sort::Sub) {
                if m.tracks[i].flags.forced != 1 {
                    m.tracks[i].flags.forced = 1;
                    did.push(format!("forced: {}", m.tracks[i].describe()));
                }
            }
            return b.changed(did);
        }
        "b_set_language" | "b_set_language_from_title" => {
            let force = b.yes("force");
            let l = b.text("language");
            let sorts = b.sorts("track_all");
            let m = model(b.r)?;
            let mut did = Vec::new();
            for t in m.tracks.iter_mut().filter(|t| !t.off && t.sort != Sort::Video && sorts.contains(&t.sort)) {
                let new = if kind == "b_set_language" { Some(l.clone()) } else { text::language_in(t.title()) };
                let Some(new) = new.filter(|n| !n.is_empty()) else { continue };
                if (t.language().is_empty() || force) && !text::same_language(&new, t.language()) {
                    did.push(format!("language {new} on {}", t.describe()));
                    t.language = Some(new);
                }
            }
            return b.changed(did);
        }
        "b_set_track_flags" => {
            let sort = Sort::named(&b.text("track")).unwrap_or(Sort::Sub);
            let flag = |k: &str| match b.text(k).as_str() {
                "set" => Some(1),
                "clear" => Some(0),
                _ => None,
            };
            let (default, forced, hi) = (flag("flag_default"), flag("flag_forced"), flag("flag_hi"));
            let pick = Match::of(b);
            let m = model(b.r)?;
            let mut did = Vec::new();
            for (n, i) in pick.pick(m, sort).into_iter().enumerate() {
                if default == Some(1) && n == 0 {
                    did.extend(make_default(m, sort, i));
                }
                let t = &mut m.tracks[i];
                let old = t.flags.clone();
                if default == Some(0) {
                    t.flags.default = 0;
                }
                if sort == Sort::Sub {
                    t.flags.forced = forced.unwrap_or(t.flags.forced);
                    t.flags.hearing_impaired = hi.unwrap_or(t.flags.hearing_impaired);
                }
                if t.flags != old {
                    did.push(format!("flags on {}", t.describe()));
                }
            }
            return b.changed(did);
        }
        "b_set_track_titles" => {
            let sort = Sort::named(&b.text("track")).unwrap_or(Sort::Audio);
            let (how, pick) = (b.raw("track_title"), Match::of(b));
            let vars = b.r.vars.clone();
            let m = model(b.r)?;
            let mut did = Vec::new();
            for (n, i) in pick.pick(m, sort).into_iter().enumerate() {
                let t = &m.tracks[i];
                let mut v = vars.clone();
                v.set("lang", flows::track_title(Some(t.language()), "", ""));
                v.set("lang-iso2", text::code2(t.language()));
                v.set("codec", codec_name(t));
                v.set("channels", if sort == Sort::Audio { flows::layout_name(t.channels()) } else { "" });
                v.set("default", if t.flags.default == 1 { "Default" } else { "" });
                v.set("forced", if t.flags.forced == 1 { "Forced" } else { "" });
                v.set("sdh", if t.flags.hearing_impaired == 1 { "SDH" } else { "" });
                v.set("bitrate", t.s.bps().map(|x| format!("{} kbit/s", x / 1000)).unwrap_or_default());
                v.set("index", n + 1);
                let new = v.fill(&how).split_whitespace().collect::<Vec<_>>().join(" ");
                if new != t.title() {
                    did.push(format!("name track {}: {new}", t.describe()));
                    m.tracks[i].title = Some(new);
                }
            }
            return b.changed(did);
        }
        "b_track_sorter" => {
            let sort = Sort::named(&b.text("track")).unwrap_or(Sort::Audio);
            let keys = b.list("sort_by");
            let m = model(b.r)?;
            let old = m.on(sort);
            let mut new = old.clone();
            // Smallest first: a fit is 0, more channels a lower number.
            new.sort_by_cached_key(|&i| {
                let t = &m.tracks[i];
                keys.iter()
                    .map(|k| {
                        let (last, k) = k.strip_prefix('-').map_or((false, k.as_str()), |k| (true, k));
                        let (what, want) = k.split_once(':').unwrap_or((k, ""));
                        let n: i64 = match what.trim().to_lowercase().as_str() {
                            "language" | "lang" if want.is_empty() => 0,
                            "language" | "lang" => i64::from(!text::same_language(want, t.language())),
                            "codec" => i64::from(!text::matches(t.codec(), want)),
                            "title" => i64::from(!text::matches(t.title(), want)),
                            "channels" if want.is_empty() => -i64::from(t.channels()),
                            "channels" => i64::from(!text::matches(&t.channels().to_string(), want)),
                            "bitrate" => -(t.s.bps().unwrap_or(0) as i64),
                            "default" => -i64::from(t.flags.default),
                            "forced" => -i64::from(t.flags.forced),
                            _ => 0,
                        };
                        if last { -n } else { n }
                    })
                    .collect::<Vec<_>>()
            });
            if new == old {
                return Ok(Go::Out(1));
            }
            let sorted: Vec<Track> = new.iter().map(|&i| m.tracks[i].clone()).collect();
            for (i, t) in old.into_iter().zip(sorted) {
                m.tracks[i] = t;
            }
            return b.did("put the tracks in order".into());
        }
        "b_trim_end_credits" => {
            let long = b.r.probe.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
            let at = super::meta::known_credits(b).await?;
            // Credits in the first half are a mistake.
            let Some(at) = at.filter(|a| *a > long * 0.5 && *a < long - 1.0) else { return Ok(Go::Out(1)) };
            return cut(b, 0.0, Some(at), long);
        }
        "b_trim_silence" => {
            let least = b.num("seconds").unwrap_or(2.0).max(0.1);
            let long = b.r.probe.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
            let (from, until) = super::audio::quiet_ends(&b.r.work.to_string_lossy(), long, least).await?;
            if from <= 0.0 && until.is_none() {
                return Ok(Go::Out(1));
            }
            return cut(b, from, until, long);
        }
        other => bail!("nothing knows how to run the box {other}"),
    }
    next
}

/// Keeps a part. A copied picture can only begin at a key picture, so from the
/// middle of the film it is encoded.
fn cut(b: &mut Set<'_, '_>, from: f64, until: Option<f64>, long: f64) -> anyhow::Result<Go> {
    ensure!(from < until.unwrap_or(long), "nothing would be left of the film");
    if from > 0.0 && model(b.r)?.video().is_some() {
        must_encode(b.r)?;
    }
    let m = model(b.r)?;
    m.from = from.max(m.from);
    m.until = match (m.until, until) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    b.did(format!("keep {} to {}", clock(from), clock(until.unwrap_or(long))))
}

pub fn clock(t: f64) -> String {
    let t = t.max(0.0) as u64;
    format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// HDR as an ordinary picture.
async fn to_sdr(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let dv5 = model(b.r)?.video().and_then(|v| v.s.dolby_vision()) == Some(5);
    let f = if has_filter("filters", "tonemapx").await {
        // Jellyfin's own: quick, and knows Dolby Vision 5's colours.
        "tonemapx=tonemap=bt2390:desat=0:peak=100:t=bt709:m=bt709:p=bt709:format=yuv420p"
    } else {
        ensure!(!dv5, "this server's ffmpeg doesn't know Dolby Vision 5's colours");
        "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p"
    };
    must_encode(b.r)?;
    let m = model(b.r)?;
    if let Picture::Encode(e) = &mut m.picture {
        e.ten = false;
    }
    m.strip = true;
    b.filter(f.into(), "HDR → SDR".into())
}

/// The language the film was made in, from a lookup before this box.
fn original_language(b: &Set<'_, '_>) -> anyhow::Result<String> {
    let l = ["OriginalLanguage", "movie.OriginalLanguage", "tvshow.OriginalLanguage"].iter().find_map(|k| b.r.vars.get(k)).filter(|l| !l.is_empty());
    Ok(l.context("the original language isn't known. Put Movie lookup, TV show lookup or a Radarr/Sonarr box before this one")?.to_string())
}

fn make_default(m: &mut Model, sort: Sort, i: usize) -> Vec<String> {
    let mut did = Vec::new();
    for k in m.on(sort) {
        let want = i32::from(k == i);
        if m.tracks[k].flags.default != want {
            m.tracks[k].flags.default = want;
            if want == 1 {
                did.push(format!("default: {}", m.tracks[k].describe()));
            }
        }
    }
    if did.is_empty() && m.on(sort).iter().any(|&k| m.tracks[k].flags != m.tracks[k].s.disposition) {
        did.push(format!("only one default: {}", m.tracks[i].describe()));
    }
    did
}

/// The track others are made from: in the language, never a commentary, with
/// the channels asked for, else the most.
fn best_audio(m: &Model, language: &str, channels: u32) -> Option<usize> {
    let commentary = |t: &Track| t.flags.comment == 1 || text::expression(flows::COMMENTARY).is_match(t.title());
    m.on(Sort::Audio)
        .into_iter()
        .filter(|&i| !commentary(&m.tracks[i]))
        .max_by_key(|&i| {
            let t = &m.tracks[i];
            (language.is_empty() || text::same_language(t.language(), language), channels > 0 && t.channels() == channels, t.channels(), std::cmp::Reverse(i))
        })
}

/// Puts a track in as number `at` among its sort.
pub fn insert(m: &mut Model, t: Track, at: usize) {
    let same = m.on(t.sort);
    let i = same.get(at).copied().unwrap_or(m.tracks.len());
    m.tracks.insert(i, t);
}

fn codec_name(t: &Track) -> String {
    let made = t.made.as_ref().map(|a| plain_codec(&a[0]));
    match made.as_deref().unwrap_or(t.codec()) {
        "eac3" => "Dolby Digital Plus",
        "ac3" => "Dolby Digital",
        "truehd" => "TrueHD",
        "dts" => "DTS",
        "subrip" | "srt" => "SRT",
        "hdmv_pgs_subtitle" => "PGS",
        c => return c.to_uppercase(),
    }
    .into()
}

/// "libx265" and "hevc_qsv" are HEVC.
fn plain_codec(encoder: &str) -> String {
    match encoder {
        "libx265" => "hevc",
        "libx264" => "h264",
        "libsvtav1" | "libaom-av1" | "librav1e" => "av1",
        "libvpx-vp9" => "vp9",
        "libopus" => "opus",
        "libmp3lame" => "mp3",
        "libvorbis" => "vorbis",
        e => e.split('_').next().unwrap_or(e),
    }
    .into()
}
