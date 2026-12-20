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
    let plan = flows::plan(&all[0], &all, &p);
    assert_eq!(plan.subs, vec![2]);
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
