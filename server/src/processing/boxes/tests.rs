//! The boxes on real files, made with ffmpeg for each test.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use super::super::flows::{Flow, Graph, Kind, Plan};
use super::super::{Job, Log};
use super::*;
use crate::{AppState, Config};

pub(super) struct Lab {
    pub s: AppState,
    pub media: PathBuf,
    _dir: tempfile::TempDir,
}

fn made(program: &str, args: &[&str]) {
    let o = Command::new(program).args(args).output().unwrap_or_else(|e| panic!("{program}: {e}"));
    assert!(o.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

async fn lab() -> Lab {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    let mut c = Config::from_env();
    c.data_dir = dir.path().join("data");
    c.movie_dirs = vec![media.clone()];
    c.show_dirs = vec![];
    c.recycle_dir = Some(dir.path().join("bin"));
    let s = AppState::new(c).await.unwrap();
    Lab { s, media, _dir: dir }
}

impl Lab {
    /// Twelve seconds: a picture with black bars, English 5.1 and Swedish
    /// stereo, English and Swedish subtitles.
    fn film(&self, name: &str) -> PathBuf {
        let p = self.media.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let d = tempfile::tempdir().unwrap();
        let srt = |n: &str, t: &str| {
            let f = d.path().join(n);
            std::fs::write(&f, format!("1\n00:00:01,000 --> 00:00:03,000\n{t}\n\n2\n00:00:05,000 --> 00:00:07,000\n{t}\n")).unwrap();
            f.display().to_string()
        };
        let (en, sv) = (srt("en.srt", "Hello there, my friend."), srt("sv.srt", "Hej på dig, min vän."));
        let mut a = vec!["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x140:r=25:d=12", "-f", "lavfi", "-i", "sine=f=440:d=12", "-i", &en, "-i", &sv];
        a.extend(["-filter_complex", "[0:v]pad=320:180:0:20,format=yuv420p[v];[1:a]pan=5.1|c0=c0|c1=c0|c2=c0|c3=c0|c4=c0|c5=c0[x];[1:a]pan=stereo|c0=c0|c1=c0[y]", "-map", "[v]", "-map", "[x]", "-map", "[y]"]);
        a.extend(["-map", "2", "-map", "3", "-c:v", "libx264", "-preset", "ultrafast", "-x264-params", "cabac=1", "-g", "50", "-c:a:0", "ac3", "-c:a:1", "aac", "-c:s", if name.ends_with("mp4") { "mov_text" } else { "srt" }]);
        a.extend(["-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=swe", "-metadata:s:s:0", "language=eng", "-metadata:s:s:1", "language=swe"]);
        let to = p.to_string_lossy().to_string();
        a.push(&to);
        made("ffmpeg", &a);
        p
    }
    fn song(&self, name: &str) -> PathBuf {
        let p = self.media.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        // Two quiet seconds, four of sound, two quiet ones.
        let f = "sine=f=440:d=4,volume=0.2,adelay=2000,apad=pad_dur=2";
        made("ffmpeg", &["-v", "error", "-y", "-f", "lavfi", "-i", f, "-metadata", "title=Song", "-metadata", "artist=Band", "-metadata", "album=Record", "-metadata", "comment=x", "-metadata", "track=3/12", &p.to_string_lossy()]);
        p
    }
    fn picture(&self, name: &str) -> PathBuf {
        let p = self.media.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        made("convert", &["-size", "300x200", "xc:white", "-fill", "blue", "-draw", "rectangle 50,40 250,160", "-fill", "red", "-draw", "circle 100,100 120,120", &p.to_string_lossy()]);
        p
    }
    fn comic(&self, name: &str) -> PathBuf {
        let (a, b) = (self.picture("pages/1.png"), self.picture("pages/2.png"));
        let p = self.media.join(name);
        made("7z", &["a", "-tzip", &p.to_string_lossy(), &a.to_string_lossy(), &b.to_string_lossy()]);
        std::fs::remove_dir_all(self.media.join("pages")).unwrap();
        p
    }
    fn pdf(&self, name: &str) -> PathBuf {
        let p = self.media.join(name);
        let t = "BT /F1 24 Tf 72 700 Td (Hello PDF world) Tj ET";
        let body = format!("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj\n4 0 obj<</Length {}>>stream\n{t}\nendstream endobj\n5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\ntrailer<</Root 1 0 R>>\n", t.len());
        std::fs::write(&p, body).unwrap();
        p
    }

    /// Runs boxes after each other; every output goes on to the next one.
    async fn go(&self, path: &Path, boxes: &[Value], dry: bool) -> (anyhow::Result<(Plan, PathBuf)>, String) {
        let f = chain(boxes);
        self.flows(path, &[f], dry).await
    }
    async fn flows(&self, path: &Path, all: &[Flow], dry: bool) -> (anyhow::Result<(Plan, PathBuf)>, String) {
        let job = Job { id: 7, path: path.to_string_lossy().into(), action: "flow".into(), flow_id: Some(1), library: None };
        let mut log = Log(String::new());
        let r = run(&self.s, &job, all, &all[0], &mut log, dry).await;
        (r, log.0)
    }
    /// The same, and it has to work.
    async fn ok(&self, path: &Path, boxes: &[Value]) -> (Plan, PathBuf) {
        let (r, log) = self.go(path, boxes, false).await;
        r.unwrap_or_else(|e| panic!("{e:#}\n{log}"))
    }
}

/// A box with what the catalog gives it from the start, and these settings.
fn with(kind: &str, set: Value) -> Value {
    let mut v = json!({"type": kind});
    if let Some(s) = spec(kind) {
        for (k, d) in &s.set {
            v[k] = start_value(&CATALOG.fields[k].how, d);
        }
    }
    for (k, x) in set.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn chain(boxes: &[Value]) -> Flow {
    let mut nodes = Vec::new();
    for (i, b) in std::iter::once(&json!({"type": "input"})).filter(|_| !boxes.first().is_some_and(|b| serde_json::from_value::<Kind>(b.clone()).unwrap().is_start())).chain(boxes).enumerate() {
        let mut n = b.clone();
        n["id"] = json!(format!("n{i}"));
        let outs = serde_json::from_value::<Kind>(b.clone()).unwrap().outputs();
        n["next"] = json!(vec![format!("n{}", i + 1); outs]);
        nodes.push(n);
    }
    let last = nodes.len() - 1;
    let outs = nodes[last]["next"].as_array().unwrap().len();
    nodes[last]["next"] = json!(vec![Value::Null; outs]);
    let graph: Graph = serde_json::from_value(json!({"nodes": nodes})).unwrap();
    Flow { id: 1, name: "Test".into(), description: String::new(), steps: vec![], graph }
}

/// Every box runs: with the file it is made for, it may say why it can't, but
/// never that nobody knows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_box_can_run() {
    let l = std::sync::Arc::new(lab().await);
    let film = l.film("a/Film (2001).mkv");
    let song = l.song("a/song.mp3");
    let (picture, comic, pdf) = (l.picture("a/p.png"), l.comic("a/Saga 012 (2019).cbz"), l.pdf("a/d.pdf"));
    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
    let mut all = tokio::task::JoinSet::new();
    for (i, b) in CATALOG.boxes.iter().enumerate() {
        let from = match (b.group_name(), b.kind.as_str()) {
            ("start" | "script" | "notify" | "web" | "servers", _) => continue,
            (_, k) if k.ends_with("_lookup") || k.starts_with("introdb") || k.starts_with("theintrodb") => continue,
            (_, "media_segment_detector" | "reprocess") => continue,
            ("afile", _) | (_, "audio_to_video" | "music_meta") => &song,
            ("images", _) => &picture,
            ("books", k) if k.starts_with("pdf") => &pdf,
            ("books", _) => &comic,
            _ => &film,
        };
        let (l, gate, from, kind) = (l.clone(), gate.clone(), from.clone(), b.kind.clone());
        all.spawn(async move {
            let _g = gate.acquire().await.unwrap();
            let to = l.media.join(format!("t{i}")).join(from.file_name().unwrap());
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(&from, &to).unwrap();
            // A cover next to the song, so the test asks nothing of MusicBrainz.
            if kind == "album_art_embedder" {
                l.picture(&format!("t{i}/cover.jpg"));
            }
            // There is no GPU where this is tested.
            let more = if matches!(kind.as_str(), "b_video_codec" | "b_video_encode_optimized_manual") { json!({"v_codec": "libx265"}) } else { json!({}) };
            let (r, log) = l.go(&to, &[with(&kind, more)], false).await;
            // Nothing half-made is left behind.
            let left: Vec<_> = std::fs::read_dir(to.parent().unwrap()).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with('.')).collect()).unwrap_or_default();
            assert!(left.is_empty(), "{kind} left {left:?}");
            (kind, r.map(|(p, at)| format!("{:?} {}", p.changes, at.display())).map_err(|e| format!("{e:#}")), log)
        });
    }
    let mut wrong = Vec::new();
    while let Some(r) = all.join_next().await {
        let (kind, r, log) = r.unwrap();
        if let Err(e) = &r {
            // Boxes whose settings have to be filled in say so.
            if !["filled in", "isn't known", "doesn't have what", "pick the flow", "to change to", "isn't set up", "write the", "there is no", "there is nothing", "needs a", "has no", "WEBM file holds", "could not reach", "recognize the archive"].iter().any(|w| e.contains(w)) {
                wrong.push(format!("{kind}: {e}\n{log}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[test]
fn the_catalog_is_whole() {
    assert!(CATALOG.boxes.len() > 280);
    let mut seen = std::collections::HashSet::new();
    for b in &CATALOG.boxes {
        assert!(seen.insert(&b.kind), "{} is there twice", b.kind);
        for (k, _) in &b.set {
            assert!(CATALOG.fields.contains_key(k), "{} has an unknown setting {k}", b.kind);
        }
        for t in b.name.iter().chain(&b.about) {
            assert!(!t.trim().is_empty(), "{} has an empty text", b.kind);
        }
        if let Outs::Count(s) | Outs::Lines(s) = &b.outs {
            assert!(b.set.iter().any(|(k, _)| k == s), "{} counts its outputs by {s}", b.kind);
        }
        // Lunarwave's own boxes have other names than these.
        assert!(matches!(serde_json::from_value::<Kind>(with(&b.kind, json!({}))).unwrap(), Kind::More(_)), "{} is one of our own", b.kind);
    }
}

fn codecs(p: &Path) -> Vec<String> {
    let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0"]).arg(p).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim_matches(',').to_string()).collect()
}

async fn look(p: &Path) -> super::super::probe::Probe {
    super::super::probe::probe(&p.to_string_lossy()).await.unwrap()
}

/// Several boxes and one of our own, made in one go: cut, another codec, one
/// language, another container.
#[tokio::test]
async fn builder_boxes_make_one_new_file() {
    let l = lab().await;
    let film = l.film("Film (2001).mkv");
    let (plan, at) = l
        .ok(
            &film,
            &[
                with("b_start", json!({})),
                with("b_crop_black_bars", json!({})),
                with("b_video_encode", json!({"video_codec": "hevc10", "encoder_any": "cpu", "speed": "fast", "quality": 30})),
                with("b_track_remover", json!({"track": "audio", "m_language": "swe"})),
                json!({"type": "subtitles_keep", "languages": ["swe"]}),
                with("b_audio_convert", json!({"audio_codec": "aac", "channels": "2"})),
                with("b_video_tag", json!({"tag": "hvc1"})),
                with("b_remux_mp4", json!({})),
                with("b_executor", json!({})),
            ],
        )
        .await;
    assert_eq!(at, l.media.join("Film (2001).mp4"), "{:?}", plan.changes);
    assert!(!film.exists(), "the original has gone to the recycle bin");
    let p = look(&at).await;
    let v = p.video().unwrap();
    assert_eq!((v.codec_name.as_deref(), v.height, v.bits()), (Some("hevc"), Some(140), 10));
    assert_eq!(codecs(&at), ["hevc", "aac", "mov_text"]);
    assert_eq!((p.audio()[0].channels, p.audio()[0].language()), (Some(2), Some("eng")));
    assert_eq!(p.subtitles()[0].language(), Some("swe"));
    assert!((p.duration().unwrap() - 12.0).abs() < 0.3);
}

/// "Test on a file" and a flow that fails leave everything as it was.
#[tokio::test]
async fn a_test_and_a_failure_change_nothing() {
    let l = lab().await;
    let film = l.film("a/Film.mkv");
    let before = std::fs::read(&film).unwrap();
    let boxes = [with("b_video_encode", json!({"encoder_any": "cpu"})), with("replace_original", json!({})), with("move_file", json!({"folder": l.media.join("new")})), with("delete", json!({"path": "{file.Orig.FullName}"}))];
    let (r, log) = l.go(&film, &boxes, true).await;
    let (plan, _) = r.unwrap();
    assert!(plan.failed.is_none() && plan.changes.len() >= 4, "{:?}\n{log}", plan);
    assert_eq!(plan.trail.len(), 5);
    let (r, _) = l.go(&film, &[with("b_video_encode", json!({"encoder_any": "cpu"})), with("b_executor", json!({})), json!({"type": "fail", "reason": "no, not {file.Orig.Name}"})], false).await;
    assert_eq!(r.unwrap_err().to_string(), "no, not Film.mkv");
    assert_eq!(std::fs::read(&film).unwrap(), before);
    assert_eq!(std::fs::read_dir(l.media.join("a")).unwrap().count(), 1);
}

#[tokio::test]
async fn files_go_where_they_should_and_no_further() {
    let l = lab().await;
    let film = l.film("a/Film.mkv");
    let size = std::fs::metadata(&film).unwrap().len();
    let new = l.media.join("b");
    let (_, at) = l.ok(&film, &[with("zip", json!({"output_file": "keep.zip"})), with("copy_file", json!({"folder": new, "new_name": "Copy"})), with("renamer", json!({"new_name": "x/{file.Orig.NameNoExtension} two"}))]).await;
    assert_eq!(at, l.media.join("a/x/Film two.mkv"));
    assert_eq!(std::fs::metadata(&at).unwrap().len(), size);
    assert_eq!(std::fs::metadata(new.join("Copy.mkv")).unwrap().len(), size);
    let zip = l.media.join("a/keep.zip");
    l.ok(&zip, &[with("unpack", json!({"folder": l.media.join("c")}))]).await;
    assert_eq!(std::fs::metadata(l.media.join("c/Film.mkv")).unwrap().len(), size);
    // Outside the libraries, a library itself, and the server's own data.
    let data = l.s.config.data_dir.display().to_string();
    for b in [
        with("copy_file", json!({"folder": "/etc"})),
        with("copy_file", json!({"folder": format!("{}/../out", l.media.display())})),
        with("delete", json!({"path": l.media})),
        with("move_folder", json!({"path": l.media, "folder": l.media.join("z")})),
        with("copy_file", json!({"folder": data})),
        with("set_working_file", json!({"path": format!("{data}/palantiri.db")})),
        with("write_text", json!({"path": "/tmp/lunarwave-no.txt", "text": "x"})),
        with("executor", json!({"program": "true"})),
        with("shell_script", json!({"code": "exit 1"})),
        with("b_custom_parameters", json!({"parameters": "-i /etc/passwd"})),
        with("b_custom_video_filter", json!({"filter": "movie=/etc/passwd"})),
    ] {
        let (r, log) = l.go(&at, std::slice::from_ref(&b), false).await;
        assert!(r.is_err(), "{b} was let through\n{log}");
    }
    assert!(at.exists() && l.media.exists());
    // What is removed can be found again, and is noted: the original only.
    sqlx::query("INSERT INTO jobs (id, action, path, status, created_at) VALUES (7, 'flow', ?, 'running', '2026')").bind(at.to_string_lossy()).execute(&l.s.db).await.unwrap();
    std::fs::write(l.media.join("extra.txt"), "x").unwrap();
    l.ok(&at, &[with("delete", json!({"path": l.media.join("extra.txt")})), with("delete_original", json!({}))]).await;
    let noted: Vec<String> = sqlx::query_scalar("SELECT path FROM originals").fetch_all(&l.s.db).await.unwrap();
    assert!(noted.len() == 1 && noted[0].contains("Film two") && Path::new(&noted[0]).exists(), "{noted:?}");
    assert!(!at.exists());
    let kept = walkdir::WalkDir::new(l.s.config.recycle_dir.as_ref().unwrap()).into_iter().flatten().any(|e| e.file_name().to_string_lossy().contains("Film two"));
    assert!(kept, "it isn't in the recycle bin");
}

/// Which way the flow goes: a branch that ends in Fail is the wrong one.
#[tokio::test]
async fn checks_send_files_the_right_way() {
    let l = std::sync::Arc::new(lab().await);
    let film = l.film("Film.mkv");
    let (song, picture) = (l.song("song.mp3"), l.picture("p.png"));
    let year = with("function", json!({"outputs": 3, "code": "Variables['a.b'] = file(); Logger.ILog('hi'); return 3; function file() { return Variables.file.Name + '!' }"}));
    let cases = [
        (&film, with("video_is_h264", json!({})), 0),
        (&film, with("video_is_hevc", json!({})), 1),
        (&film, with("video_is_mkv", json!({})), 0),
        (&film, with("video_is_mp4", json!({})), 1),
        (&film, with("video_is_8bit", json!({})), 0),
        (&film, with("video_bit_check", json!({})), 0),
        (&film, with("video_has_black_bars", json!({})), 0),
        (&film, with("video_has_chapters", json!({})), 1),
        (&film, with("video_has_errors", json!({})), 1),
        (&film, with("video_health_check", json!({})), 0),
        (&film, with("video_is_interlaced", json!({})), 1),
        (&film, with("video_has_codec", json!({"codec_name": "*ac3"})), 0),
        (&film, with("video_has_stream", json!({"track": "audio", "m_language": "swe", "count": ">=1"})), 0),
        (&film, with("video_has_stream", json!({"track": "subtitle", "count": ">2"})), 1),
        (&film, with("video_duration", json!({"min_minutes": 1, "max_minutes": 0})), 1),
        (&film, with("video_already_processed", json!({})), 1),
        (&film, with("file_extension", json!({"extensions": ["mp4", ".MKV"]})), 0),
        (&film, with("file_name_matches", json!({"pattern": "*film*"})), 0),
        (&film, with("file_exists", json!({"path": "{folder.FullName}/nothing"})), 1),
        (&film, with("folder_exists", json!({"folder": "{folder.FullName}"})), 0),
        (&film, with("is_temp_file", json!({})), 1),
        (&film, with("has_hard_links", json!({})), 1),
        (&film, with("file_size_compare", json!({})), 1),
        (&film, year, 2),
        (&film, with("function", json!({"outputs": 2, "code": "return Variables.file.Orig.Name == 'Film.mkv'"})), 0),
        (&song, with("audio_is_codec", json!({"codec_name": "mp3"})), 0),
        (&song, with("audio_bitrate_matches", json!({"compare": "<20"})), 1),
        (&picture, with("image_is_landscape", json!({})), 0),
        (&picture, with("image_is_portrait", json!({})), 1),
        (&picture, with("is_image", json!({})), 0),
        (&film, with("is_image", json!({})), 1),
        (&picture, with("pixel_check", json!({"pixels": 59999})), 0),
    ];
    let mut wrong = Vec::new();
    for (file, b, want) in cases {
        let mut f = chain(std::slice::from_ref(&b));
        let outs = f.graph.nodes[1].kind.outputs();
        for o in 0..outs {
            let id = format!("o{o}");
            f.graph.nodes[1].next[o] = Some(id.clone());
            f.graph.nodes.push(serde_json::from_value(json!({"id": id, "type": "skip", "reason": o.to_string()})).unwrap());
        }
        let (r, log) = l.flows(file, &[f], false).await;
        let got = r.map(|r| r.0.skipped.unwrap_or_default()).unwrap_or_else(|e| format!("{e:#}\n{log}"));
        if got != want.to_string() {
            wrong.push(format!("{b}: {got}, not {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn scripts_stay_in_their_box() {
    let l = lab().await;
    let film = l.film("Film.mkv");
    let go = async |code: &str| l.go(&film, &[with("function", json!({"code": code}))], false).await.0;
    let at = std::time::Instant::now();
    for bad in ["while (true) {}", "return -1", "throw new Error('no')", "let a = []; while (true) a.push('x'.repeat(100000))", "return require('fs')", "}); ("] {
        assert!(go(bad).await.is_err(), "{bad}");
    }
    assert!(at.elapsed().as_secs() < 30);
    // A script before ffmpeg may add settings, not files.
    let pre = async |code: &str| l.go(&film, &[with("b_pre_execute", json!({"code": code})), with("b_remux_mp4", json!({}))], false).await;
    assert!(pre("args.push('-y', '/tmp/x.mkv')").await.0.is_err());
    assert!(pre("args.push('-shortest', 'x.mkv')").await.0.is_err());
    assert!(pre("args.unshift('-i', '/etc/passwd')").await.0.is_err());
    let (r, log) = pre("args.push('-metadata', 'title=New'); return args").await;
    let (_, at) = r.unwrap_or_else(|e| panic!("{e:#}\n{log}"));
    assert_eq!(look(&at).await.format.tags["title"], "New");
}

#[tokio::test]
async fn sound_files_are_made_and_tagged() {
    let l = lab().await;
    let song = l.song("a/song.mp3");
    let (_, at) = l.ok(&song, &[with("ab_start", json!({})), with("ab_trim_silence", json!({"seconds": 1})), with("ab_normalize", json!({"loudness": -16})), with("ab_codec", json!({"audio_codec": "flac"})), with("ab_executor", json!({}))]).await;
    let p = look(&at).await;
    assert_eq!(codecs(&at), ["flac"]);
    assert!((p.duration().unwrap() - 4.0).abs() < 0.3, "{:?}", p.duration());
    assert_eq!(audio::tags(&p)["artist"], "Band");
    let (_, loud) = audio::loudness(&at.to_string_lossy(), 0, -16.0).await.unwrap().unwrap();
    assert!((loud + 16.0).abs() < 1.5, "{loud}");
    // Tags stay the same through every kind of file.
    let mut now = at;
    for (kind, codec) in [("convert_to_ogg", "vorbis"), ("convert_to_aac", "aac"), ("convert_to_alac", "alac"), ("convert_to_wav", "pcm_s16le"), ("convert_to_mp3", "mp3")] {
        now = l.ok(&now, &[with(kind, json!({}))]).await.1;
        assert_eq!(codecs(&now)[0], codec);
        assert_eq!(audio::tags(&look(&now).await)["title"], "Song", "{kind}");
    }
    // A cover beside it is put in, once.
    std::fs::rename(l.picture("p.png"), l.media.join("a/cover.png")).unwrap();
    let (_, at) = l.ok(&now, &[with("album_art_embedder", json!({})), with("tag_normalizer", json!({"keep_tags": ["title"]}))]).await;
    let p = look(&at).await;
    assert_eq!(codecs(&at), ["mp3", "mjpeg"]);
    assert_eq!(audio::tags(&p).keys().collect::<Vec<_>>(), ["title"]);
    // One audio book of a folder.
    for i in [1, 2, 10] {
        l.song(&format!("Book/{i}.mp3"));
    }
    l.ok(&l.media.join("Book/1.mp3"), &[with("create_audio_book", json!({}))]).await;
    let p = look(&l.media.join("Book/Record.m4b")).await;
    assert_eq!(p.chapters.len(), 3);
    assert!((p.duration().unwrap() - 24.0).abs() < 1.0);
}

#[tokio::test]
async fn pictures_and_comics() {
    let l = lab().await;
    let size = |p: &Path| String::from_utf8(Command::new("identify").args(["-format", "%m %wx%h"]).arg(p).output().unwrap().stdout).unwrap();
    let p = l.picture("p.png");
    let (_, at) = l.ok(&p, &[with("ib_start", json!({})), with("ib_trim", json!({})), with("ib_rotate", json!({"degrees": "90"})), with("ib_resize", json!({"width": 60, "height": 60})), with("ib_format", json!({"image_format": "jpg"})), with("ib_executor", json!({}))]).await;
    assert_eq!(size(&at), "JPEG 36x60");
    let (_, at) = l.ok(&at, &[with("set_photo_date", json!({"date": "2024-07-01 12:30:00"}))]).await;
    let o = Command::new("exiftool").args(["-s3", "-DateTimeOriginal"]).arg(&at).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "2024:07:01 12:30:00");
    let (_, at) = l.ok(&at, &[with("image_resizer", json!({"width": 50, "height": 20, "fit": "cover"})), with("image_convert", json!({"image_format": "webp"}))]).await;
    assert_eq!(size(&at), "WEBP 50x20");
    let (_, at) = l.ok(&at, &[with("image_convert", json!({"image_format": "avif"}))]).await;
    assert_eq!(size(&at), "AVIF 50x20");
    let comic = l.comic("Saga 012 (2019).cbz");
    let (_, at) = l.ok(&comic, &[with("create_comic_info", json!({})), with("comic_converter", json!({"comic_format": "cb7"}))]).await;
    let o = String::from_utf8(Command::new("7z").arg("l").arg(&at).output().unwrap().stdout).unwrap();
    assert!(o.contains("ComicInfo.xml") && o.contains("1.png") && o.contains("2.png"), "{o}");
    let (_, at) = l.ok(&at, &[with("comic_converter", json!({"comic_format": "pdf"}))]).await;
    let o = String::from_utf8(Command::new("pdfinfo").arg(&at).output().unwrap().stdout).unwrap();
    assert!(o.contains("Pages:") && o.contains(" 2\n"), "{o}");
    let (_, at) = l.ok(&at, &[with("comic_converter", json!({"comic_format": "cbz"}))]).await;
    let o = String::from_utf8(Command::new("7z").arg("l").arg(&at).output().unwrap().stdout).unwrap();
    assert_eq!(o.matches(".jpg").count(), 2, "{o}");
    let pdf = l.pdf("d.pdf");
    let (_, at) = l.ok(&pdf, &[with("pdf_to_text_file", json!({}))]).await;
    assert_eq!(at, pdf, "the PDF stays the job's file");
    assert!(std::fs::read_to_string(l.media.join("d.txt")).unwrap().contains("Hello PDF world"));
}

/// Cutting, chapters, subtitles and the film's sound.
#[tokio::test]
async fn films_are_cut_and_marked() {
    let l = lab().await;
    let film = l.film("a/Film.mkv");
    let (_, at) = l.ok(&film, &[with("b_duration_start", json!({"start_at": "00:00:02", "length": "00:00:06"})), with("b_video_encode", json!({"video_codec": "h264", "encoder_any": "cpu", "force": true}))]).await;
    let p = look(&at).await;
    assert!((p.duration().unwrap() - 6.0).abs() < 0.4, "{:?}", p.duration());
    let lines = crate::subfix::read_subtitle(&at.to_string_lossy(), Some(0)).await.unwrap();
    assert!((lines.iter().find(|c| c.start > 1000).unwrap().start - 3000).abs() < 200, "{:?}", lines.iter().map(|c| c.start).collect::<Vec<_>>());
    let (_, at) = l.ok(&at, &[with("b_track_remover", json!({"track": "subtitle"})), with("b_trim", json!({"start_at": "1", "end_cut": "2"}))]).await;
    assert!((look(&at).await.duration().unwrap() - 3.0).abs() < 0.3, "{:?}", look(&at).await.duration());
    let film = l.film("b/Film.mkv");
    let (_, at) = l.ok(&film, &[with("b_auto_chapters", json!({"min_chapter": 10, "every_chapter": 0.1}))]).await;
    let _ = look(&at).await;
    let (_, at) = l.ok(&at, &[with("subtitle_extractor", json!({"m_language": "swe"})), with("create_thumbnail", json!({})), with("b_subtitle_burn_in", json!({"m_language": "swe"})), with("b_video_encode", json!({"video_codec": "h264", "encoder_any": "cpu"}))]).await;
    assert!(std::fs::read_to_string(l.media.join("b/Film.sv.srt")).unwrap().contains("min vän"));
    assert!(l.media.join("b/Film.jpg").exists());
    assert!(look(&at).await.video().is_some());
    // HDR becomes an ordinary picture, and says so.
    let hdr = l.media.join("hdr.mkv");
    made("ffmpeg", &["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=3", "-vf", "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc", "-c:v", "libx265", "-x265-params", "log-level=error", "-color_primaries", "bt2020", "-color_trc", "smpte2084", "-colorspace", "bt2020nc", &hdr.to_string_lossy()]);
    assert!(super::super::flows::is_hdr(&look(&hdr).await));
    let (_, at) = l.ok(&hdr, &[with("b_hdr_to_sdr", json!({}))]).await;
    let p = look(&at).await;
    assert!(!super::super::flows::is_hdr(&p) && p.video().unwrap().bits() == 8, "{:?}", p.video());
}

/// A flow that runs another on every file in a folder, and on every line.
#[tokio::test]
async fn one_flow_runs_another() {
    let l = lab().await;
    for n in ["d/1.png", "d/2.png", "d/x/3.png"] {
        l.picture(n);
    }
    let mut each = chain(&[json!({"type": "input_folder"}), with("folder_iterator", json!({"folder": "{folder.FullName}", "flow": 2, "recursive": true, "only_files": "*.png"})), with("list_iterator", json!({"list": "a\nb", "flow": 3}))]);
    each.id = 1;
    let mut inner = chain(&[with("image_convert", json!({"image_format": "jpg"}))]);
    inner.id = 2;
    let mut line = chain(&[with("write_text", json!({"path": format!("{}/out.txt", l.media.display()), "text": "{item}{index} ", "append": true}))]);
    line.id = 3;
    let (r, log) = l.flows(&l.media.join("d"), &[each, inner, line], false).await;
    r.unwrap_or_else(|e| panic!("{e:#}\n{log}"));
    for n in ["d/1.jpg", "d/2.jpg", "d/x/3.jpg"] {
        assert!(l.media.join(n).exists(), "{n}\n{log}");
    }
    assert!(!l.media.join("d/1.png").exists());
    assert_eq!(std::fs::read_to_string(l.media.join("out.txt")).unwrap().split_whitespace().collect::<Vec<_>>(), ["a0", "b1"]);
}

/// What the boxes for other services send, to a server of our own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn messages_and_web() {
    use axum::{Router, body::Bytes, http::{HeaderMap, Method, Uri}};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let s2 = seen.clone();
    let answer = move |m: Method, u: Uri, h: HeaderMap, b: Bytes| async move {
        let key = ["x-gotify-key", "x-plex-token", "x-emby-token", "authorization"].iter().find_map(|k| h.get(*k)).map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
        s2.lock().unwrap().push(format!("{m} {u} [{key}] {}", String::from_utf8_lossy(&b).chars().take(300).collect::<String>()));
        match u.path() {
            "/library/sections" => r#"{"MediaContainer":{"Directory":[{"key":"3","Location":[{"path":"/plex/films"}]}]}}"#.to_string(),
            "/library/sections/3/all" => r#"{"MediaContainer":{"Metadata":[{"ratingKey":"77","Media":[{"Part":[{"file":"/plex/films/Film.mkv"}]}]}]}}"#.to_string(),
            "/page.html" => r#"<a href="files/one.txt">1</a><a href="two.zip">2</a>"#.to_string(),
            _ => "ok".to_string(),
        }
    };
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", web.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(web, Router::new().fallback(answer)).await });
    let l = lab().await;
    let film = l.film("Film.mkv");
    let plex = json!({"server": at, "token": "pt", "path_there": "/plex/films"});
    l.ok(
        &film,
        &[
            with("notification", json!({"text": "Done: {file.Name}"})),
            with("gotify", json!({"server": at, "token": "gt", "title": "T", "text": "Hi"})),
            with("discord", json!({"webhook": format!("{at}/hook"), "title": "T", "text": "@everyone"})),
            with("apprise", json!({"url": format!("{at}/notify"), "text": "Hi"})),
            with("web_request", json!({"url": format!("{at}/x"), "method": "POST", "body": "{\"a\": \"{file.NameNoExtension}\"}"})),
            with("jellyfin_updater", json!({"server": at, "token": "jt"})),
            with("plex_updater", plex.clone()),
            with("plex_analyze", plex),
            with("nextcloud_upload", json!({"server": at, "user": "me", "password": "pw", "remote_path": "A b/C"})),
        ],
    )
    .await;
    let all = seen.lock().unwrap().join("\n");
    for want in [
        "POST /message [gt]", "\"allowed_mentions\":{\"parse\":[]}", "POST /notify", "POST /x [] {\"a\": \"Film\"}", "POST /Library/Refresh [jt]",
        "GET /library/sections/3/refresh?path=%2Fplex%2Ffilms [pt]", "PUT /library/metadata/77/analyze [pt]", "MKCOL /remote.php/dav/files/me/A%20b ", "PUT /remote.php/dav/files/me/A%20b/C/Film.mkv [Basic",
    ] {
        assert!(all.contains(want), "{want} is missing in\n{all}");
    }
    let told: String = sqlx::query_scalar("SELECT text FROM activity WHERE level = 'alert'").fetch_one(&l.s.db).await.unwrap();
    assert_eq!(told, "Done: Film.mkv");
    // An address that becomes a file, and the links in it.
    let (_, to) = l.ok(Path::new(&format!("{at}/page.html")), &[json!({"type": "input_url"}), with("downloader", json!({"folder": l.media.join("down")})), with("html_link_parser", json!({"pattern": "*.zip"})), with("write_text", json!({"path": l.media.join("links.txt"), "text": "{Links}"}))]).await;
    assert_eq!(to, l.media.join("down/page.html"));
    assert_eq!(std::fs::read_to_string(l.media.join("links.txt")).unwrap().trim(), format!("{at}/two.zip"));
}

/// Flows made before don't come here at all, and are saved as they were.
#[test]
fn our_own_flows_stay_as_they_are() {
    let mut own = super::super::flows::defaults([1, 2, 3]);
    own.push(super::super::flows::hevc_dolby());
    assert!(own.iter().all(|f| !wanted(f, &own)));
    let g = own[3].graph();
    let again: Graph = serde_json::from_value(serde_json::to_value(&*g).unwrap()).unwrap();
    assert_eq!(*g, again);
    let mut f = own[3].clone();
    f.graph.nodes[1].kind = Kind::GotoFlow { flow: 9 };
    let mut other = chain(&[with("log", json!({}))]);
    other.id = 9;
    own.push(other);
    assert!(wanted(&f, &own), "a flow that goes on to one with new boxes");
}

#[test]
fn files_cannot_be_named_in_ffmpegs_settings() {
    use super::build::safe_args;
    let args = |t: &str| t.split(' ').map(String::from).collect::<Vec<_>>();
    for bad in ["-xerror ../data/x.db", "-xerror file:/data/x.mkv", "-vf mo'v'ie=x.mkv", "-vf mo\\vie=x.mkv", "-af ametadata=print:fi'l'e=x", "-map 0 out.mkv"] {
        assert!(safe_args(&args(bad)).is_err(), "{bad}");
    }
    for good in ["-map 0:a:0", "-force_key_frames expr:gte(t,n_forced*5)", "-crf 20 -preset slow", "-vf scale=1280:-2,setsar=1"] {
        safe_args(&args(good)).unwrap();
    }
}

#[test]
fn the_read_only_key_sees_no_passwords() {
    let mut f = chain(&[with("email", json!({"smtp": "mail.example", "password": "p1", "subject": "Hi"})), with("function", json!({"code": "p2"})), with("web_request", json!({"url": "https://x/?k=p3", "headers": "A: p4"}))]);
    super::hide_secrets(&mut f);
    let t = serde_json::to_string(&f).unwrap();
    assert!(["p1", "p2", "p3", "p4"].iter().all(|p| !t.contains(p)) && t.contains("Hi"), "{t}");
}
