use std::path::PathBuf;

use super::super::flows::{self, Flow, Kind};
use super::*;
use crate::Config;

const SHAPE: Shape = Shape { w: 640, h: 360 };

/// A soft scene with grain (0 to 1 of it), its fine grain kept at `left`, and
/// colour patches `off` steps beside the right ones.
fn picture(left: f32, off: f32) -> Picture {
    let mut seed = 7u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as f32 / 65535.0 * 10.0 - 5.0
    };
    let planes = [0, 1, 2].map(|n| {
        let s = SHAPE.plane(n);
        let px = (0..s.w * s.h)
            .map(|i| {
                let (x, y) = (i % s.w, i / s.w);
                let patch = if n > 0 && (x / 8 + y / 8) % 2 == 0 { off } else { -off };
                300.0 + 60.0 * (x as f32 / 90.0).sin() + noise() * left + if n > 0 { patch } else { 0.0 }
            })
            .collect();
        (s, px)
    });
    Picture { planes }
}

#[test]
fn lost_grain_and_patches_of_colour_count() {
    let o = Original::of(&picture(1.0, 0.0));
    let same = o.worth(&picture(1.0, 0.0));
    assert_eq!((same.grain, same.colour), (100.0, 100.0));
    let smooth = o.worth(&picture(0.4, 0.0));
    assert!((40.0..60.0).contains(&smooth.grain) && smooth.colour > 75.0, "{smooth:?}");
    let patches = o.worth(&picture(1.0, 0.75));
    assert!(patches.grain > 99.0 && (45.0..55.0).contains(&patches.colour), "{patches:?}");
    // A film without grain has none to lose.
    let clean = Original::of(&picture(0.05, 0.0));
    assert!(clean.worth(&picture(0.0, 0.0)).score() > 75.0);
}

#[test]
fn the_same_picture_is_found_again() {
    let o = Original::of(&picture(1.0, 0.0));
    let mut other = picture(1.0, 0.0);
    other.planes[0].1.iter_mut().for_each(|p| *p += 200.0);
    assert!(o.find(std::slice::from_ref(&other)).is_none());
    let among = [other, picture(0.5, 0.0)];
    assert!(std::ptr::eq(o.find(&among).unwrap(), &among[1]));
}

#[test]
fn the_smallest_good_one_is_found() {
    // What each quality is worth here: 14 is the first good one at 60.
    let run = |limit: f64, finest: u32| {
        let mut s = Search::new(finest);
        let mut tried = Vec::new();
        while let Some(q) = s.next() {
            let score = 60.0 + f64::from(14 - q as i32) * 3.0;
            s.was(score >= limit);
            tried.push(Tried { quality: q, score, kbps: 0.0 });
        }
        assert!(tried.len() <= 3, "{tried:?}");
        pick(&tried, limit).unwrap().quality
    };
    assert_eq!(run(60.0, 10), 14);
    assert_eq!(run(0.0, 10), 22);
    // Nothing is good enough: the best that may be used.
    assert_eq!(run(99.0, 10), 10);
    assert_eq!(run(99.0, 15), 15);
    // As good to the eye: the smaller film.
    let t = |quality, score| Tried { quality, score, kbps: 0.0 };
    assert_eq!(pick(&[t(16, 40.0), t(12, 48.2), t(10, 48.6)], 60.0).unwrap().quality, 12);
    assert!(pick(&[], 60.0).is_none());
}

#[test]
fn clips_are_from_the_whole_film_and_its_hard_places() {
    let mut seen: Vec<Seen> = (0..40).map(|i| Seen { at: f64::from(i) * 100.0, light: 300.0, grain: 1.0 }).collect();
    seen[5].light = 64.0; // black
    seen[7].light = 90.0;
    seen[21].grain = 9.0;
    let at = spots(&seen, 8);
    assert_eq!(at.len(), 8);
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
    assert!(at.contains(&700.0) && at.contains(&2100.0) && !at.contains(&500.0), "{at:?}");
    assert!(at.iter().any(|t| *t > 2500.0));
    assert_eq!(spots(&seen[..2], 8).len(), 2);
    // Short films have fewer places.
    assert_eq!(places(5.0, 40).len(), 1);
    assert_eq!(places(7200.0, 40).len(), 40);
}

#[test]
fn black_bars_are_left_out() {
    let mut rows = vec![64.0; 2160];
    rows[280..1880].fill(300.0);
    let (top, end) = picture_rows(&rows);
    assert!(top >= 280 && end <= 1880 && end - top > 1500 && top % 16 == 0 && end % 16 == 0, "{top} {end}");
    assert_eq!(picture_rows(&vec![64.0; 1080]), (0, 1080));
    assert_eq!(picture_rows(&vec![200.0; 1080]), (0, 1080));
}

// ---------- whole films ----------

struct Lab {
    s: AppState,
    media: PathBuf,
    bin: PathBuf,
    _dir: tempfile::TempDir,
}

async fn lab() -> Lab {
    let dir = tempfile::tempdir().unwrap();
    let (media, bin) = (dir.path().join("media"), dir.path().join("bin"));
    std::fs::create_dir_all(&media).unwrap();
    let mut c = Config::from_env();
    c.data_dir = dir.path().join("data");
    c.movie_dirs = vec![media.clone()];
    c.show_dirs = vec![];
    c.recycle_dir = Some(bin.clone());
    Lab { s: AppState::new(c).await.unwrap(), media, bin, _dir: dir }
}

impl Lab {
    /// Ten seconds in 10-bit, grainy or clean.
    fn film(&self, name: &str, grainy: bool) -> PathBuf {
        let to = self.media.join(name);
        let look = format!("hue=s=0.2,gblur=6{},format=yuv420p10le", if grainy { ",noise=c0s=5:c0f=t:c1s=1:c1f=t:c2s=1:c2f=t" } else { "" });
        let o = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=384x216:r=24:d=10", "-f", "lavfi", "-i", "sine=d=10:r=48000"])
            .args(["-vf", &look, "-c:v", "libx264", "-preset", "ultrafast", "-qp", "4", "-pix_fmt", "yuv420p10le", "-c:a", "ac3"])
            .arg(&to)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        to
    }

    /// Runs the flow on it, with this limit, on the processor. Gives how the
    /// job ended, its note and its log.
    async fn convert(&self, film: &Path, limit: u32, boxes: bool) -> (String, String, String) {
        let mut f = flows::hevc_tested();
        for n in &mut f.graph.nodes {
            if let Kind::VideoHevc { encoder, keep, max_kbps, .. } = &mut n.kind {
                // Without a graphics card the first ones fail, and it goes on.
                *encoder = if limit == 100 && !boxes { "qsv" } else { "cpu" }.into();
                *keep = Some(limit);
                *max_kbps = 60000;
            }
        }
        if boxes {
            // A box from the catalog sends it the other way.
            let end = f.graph.nodes.len() - 1;
            f.graph.nodes[end].kind = serde_json::from_value(serde_json::json!({"type": "replace_original"})).unwrap();
        }
        let db = &self.s.db;
        let flow = sqlx::query("INSERT INTO flows (name, steps, graph, updated_at) VALUES ('t', '[]', ?, '')").bind(serde_json::to_string(&f.graph).unwrap()).execute(db).await.unwrap().last_insert_rowid();
        let id = sqlx::query("INSERT INTO jobs (path, action, flow_id, status, created_at) VALUES (?, 'flow', ?, 'queued', '2026-12-30T00:00:00Z')")
            .bind(film.to_string_lossy())
            .bind(flow)
            .execute(db)
            .await
            .unwrap()
            .last_insert_rowid();
        crate::processing::run_job(&self.s, id).await;
        sqlx::query_as("SELECT status, note, log FROM jobs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    async fn count(&self, q: &str) -> i64 {
        sqlx::query_scalar(q).fetch_one(&self.s.db).await.unwrap()
    }

    fn binned(&self) -> usize {
        std::fs::read_dir(&self.bin).map_or(0, |d| d.count())
    }
}

/// The quality in the note: "quality 14 by test".
fn quality(note: &str) -> u32 {
    assert!(!note.contains("not tested"), "{note}");
    note.split("quality ").nth(1).and_then(|n| n.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{note}"))
}

#[tokio::test]
async fn a_grainy_film_gets_more_than_a_clean_one() {
    let l = lab().await;
    let (clean, grainy) = (l.film("clean.mkv", false), l.film("grainy.mkv", true));
    let (a, b) = tokio::join!(l.convert(&clean, 45, false), l.convert(&grainy, 45, false));
    assert_eq!((a.0.as_str(), b.0.as_str()), ("done", "done"), "{}\n{}", a.2, b.2);
    assert!(quality(&a.1) > quality(&b.1), "{}\n{}\n{}", a.1, b.1, b.2);
    // Both are good enough: their originals may go when the new ones are ready.
    assert!(b.2.contains("The finished film looks"), "{}", b.2);
    assert_eq!((l.binned(), l.count("SELECT COUNT(*) FROM originals").await), (2, 2), "{}\n{}", a.2, b.2);
    // Nothing is left behind, and it is never converted again.
    assert_eq!(std::fs::read_dir(&l.media).unwrap().count(), 2);
    let p = crate::processing::probe::probe(&grainy.to_string_lossy()).await.unwrap();
    let f = flows::hevc_tested();
    assert_eq!(flows::plan(&f, std::slice::from_ref(&f), &p).video, VideoOut::Copy);
}

#[tokio::test]
async fn a_film_that_falls_short_is_converted_and_keeps_its_original() {
    let l = lab().await;
    for (n, boxes) in [("one.mkv", false), ("two.mkv", true)] {
        let film = l.film(n, true);
        let (status, note, log) = l.convert(&film, 100, boxes).await;
        assert_eq!(status, "done", "{log}");
        assert_eq!(log.contains("Trying again with the CPU encoder"), !boxes, "{log}");
        // The best one there is, never the picture as it was.
        assert!(quality(&note) <= 12, "{note}\n{log}");
        let p = crate::processing::probe::probe(&film.to_string_lossy()).await.unwrap();
        assert!(p.video().unwrap().is_codec("hevc"));
        assert!(log.contains("It stays there: the picture reached"), "{log}");
    }
    assert_eq!((l.binned(), l.count("SELECT COUNT(*) FROM originals").await), (2, 0));
    assert_eq!(l.count("SELECT COUNT(*) FROM activity WHERE level = 'alert' AND text LIKE 'The original of %stays in the recycle bin, because the picture reached%'").await, 2);
}

#[tokio::test]
async fn without_a_recycle_bin_the_original_is_not_replaced() {
    let mut l = lab().await;
    let mut c = (*l.s.config).clone();
    c.recycle_dir = None;
    l.s.config = std::sync::Arc::new(c);
    let film = l.film("one.mkv", true);
    let before = std::fs::read(&film).unwrap();
    let (status, note, log) = l.convert(&film, 100, false).await;
    assert_eq!(status, "failed", "{log}");
    assert!(note.contains(NOT_GOOD), "{note}");
    assert!(std::fs::read(&film).unwrap() == before && std::fs::read_dir(&l.media).unwrap().count() == 1);
}

#[test]
fn the_flow_with_a_test_leaves_small_and_converted_films() {
    let f = flows::hevc_tested();
    let run = |kbps: u64, mark: bool| {
        let mut p: Probe = serde_json::from_value(serde_json::json!({"streams": [{"index": 0, "codec_type": "video", "codec_name": "hevc", "width": 3840, "height": 2160, "bit_rate": (kbps * 1000).to_string()}]})).unwrap();
        if mark {
            p.format.tags.insert(flows::PICTURE_MARK.into(), "1".into());
        }
        flows::plan(&f, std::slice::from_ref(&f), &p).video
    };
    assert_eq!(run(28000, false), VideoOut::Copy);
    assert_eq!(run(44000, true), VideoOut::Copy);
    assert!(matches!(run(44000, false), VideoOut::Hevc { keep: Some(50), quality: Some(10), kbps: 40000, .. }));
}

#[tokio::test]
async fn the_flow_is_added_once() {
    let l = lab().await;
    let there = async || l.count("SELECT COUNT(*) FROM flows WHERE name = 'Convert to HEVC, protect the picture'").await;
    crate::processing::add_tested_flow(&l.s.db).await.unwrap();
    assert_eq!(there().await, 1);
    // Taken out by the Admin, it stays out.
    sqlx::query("DELETE FROM flows").execute(&l.s.db).await.unwrap();
    crate::processing::add_tested_flow(&l.s.db).await.unwrap();
    assert_eq!(there().await, 0);
}

#[tokio::test]
#[ignore = "needs ffmpeg and mkvmerge"]
async fn dolby_vision_and_the_mark_survive() {
    let l = lab().await;
    let d = tempfile::tempdir().unwrap();
    let film = l.media.join("dolby.mkv");
    std::fs::copy(crate::processing::dolby::tests::film(d.path(), 8), &film).unwrap();
    // Its bitrate is under the ceiling's three quarters, as a web release's
    // is: say that it is higher.
    let mut p = crate::processing::probe::probe(&film.to_string_lossy()).await.unwrap();
    for limit in [1, 100] {
        let v = p.streams.iter_mut().find(|s| s.codec_type.as_deref() == Some("video")).unwrap();
        v.bit_rate = Some("70000000".into());
        let mut plan = flows::plan(&flows::hevc_tested(), &[], &p);
        plan.video.set_encoder("cpu");
        if let VideoOut::Hevc { keep, dolby, .. } = &mut plan.video {
            assert!(*dolby);
            *keep = Some(limit);
        }
        let mut log = Log(String::new());
        settle(&l.s, 1, &film, &p, &mut plan, &mut log).await.unwrap();
        assert!(log.0.contains(if limit == 1 { "smallest film that looks good" } else { "No quality reaches" }), "{}", log.0);
        let job = super::super::Job { id: 1, path: film.to_string_lossy().into(), action: "flow".into(), flow_id: None, library: None };
        let src = std::fs::read(&film).unwrap();
        crate::processing::convert(&l.s, &job, &p, &plan, &mut log).await.unwrap_or_else(|e| panic!("{e:#}\n{}", log.0));
        assert!(log.0.contains("The finished film looks"), "{}", log.0);
        let new = crate::processing::probe::probe(&film.to_string_lossy()).await.unwrap();
        assert_eq!(new.video().unwrap().dolby_vision(), Some(8));
        assert!(new.format.tags.keys().any(|k| k == flows::PICTURE_MARK), "{:?}", new.format.tags);
        std::fs::write(&film, src).unwrap();
        p = crate::processing::probe::probe(&film.to_string_lossy()).await.unwrap();
    }
}
