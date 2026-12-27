//! Tools for films that work on the whole file, and the encoder that looks
//! for the smallest size that still looks the same.

use std::path::Path;

use anyhow::{Context, bail, ensure};

use super::super::run_ffmpeg;
use super::audio::own_file;
use super::build::{Encode, Match, Picture, Sort, clock, has_filter, is_h26, model, safe_args};
use super::files::{Go, Set};
use super::{script, text};

/// Whether an encoder really works here: it makes a few pictures with it.
pub async fn encoder_works(name: &str, device: &str) -> bool {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
        return false;
    }
    let va = format!("vaapi=va:{device}");
    let (before, end): (Vec<&str>, &str) = if name.ends_with("_qsv") {
        (vec!["-init_hw_device", &va, "-init_hw_device", "qsv=qs@va", "-filter_hw_device", "qs"], "format=nv12,hwupload=extra_hw_frames=64")
    } else if name.ends_with("_vaapi") {
        (vec!["-init_hw_device", &va, "-filter_hw_device", "va"], "format=nv12,hwupload")
    } else {
        (vec![], "format=yuv420p")
    };
    let out = crate::subfix::ffmpeg()
        .args(["-nostdin", "-v", "error"])
        .args(before)
        .args(["-f", "lavfi", "-i", "testsrc=s=640x360:d=0.4", "-vf", end, "-c:v", name, "-f", "null", "-"])
        .kill_on_drop(true)
        .output();
    matches!(tokio::time::timeout(std::time::Duration::from_secs(30), out).await, Ok(Ok(o)) if o.status.success())
}

/// Where the adverts are, as Comskip finds them.
pub(super) async fn adverts(b: &mut Set<'_, '_>) -> anyhow::Result<Vec<(f64, f64)>> {
    let d = std::env::temp_dir().join(format!("lunarwave-comskip-{}", crate::unique()));
    tokio::fs::create_dir_all(&d).await?;
    let ini = d.join("comskip.ini");
    // 111: black pictures, logo, scene changes, shapes and silence together.
    tokio::fs::write(&ini, "detect_method=111\noutput_edl=1\noutput_default=0\nthread_count=2\n").await?;
    let args = [format!("--ini={}", ini.display()), format!("--output={}", d.display()), "--output-filename=ads".into(), b.r.work.display().to_string()];
    // It answers 1 when there are no adverts.
    let ran = script::tool_codes("comskip", &args, 6 * 3600, b.r, &[0, 1]).await;
    let edl = tokio::fs::read_to_string(d.join("ads.edl")).await.unwrap_or_default();
    let _ = tokio::fs::remove_dir_all(&d).await;
    ran?;
    Ok(edl
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.parse::<f64>().ok()?, w.next()?.parse::<f64>().ok()?))
        })
        .filter(|(a, z)| z > a)
        .collect())
}

/// Video encode optimized: tries a few pieces at different qualities and
/// takes the worst quality that is still like enough.
pub(super) async fn optimized(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let manual = b.m.kind.ends_with("manual");
    let p = b.r.probe.clone().context("there is no picture")?;
    let v = p.video().context("there is no picture")?.clone();
    ensure!(v.dolby_vision().is_none_or(|n| n != 5), "Dolby Vision profile 5 can't be encoded again with the right colours");
    let (codec, name) = (b.text("video_codec"), b.text("v_codec"));
    let mut args = text::words(&b.text("parameters"));
    safe_args(&args)?;
    let mut e = if manual {
        ensure!(!name.is_empty(), "write the encoder's name, such as hevc_qsv");
        let (c, x) = match name.as_str() {
            "libx265" => ("hevc", "cpu"),
            "libx264" => ("h264", "cpu"),
            "libsvtav1" => ("av1", "cpu"),
            "libvpx-vp9" => ("vp9", "cpu"),
            n => n.split_once('_').context("write the encoder's name, such as hevc_qsv or libx265")?,
        };
        Encode { codec: c.into(), ten: v.bits() > 8, encoder: x.into(), quality: None, kbps: None, speed: "medium".into(), args: std::mem::take(&mut args) }
    } else {
        let (c, ten) = codec.strip_suffix("10").map_or((codec.as_str(), false), |c| (c, true));
        Encode { codec: c.into(), ten, encoder: super::build::encoder(b.r, &b.text("encoder_any")), quality: None, kbps: None, speed: b.text("speed"), args }
    };
    let want = b.num("likeness").unwrap_or(95.0).clamp(50.0, 99.9);
    let most = b.num("max_size").unwrap_or(80.0).clamp(5.0, 200.0);
    let long = p.duration().unwrap_or(0.0);
    let n = b.int("samples", 4).clamp(1, 12);
    let words = |q: f64, part: f64| format!("video {} → {}{} at quality {q}, about {part:.0}% of the size", v.codec_name.as_deref().unwrap_or("?"), e.codec.to_uppercase(), if e.ten { " 10-bit" } else { "" });
    if b.r.dry {
        b.r.log.line("The pieces are tried when the flow runs.");
        let w = format!("find the smallest quality that is {want}% like the original, at most {most}% of its size");
        model(b.r)?.picture = Picture::Encode(Encode { quality: Some(24.0), ..e });
        return b.did(w);
    }
    // VMAF is made for this; without it, SSIM on the same scale: 95 is 0.98.
    let vmaf = has_filter("filters", "libvmaf").await;
    let path = b.r.work.to_string_lossy().to_string();
    let len = 4.0f64.min(long.max(1.0));
    let places: Vec<f64> = (0..n).map(|i| (long - len).max(0.0) * (f64::from(i) + 0.5) / f64::from(n)).collect();
    let mut cuts = Vec::new();
    for at in &places {
        // The pieces as they are, without loss, to compare with.
        let f = b.r.fresh_named("piece.mkv").await?;
        let a = ["-ss", &format!("{at:.2}"), "-i", &path, "-map", &format!("0:{}", v.index), "-t", &format!("{len}"), "-c:v", "ffv1", "-an", "-y", &f.to_string_lossy()].map(String::from);
        let o = crate::subfix::ffmpeg().args(["-nostdin", "-v", "error"]).args(&a).kill_on_drop(true).output().await?;
        ensure!(o.status.success(), "ffmpeg: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("no message"));
        cuts.push(f);
    }
    let (mut low, mut high) = (14i32, 40i32);
    let mut best: Option<(i32, f64)> = None;
    while low <= high {
        b.r.stopped()?;
        let q = (low + high) / 2;
        e.quality = Some(f64::from(q));
        let (mut worst, mut bytes) = (100.0f64, 0u64);
        for c in &cuts {
            let (like, size) = try_piece(b, c, &e, vmaf).await?;
            worst = worst.min(like);
            bytes += size;
        }
        let kbps = bytes as f64 * 8.0 / 1000.0 / (len * cuts.len() as f64);
        b.r.log.line(format!("Quality {q}: {worst:.1}% like the original, {kbps:.0} kbit/s"));
        super::super::set_live(b.r.s, b.r.job.id, |l| l.step = format!("Trying quality {q}")).await;
        if worst >= want {
            best = Some((q, kbps));
            low = q + 1;
        } else {
            high = q - 1;
        }
    }
    for c in &cuts {
        let _ = tokio::fs::remove_file(c).await;
    }
    let now = f64::from(p.video_kbps().unwrap_or(0));
    let Some((q, kbps)) = best else {
        b.r.log.line("No quality tried was like enough, so the video stays as it is.");
        return Ok(Go::Out(1));
    };
    let part = if now > 0.0 { kbps * 100.0 / now } else { 100.0 };
    b.r.vars.set("OptimizedValue", q);
    b.r.vars.set("OptimizedEstimate", (kbps * 125.0 * long) as u64);
    b.r.vars.set("OptimizedEstimatePerHour", (kbps * 125.0 * 3600.0) as u64);
    if part > most {
        b.r.log.line(format!("It would be {part:.0}% of the size, so the video stays as it is."));
        return Ok(Go::Out(1));
    }
    let what = words(f64::from(q), part);
    e.quality = Some(f64::from(q));
    let _ = is_h26;
    model(b.r)?.picture = Picture::Encode(e);
    b.did(what)
}

/// How like the original an encoded piece is (0-100), and how big it became.
async fn try_piece(b: &mut Set<'_, '_>, piece: &Path, e: &Encode, vmaf: bool) -> anyhow::Result<(f64, u64)> {
    let out = b.r.fresh_named("try.mkv").await?;
    let p = super::super::probe::probe(&piece.to_string_lossy()).await?;
    let mut m = super::build::Model::new(piece.to_string_lossy().into(), &p, "mkv".into());
    (m.picture, m.unmarked, m.attachments) = (Picture::Encode(e.clone()), true, false);
    let mut args = super::build::command(&m, &p, &b.r.device, &out, false)?;
    args.push(out.to_string_lossy().into());
    let o = crate::subfix::ffmpeg().args(&args).kill_on_drop(true).output().await?;
    ensure!(o.status.success(), "the encoder {} doesn't work here: {}", e.encoder, String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("no message"));
    let size = tokio::fs::metadata(&out).await?.len();
    let f = if vmaf { "[0:v]format=yuv420p10le[a];[1:v]format=yuv420p10le[b];[a][b]libvmaf=n_threads=4" } else { "[0:v]format=yuv420p10le[a];[1:v]format=yuv420p10le[b];[a][b]ssim" };
    let said = super::build::measure(&["-i", &out.to_string_lossy(), "-i", &piece.to_string_lossy(), "-lavfi", f].map(String::from)).await?;
    let _ = tokio::fs::remove_file(&out).await;
    let find = regex::Regex::new(if vmaf { r"VMAF score: ([\d.]+)" } else { r"All:([\d.]+)" }).expect("a pattern");
    let n: f64 = find.captures_iter(&said).last().context("the likeness couldn't be measured")?[1].parse()?;
    Ok((if vmaf { n } else { (100.0 - (1.0 - n) * 250.0).max(0.0) }, size))
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let next = Ok(Go::Out(0));
    let work = b.r.work.to_string_lossy().to_string();
    match b.m.kind.clone().as_str() {
        "read_video_info" => {
            b.r.reread().await;
            ensure!(b.r.probe.as_ref().is_some_and(|p| p.video().is_some()), "this isn't a video");
        }
        "disable_amd" => {
            b.r.no_gpu.insert("amd");
        }
        "disable_intel_qsv" => {
            b.r.no_gpu.insert("qsv");
        }
        "disable_nvidia" => {
            b.r.no_gpu.insert("nvidia");
        }
        "disable_vaapi" => {
            b.r.no_gpu.insert("vaapi");
        }
        "audio_to_video" => {
            let long = b.r.probe.as_ref().filter(|p| !p.audio().is_empty()).context("this isn't a sound file")?.duration().unwrap_or(0.0);
            let (w, h) = (b.int("width", 1280).clamp(64, 3840) & !1, b.int("height", 720).clamp(64, 2160) & !1);
            if b.r.would("make a video of the sound".into()) {
                return next;
            }
            let out = b.r.fresh("mp4").await?;
            let f = format!("[0:a:0]showwaves=s={w}x{h}:mode=cline:colors=0x9fb4ff:rate=25,format=yuv420p[v]");
            let a = ["-y", "-loglevel", "warning", "-progress", "pipe:1", "-i", &work, "-filter_complex", &f, "-map", "[v]", "-map", "0:a:0", "-c:v", "libx264", "-preset", "fast", "-crf", "23", "-c:a", "aac", "-b:a", "192k", &out.to_string_lossy()].map(String::from);
            run_ffmpeg(b.r.s, b.r.job.id, &a, long, 25.0, b.r.log).await?;
            b.r.set_work(out).await;
        }
        "comskip_remove_ads" => {
            if b.r.dry {
                b.r.would("cut out the adverts".into());
                return next;
            }
            let ads = adverts(b).await?;
            if ads.is_empty() {
                return Ok(Go::Out(1));
            }
            let long = b.r.probe.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
            let mut keep = Vec::new();
            let mut at = 0.0;
            for &(x, y) in &ads {
                keep.push((at, x));
                at = y;
            }
            keep.push((at, long));
            keep.retain(|(a, z)| z - a > 1.0);
            ensure!(!keep.is_empty(), "nothing would be left of the recording");
            // Piece by piece without a new encode, then put together.
            let mut parts = Vec::new();
            for (a, z) in &keep {
                let f = b.r.fresh_named("part.mkv").await?;
                let args = ["-y", "-loglevel", "warning", "-progress", "pipe:1", "-ss", &format!("{a:.3}"), "-i", &work, "-t", &format!("{:.3}", z - a), "-map", "0:v:0?", "-map", "0:a?", "-map", "0:s?", "-c", "copy", "-avoid_negative_ts", "make_zero", &f.to_string_lossy()].map(String::from);
                run_ffmpeg(b.r.s, b.r.job.id, &args, z - a, 0.0, b.r.log).await?;
                parts.push(f);
            }
            let out = b.r.fresh("mkv").await?;
            join(b, &parts, &out, &["-map", "0", "-c", "copy"], keep.iter().map(|(a, z)| z - a).sum()).await?;
            for p in parts {
                let _ = tokio::fs::remove_file(p).await;
            }
            let gone: f64 = ads.iter().map(|(a, z)| z - a).sum();
            b.r.plan.changes.push(format!("cut out {} of adverts", clock(gone)));
            b.r.set_work(out).await;
        }
        "create_thumbnail" => {
            let p = b.r.probe.clone().context("this isn't a video")?;
            let v = p.video().context("there is no picture")?.index;
            let long = p.duration().unwrap_or(0.0);
            let at = b.text("at");
            let at = match at.strip_suffix('%').and_then(text::number) {
                Some(n) => long * n / 100.0,
                None => text::seconds(&at).unwrap_or(long * 0.2),
            }
            .clamp(0.0, (long - 0.5).max(0.0));
            let to = own_file(b, "output_file", "jpg")?;
            if b.r.would(format!("save a picture as {}", to.display())) {
                return next;
            }
            let half = b.r.fresh_named(&format!("picture.{}", to.extension().unwrap_or_default().to_string_lossy())).await?;
            let a = ["-y", "-v", "error", "-ss", &format!("{at:.2}"), "-i", &work, "-map", &format!("0:{v}"), "-frames:v", "1", "-vf", &format!("scale={}:-2", b.int("width", 640).max(16)), &half.to_string_lossy()].map(String::from);
            script::tool("ffmpeg", &a, 600, b.r).await?;
            b.r.save_beside(&half, &to).await?;
        }
        "mkvmerge_remux" => {
            if b.r.would("pack it again with MKVMerge".into()) {
                return next;
            }
            let out = b.r.fresh("mkv").await?;
            // 1 is a warning: the file is made all the same.
            script::tool_codes("mkvmerge", &["--quiet".into(), "-o".into(), out.display().to_string(), work], 6 * 3600, b.r, &[0, 1]).await?;
            b.r.set_work(out).await;
        }
        "subtitle_extractor" => {
            let p = b.r.probe.clone().context("this isn't a video")?;
            let m = super::build::Model::new(work.clone(), &p, "mkv".into());
            let Some(t) = Match::of(b).pick(&m, Sort::Sub).first().map(|&i| m.tracks[i].clone()) else { return Ok(Go::Out(1)) };
            let how = b.text("sub_format");
            let ext = match (t.is_text(), t.codec()) {
                (false, "hdmv_pgs_subtitle") => "sup",
                (false, _) => "mks",
                (true, "ass" | "ssa") if how == "copy" => "ass",
                (true, "webvtt") if how == "copy" => "vtt",
                (true, _) if how == "copy" => "srt",
                _ => how.as_str(),
            };
            let code = text::code2(t.language());
            let to = own_file(b, "output_file", &if code.is_empty() { ext.to_string() } else { format!("{code}.{ext}") })?;
            if b.r.would(format!("save a subtitle as {}", to.display())) {
                return next;
            }
            let half = b.r.fresh_named(&format!("subtitle.{ext}")).await?;
            let plain = t.is_text() && how != "copy" || t.codec() == "mov_text";
            let mut a = ["-y", "-v", "error", "-i", &work, "-map", &format!("0:{}", t.s.index)].map(String::from).to_vec();
            if !plain {
                a.extend(["-c".into(), "copy".into()]);
            }
            if ext == "mks" {
                a.extend(["-f".into(), "matroska".into()]);
            }
            a.push(half.display().to_string());
            script::tool("ffmpeg", &a, 3600, b.r).await?;
            b.r.save_beside(&half, &to).await?;
            b.r.vars.set("ExtractedSubtitle", to.display());
        }
        "video_extract_audio" => {
            let p = b.r.probe.clone().context("this isn't a video")?;
            let l = b.text("language");
            let l = if l.is_empty() { "eng".to_string() } else { text::code3(&l) };
            let Some(n) = super::super::flows::main_audio(&p, &l) else { return Ok(Go::Out(1)) };
            let (codec, kbps) = (b.text("audio_codec"), b.int("audio_kbps", 0));
            let audio = p.audio();
            let ext = super::audio::ending(&codec);
            if b.r.would(format!("take out the sound as .{ext}")) {
                return next;
            }
            let half = b.r.fresh(ext).await?;
            let mut a = ["-y", "-loglevel", "warning", "-progress", "pipe:1", "-i", &work, "-map", &format!("0:{}", audio[n].index)].map(String::from).to_vec();
            super::audio::codec_args(&mut a, &codec, audio[n].channels.unwrap_or(2), kbps, audio[n].is_codec(&codec), None);
            a.push(half.display().to_string());
            run_ffmpeg(b.r.s, b.r.job.id, &a, p.duration().unwrap_or(0.0), 0.0, b.r.log).await?;
            if b.text("output_file").is_empty() {
                // The film stays where it is; the sound lies next to it.
                let to = own_file(b, "output_file", ext)?;
                b.r.save_beside(&half, &to).await?;
                b.r.set_work(to).await;
            } else {
                let to = b.path("output_file")?;
                b.r.save_beside(&half, &to).await?;
                b.r.set_work(to).await;
            }
        }
        other => bail!("nothing knows how to run the box {other}"),
    }
    next
}

/// Puts files of the same kind after each other.
pub(super) async fn join(b: &mut Set<'_, '_>, parts: &[std::path::PathBuf], out: &Path, how: &[&str], long: f64) -> anyhow::Result<()> {
    let list = b.r.fresh_named("parts.txt").await?;
    let lines: String = parts.iter().map(|p| format!("file '{}'\n", p.display().to_string().replace('\'', "'\\''"))).collect();
    tokio::fs::write(&list, lines).await?;
    let mut a = ["-y", "-loglevel", "warning", "-progress", "pipe:1", "-f", "concat", "-safe", "0", "-i", &list.to_string_lossy()].map(String::from).to_vec();
    a.extend(how.iter().map(|x| x.to_string()));
    a.push(out.display().to_string());
    run_ffmpeg(b.r.s, b.r.job.id, &a, long, 0.0, b.r.log).await
}
