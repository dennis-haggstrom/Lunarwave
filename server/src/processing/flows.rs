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
    pub steps: Vec<Step>,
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

/// Dennis's FileFlows setup, as Palantíri flows. `ids` are the ids the
/// three flows get (router, UHD, FHD).
pub fn defaults(ids: [i64; 3]) -> Vec<Flow> {
    let convert = |id: i64, name: &str, kbps: u32| Flow {
        id,
        name: name.into(),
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
}

#[derive(Debug, Clone, PartialEq)]
pub enum VideoOut {
    Copy,
    Av1 { encoder: String, kbps: u32 },
}

/// What the ffmpeg run will do.
#[derive(Debug, Clone)]
pub struct Plan {
    pub video: VideoOut,
    pub audio: Vec<AudioOut>,
    /// Subtitle streams kept (position among the file's subtitles).
    pub subs: Vec<usize>,
    /// What changes, in words, for the history.
    pub changes: Vec<String>,
    pub arr_import: bool,
    pub flows_used: Vec<String>,
    pub skipped: Option<String>,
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

/// Runs the flow (following routers) and decides what to do.
pub fn plan(start: &Flow, all: &[Flow], p: &Probe) -> Plan {
    let mut plan = Plan {
        video: VideoOut::Copy,
        audio: (0..p.audio().len())
            .map(|i| AudioOut::Copy { input: i })
            .collect(),
        subs: (0..p.subtitles().len()).collect(),
        changes: Vec::new(),
        arr_import: false,
        flows_used: Vec::new(),
        skipped: None,
    };
    let mut flow = start;
    let mut hops = 0;
    'flows: loop {
        plan.flows_used.push(flow.name.clone());
        for step in &flow.steps {
            match step {
                Step::GotoFlow { flow: next, when } if when.matches(p) => {
                    hops += 1;
                    match all.iter().find(|f| f.id == *next) {
                        Some(f) if hops < 8 => {
                            flow = f;
                            continue 'flows;
                        }
                        _ => {
                            plan.skipped = Some("a router points to a flow that is gone".into());
                            return plan;
                        }
                    }
                }
                Step::Skip { when, reason } if when.matches(p) => {
                    plan.skipped = Some(if reason.is_empty() {
                        "skipped by the flow".into()
                    } else {
                        reason.clone()
                    });
                    return plan;
                }
                Step::VideoAv1 {
                    encoder,
                    max_kbps,
                    when,
                } if when.matches(p) => {
                    let Some(v) = p.video() else { continue };
                    if v.codec_name.as_deref() == Some("av1") {
                        continue;
                    }
                    let source = p.video_kbps().unwrap_or(*max_kbps);
                    let kbps = source.min(*max_kbps).max(500);
                    plan.video = VideoOut::Av1 {
                        encoder: encoder.clone(),
                        kbps,
                    };
                    plan.changes.push(format!(
                        "video {} → AV1 {kbps}k ({encoder})",
                        v.codec_name.as_deref().unwrap_or("?")
                    ));
                }
                Step::AudioOpus {
                    surround_kbps,
                    stereo_kbps,
                    language,
                    title,
                    drop_codecs,
                } => {
                    let audio = p.audio();
                    if audio.is_empty() {
                        continue;
                    }
                    let opus_surround = audio.iter().any(|s| {
                        s.is_codec("opus") && s.channels.unwrap_or(2) > 2 && !is_commentary(s)
                    });
                    let opus_stereo = audio.iter().any(|s| {
                        s.is_codec("opus") && s.channels.unwrap_or(2) <= 2 && !is_commentary(s)
                    });
                    let Some(main) = main_audio(p, language) else {
                        continue;
                    };
                    let main_ch = audio[main].channels.unwrap_or(2);
                    let mut out = Vec::new();
                    if !opus_surround && main_ch > 2 {
                        out.push(AudioOut::Opus {
                            input: main,
                            kbps: *surround_kbps,
                            stereo: false,
                            channels: main_ch.min(8),
                            language: audio[main].language().unwrap_or(language).to_string(),
                            title: title.clone(),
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
                            kbps: *stereo_kbps,
                            stereo: true,
                            channels: 2,
                            language: audio[main].language().unwrap_or(language).to_string(),
                            title: title.clone(),
                        });
                        plan.changes.push(format!(
                            "Opus {stereo_kbps}k stereo from track {} ({})",
                            main + 1,
                            audio[main].describe()
                        ));
                    }
                    // Keep what isn't on the drop list (Opus, commentary in
                    // Opus, other languages in kept codecs).
                    for (i, s) in audio.iter().enumerate() {
                        let codec = s
                            .codec_name
                            .as_deref()
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if drop_codecs.iter().any(|d| d.eq_ignore_ascii_case(&codec)) {
                            plan.changes.push(format!(
                                "remove audio track {} ({})",
                                i + 1,
                                s.describe()
                            ));
                        } else {
                            out.push(AudioOut::Copy { input: i });
                        }
                    }
                    // Our new tracks first, so players pick them.
                    plan.audio = out;
                }
                Step::SubtitlesKeep { languages } => {
                    let subs = p.subtitles();
                    plan.subs.retain(|i| {
                        let keep = subs[*i]
                            .language()
                            .is_some_and(|l| languages.iter().any(|w| w.eq_ignore_ascii_case(l)));
                        if !keep {
                            plan.changes.push(format!(
                                "remove subtitle {} ({})",
                                i + 1,
                                subs[*i].describe()
                            ));
                        }
                        keep
                    });
                }
                Step::SubtitlesRemove { pattern } => {
                    let r = re(pattern);
                    let subs = p.subtitles();
                    plan.subs.retain(|i| {
                        let hit = subs[*i].title().is_some_and(|t| r.is_match(t))
                            || subs[*i].disposition.hearing_impaired == 1;
                        if hit {
                            plan.changes.push(format!(
                                "remove subtitle {} ({})",
                                i + 1,
                                subs[*i].describe()
                            ));
                        }
                        !hit
                    });
                }
                Step::ArrImport {} => plan.arr_import = true,
                _ => {}
            }
        }
        break;
    }
    plan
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
