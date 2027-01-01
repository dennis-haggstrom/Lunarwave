use std::path::{Path, PathBuf};
use std::process::Command;

use dolby_vision::rpu::extension_metadata::blocks::{ExtMetadataBlock, ExtMetadataBlockLevel1};
use dolby_vision::rpu::generate::GenerateConfig;

use super::*;

const FRAMES: usize = 72;

fn run(cmd: &str, args: &[&str]) {
    let out = Command::new(cmd).args(args).output().unwrap();
    assert!(matches!(out.status.code(), Some(0 | 1)), "{cmd}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

/// Data that says which picture it belongs to (its brightest spot is 2100 + n).
fn marked(n: usize, profile: u8) -> Vec<u8> {
    let mut rpu = DoviRpu::profile81_config(&GenerateConfig::default()).unwrap();
    let dm = rpu.vdr_dm_data.as_mut().unwrap();
    dm.replace_metadata_block(ExtMetadataBlock::Level1(ExtMetadataBlockLevel1::new(0, 2100 + n as u16, 1500))).unwrap();
    if profile == 7 {
        rpu.convert_with_mode(ConversionMode::ToMel).unwrap();
    }
    rpu.write_hevc_unspec62_nalu().unwrap()
}

fn mark_of(nal: &[u8]) -> (u8, usize) {
    let rpu = DoviRpu::parse_unspec62_nalu(nal).unwrap();
    match rpu.vdr_dm_data.as_ref().unwrap().get_block(1) {
        Some(ExtMetadataBlock::Level1(l)) => (rpu.dovi_profile, l.max_pq as usize - 2100),
        _ => panic!("no level 1"),
    }
}

/// A film with B-pictures, sound, a chapterless subtitle and Dolby Vision
/// data in every picture. Profile 7 also gets a (made-up) second layer.
pub(in crate::processing) fn film(dir: &Path, profile: u8) -> PathBuf {
    let (plain, bare, out) = (dir.join("plain.mkv"), dir.join("bare.hevc"), dir.join("film.mkv"));
    let srt = dir.join("s.srt");
    std::fs::write(&srt, "1\n00:00:00,500 --> 00:00:01,500\nHello\n").unwrap();
    run("ffmpeg", &[
        "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=24000/1001:d=3.003",
        "-f", "lavfi", "-i", "sine=d=3:r=48000", "-i", srt.to_str().unwrap(),
        "-map", "0", "-map", "1", "-map", "2", "-c:v", "libx265", "-preset", "fast", "-x265-params", "log-level=error:bframes=4",
        "-pix_fmt", "yuv420p10le", "-color_primaries", "bt2020", "-color_trc", "smpte2084", "-colorspace", "bt2020nc",
        // TrueHD needs -strict in ffmpeg's encoder.
        "-c:a", "truehd", "-strict", "-2", "-ac", "2", "-c:s", "srt", plain.to_str().unwrap(),
    ]);
    let mut shown = times(&plain, &|| false).unwrap();
    let order = ranks(&shown);
    shown.sort_by(f64::total_cmp);
    assert_eq!(order.len(), FRAMES);
    assert!(order.windows(2).any(|w| w[1] < w[0]), "the clip has no B-pictures");
    let mut w = std::fs::File::create(&bare).unwrap();
    let mut n = 0;
    pictures(&plain, MADE, &|| false, |units| {
        for u in units {
            w.write_all(u)?;
        }
        if profile == 7 {
            w.write_all(&[0, 0, 0, 1, ENHANCEMENT << 1, 1, 0x26, 0x01, 0xaf, 0x80])?;
        }
        w.write_all(&[0, 0, 0, 1])?;
        w.write_all(&marked(order[n], profile))?;
        n += 1;
        Ok(())
    })
    .unwrap();
    drop(w);
    merge(&bare, &plain, "24000/1001", &shown, &out, &|| false).unwrap();
    out
}

#[tokio::test]
#[ignore = "needs ffmpeg and mkvmerge"]
async fn every_picture_gets_its_own_data_back() {
    for profile in [8u8, 7] {
        let dir = tempfile::tempdir().unwrap();
        let src = film(dir.path(), profile);
        let p = crate::processing::probe::probe(src.to_str().unwrap()).await.unwrap();
        assert_eq!(p.video().unwrap().dolby_vision(), Some(profile as i64));

        let rpus = read(&src, &|| false).unwrap();
        let marks: Vec<_> = rpus.data.iter().map(|r| mark_of(r)).collect();
        assert_eq!(marks, (0..FRAMES).map(|n| (8, n)).collect::<Vec<_>>());

        // Another encoder, with another order of pictures.
        let made = dir.path().join("made.mkv");
        run("ffmpeg", &[
            "-loglevel", "error", "-y", "-i", src.to_str().unwrap(), "-map", "0", "-c", "copy", "-c:v", "libx265", "-preset", "fast",
            "-x265-params", "log-level=error:bframes=2:b-adapt=0", "-fps_mode", "passthrough", "-pix_fmt", "yuv420p10le", made.to_str().unwrap(),
        ]);
        let out = dir.path().join("out.mkv");
        put_back(&made, &rpus, "24000/1001", &out, &|| false).unwrap();

        let q = crate::processing::probe::probe(out.to_str().unwrap()).await.unwrap();
        assert_eq!(q.video().unwrap().dolby_vision(), Some(8));
        assert_eq!(q.video().unwrap().avg_frame_rate.as_deref(), Some("24000/1001"));
        assert!(q.audio()[0].is_codec("truehd"));
        assert_eq!(q.subtitles().len(), 1);
        let again = read(&out, &|| false).unwrap();
        assert_eq!(again.data, rpus.data);
        // The sound is the very same.
        let hash = |f: &Path| Command::new("ffmpeg").args(["-loglevel", "error", "-i"]).arg(f).args(["-map", "0:a", "-c", "copy", "-f", "md5", "-"]).output().unwrap().stdout;
        assert_eq!(hash(&src), hash(&out));
        // The commentary and subtitle fixes copy with ffmpeg: still there.
        let fixed = dir.path().join("fixed.mkv");
        run("ffmpeg", &["-loglevel", "error", "-y", "-i", out.to_str().unwrap(), "-map", "0:v", "-map", "0:a", "-c", "copy", "-f", "matroska", fixed.to_str().unwrap()]);
        let f = crate::processing::probe::probe(fixed.to_str().unwrap()).await.unwrap();
        assert_eq!(f.video().unwrap().dolby_vision(), Some(8));
        assert_eq!(read(&fixed, &|| false).unwrap().data, rpus.data);
        assert_eq!(hash(&fixed), hash(&src));
        // Nothing half-made is left behind.
        assert!(!made.with_extension("hevc").exists());

        // Pictures that couldn't be decoded, in the middle and at the start:
        // the others keep their own data and their times.
        // With ffmpeg's notes and, without them, by their times.
        for (lost, noted) in [("between(n,20,22)+eq(n,50)", true), ("lt(n,2)+eq(n,40)", true), ("between(n,20,22)+eq(n,50)", false), ("lt(n,2)+eq(n,40)", false)] {
            let made = dir.path().join("lost.mkv");
            let note = note_pictures(&made);
            run("ffmpeg", &[
                "-loglevel", "error", "-y", "-i", src.to_str().unwrap(), "-map", "0", "-c", "copy", "-c:v", "libx265", "-preset", "fast",
                "-vf", &format!("select='not({lost})'"), "-x265-params", "log-level=error:bframes=2:b-adapt=0", "-fps_mode", "passthrough",
                "-pix_fmt", "yuv420p10le", &note[0], &note[1], &note[2], &note[3], made.to_str().unwrap(),
            ]);
            assert!(notes(&made).exists());
            if !noted {
                std::fs::remove_file(notes(&made)).unwrap();
            }
            let (gone, unknown) = put_back(&made, &rpus, "24000/1001", &out, &|| false).unwrap();
            assert!(gone >= 3);
            assert_eq!(unknown.is_none(), noted, "{unknown:?}");
            assert!(!notes(&made).exists());
            let again = read(&out, &|| false).unwrap();
            assert!(again.len() < FRAMES);
            for (d, t) in again.data.iter().zip(&again.times) {
                assert_eq!(mark_of(d).1, (t * 24000.0 / 1001.0).round() as usize, "{lost}");
            }
            assert_eq!(hash(&src), hash(&out));
            let q = crate::processing::probe::probe(out.to_str().unwrap()).await.unwrap();
            assert_eq!(q.video().unwrap().avg_frame_rate.as_deref(), Some("24000/1001"), "{lost}");
        }

        // Data of another film (one picture short) is refused.
        let short = Rpus { data: rpus.data[1..].to_vec(), times: rpus.times[1..].to_vec(), start: 0.0 };
        assert!(put_back(&made, &short, "24000/1001", &out, &|| false).is_err());
        assert!(!out.exists());
        // Stop stops.
        assert!(read(&src, &|| true).err().unwrap().to_string().contains(STOPPED));
    }
}

/// Harry Potter and the Half-Blood Prince: an "end of sequence" mark of one
/// byte instead of two after the last picture.
#[test]
#[ignore = "needs ffmpeg and mkvmerge"]
fn a_mark_cut_short_after_the_last_picture() {
    let dir = tempfile::tempdir().unwrap();
    let src = film(dir.path(), 8);
    let whole = read(&src, &|| false).unwrap();
    // One more unit of ten bytes after the last picture...
    let (bare, broken) = (dir.path().join("bare.hevc"), dir.path().join("broken.mkv"));
    let unit = [63 << 1, 1, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8];
    let mut w = std::fs::OpenOptions::new().append(true).open(&bare).unwrap();
    w.write_all(&[0, 0, 0, 1]).unwrap();
    w.write_all(&unit).unwrap();
    drop(w);
    merge(&bare, &src, "24000/1001", &whole.times, &broken, &|| false).unwrap();
    // ...becomes one of five and the mark.
    let mut file = std::fs::read(&broken).unwrap();
    let at = file.windows(10).rposition(|w| w == unit).expect("the extra unit");
    assert_eq!(file[at - 4..at], [0, 0, 0, 10]);
    file[at - 1] = 5;
    file[at + 5..at + 10].copy_from_slice(&[0, 0, 0, 1, 36 << 1]);
    std::fs::write(&broken, file).unwrap();

    let count = |filters| {
        let mut n = 0;
        pictures(&broken, filters, &|| false, |_| {
            n += 1;
            Ok(())
        })
        .unwrap();
        n
    };
    assert_eq!(count(MADE), FRAMES - 1, "ffmpeg no longer drops the picture");
    assert_eq!(count(SOURCE), FRAMES);
    assert_eq!(read(&broken, &|| false).unwrap().data, whole.data);
}

/// Avengers: Age of Ultron has two delimiters before each picture but the
/// first. They don't make two pictures of it.
#[test]
#[ignore = "needs ffmpeg and mkvmerge"]
fn two_delimiters_before_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let src = film(dir.path(), 8);
    let whole = read(&src, &|| false).unwrap();
    let (once, twice, out) = (dir.path().join("bare.hevc"), dir.path().join("twice.hevc"), dir.path().join("twice.mkv"));
    let aud = [0, 0, 0, 1, DELIMITER << 1, 1, 0x50];
    let mut w = std::fs::File::create(&twice).unwrap();
    let mut n = 0;
    let mut s = Splitter::default();
    let mut each = |units: &[&[u8]]| {
        for u in units {
            if n > 0 && kind(u) == Some(DELIMITER) {
                w.write_all(&aud)?;
            }
            w.write_all(u)?;
        }
        n += 1;
        Ok(())
    };
    s.add(&std::fs::read(once).unwrap(), &mut each).unwrap();
    s.end(&mut each).unwrap();
    merge(&twice, &src, "24000/1001", &whole.times, &out, &|| false).unwrap();
    let double = [0, 0, 0, 3, DELIMITER << 1, 1];
    let file = std::fs::read(&out).unwrap();
    let pairs = file.windows(13).filter(|w| w[..6] == double && w[7..] == double).count();
    assert_eq!(pairs, FRAMES - 1, "mkvmerge took the second delimiters away");
    assert_eq!(read(&out, &|| false).unwrap().data, whole.data);
}

#[test]
fn cuts_a_stream_into_pictures_wherever_the_chunks_end() {
    let aud = [0, 0, 0, 1, DELIMITER << 1, 1, 0x50];
    let slice = [0, 0, 1, 2, 1, 9, 9, 3, 7, 0, 5];
    // The second picture has two delimiters.
    let stream = [&aud[..], &slice, &slice, &aud, &aud, &slice].concat();
    for size in 1..stream.len() {
        let mut got = Vec::new();
        let mut each = |u: &[&[u8]]| {
            got.push(u.iter().map(|x| kind(x).unwrap()).collect::<Vec<_>>());
            Ok(())
        };
        let mut s = Splitter::default();
        for c in stream.chunks(size) {
            s.add(c, &mut each).unwrap();
        }
        s.end(&mut each).unwrap();
        assert_eq!(got, vec![vec![DELIMITER, 1, 1], vec![DELIMITER, DELIMITER, 1]], "chunks of {size}");
    }
}

#[test]
fn only_a_few_pictures_may_be_missing() {
    let f = 1.0 / 24.0;
    let film: Vec<f64> = (0..5000).map(|n| n as f64 * f).collect();
    let without = |lost: std::ops::Range<usize>, shift: f64| -> Vec<f64> { film.iter().enumerate().filter(|(n, _)| !lost.contains(n)).map(|(_, t)| t + shift).collect() };
    let of = |lost: std::ops::Range<usize>| -> Vec<usize> { (0..5000).filter(|n| !lost.contains(n)).collect() };
    assert_eq!(whose(&film, 0.0, &film, f).unwrap(), of(0..0));
    assert_eq!(whose(&film, 0.0, &without(100..109, 0.0), f).unwrap(), of(100..109));
    // The new file starts counting later, or the first pictures are gone.
    assert_eq!(whose(&film, 0.0, &without(100..109, 0.5), f).unwrap(), of(100..109));
    assert_eq!(whose(&film, 0.0, &without(0..3, 0.0), f).unwrap(), of(0..3));
    assert_eq!(whose(&film, 0.0, &without(4990..5000, 0.0), f).unwrap(), of(4990..5000));
    assert!(whose(&film, 0.0, &without(100..200, 0.0), f).is_err());
    assert!(whose(&film[1..], 0.0, &film, f).is_err());
    let odd: Vec<f64> = without(100..109, 0.0).iter().map(|t| t * 1.001).collect();
    assert!(whose(&film, 0.0, &odd, f).is_err());
}

/// As the encoder writes them: rounded to whole pictures.
fn rounded(times: &[f64], frame: f64) -> Vec<f64> {
    times.iter().map(|t| ((t / frame).round() * frame * 1000.0).round() / 1000.0).collect()
}

#[test]
fn a_joined_film_whose_times_jump_by_part_of_a_picture() {
    let f = 1001.0 / 24000.0;
    // The Fellowship of the Ring failed: pictures lost at joins, after which
    // the times are up to half a picture beside the encoder's.
    for jump in [0.1, 0.3, 0.45, 0.5, 0.55, 0.7, 0.9, 1.4] {
        for lost in [vec![2001..2004, 5001..5004, 7001..7004], vec![2000..2001, 2003..2004, 7990..7993]] {
            let mut t = 0.0;
            let film: Vec<f64> = (0..8000)
                .map(|n| {
                    if n > 0 {
                        t += if [2000, 5000, 7000].contains(&n) { f * (1.0 + jump) } else { f };
                    }
                    (t * 1000.0f64).round() / 1000.0
                })
                .collect();
            let kept: Vec<usize> = (0..8000).filter(|n| !lost.iter().any(|l| l.contains(n))).collect();
            let shown: Vec<f64> = kept.iter().map(|n| film[*n]).collect();
            for made in [shown.clone(), rounded(&shown, f)] {
                let got = whose(&film, 0.0, &made, f).unwrap();
                let wrong = got.iter().zip(&kept).filter(|(a, b)| a != b).count();
                // At exactly half a picture the few right at a join are a
                // toss-up, never the stretch after it.
                assert!(wrong <= if jump == 0.5 { 6 } else { 0 }, "jump {jump}, lost {lost:?}: {wrong}");
            }
        }
    }
}

#[test]
fn a_whole_film_is_lined_up_quickly() {
    let f = 1001.0 / 24000.0;
    let film: Vec<f64> = (0..330_000).map(|n| (n as f64 * f * 1000.0).round() / 1000.0).collect();
    let lost = |n: usize| n % 3000 < 3 && n < 300_000 && n % 2 == 0;
    let made: Vec<f64> = film.iter().enumerate().filter(|(n, _)| !lost(*n)).map(|(_, t)| *t).collect();
    let at = std::time::Instant::now();
    let got = whose(&film, 0.0, &rounded(&made, f), f).unwrap();
    assert_eq!(got, (0..330_000).filter(|n| !lost(*n)).collect::<Vec<_>>());
    assert!(at.elapsed().as_secs() < 30, "{:?}", at.elapsed());
}

#[test]
fn ffmpegs_notes_say_which_pictures_are_left() {
    // At a join two pictures lie at one time, and later the times jump.
    let film = [0.0, 0.042, 0.083, 0.125, 0.125, 0.167, 0.23, 0.271];
    let notes = "0 1/1000 0\n42 1/1000 1\n125 1/1000 3\n125 1/1000 3\n230 1/1000 6\n271 1/1000 7\n";
    assert_eq!(noted(notes, &film, 0.0, 6).unwrap(), (vec![0, 1, 3, 4, 6, 7], 0.0));
    // A film that starts later: ffmpeg starts at 0.
    let later = film.map(|t| t + 5.0);
    assert_eq!(noted(notes, &later, 5.0, 6).unwrap(), (vec![0, 1, 3, 4, 6, 7], -5.0));
    // The Fellowship of the Ring: the sound starts before the picture, and
    // neither at 0. Also with the first picture lost.
    let apart = film.map(|t| t + 0.063);
    let without = |lost: usize| film.iter().enumerate().filter(|(n, _)| ![lost, 5].contains(n)).map(|(n, t)| format!("{} 1/1000 {n}\n", ((t + 0.056) * 1000.0).round())).collect::<String>();
    for (lost, left, start) in [(2, [0, 1, 3, 4, 6, 7], 0.007), (0, [1, 2, 3, 4, 6, 7], 0.007), (2, [0, 1, 3, 4, 6, 7], 0.0)] {
        let (at, shift) = noted(&without(lost), &apart, start, 6).unwrap();
        assert_eq!(at, left);
        assert!((shift + 0.007).abs() < 1e-6, "{shift}");
    }
    // Not the same number, a time the film doesn't have, no times at all.
    assert!(noted(notes, &film, 0.0, 7).is_err());
    assert!(noted("0 1/1000 0\n60 1/1000 1\n", &film, 0.0, 2).is_err());
    assert!(noted("9223372036854775807 1/1000 0\n", &film, 0.0, 1).is_err());
    assert!(noted("", &film, 0.0, 0).is_err());
}
