//! Boxes that only ask something about the file.

use std::path::Path;

use anyhow::{Context, bail};

use super::super::flows;
use super::super::probe::Probe;
use super::build::{MARK, Match, Model, Sort, bars, is_h26, measure};
use super::files::{Go, Set};
use super::text;

/// Sent as half pictures? The file's own word, else a look at some of them.
pub async fn interlaced(path: &str, p: &Probe) -> anyhow::Result<bool> {
    let v = p.video().context("there is no picture")?;
    match v.field_order.as_deref() {
        Some("progressive") => return Ok(false),
        Some("tt" | "bb" | "tb" | "bt") => return Ok(true),
        _ => {}
    }
    let at = p.duration().unwrap_or(0.0) * 0.3;
    let args = ["-ss", &format!("{at:.1}"), "-i", path, "-map", &format!("0:{}", v.index), "-frames:v", "500", "-vf", "idet"].map(String::from);
    let said = measure(&args).await?;
    let find = regex::Regex::new(r"Multi frame detection: TFF:\s*(\d+) BFF:\s*(\d+) Progressive:\s*(\d+)").expect("a pattern");
    Ok(find.captures_iter(&said).last().is_some_and(|c| {
        let n = |i: usize| c[i].parse::<u32>().unwrap_or(0);
        n(1) + n(2) > n(3)
    }))
}

/// Reads the whole film and gives what ffmpeg complains about.
async fn errors(path: &str) -> anyhow::Result<Vec<String>> {
    let out = crate::subfix::ffmpeg().args(["-nostdin", "-v", "error", "-i", path, "-map", "0:v:0?", "-map", "0:a?", "-f", "null", "-"]).kill_on_drop(true).output().await?;
    let mut e: Vec<String> = String::from_utf8_lossy(&out.stderr).lines().filter(|l| !l.trim().is_empty()).take(50).map(String::from).collect();
    if !out.status.success() && e.is_empty() {
        e.push("ffmpeg couldn't read it".into());
    }
    Ok(e)
}

/// When the key pictures are, in seconds.
async fn key_pictures(path: &str) -> anyhow::Result<Vec<f64>> {
    let out = tokio::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pts_time,flags", "-of", "csv=p=0", path])
        .kill_on_drop(true)
        .output()
        .await?;
    let mut t: Vec<f64> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split_once(',')).filter(|(_, f)| f.contains('K')).filter_map(|(t, _)| t.parse().ok()).collect();
    t.sort_by(f64::total_cmp);
    Ok(t)
}

pub(super) async fn run(b: &mut Set<'_, '_>) -> anyhow::Result<Go> {
    let kind = b.m.kind.clone();
    let path = b.r.work.to_string_lossy().to_string();
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) as f64;
    // ---------- files and folders ----------
    match kind.as_str() {
        "file_date_compare" | "folder_date_compare" => {
            let p = if kind.starts_with("file") { b.path_or("file", &b.r.work)? } else { b.path_or("folder", b.r.orig.parent().unwrap_or(Path::new("/")))? };
            let m = tokio::fs::metadata(&p).await.with_context(|| format!("there is nothing at {}", p.display()))?;
            // Some disks don't know when a file was made.
            let t = if b.text("what_date") == "created" { m.created().or(m.modified())? } else { m.modified()? };
            let days = t.elapsed().map(|e| e.as_secs_f64() / 86400.0).unwrap_or(0.0);
            return b.yn(b.num("min_days").is_none_or(|n| days >= n) && b.num("max_days").is_none_or(|n| days <= n));
        }
        "file_exists" => return b.yn(b.path("path")?.is_file()),
        "folder_exists" => return b.yn(b.path("folder")?.is_dir()),
        "file_extension" => {
            let e = b.r.work.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            return b.yn(b.list("extensions").iter().any(|x| x.trim_start_matches('.').to_lowercase() == e));
        }
        "file_name_matches" => {
            let p = if b.yes("original") { &b.r.orig } else { &b.r.work };
            return b.yn(text::matches(&p.to_string_lossy(), &b.text("pattern")));
        }
        "pattern_match" => {
            let e = text::expression(&b.raw("pattern"));
            return b.yn(e.is_match(&path) || e.is_match(&b.r.orig.to_string_lossy()));
        }
        "file_size_compare" => {
            let (new, old) = (size(&b.r.work), size(&b.r.orig));
            return Ok(Go::Out(if new < old { 0 } else if new == old { 1 } else { 2 }));
        }
        "file_size_within" => {
            let part = 100.0 * size(&b.r.work) / size(&b.r.orig).max(1.0);
            return b.yn(part >= b.num("min_percent").unwrap_or(0.0) && b.num("max_percent").is_none_or(|n| part <= n));
        }
        "file_size_range" => {
            let mb = size(&b.r.work) / 1024.0 / 1024.0;
            return b.yn(mb >= b.num("min_mb").unwrap_or(0.0) && b.num("max_mb").is_none_or(|n| n <= 0.0 || mb <= n));
        }
        "has_hard_links" => {
            use std::os::unix::fs::MetadataExt;
            let p = if b.yes("original") { &b.r.orig } else { &b.r.work };
            return b.yn(std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.nlink() > 1));
        }
        "is_from_library" => {
            let l = b.text("library");
            return b.yn(b.r.job.library.as_ref().is_some_and(|x| text::matches(&x.name, &l)));
        }
        "is_temp_file" => return b.yn(b.r.work != b.r.orig),
        "file_property_exists" | "file_property_matches" => return b.files_and_logic().await,
        "can_use_hardware_encoding" => return b.yn(super::video::encoder_works(&b.text("v_codec"), &b.r.device).await),
        _ => {}
    }

    // ---------- the film ----------
    let Some(p) = b.r.probe.clone() else {
        // Not a film at all: the last way out, "no" or "other".
        b.r.log.line("The file isn't a video ffmpeg can read.");
        return Ok(Go::Out(match kind.as_str() {
            // Then it does have errors.
            "video_has_errors" => 0,
            _ => b.m.outputs().saturating_sub(1),
        }));
    };
    let v = p.video();
    let bits = v.map_or(0, |v| v.bits());
    let ext = b.r.work.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let format = p.format.format_name.clone().unwrap_or_default();
    let is = |n: &str| format.split(',').any(|f| f == n);
    let long = p.duration().unwrap_or(0.0);
    let yes = match kind.as_str() {
        "size_per_hour" => size(&b.r.work) / 1024.0 / 1024.0 / (long / 3600.0).max(0.001) <= b.num("mb_hour").unwrap_or(3000.0),
        "video_already_processed" => p.format.tags.iter().any(|(k, v)| k.eq_ignore_ascii_case(MARK) || (k.eq_ignore_ascii_case("comment") && matches!(v.as_str(), "Lunarwave" | "Created by FileFlows"))),
        "video_bit_check" => {
            return Ok(Go::Out(match bits {
                8 => 0,
                10 => 1,
                12 => 2,
                _ => 3,
            }));
        }
        "video_is_8bit" => bits == 8,
        "video_is_10bit" => bits == 10,
        "video_is_12bit" => bits == 12,
        "video_bitrate_greater" => f64::from(p.video_kbps().unwrap_or(0)) > b.num("kbps").unwrap_or(0.0),
        "video_dv_profile" => {
            return Ok(Go::Out(match v.and_then(|v| v.dolby_vision()) {
                Some(5) => 0,
                Some(7) => 1,
                Some(8) => 2,
                _ => 3,
            }));
        }
        "video_duration_compare" => {
            let old = b.r.first.as_ref().and_then(|p| p.duration()).unwrap_or(0.0);
            old > 0.0 && (long - old).abs() * 100.0 / old <= b.num("percent").unwrap_or(1.0)
        }
        "video_duration" => long / 60.0 >= b.num("min_minutes").unwrap_or(0.0) && b.num("max_minutes").is_none_or(|m| m <= 0.0 || long / 60.0 <= m),
        "video_has_audio" => !p.audio().is_empty(),
        "video_has_black_bars" => {
            let least = b.int("threshold", 20).max(2);
            let (w, h) = v.map_or((0, 0), |v| (v.width.unwrap_or(0), v.height.unwrap_or(0)));
            v.is_some() && bars(&path, &p, 12, false).await?.is_some_and(|(cw, ch, ..)| w - cw >= least || h - ch >= least)
        }
        "video_has_chapters" => !p.chapters.is_empty(),
        "video_has_codec" => {
            let c = b.text("codec_name");
            p.streams.iter().any(|s| s.codec_name.as_deref().is_some_and(|n| c.split(',').any(|c| text::matches(n, c))))
        }
        "video_has_errors" => {
            let e = errors(&path).await?;
            e.iter().take(10).for_each(|l| b.r.log.line(format!("ffmpeg: {l}")));
            b.r.vars.set("VideoErrors", e.join("\n"));
            !e.is_empty()
        }
        "video_has_stream" => {
            let sort = Sort::named(&b.text("track")).unwrap_or(Sort::Audio);
            let m = Model::new(path, &p, ext);
            let n = Match::of(b).pick(&m, sort).len();
            text::matches(&n.to_string(), &b.text("count"))
        }
        "video_health_check" => {
            let mut wrong = Vec::new();
            let (mut remux, mut again) = (false, false);
            let gap = b.num("max_gap").unwrap_or(20.0);
            if is("matroska") && v.is_some() {
                let keys = key_pictures(&path).await?;
                if keys.is_empty() {
                    wrong.push("no picture says it is a key picture".to_string());
                    remux = true;
                }
                let widest = keys.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
                if gap > 0.0 && widest > gap {
                    wrong.push(format!("{widest:.0} seconds between places to skip to"));
                    again = true;
                }
                let index = crate::keyframes::has_index(&path);
                if !index {
                    wrong.push("the file has no list of places to skip to".into());
                    remux = true;
                }
                if !wrong.is_empty() {
                    b.r.vars.set("VideoSeekNeedsReencode", again);
                }
            }
            if b.yes("decode") && !again {
                let e = errors(&path).await?;
                again = !e.is_empty();
                wrong.extend(e);
            }
            wrong.iter().take(10).for_each(|l| b.r.log.line(format!("Found: {l}")));
            b.r.vars.set("VideoErrors", wrong.join("\n"));
            return Ok(Go::Out(if again { 2 } else { usize::from(remux) }));
        }
        "video_is_av1" => v.is_some_and(|v| v.is_codec("av1")),
        "video_is_h264" => v.is_some_and(|v| is_h26(v.codec_name.as_deref().unwrap_or_default(), "h264")),
        "video_is_hevc" => v.is_some_and(|v| v.is_codec("hevc")),
        // ffmpeg names MKV and WEBM the same, and MP4 and MOV.
        "video_is_mkv" => is("matroska") && ext != "webm",
        "video_is_webm" => is("matroska") && ext == "webm",
        "video_is_mp4" => is("mp4") && ext != "mov",
        "video_is_mov" => is("mov") && ext == "mov",
        "video_is_avi" => is("avi"),
        "video_is_mpeg" => is("mpeg") || is("mpegvideo"),
        "video_is_mxf" => is("mxf"),
        "video_is_ts" => is("mpegts"),
        "video_is_wmv" => is("asf"),
        "video_is_interlaced" => v.is_some() && interlaced(&path, &p).await?,
        other => bail!("nothing knows how to run the box {other}"),
    };
    let _ = flows::is_hdr;
    b.yn(yes)
}
