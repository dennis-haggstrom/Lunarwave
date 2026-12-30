use super::flows::{self, AudioOut, VideoOut};
use super::probe::{Disposition, Probe, Stream};

fn stream(kind: &str, codec: &str, f: impl FnOnce(&mut Stream)) -> Stream {
    let mut s = Stream {
        codec_type: Some(kind.into()),
        codec_name: Some(codec.into()),
        ..Stream::default()
    };
    f(&mut s);
    s
}

fn tag(s: &mut Stream, k: &str, v: &str) {
    s.tags.insert(k.into(), v.into());
}

/// A typical 4K release: HEVC, TrueHD 7.1, commentary AC3 as track 2,
/// subtitles in English, English SDH, Swedish and French.
fn release() -> Probe {
    Probe {
        streams: vec![
            stream("video", "hevc", |s| {
                s.height = Some(2160);
                tag(s, "BPS", "40000000");
            }),
            stream("audio", "truehd", |s| {
                s.channels = Some(8);
                tag(s, "language", "eng");
            }),
            stream("audio", "ac3", |s| {
                s.channels = Some(2);
                tag(s, "language", "eng");
                tag(s, "title", "Director's Commentary");
            }),
            stream("subtitle", "subrip", |s| tag(s, "language", "eng")),
            stream("subtitle", "subrip", |s| {
                tag(s, "language", "eng");
                tag(s, "title", "English SDH");
            }),
            stream("subtitle", "hdmv_pgs_subtitle", |s| {
                tag(s, "language", "swe")
            }),
            stream("subtitle", "subrip", |s| tag(s, "language", "fre")),
        ],
        format: Default::default(),
        chapters: Vec::new(),
    }
}

fn dennis() -> Vec<flows::Flow> {
    flows::defaults([1, 2, 3])
}

#[test]
fn uhd_release_is_converted_like_fileflows() {
    let all = dennis();
    let p = release();
    let plan = flows::plan(&all[0], &all, &p);
    assert_eq!(plan.flows_used, vec!["Router", "Convert to AV1 UHD"]);
    assert_eq!(
        plan.video,
        VideoOut::Av1 {
            encoder: "vaapi".into(),
            kbps: 15000
        }
    );
    // Surround and stereo both come from the TrueHD track, never the commentary.
    assert_eq!(
        plan.audio,
        vec![
            AudioOut::Opus {
                input: 0,
                kbps: 384,
                stereo: false,
                channels: 8,
                language: "eng".into(),
                title: "English".into()
            },
            AudioOut::Opus {
                input: 0,
                kbps: 192,
                stereo: true,
                channels: 2,
                language: "eng".into(),
                title: "English".into()
            },
        ]
    );
    // English and Swedish kept, SDH and French gone.
    assert_eq!(plan.subs, vec![0, 2]);
    assert!(plan.arr_import);
}

#[test]
fn commentary_as_second_track_is_never_the_source() {
    let mut p = release();
    // Commentary first this time, and in Opus surround (the old mistake).
    p.streams.swap(1, 2);
    assert_eq!(flows::main_audio(&p, "eng"), Some(1));
}

#[test]
fn finished_files_are_left_alone() {
    let all = dennis();
    let p = Probe {
        streams: vec![
            stream("video", "av1", |s| s.height = Some(1080)),
            stream("audio", "opus", |s| {
                s.channels = Some(6);
                tag(s, "language", "eng");
            }),
            stream("audio", "opus", |s| {
                s.channels = Some(2);
                tag(s, "language", "eng");
            }),
            stream("subtitle", "subrip", |s| tag(s, "language", "eng")),
            stream("subtitle", "subrip", |s| tag(s, "language", "swe")),
        ],
        format: Default::default(),
        chapters: Vec::new(),
    };
    let plan = flows::plan(&all[0], &all, &p);
    assert_eq!(plan.flows_used, vec!["Router", "Convert to AV1 FHD"]);
    assert!(plan.nothing_to_do(), "{:?}", plan.changes);
}

#[test]
fn low_bitrate_keeps_its_bitrate() {
    let all = dennis();
    let mut p = release();
    p.streams[0].height = Some(1080);
    p.streams[0].tags.insert("BPS".into(), "3200000".into());
    let plan = flows::plan(&all[0], &all, &p);
    assert_eq!(
        plan.video,
        VideoOut::Av1 {
            encoder: "vaapi".into(),
            kbps: 3200
        }
    );
}

#[test]
fn hearing_impaired_flag_counts_as_sdh() {
    let all = dennis();
    let mut p = release();
    p.streams[3].disposition = Disposition {
        hearing_impaired: 1,
        ..Disposition::default()
    };
    // The other English one is a plain one now.
    tag(&mut p.streams[4], "title", "English");
    let plan = flows::plan(&all[0], &all, &p);
    assert_eq!(plan.subs, vec![1, 2]);
}

#[test]
fn similarity_tells_same_from_different() {
    let a: Vec<f64> = (0..300)
        .map(|i| ((i as f64) / 7.0).sin().abs() * 1000.0)
        .collect();
    let b: Vec<f64> = a.iter().map(|x| x * 0.6 + 3.0).collect();
    let c: Vec<f64> = (0..300)
        .map(|i| ((i as f64) / 3.1).cos().abs() * 900.0)
        .collect();
    assert!(super::audio_check::similarity(&a, &b).unwrap() > 0.99);
    assert!(super::audio_check::similarity(&a, &c).unwrap() < 0.5);
}

fn node(id: &str, kind: flows::Kind, next: &[Option<&str>]) -> flows::Node {
    flows::Node {
        id: id.into(),
        x: 0.0,
        y: 0.0,
        label: String::new(),
        kind,
        next: next.iter().map(|n| n.map(String::from)).collect(),
    }
}

#[test]
fn old_lists_are_drawn_as_boxes() {
    let all = dennis();
    let g = flows::Graph::from_steps(&all[0].steps);
    // Input → check (≥1500) → yes: go to UHD / no: go to FHD
    let kinds: Vec<_> = g.nodes.iter().map(|n| n.kind.outputs()).collect();
    assert_eq!(kinds, vec![1, 2, 0, 0]);
    assert_eq!(g.nodes[1].next, vec![Some("n2".into()), Some("n3".into())]);
    let g = flows::Graph::from_steps(&all[1].steps);
    // Input → AV1 → Opus → keep → remove → import, wired in a line
    assert_eq!(g.nodes.len(), 6);
    for w in g.nodes.windows(2) {
        assert_eq!(w[0].next, vec![Some(w[1].id.clone())]);
    }
    // A step with "only when": both sides of its check go on to the next step.
    let steps = vec![
        flows::Step::VideoAv1 {
            encoder: "qsv".into(),
            max_kbps: 5000,
            when: flows::When {
                codec_not: Some("av1".into()),
                ..Default::default()
            },
        },
        flows::Step::ArrImport {},
    ];
    let g = flows::Graph::from_steps(&steps);
    assert_eq!(g.nodes.len(), 4);
    assert_eq!(g.nodes[1].next, vec![Some("n2".into()), Some("n3".into())]);
    assert_eq!(g.nodes[2].next, vec![Some("n3".into())]);
}

#[test]
fn drawn_flow_follows_the_wires() {
    use flows::Kind;
    let g = flows::Graph {
        nodes: vec![
            node("in", Kind::Input {}, &[Some("res")]),
            node(
                "res",
                Kind::Resolution {},
                &[Some("av1"), Some("skip"), Some("skip"), Some("fail")],
            ),
            node(
                "av1",
                Kind::VideoAv1 {
                    encoder: "qsv".into(),
                    max_kbps: 15000,
                },
                &[Some("subs")],
            ),
            node(
                "subs",
                Kind::SubtitlesKeep {
                    languages: vec!["eng".into(), "swe".into()],
                },
                &[None],
            ),
            node(
                "skip",
                Kind::Skip {
                    reason: "not 4K".into(),
                },
                &[],
            ),
            node(
                "fail",
                Kind::Fail {
                    reason: "too small".into(),
                },
                &[],
            ),
        ],
    };
    let f = flows::Flow {
        id: 9,
        name: "Drawn".into(),
        description: String::new(),
        steps: vec![],
        graph: g,
    };
    let all = vec![f.clone()];
    let plan = flows::plan(&f, &all, &release());
    let trail: Vec<_> = plan.trail.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(trail, vec!["in", "res", "av1", "subs"]);
    assert!(matches!(plan.video, VideoOut::Av1 { .. }));
    assert_eq!(plan.subs, vec![0, 1, 2]);

    let mut sd = release();
    sd.streams[0].height = Some(480);
    let plan = flows::plan(&f, &all, &sd);
    assert_eq!(plan.failed.as_deref(), Some("too small"));
    assert!(plan.changes.is_empty());
}

#[test]
fn a_track_is_named_after_its_own_language() {
    assert_eq!(super::flows::track_title(Some("eng"), "eng", "English"), "English");
    assert_eq!(super::flows::track_title(None, "eng", "English"), "English");
    assert_eq!(super::flows::track_title(Some("und"), "eng", "English"), "English");
    assert_eq!(super::flows::track_title(Some("jpn"), "eng", "English"), "Japanese");
    assert_eq!(super::flows::track_title(Some("xyz"), "eng", "English"), "XYZ");
}

fn dolby_vision(p: &mut Probe, profile: i64, kbps: &str) {
    p.streams[0].side_data_list = vec![serde_json::json!({"side_data_type": "DOVI configuration record", "dv_profile": profile})];
    tag(&mut p.streams[0], "BPS", kbps);
}

fn hevc(p: &Probe) -> flows::Plan {
    let f = flows::hevc_dolby();
    let plan = flows::plan(&f, std::slice::from_ref(&f), p);
    assert!(plan.arr_import);
    plan
}

/// Dolby Digital Plus 5.1 in English.
fn plus(profile: &str) -> Stream {
    stream("audio", "eac3", |s| {
        s.channels = Some(6);
        s.profile = Some(profile.into());
        tag(s, "language", "eng");
    })
}
const ATMOS: &str = "Dolby Digital Plus + Dolby Atmos";

fn opus(channels: u32) -> Stream {
    stream("audio", "opus", |s| {
        s.channels = Some(channels);
        tag(s, "language", "eng");
    })
}
fn made(input: usize) -> AudioOut {
    AudioOut::Dolby { input, kbps: 640, language: "eng".into(), title: "English".into() }
}

fn stereo(input: usize) -> AudioOut {
    AudioOut::DolbyStereo { input, kbps: 256, language: "eng".into(), title: "English".into() }
}

#[test]
fn hevc_flow_leaves_one_dolby_track() {
    for profile in [7, 8] {
        // TrueHD, commentary, Digital Plus in stereo, plain, and with Atmos.
        let mut p = release();
        dolby_vision(&mut p, profile, "60000000");
        let mut small = plus(ATMOS);
        small.channels = Some(2);
        p.streams.splice(3..3, [small, plus("Dolby Digital Plus"), plus(ATMOS)]);
        let plan = hevc(&p);
        assert_eq!(plan.video, VideoOut::Hevc { encoder: "qsv".into(), kbps: 15000, quality: None, speed: String::new(), dolby: true, keep: None });
        assert_eq!(plan.audio, vec![AudioOut::Copy { input: 4 }, stereo(4)]);
        for (n, gone) in [(1, true), (2, true), (3, true), (4, true), (5, false)] {
            assert_eq!(plan.changes.iter().any(|c| c.starts_with(&format!("remove audio track {n} "))), gone, "{n}");
        }
        assert_eq!(plan.subs, vec![0, 2]);
    }
    // Only TrueHD: Digital Plus is made from it, and it goes.
    assert_eq!(hevc(&release()).audio, vec![made(0), stereo(0)]);
    // A converted file from version 366: from its TrueHD, not its Opus.
    let mut p = release();
    p.streams.splice(1..3, [opus(8), opus(2), p.streams[1].clone()]);
    assert_eq!(hevc(&p).audio, vec![made(2), stereo(2)]);
}

#[test]
fn hevc_flow_leaves_finished_files_alone() {
    let mut p = release();
    dolby_vision(&mut p, 8, "15900000");
    p.format.tags.insert(flows::PICTURE_MARK.into(), "1".into());
    let mut small = opus(2);
    small.codec_name = Some("ac3".into());
    p.streams.splice(1..3, [plus(ATMOS), small]);
    p.streams.truncate(4);
    assert!(hevc(&p).nothing_to_do(), "{:?}", hevc(&p).changes);
    assert!(flows::stereo_beside(&p, "eng", "English").is_none());
    // Made before the stereo track: only that is added.
    p.streams.remove(2);
    let plan = flows::stereo_beside(&p, "eng", "English").unwrap();
    assert_eq!((plan.video, plan.audio), (VideoOut::Copy, vec![AudioOut::Copy { input: 0 }, stereo(0)]));
    // What the AV1 flows made isn't converted again.
    p.streams[0] = stream("video", "av1", |s| s.height = Some(2160));
    p.streams.splice(1..2, [opus(8), opus(2)]);
    assert!(hevc(&p).nothing_to_do(), "{:?}", hevc(&p).changes);
}

#[test]
fn hevc_flow_keeps_the_best_of_other_files() {
    // A show from a streaming service: profile 5, Dolby Digital Plus.
    let mut p = release();
    dolby_vision(&mut p, 5, "25000000");
    p.streams[1] = plus(ATMOS);
    let plan = hevc(&p);
    assert_eq!(plan.video, VideoOut::Copy);
    assert_eq!(plan.audio, vec![AudioOut::Copy { input: 0 }, stereo(0)]);
    // Without Dolby: HEVC all the same.
    let mut p = release();
    p.streams[0].codec_name = Some("h264".into());
    p.streams[0].height = Some(1080);
    p.streams[1].codec_name = Some("dts".into());
    let plan = hevc(&p);
    assert_eq!(plan.video, VideoOut::Hevc { encoder: "qsv".into(), kbps: 5000, quality: None, speed: String::new(), dolby: false, keep: None });
    assert_eq!(plan.audio, vec![made(0), stereo(0)]);
    // Surround in Dolby Digital becomes Plus as well, rather from the disc's
    // own sound beside it; stereo and mono stay stereo.
    p.streams[1].codec_name = Some("ac3".into());
    assert_eq!(hevc(&p).audio, vec![made(0), stereo(0)]);
    let mut disc = p.streams[1].clone();
    disc.codec_name = Some("truehd".into());
    p.streams.insert(2, disc);
    assert_eq!(hevc(&p).audio, vec![made(1), stereo(1)]);
    p.streams.remove(2);
    p.streams[1].codec_name = Some("aac".into());
    p.streams[1].channels = Some(2);
    assert_eq!(hevc(&p).audio, vec![stereo(0)]);
    p.streams[1].codec_name = Some("eac3".into());
    assert_eq!(hevc(&p).audio, vec![stereo(0)]);
    p.streams[1].codec_name = Some("ac3".into());
    assert_eq!(hevc(&p).audio, vec![AudioOut::Copy { input: 0 }]);
}

#[test]
fn quality_flow_only_differs_in_the_picture() {
    let f = flows::hevc_quality();
    let run = |p: &Probe| flows::plan(&f, std::slice::from_ref(&f), p);
    let mut p = release();
    dolby_vision(&mut p, 7, "60000000");
    let (plan, other) = (run(&p), hevc(&p));
    assert_eq!(plan.video, VideoOut::Hevc { encoder: "qsv".into(), kbps: 25000, quality: Some(20), speed: "veryslow".into(), dolby: true, keep: None });
    assert_eq!((plan.audio, plan.subs, plan.arr_import), (other.audio, other.subs, other.arr_import));
    // Below the ceiling it is left alone.
    dolby_vision(&mut p, 8, "24000000");
    assert_eq!(run(&p).video, VideoOut::Copy);
    dolby_vision(&mut p, 8, "25000000");
    assert_eq!(run(&p).video, VideoOut::Copy);
    // A little above it is too much, unless it was made here.
    dolby_vision(&mut p, 8, "25100000");
    assert_eq!(run(&p).video, VideoOut::Hevc { encoder: "qsv".into(), kbps: 25000, quality: Some(20), speed: "veryslow".into(), dolby: true, keep: None });
    let mut made = p.clone();
    made.format.tags.insert(flows::PICTURE_MARK.to_lowercase(), "1".into());
    assert_eq!(run(&made).video, VideoOut::Copy);
    dolby_vision(&mut made, 8, "29000000");
    assert_ne!(run(&made).video, VideoOut::Copy);
    // A film whose sound was done here and whose picture was left: only the
    // picture is made, the sound stays as it is.
    let mut done = p.clone();
    done.streams.retain(|s| s.codec_type.as_deref() != Some("audio"));
    done.streams.splice(1..1, [plus("Dolby Digital Plus"), Stream { codec_name: Some("ac3".into()), channels: Some(2), ..plus("") }]);
    let plan = run(&done);
    assert!(matches!(plan.video, VideoOut::Hevc { kbps: 25000, .. }));
    assert_eq!(plan.audio, vec![AudioOut::Copy { input: 0 }, AudioOut::Copy { input: 1 }]);
    // Never more than the film had.
    p.streams[0].codec_name = Some("h264".into());
    p.streams[0].height = Some(1080);
    p.streams[0].side_data_list.clear();
    tag(&mut p.streams[0], "BPS", "6000000");
    assert_eq!(run(&p).video, VideoOut::Hevc { encoder: "qsv".into(), kbps: 6000, quality: Some(20), speed: "veryslow".into(), dolby: false, keep: None });
    // The other flow's boxes are saved as before.
    assert!(!serde_json::to_string(&flows::hevc_dolby().graph).unwrap().contains("quality"));
}

#[test]
fn a_commentary_in_digital_plus_is_not_kept() {
    let mut p = release();
    // The guard before a conversion marked this one.
    let mut talk = plus(ATMOS);
    talk.disposition = Disposition { comment: 1, ..Disposition::default() };
    p.streams.splice(3..3, [talk, plus("Dolby Digital Plus")]);
    assert_eq!(hevc(&p).audio, vec![AudioOut::Copy { input: 3 }, stereo(3)]);
}

#[tokio::test]
async fn the_flow_of_version_366_loses_only_its_opus_box() {
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    for q in ["CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)", "CREATE TABLE flows (id INTEGER PRIMARY KEY, name TEXT, description TEXT, steps TEXT, graph TEXT, updated_at TEXT)"] {
        sqlx::query(q).execute(&db).await.unwrap();
    }
    // As 366 left it, but with a bitrate somebody chose; and an old flow.
    let new = serde_json::to_string(&flows::hevc_dolby().graph).unwrap();
    let was = new
        .replace(r#""type":"audio_dolby","surround_kbps":640,"stereo_kbps":256"#, r#""type":"audio_opus","surround_kbps":384,"stereo_kbps":192,"drop_codecs":["truehd"]"#)
        .replace("5000,", "6000,");
    assert!(was.contains("audio_opus") && was.contains("6000,"));
    let av1 = serde_json::to_string(&flows::Graph::from_steps(&dennis()[1].steps)).unwrap();
    sqlx::query("INSERT INTO settings VALUES ('hevc_flow_added', '1')").execute(&db).await.unwrap();
    for (id, name, words, graph) in [(1, "Convert to AV1 UHD", "old", &av1), (4, flows::HEVC_DOLBY, flows::HEVC_DOLBY_366, &was)] {
        sqlx::query("INSERT INTO flows (id, name, description, graph) VALUES (?, ?, ?, ?)").bind(id).bind(name).bind(words).bind(graph).execute(&db).await.unwrap();
    }
    for _ in 0..2 {
        super::add_hevc_flow(&db).await.unwrap();
        let all: Vec<(String, String)> = sqlx::query_as("SELECT description, graph FROM flows ORDER BY id").fetch_all(&db).await.unwrap();
        assert_eq!(all, vec![("old".to_string(), av1.clone()), (flows::hevc_dolby().description, new.replace("5000,", "6000,"))]);
    }
}

#[tokio::test]
async fn the_quality_flow_of_version_467_gets_the_slowest_speed_once() {
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    for q in ["CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)", "CREATE TABLE flows (id INTEGER PRIMARY KEY, name TEXT, description TEXT, steps TEXT, graph TEXT, updated_at TEXT)", "INSERT INTO settings VALUES ('quality_flow_added', '1')"] {
        sqlx::query(q).execute(&db).await.unwrap();
    }
    // As 467 left it, with a quality somebody chose.
    let new = serde_json::to_string(&flows::hevc_quality().graph).unwrap().replace(r#""quality":20"#, r#""quality":18"#);
    let was = new.replace(r#","speed":"veryslow""#, "");
    assert!(was.contains("18") && was != new);
    sqlx::query("INSERT INTO flows (id, name, graph) VALUES (5, ?, ?)").bind(flows::HEVC_QUALITY).bind(&was).execute(&db).await.unwrap();
    super::add_quality_flow(&db).await.unwrap();
    let now = || async { sqlx::query_as::<_, (String,)>("SELECT graph FROM flows").fetch_all(&db).await.unwrap() };
    assert_eq!(now().await, vec![(new,)]);
    // Taken out again, it stays out.
    sqlx::query("UPDATE flows SET graph = ?").bind(&was).execute(&db).await.unwrap();
    super::add_quality_flow(&db).await.unwrap();
    assert_eq!(now().await, vec![(was,)]);
}

#[test]
fn an_only_sdh_subtitle_stays_for_the_subtitle_check() {
    let sub = |lang: &str, title: &str| {
        stream("subtitle", "hdmv_pgs_subtitle", |s| {
            tag(s, "language", lang);
            tag(s, "title", title);
        })
    };
    let kept = |list: &[(&str, &str)]| {
        let mut p = release();
        p.streams.retain(|s| s.codec_type.as_deref() != Some("subtitle"));
        p.streams.extend(list.iter().map(|(l, t)| sub(l, t)));
        hevc(&p).subs
    };
    assert_eq!(kept(&[("eng", "English SDH"), ("swe", "Swedish")]), vec![0, 1]);
    assert_eq!(kept(&[("eng", "English SDH"), ("eng", "English")]), vec![1]);
    // A forced one or a commentary isn't a whole subtitle.
    assert_eq!(kept(&[("eng", "English SDH"), ("eng", "English (Forced)")]), vec![0, 1]);
    assert_eq!(kept(&[("eng", "English SDH"), ("eng", "Commentary")]), vec![0]);
    assert_eq!(kept(&[("eng", "Commentary SDH")]), Vec::<usize>::new());
}

#[test]
fn one_subtitle_of_each_language_stays() {
    use crate::subfix::Cue;
    let said = |n: i64, sdh: bool| -> Vec<Cue> {
        (0..n)
            .map(|i| Cue { start: i * 3000, end: i * 3000 + 2000, text: if sdh && i % 4 == 0 { "[door creaks]\nJOHN: Who is there?".into() } else { "Who is there tonight?".into() } })
            .collect()
    };
    let sub = |codec: &str, lang: &str| stream("subtitle", codec, |s| tag(s, "language", lang));
    // Nothing says which English one is SDH, as in many MP4 releases.
    let mut p = release();
    p.streams.truncate(3);
    p.streams.extend([sub("mov_text", "eng"), sub("mov_text", "eng"), sub("mov_text", "eng"), sub("hdmv_pgs_subtitle", "swe"), sub("subrip", "swe")]);
    p.streams.push(stream("subtitle", "subrip", |s| {
        tag(s, "language", "eng");
        s.disposition.forced = 1;
    }));
    let mut plan = hevc(&p);
    assert_eq!(plan.subs, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(flows::subtitles_to_compare(&plan, &p), vec![0, 1, 2]);
    // 0 = SDH, 1 = only the foreign parts, 2 = the plain one.
    let lines = [(0, said(900, true)), (1, said(20, false)), (2, said(880, false))].into();
    flows::one_subtitle_each(&mut plan, &p, &lines);
    assert_eq!(plan.subs, vec![2, 4, 5]);
    assert!(plan.changes.iter().any(|c| c.starts_with("remove subtitle 1 ")));
    // Text that can't be read: the first one.
    let mut plan = hevc(&p);
    flows::one_subtitle_each(&mut plan, &p, &Default::default());
    assert_eq!(plan.subs, vec![0, 4, 5]);
}
