//! Flows: a list of steps run on one file, like FileFlows. The steps
//! that change the file (video, audio, subtitles) are gathered into one
//! ffmpeg run; nothing is touched when there is nothing to change.

use serde::{Deserialize, Serialize};

use super::probe::{Probe, Stream};

/// When a step applies. Empty = always.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct When {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    /// The video codec is this ("av1", "hevc" …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec_is: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec_not: Option<String>,
}

impl When {
    pub fn matches(&self, p: &Probe) -> bool {
        let v = p.video();
        let h = v.and_then(|v| v.height).unwrap_or(0);
        let codec = v
            .and_then(|v| v.codec_name.clone())
            .unwrap_or_default()
            .to_ascii_lowercase();
        self.min_height.is_none_or(|m| h >= m)
            && self.max_height.is_none_or(|m| h <= m)
            && self
                .codec_is
                .as_deref()
                .is_none_or(|c| codec == c.to_ascii_lowercase())
            && self
                .codec_not
                .as_deref()
                .is_none_or(|c| codec != c.to_ascii_lowercase())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// Go on in another flow (a router).
    GotoFlow {
        flow: i64,
        #[serde(default)]
        when: When,
    },
    /// Stop here; the file is left as it is.
    Skip {
        #[serde(default)]
        when: When,
        #[serde(default)]
        reason: String,
    },
    /// Video to AV1, unless it already is. The bitrate follows the
    /// source, capped at `max_kbps`.
    VideoAv1 {
        /// qsv (Intel), vaapi, cpu
        encoder: String,
        max_kbps: u32,
        #[serde(default)]
        when: When,
    },
    /// Opus surround + Opus stereo, made from the main (never commentary)
    /// track; the codecs listed are removed.
    AudioOpus {
        surround_kbps: u32,
        stereo_kbps: u32,
        language: String,
        title: String,
        drop_codecs: Vec<String>,
    },
    /// Keep only subtitles in these languages.
    SubtitlesKeep { languages: Vec<String> },
    /// Remove subtitle (and audio commentary) tracks whose title matches.
    SubtitlesRemove { pattern: String },
    /// For a Downloads library: ask Radarr/Sonarr to import the result.
    ArrImport {},
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Flow {
    pub id: i64,
    pub name: String,
    pub description: String,
    /// The old list form; flows made in the editor keep this empty.
    #[serde(default)]
    pub steps: Vec<Step>,
    /// The flow as boxes and wires. Empty = made from `steps`.
    #[serde(default)]
    pub graph: Graph,
}

pub const COMMENTARY: &str = "(?i)commentary|kommentar";
pub const SDH: &str = r"(?i)(SDH|\bHI\b|hearing|commentary|kommentar)";
pub const DROP_AUDIO: &[&str] = &[
    "truehd",
    "eac3",
    "dts",
    "aac",
    "ac3",
    "flac",
    "pcm_s16le",
    "pcm_s24le",
    "mp3",
    "vorbis",
];

/// Dennis's FileFlows setup, as Lunarwave flows. `ids` are the ids the
/// three flows get (router, UHD, FHD).
pub fn defaults(ids: [i64; 3]) -> Vec<Flow> {
    let convert = |id: i64, name: &str, kbps: u32| Flow {
        id,
        name: name.into(),
        graph: Graph::default(),
        description: format!(
            "Video to AV1 10-bit on the GPU (bitrate as the source, at most {kbps}k), \
             Opus 384k surround + 192k stereo, English and Swedish subtitles only, no SDH \
             or commentary. Skips the video when it already is AV1."
        ),
        steps: vec![
            Step::VideoAv1 {
                encoder: "vaapi".into(),
                max_kbps: kbps,
                when: When::default(),
            },
            Step::AudioOpus {
                surround_kbps: 384,
                stereo_kbps: 192,
                language: "eng".into(),
                title: "English".into(),
                drop_codecs: DROP_AUDIO.iter().map(|s| s.to_string()).collect(),
            },
            Step::SubtitlesKeep {
                languages: vec!["eng".into(), "swe".into()],
            },
            Step::SubtitlesRemove {
                pattern: SDH.into(),
            },
            Step::ArrImport {},
        ],
    };
    vec![
        Flow {
            id: ids[0],
            name: "Router".into(),
            graph: Graph::default(),
            description: "Sends 4K files to the UHD flow and the rest to the FHD flow.".into(),
            steps: vec![
                Step::GotoFlow {
                    flow: ids[1],
                    when: When {
                        min_height: Some(1500),
                        ..When::default()
                    },
                },
                Step::GotoFlow {
                    flow: ids[2],
                    when: When::default(),
                },
            ],
        },
        convert(ids[1], "Convert to AV1 UHD", 15000),
        convert(ids[2], "Convert to AV1 FHD", 5000),
    ]
}

pub const HEVC_DOLBY: &str = "Convert to HEVC, keep Dolby";

/// What `hevc_dolby` said about itself in version 366, when it kept TrueHD.
pub const HEVC_DOLBY_366: &str = "For films and shows. HEVC on the GPU (4K at most 15000k, the rest 5000k) with its Dolby Vision, \
     the TrueHD or Dolby Digital Plus track untouched, Opus surround + stereo for other players, \
     English and Swedish subtitles only, no SDH or commentary.";

/// What it said while it left one track.
pub const HEVC_DOLBY_415: &str = "For films and shows. HEVC on the GPU (4K at most 15000k, the rest 5000k) with its Dolby Vision, \
     one Dolby Digital Plus track (the film's own with its Atmos, else made in 5.1), \
     English and Swedish subtitles only, no SDH or commentary.";

/// The flow as version 366 made it, with the Dolby Digital Plus box where its
/// Opus box was. Everything else somebody has changed in it stays.
pub fn without_opus(graph: &mut Graph) -> bool {
    let mut changed = false;
    for n in &mut graph.nodes {
        if let Kind::AudioOpus { language, title, .. } = &n.kind {
            n.kind = Kind::AudioDolby { surround_kbps: 640, stereo_kbps: 256, language: language.clone(), title: title.clone() };
            changed = true;
        }
    }
    changed
}

/// Films and shows as HEVC with their Dolby Vision and Dolby sound. Beside
/// `defaults`; no library uses it until somebody chooses it.
pub fn hevc_dolby() -> Flow {
    hevc_flow(
        HEVC_DOLBY,
        "For films and shows. HEVC on the GPU (4K at most 15000k, the rest 5000k) with its Dolby Vision, \
         one Dolby Digital Plus track (the film's own with its Atmos, else made in 5.1) \
         and Dolby Digital stereo beside it, \
         English and Swedish subtitles only, no SDH or commentary.",
        [(15000, None), (5000, None)],
    )
}

pub const HEVC_QUALITY: &str = "Convert to HEVC by quality, keep Dolby";

/// The same, but each film gets the bitrate it needs to look good, up to a
/// ceiling.
pub fn hevc_quality() -> Flow {
    hevc_flow(
        HEVC_QUALITY,
        "Like Convert to HEVC, keep Dolby, but every scene gets the bitrate it needs to look equally good: \
         easy films get smaller, grainy ones bigger. A lower quality number looks better. \
         The highest bitrate stops a film from getting huge, and HEVC at or below it is left as it is.",
        [(25000, Some(20)), (8000, Some(20))],
    )
}

/// Quick Sync's presets.
pub const SPEEDS: [&str; 7] = ["veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow"];

/// The quality flow as version 467 made it, at the slowest speed. False when
/// it has one already.
pub fn slowed(graph: &mut Graph) -> bool {
    let mut changed = false;
    for n in &mut graph.nodes {
        if let Kind::VideoHevc { quality: Some(_), speed, .. } = &mut n.kind {
            if speed.is_empty() {
                *speed = "veryslow".into();
                changed = true;
            }
        }
    }
    changed
}

pub const HEVC_TESTED: &str = "Convert to HEVC, protect the picture";

/// The same, but short clips of each film are converted first, and it gets the
/// smallest size that still looks like the original.
pub fn hevc_tested() -> Flow {
    let mut f = hevc_flow(
        HEVC_TESTED,
        "Tests short clips of every film first and picks the smallest size that still looks like the original: \
         grain and colours are compared. If nothing reaches the limit, the best one is used. \
         The finished film is compared too, and the original is only deleted if it looks good enough. \
         With Dolby Vision, Dolby Digital Plus and Dolby Digital stereo.",
        [(40000, Some(10)), (12000, Some(10))],
    );
    for n in &mut f.graph.nodes {
        if let Kind::VideoHevc { keep, .. } = &mut n.kind {
            *keep = Some(KEEP);
        }
    }
    f
}

/// Set after Sorcerer's Stone on Dennis's TV: at quality 14 the whole film
/// reaches 45 and looks "much better", at 18 it reached 32 and looked grainy
/// and reddish.
const KEEP: u32 = 42;

/// In the words about a film whose quality isn't chosen yet.
pub const BY_TEST: &str = "quality by test";
/// In the tags of a file whose picture was converted here.
pub const PICTURE_MARK: &str = "LUNARWAVE_PICTURE";

/// `video` is the highest bitrate and the quality, for 4K and for the rest.
fn hevc_flow(name: &str, description: &str, video: [(u32, Option<u32>); 2]) -> Flow {
    let sizes = |id: &str, (kbps, quality): (u32, Option<u32>), x: f64| {
        let mut n = serde_json::json!({"id": id, "type": "video_hevc", "encoder": "qsv", "max_kbps": kbps, "x": x, "y": 280, "next": ["n4"]});
        if let Some(q) = quality {
            n["quality"] = q.into();
            n["speed"] = "veryslow".into();
        }
        n
    };
    let graph = serde_json::json!({"nodes": [
        {"id": "n0", "type": "input", "x": 220, "y": 40, "next": ["n1"]},
        {"id": "n1", "type": "resolution", "x": 220, "y": 160, "next": ["n2", "n3", "n3", "n3"]},
        sizes("n2", video[0], 60.0),
        sizes("n3", video[1], 380.0),
        {"id": "n4", "type": "audio_dolby", "surround_kbps": 640, "stereo_kbps": 256, "language": "eng", "title": "English", "x": 220, "y": 400, "next": ["n5"]},
        {"id": "n5", "type": "subtitles_keep", "languages": ["eng", "swe"], "x": 220, "y": 520, "next": ["n6"]},
        {"id": "n6", "type": "subtitles_remove", "pattern": SDH, "x": 220, "y": 640, "next": ["n7"]},
        {"id": "n7", "type": "arr_import", "x": 220, "y": 760, "next": [null]},
    ]});
    Flow {
        id: 0,
        name: name.into(),
        description: description.into(),
        steps: Vec::new(),
        graph: serde_json::from_value(graph).expect("the flow's boxes"),
    }
}

/// One audio track in the result.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioOut {
    Copy {
        input: usize,
    },
    Opus {
        input: usize,
        kbps: u32,
        stereo: bool,
        channels: u32,
        language: String,
        title: String,
    },
    /// Dolby Digital Plus in 5.1 (ffmpeg makes no 7.1 and no Atmos).
    Dolby {
        input: usize,
        kbps: u32,
        language: String,
        title: String,
    },
    /// Dolby Digital in stereo, beside a surround track if there is one.
    DolbyStereo {
        input: usize,
        kbps: u32,
        language: String,
        title: String,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum VideoOut {
    #[default]
    Copy,
    Av1 {
        encoder: String,
        kbps: u32,
    },
    Hevc {
        encoder: String,
        kbps: u32,
        /// 1 (best) to 51: `kbps` is then only the ceiling.
        quality: Option<u32>,
        /// One of `SPEEDS`, or empty for the encoder's own.
        speed: String,
        /// Its Dolby Vision data is put back afterwards (dolby.rs).
        dolby: bool,
        /// What it must reach in the picture test (quality.rs), if it has one.
        keep: Option<u32>,
    },
}

impl VideoOut {
    /// Which encoder makes the picture; None when it is copied.
    pub fn encoder(&self) -> Option<&str> {
        match self {
            VideoOut::Copy => None,
            VideoOut::Av1 { encoder, .. } | VideoOut::Hevc { encoder, .. } => Some(encoder),
        }
    }
    pub fn set_encoder(&mut self, to: &str) {
        if let VideoOut::Av1 { encoder, .. } | VideoOut::Hevc { encoder, .. } = self {
            *encoder = to.into();
        }
    }
}

/// What the ffmpeg run will do.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub video: VideoOut,
    /// The HEVC box was reached: no other box changes the picture.
    pub hevc: bool,
    pub audio: Vec<AudioOut>,
    /// Subtitle streams kept (position among the file's subtitles).
    pub subs: Vec<usize>,
    /// A "Keep subtitles in" box was reached: one of each language stays,
    /// named after it (see `one_subtitle_each`).
    pub one_sub_each: bool,
    /// What changes, in words, for the history.
    pub changes: Vec<String>,
    pub arr_import: bool,
    pub flows_used: Vec<String>,
    pub skipped: Option<String>,
    /// A Fail box was reached: the job fails with this reason.
    pub failed: Option<String>,
    /// The boxes the file went through: (flow id, box id).
    pub trail: Vec<(i64, String)>,
}

impl Plan {
    pub fn nothing_to_do(&self) -> bool {
        self.changes.is_empty()
    }
}

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).unwrap_or_else(|_| regex::Regex::new("$^").expect("regex"))
}

pub fn is_commentary(s: &Stream) -> bool {
    s.disposition.comment == 1 || s.title().is_some_and(|t| re(COMMENTARY).is_match(t))
}

/// The track surround and stereo are made from: English if there is one,
/// never commentary, most channels first, then the first such track.
pub fn main_audio(p: &Probe, language: &str) -> Option<usize> {
    let audio = p.audio();
    let candidates: Vec<(usize, &Stream)> = audio
        .iter()
        .enumerate()
        .filter(|(_, s)| !is_commentary(s))
        .map(|(i, s)| (i, *s))
        .collect();
    let pick = |list: &[(usize, &Stream)]| {
        list.iter()
            .max_by_key(|(i, s)| (s.channels.unwrap_or(2), std::cmp::Reverse(*i)))
            .map(|(i, _)| *i)
    };
    let lang: Vec<(usize, &Stream)> = candidates
        .iter()
        .filter(|(_, s)| {
            s.language()
                .is_some_and(|l| l.eq_ignore_ascii_case(language))
        })
        .copied()
        .collect();
    pick(&lang).or_else(|| pick(&candidates))
}

// ---------- flows as boxes and wires ----------

/// One box in a flow. `next[i]` is the box wired to output `i` (outputs
/// counted from 0; a check has "yes" = 0 and "no" = 1).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Node {
    pub id: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    /// A name of the person's own; empty = the box's usual name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(flatten)]
    pub kind: Kind,
    #[serde(default)]
    pub next: Vec<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    /// Where every file starts.
    Input {},
    // --- checks ---
    /// Height / codec rules (the old "only when"): yes / no.
    Check {
        when: When,
    },
    /// 4K / 1080p / 720p / SD.
    Resolution {},
    /// The video codec is one of these: yes / no.
    VideoCodec {
        codecs: Vec<String>,
    },
    /// The picture is HDR (PQ or HLG): yes / no.
    Hdr {},
    /// The picture has Dolby Vision: yes / no.
    DolbyVision {},
    /// There is an audio track in this language: yes / no.
    AudioLanguage {
        language: String,
    },
    /// There is an audio track in one of these codecs: yes / no.
    AudioCodec {
        codecs: Vec<String>,
    },
    /// There is a subtitle in this language: yes / no.
    SubtitleLanguage {
        language: String,
    },
    /// The file is bigger than this: yes / no.
    FileSize {
        min_mb: u64,
    },
    /// The file's path matches this pattern: yes / no.
    PathMatches {
        pattern: String,
    },
    // --- changes (gathered into one ffmpeg run) ---
    VideoAv1 {
        encoder: String,
        max_kbps: u32,
    },
    /// Video to HEVC with its Dolby Vision.
    VideoHevc {
        encoder: String,
        max_kbps: u32,
        /// Lower looks better (1 to 51). Without it the film gets `max_kbps`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<u32>,
        /// One of `SPEEDS`: slower looks a little better at the same size.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        speed: String,
        /// How much of the original's look must be left, 1 to 100: each film's
        /// quality is then chosen by test clips (quality.rs), and `quality` is
        /// the best one it may get.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep: Option<u32>,
    },
    AudioOpus {
        surround_kbps: u32,
        stereo_kbps: u32,
        language: String,
        title: String,
        drop_codecs: Vec<String>,
    },
    /// One Dolby Digital Plus track: the film's own (with its Atmos), else 5.1
    /// made from the best sound. Dolby Digital stereo beside it, and no others.
    /// A film in stereo or mono gets only the stereo.
    AudioDolby {
        surround_kbps: u32,
        stereo_kbps: u32,
        language: String,
        title: String,
    },
    SubtitlesKeep {
        languages: Vec<String>,
    },
    SubtitlesRemove {
        pattern: String,
    },
    ArrImport {},
    // --- endings ---
    GotoFlow {
        flow: i64,
    },
    Skip {
        #[serde(default)]
        reason: String,
    },
    Fail {
        #[serde(default)]
        reason: String,
    },
    /// Any of the boxes in boxes/catalog.txt.
    #[serde(untagged)]
    More(super::boxes::More),
}

impl Kind {
    /// How many outputs the box has.
    pub fn outputs(&self) -> usize {
        match self {
            Kind::Resolution {} => 4,
            Kind::Check { .. }
            | Kind::VideoCodec { .. }
            | Kind::Hdr {}
            | Kind::DolbyVision {}
            | Kind::AudioLanguage { .. }
            | Kind::AudioCodec { .. }
            | Kind::SubtitleLanguage { .. }
            | Kind::FileSize { .. }
            | Kind::PathMatches { .. } => 2,
            Kind::GotoFlow { .. } | Kind::Skip { .. } | Kind::Fail { .. } => 0,
            Kind::More(m) => m.outputs(),
            _ => 1,
        }
    }

    /// Where a file comes in.
    pub fn is_start(&self) -> bool {
        match self {
            Kind::Input {} => true,
            Kind::More(m) => m.is_start(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Graph {
    #[serde(default)]
    pub nodes: Vec<Node>,
}

impl Graph {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// A new flow: just the Input box.
    pub fn start() -> Graph {
        Graph {
            nodes: vec![Node {
                id: "n0".into(),
                x: 60.0,
                y: 40.0,
                label: String::new(),
                kind: Kind::Input {},
                next: vec![None],
            }],
        }
    }

    /// The same flow drawn as boxes: one column top to bottom; a step with
    /// "only when" becomes a check, its yes-side does the step, both sides
    /// go on to the next step.
    pub fn from_steps(steps: &[Step]) -> Graph {
        const X: f64 = 60.0;
        const SIDE: f64 = 340.0;
        const ROW: f64 = 120.0;
        let mut g = Graph::start();
        let mut open: Vec<(usize, usize)> = vec![(0, 0)];
        let mut row = 1.0;
        let push = |g: &mut Graph, kind: Kind, x: f64, y: f64, open: &mut Vec<(usize, usize)>| {
            let id = format!("n{}", g.nodes.len());
            for (n, o) in open.drain(..) {
                g.nodes[n].next[o] = Some(id.clone());
            }
            let outs = kind.outputs();
            g.nodes.push(Node {
                id,
                x,
                y,
                label: String::new(),
                kind,
                next: vec![None; outs],
            });
            g.nodes.len() - 1
        };
        for step in steps {
            let (kind, when) = match step.clone() {
                Step::GotoFlow { flow, when } => (Kind::GotoFlow { flow }, when),
                Step::Skip { when, reason } => (Kind::Skip { reason }, when),
                Step::VideoAv1 {
                    encoder,
                    max_kbps,
                    when,
                } => (Kind::VideoAv1 { encoder, max_kbps }, when),
                Step::AudioOpus {
                    surround_kbps,
                    stereo_kbps,
                    language,
                    title,
                    drop_codecs,
                } => (
                    Kind::AudioOpus {
                        surround_kbps,
                        stereo_kbps,
                        language,
                        title,
                        drop_codecs,
                    },
                    When::default(),
                ),
                Step::SubtitlesKeep { languages } => {
                    (Kind::SubtitlesKeep { languages }, When::default())
                }
                Step::SubtitlesRemove { pattern } => {
                    (Kind::SubtitlesRemove { pattern }, When::default())
                }
                Step::ArrImport {} => (Kind::ArrImport {}, When::default()),
            };
            if open.is_empty() {
                break; // nothing reaches here any more
            }
            let ends = kind.outputs() == 0;
            if when == When::default() {
                let n = push(&mut g, kind, X, 40.0 + row * ROW, &mut open);
                row += 1.0;
                if !ends {
                    open.push((n, 0));
                }
            } else {
                let c = push(&mut g, Kind::Check { when }, X, 40.0 + row * ROW, &mut open);
                open.push((c, 0));
                if ends {
                    // the yes-side ends: put it below and to the left (yes is the left dot)
                    push(&mut g, kind, X - SIDE, 40.0 + (row + 1.0) * ROW, &mut open);
                    row += 1.0;
                } else {
                    let n = push(&mut g, kind, X, 40.0 + (row + 1.0) * ROW, &mut open);
                    row += 2.0;
                    open.push((n, 0));
                }
                open.push((c, 1));
            }
        }
        g
    }
}

impl Flow {
    /// The boxes to run: the drawn graph, or the old steps drawn as one.
    pub fn graph(&self) -> std::borrow::Cow<'_, Graph> {
        if self.graph.nodes.is_empty() {
            std::borrow::Cow::Owned(Graph::from_steps(&self.steps))
        } else {
            std::borrow::Cow::Borrowed(&self.graph)
        }
    }
}

/// 0 = 4K, 1 = 1080p, 2 = 720p, 3 = SD.
pub fn resolution(p: &Probe) -> usize {
    let v = p.video();
    let w = v.and_then(|v| v.width).unwrap_or(0);
    let h = v.and_then(|v| v.height).unwrap_or(0);
    if w >= 3200 || h >= 1500 {
        0
    } else if w >= 1700 || h >= 900 {
        1
    } else if w >= 1100 || h >= 600 {
        2
    } else {
        3
    }
}

fn yes(b: bool) -> usize {
    if b { 0 } else { 1 }
}

fn in_list(list: &[String], v: Option<&str>) -> bool {
    v.is_some_and(|v| list.iter().any(|c| c.trim().eq_ignore_ascii_case(v)))
}

/// Runs the flow from its Input box (following Go-to-flow boxes) and
/// decides what to do with the file at `path`.
pub fn plan(start: &Flow, all: &[Flow], p: &Probe) -> Plan {
    plan_at(start, all, p, "")
}

pub fn plan_at(start: &Flow, all: &[Flow], p: &Probe, path: &str) -> Plan {
    let mut plan = Plan {
        audio: (0..p.audio().len())
            .map(|i| AudioOut::Copy { input: i })
            .collect(),
        subs: (0..p.subtitles().len()).collect(),
        ..Plan::default()
    };
    let mut flow = start;
    let mut hops = 0;
    'flows: loop {
        plan.flows_used.push(flow.name.clone());
        let g = flow.graph();
        let mut at = g
            .nodes
            .iter()
            .find(|n| n.kind.is_start())
            .map(|n| n.id.clone());
        let mut visits = 0;
        while let Some(id) = at {
            visits += 1;
            if visits > 500 {
                plan.failed = Some(format!("the flow {} goes round in a loop", flow.name));
                return plan;
            }
            let Some(n) = g.node(&id) else { break };
            plan.trail.push((flow.id, n.id.clone()));
            let out = match &n.kind {
                Kind::GotoFlow { flow: next } => {
                    hops += 1;
                    match all.iter().find(|f| f.id == *next) {
                        Some(f) if hops < 8 => {
                            flow = f;
                            continue 'flows;
                        }
                        _ => {
                            plan.skipped =
                                Some("a Go to flow box points to a flow that is gone".into());
                            return plan;
                        }
                    }
                }
                Kind::Skip { reason } => {
                    plan.skipped = Some(if reason.is_empty() {
                        "skipped by the flow".into()
                    } else {
                        reason.clone()
                    });
                    return plan;
                }
                Kind::Fail { reason } => {
                    plan.failed = Some(if reason.is_empty() {
                        "the flow says this file fails".into()
                    } else {
                        reason.clone()
                    });
                    return plan;
                }
                kind => answer(kind, p, path).unwrap_or_else(|| {
                    change(&mut plan, p, kind);
                    0
                }),
            };
            at = n.next.get(out).cloned().flatten();
        }
        break;
    }
    plan
}

/// Which output a check sends the file to. None: the box isn't a check.
pub fn answer(kind: &Kind, p: &Probe, path: &str) -> Option<usize> {
    let speaks = |s: &Stream, language: &str| s.language().is_some_and(|l| l.eq_ignore_ascii_case(language));
    Some(match kind {
        Kind::Input {} => 0,
        Kind::Check { when } => yes(when.matches(p)),
        Kind::Resolution {} => resolution(p),
        Kind::VideoCodec { codecs } => yes(in_list(codecs, p.video().and_then(|v| v.codec_name.as_deref()))),
        Kind::Hdr {} => yes(is_hdr(p)),
        Kind::DolbyVision {} => yes(p.video().is_some_and(|v| v.dolby_vision().is_some())),
        Kind::AudioLanguage { language } => yes(p.audio().iter().any(|s| speaks(s, language))),
        Kind::AudioCodec { codecs } => yes(p.audio().iter().any(|s| in_list(codecs, s.codec_name.as_deref()))),
        Kind::SubtitleLanguage { language } => yes(p.subtitles().iter().any(|s| speaks(s, language))),
        Kind::FileSize { min_mb } => yes(p.format.size.as_deref().and_then(|s| s.parse::<u64>().ok()).is_some_and(|b| b > min_mb * 1024 * 1024)),
        Kind::PathMatches { pattern } => yes(re(pattern).is_match(path)),
        _ => return None,
    })
}

/// What one of Lunarwave's own boxes changes, added to the plan.
pub fn change(plan: &mut Plan, p: &Probe, kind: &Kind) {
    match kind {
        Kind::VideoAv1 { encoder, max_kbps } => video_av1(plan, p, encoder, *max_kbps),
        Kind::VideoHevc { encoder, max_kbps, quality, speed, keep } => video_hevc(plan, p, encoder, *max_kbps, *quality, speed, *keep),
        Kind::AudioOpus { surround_kbps, stereo_kbps, language, title, drop_codecs } => audio_opus(plan, p, *surround_kbps, *stereo_kbps, language, title, drop_codecs),
        Kind::AudioDolby { surround_kbps, stereo_kbps, language, title } => audio_dolby(plan, p, *surround_kbps, *stereo_kbps, language, title),
        Kind::SubtitlesKeep { languages } => subtitles_keep(plan, p, languages),
        Kind::SubtitlesRemove { pattern } => subtitles_remove(plan, p, pattern),
        Kind::ArrImport {} => plan.arr_import = true,
        _ => {}
    }
}

/// HDR10, HDR10+, Dolby Vision's HDR base, or HLG.
pub fn is_hdr(p: &Probe) -> bool {
    p.video().is_some_and(|v| matches!(v.color_transfer.as_deref(), Some("smpte2084" | "arib-std-b67")))
}

fn video_av1(plan: &mut Plan, p: &Probe, encoder: &str, max_kbps: u32) {
    let Some(v) = p.video() else { return };
    if plan.hevc || v.codec_name.as_deref() == Some("av1") {
        return;
    }
    let source = p.video_kbps().unwrap_or(max_kbps);
    let kbps = source.min(max_kbps).max(500);
    plan.video = VideoOut::Av1 {
        encoder: encoder.to_string(),
        kbps,
    };
    plan.changes.push(format!(
        "video {} → AV1 {kbps}k ({encoder})",
        v.codec_name.as_deref().unwrap_or("?")
    ));
}

/// The HEVC box. What is small enough already stays as it is, and so do AV1
/// (made smaller before) and the kinds of Dolby Vision that can't be put
/// back, such as profile 5 on streaming releases: without it their colours
/// are wrong.
fn video_hevc(plan: &mut Plan, p: &Probe, encoder: &str, max_kbps: u32, quality: Option<u32>, speed: &str, keep: Option<u32>) {
    let Some(v) = p.video() else { return };
    plan.hevc = true;
    plan.video = VideoOut::Copy;
    plan.changes.retain(|c| !c.starts_with("video "));
    let source = p.video_kbps().unwrap_or(max_kbps);
    let (hevc, dolby) = (v.is_codec("hevc"), v.dolby_vision());
    // An emptied field in the editor is 0.
    let keep = keep.filter(|k| *k > 0).map(|k| k.min(100));
    // What was made here has a mark.
    let made_here = p.format.tags.keys().any(|k| k.eq_ignore_ascii_case(PICTURE_MARK));
    let small = hevc
        && match keep {
            // The ceiling is a real one. An encoder lands a little beside the
            // bitrate it was given, though: a film that has been through here
            // isn't made smaller again.
            None => source <= max_kbps || made_here && u64::from(source) <= u64::from(max_kbps) * 115 / 100,
            // The ceiling is high here, so that a grainy film may get much.
            // Other small ones are web releases.
            Some(_) => source <= max_kbps / 4 * 3 || made_here,
        };
    if small || v.is_codec("av1") || dolby.is_some_and(|n| !hevc || !matches!(n, 7 | 8)) {
        return;
    }
    let kbps = source.min(max_kbps).max(500);
    let quality = quality.filter(|q| *q > 0).map(|q| q.min(51));
    plan.changes.push(format!(
        "video {} → HEVC {}{} ({encoder})",
        v.codec_name.as_deref().unwrap_or("?"),
        match (keep, quality) {
            (Some(_), _) => format!("{BY_TEST}, at most {kbps}k"),
            (None, Some(q)) => format!("quality {q}, at most {kbps}k"),
            (None, None) => format!("{kbps}k"),
        },
        if dolby.is_some() { " with Dolby Vision" } else { "" }
    ));
    let speed = if SPEEDS.contains(&speed) { speed } else { "" };
    plan.video = VideoOut::Hevc { encoder: encoder.to_string(), kbps, quality, speed: speed.into(), dolby: dolby.is_some(), keep };
}

/// The film's own Dolby Digital Plus track, the one with Atmos before others:
/// in the main track's language, never a commentary, and not a small one
/// beside a main track in surround.
fn own_dolby(audio: &[&Stream], main: usize) -> Option<usize> {
    let channels = |i: usize| audio[i].channels.unwrap_or(2);
    let atmos = |s: &Stream| [s.profile.as_deref(), s.title()].into_iter().flatten().any(|t| t.to_lowercase().contains("atmos"));
    (0..audio.len())
        .filter(|&i| {
            audio[i].is_codec("eac3") && !is_commentary(audio[i]) && audio[i].language() == audio[main].language() && channels(i) >= channels(main).min(6)
        })
        .max_by_key(|&i| (atmos(audio[i]), channels(i), std::cmp::Reverse(i)))
}

/// Dolby Digital plays on everything, but its encoder stops at 640k.
const STEREO_KBPS: std::ops::RangeInclusive<u32> = 96..=640;

/// The film's own stereo in Dolby Digital, for beside `surround`.
fn own_stereo(audio: &[&Stream], surround: usize) -> Option<usize> {
    (0..audio.len()).find(|&i| {
        audio[i].is_codec("ac3") && audio[i].channels == Some(2) && !is_commentary(audio[i]) && audio[i].language() == audio[surround].language()
    })
}

/// A finished film that only lacks the stereo track: everything as it is, and
/// that track after the surround it is made from. None when there is nothing
/// to add.
pub fn stereo_beside(p: &Probe, language: &str, title: &str) -> Option<Plan> {
    let audio = p.audio();
    let main = main_audio(p, language)?;
    let surround = audio[main].channels.unwrap_or(2) > 2 && (audio[main].is_codec("eac3") || audio[main].is_codec("ac3"));
    let stereo = audio.iter().any(|s| s.channels.unwrap_or(2) <= 2 && !is_commentary(s) && s.language() == audio[main].language());
    if !surround || stereo {
        return None;
    }
    let mut plan = Plan {
        audio: (0..audio.len()).map(|input| AudioOut::Copy { input }).collect(),
        subs: (0..p.subtitles().len()).collect(),
        flows_used: vec!["Add a stereo track".into()],
        ..Plan::default()
    };
    plan.audio.insert(main + 1, stereo_from(&mut plan.changes, &audio, main, 256, language, title));
    Some(plan)
}

fn stereo_from(changes: &mut Vec<String>, audio: &[&Stream], input: usize, kbps: u32, language: &str, title: &str) -> AudioOut {
    let kbps = kbps.clamp(*STEREO_KBPS.start(), *STEREO_KBPS.end());
    changes.push(format!("Dolby Digital {kbps}k stereo from track {} ({})", input + 1, audio[input].describe()));
    AudioOut::DolbyStereo {
        input,
        kbps,
        language: audio[input].language().unwrap_or(language).to_string(),
        title: track_title(audio[input].language(), language, title),
    }
}

/// The Dolby Digital Plus box: 5.1 in it (or the film's own with more), and
/// Dolby Digital in stereo beside it. Stereo and mono films have no surround
/// to make it from: they get only the stereo.
fn audio_dolby(plan: &mut Plan, p: &Probe, surround_kbps: u32, stereo_kbps: u32, language: &str, title: &str) {
    let audio = p.audio();
    let Some(main) = main_audio(p, language) else { return };
    let av1 = p.video().is_some_and(|v| v.is_codec("av1"));
    if av1 && audio[main].is_codec("opus") {
        // Made by the AV1 flows: done again it would only get worse.
        return;
    }
    let channels = |i: usize| audio[i].channels.unwrap_or(2);
    // As much surround as there is, rather from the disc's own sound than
    // from a small copy of it.
    let best = |i: usize| match audio[i].codec_name.as_deref().unwrap_or("") {
        "opus" => 0,
        "truehd" | "dts" | "flac" => 2,
        c if c.starts_with("pcm") => 2,
        _ => 1,
    };
    let input = own_dolby(&audio, main).filter(|&i| channels(i) > 2).unwrap_or_else(|| {
        (0..audio.len())
            .filter(|&i| !is_commentary(audio[i]) && audio[i].language() == audio[main].language())
            .max_by_key(|&i| (channels(i).min(6), best(i), i == main))
            .unwrap_or(main)
    });
    let mut out = Vec::new();
    if channels(input) > 2 {
        out.push(if audio[input].is_codec("eac3") {
            AudioOut::Copy { input }
        } else {
            plan.changes.push(format!("Dolby Digital Plus {surround_kbps}k 5.1 from track {} ({})", input + 1, audio[input].describe()));
            AudioOut::Dolby {
                input,
                kbps: surround_kbps,
                language: audio[input].language().unwrap_or(language).to_string(),
                title: track_title(audio[input].language(), language, title),
            }
        });
    }
    out.push(match own_stereo(&audio, input) {
        Some(input) => AudioOut::Copy { input },
        None => stereo_from(&mut plan.changes, &audio, input, stereo_kbps, language, title),
    });
    for (i, s) in audio.iter().enumerate().filter(|(i, _)| !out.contains(&AudioOut::Copy { input: *i })) {
        plan.changes.push(format!("remove audio track {} ({})", i + 1, s.describe()));
    }
    plan.audio = out;
}

/// The flow's title ("English") when the track is in the flow's language
/// or doesn't say; a film in another language gets that language's name.
pub(super) fn track_title(tag: Option<&str>, language: &str, title: &str) -> String {
    let short = |l: &str| l.to_ascii_lowercase();
    let Some(tag) = tag.map(short).filter(|t| !matches!(t.as_str(), "" | "und" | "unk") && *t != short(language)) else {
        return title.to_string();
    };
    match tag.as_str() {
        "eng" | "en" => "English",
        "swe" | "sv" => "Swedish",
        "nor" | "nob" | "nno" | "no" | "nb" => "Norwegian",
        "dan" | "da" => "Danish",
        "fin" | "fi" => "Finnish",
        "ice" | "isl" | "is" => "Icelandic",
        "ger" | "deu" | "de" => "German",
        "fre" | "fra" | "fr" => "French",
        "spa" | "es" => "Spanish",
        "ita" | "it" => "Italian",
        "por" | "pt" => "Portuguese",
        "dut" | "nld" | "nl" => "Dutch",
        "pol" | "pl" => "Polish",
        "rus" | "ru" => "Russian",
        "jpn" | "ja" => "Japanese",
        "kor" | "ko" => "Korean",
        "chi" | "zho" | "zh" => "Chinese",
        "hin" | "hi" => "Hindi",
        "ara" | "ar" => "Arabic",
        "tur" | "tr" => "Turkish",
        other => return other.to_uppercase(),
    }
    .to_string()
}

fn audio_opus(
    plan: &mut Plan,
    p: &Probe,
    surround_kbps: u32,
    stereo_kbps: u32,
    language: &str,
    title: &str,
    drop_codecs: &[String],
) {
    let audio = p.audio();
    if audio.is_empty() {
        return;
    }
    let opus_surround = audio
        .iter()
        .any(|s| s.is_codec("opus") && s.channels.unwrap_or(2) > 2 && !is_commentary(s));
    let opus_stereo = audio
        .iter()
        .any(|s| s.is_codec("opus") && s.channels.unwrap_or(2) <= 2 && !is_commentary(s));
    let Some(main) = main_audio(p, language) else {
        return;
    };
    let main_ch = audio[main].channels.unwrap_or(2);
    let name = track_title(audio[main].language(), language, title);
    let mut out = Vec::new();
    if !opus_surround && main_ch > 2 {
        out.push(AudioOut::Opus {
            input: main,
            kbps: surround_kbps,
            stereo: false,
            channels: main_ch.min(8),
            language: audio[main].language().unwrap_or(language).to_string(),
            title: name.clone(),
        });
        plan.changes.push(format!(
            "Opus {surround_kbps}k {} from track {} ({})",
            layout_name(main_ch.min(8)),
            main + 1,
            audio[main].describe()
        ));
    }
    if !opus_stereo {
        out.push(AudioOut::Opus {
            input: main,
            kbps: stereo_kbps,
            stereo: true,
            channels: 2,
            language: audio[main].language().unwrap_or(language).to_string(),
            title: name.clone(),
        });
        plan.changes.push(format!(
            "Opus {stereo_kbps}k stereo from track {} ({})",
            main + 1,
            audio[main].describe()
        ));
    }
    // Keep what isn't on the drop list (Opus, commentary in Opus, other
    // languages in kept codecs).
    for (i, s) in audio.iter().enumerate() {
        let codec = s
            .codec_name
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if drop_codecs.iter().any(|d| d.eq_ignore_ascii_case(&codec)) {
            plan.changes
                .push(format!("remove audio track {} ({})", i + 1, s.describe()));
        } else {
            out.push(AudioOut::Copy { input: i });
        }
    }
    // Our new tracks first, so players pick them.
    plan.audio = out;
}

fn subtitles_keep(plan: &mut Plan, p: &Probe, languages: &[String]) {
    plan.one_sub_each = true;
    let subs = p.subtitles();
    let mut changes = Vec::new();
    plan.subs.retain(|i| {
        let keep = subs[*i]
            .language()
            .is_some_and(|l| languages.iter().any(|w| w.eq_ignore_ascii_case(l)));
        if !keep {
            changes.push(format!(
                "remove subtitle {} ({})",
                i + 1,
                subs[*i].describe()
            ));
        }
        keep
    });
    plan.changes.extend(changes);
}

fn forced(s: &Stream) -> bool {
    s.disposition.forced == 1 || s.title().is_some_and(|t| t.to_lowercase().contains("forced"))
}

pub fn is_sdh(s: &Stream) -> bool {
    s.disposition.hearing_impaired == 1 || s.title().is_some_and(crate::subcheck::sdh_title)
}

fn text_subtitle(s: &Stream) -> bool {
    !["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"].iter().any(|c| s.is_codec(c))
}

/// The kept subtitles that share a language, forced ones left out.
fn same_language(plan: &Plan, p: &Probe) -> Vec<Vec<usize>> {
    let subs = p.subtitles();
    let mut by: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for &i in plan.subs.iter().filter(|&&i| plan.one_sub_each && !forced(subs[i])) {
        let l = subs[i].language().unwrap_or("und");
        let l = crate::subcheck::lang_code(l).map_or_else(|| l.to_lowercase(), String::from);
        by.entry(l).or_default().push(i);
    }
    by.into_values().filter(|v| v.len() > 1).collect()
}

/// The subtitles that have to be read to choose between them.
pub fn subtitles_to_compare(plan: &Plan, p: &Probe) -> Vec<usize> {
    let subs = p.subtitles();
    same_language(plan, p)
        .into_iter()
        .map(|v| v.into_iter().filter(|&i| text_subtitle(subs[i])).collect::<Vec<_>>())
        .filter(|v| v.len() > 1)
        .flatten()
        .collect()
}

/// One subtitle of each language stays, beside a forced one: text before
/// pictures, a whole one before one with a few lines, and the one with the
/// fewest sound descriptions, as many releases don't say which is SDH.
/// `lines` has the text of `subtitles_to_compare`.
pub fn one_subtitle_each(plan: &mut Plan, p: &Probe, lines: &std::collections::HashMap<usize, Vec<crate::subfix::Cue>>) {
    let subs = p.subtitles();
    let len = |c: &[crate::subfix::Cue]| c.iter().map(|c| c.text.chars().count()).sum::<usize>();
    for group in same_language(plan, p) {
        let count = |i: usize| lines.get(&i).map_or(0, Vec::len);
        let most = group.iter().map(|&i| count(i)).max().unwrap_or(0);
        let described = |i: usize| {
            let Some(c) = lines.get(&i).filter(|c| len(c) > 0) else { return 0 };
            let percent = 100 - 100 * len(&crate::subfix::clean_sdh(c)).min(len(c)) / len(c);
            // A song or a sign here and there is in every subtitle.
            if percent < 2 { 0 } else { percent }
        };
        let best = group.iter().copied().min_by_key(|&i| (!text_subtitle(subs[i]), count(i) * 2 < most, described(i), i));
        for i in group.into_iter().filter(|&i| Some(i) != best) {
            plan.subs.retain(|&k| k != i);
            plan.changes.push(format!("remove subtitle {} ({}), one of each language stays", i + 1, subs[i].describe()));
        }
    }
}

/// The Remove subtitles box. A film whose only subtitle in a language is SDH
/// keeps it: the subtitle check makes a clean one of it (subfix.rs).
fn subtitles_remove(plan: &mut Plan, p: &Probe, pattern: &str) {
    let r = re(pattern);
    let subs = p.subtitles();
    let hit = |i: usize| subs[i].title().is_some_and(|t| r.is_match(t)) || subs[i].disposition.hearing_impaired == 1;
    let talk = |i: usize| is_commentary(subs[i]);
    let sdh = |i: usize| is_sdh(subs[i]);
    let forced = |i: usize| forced(subs[i]);
    let kept = std::mem::take(&mut plan.subs);
    for &i in &kept {
        let alone = |i: usize| {
            subs[i].language().is_some() && !kept.iter().any(|&k| !hit(k) && !forced(k) && !talk(k) && subs[k].language() == subs[i].language())
        };
        if !hit(i) {
            plan.subs.push(i);
        } else if sdh(i) && !talk(i) && !forced(i) && alone(i) {
            plan.subs.push(i);
        } else {
            plan.changes.push(format!("remove subtitle {} ({})", i + 1, subs[i].describe()));
        }
    }
}

pub fn layout_name(ch: u32) -> &'static str {
    match ch {
        8 => "7.1",
        6 => "5.1",
        2 => "stereo",
        1 => "mono",
        _ => "surround",
    }
}
