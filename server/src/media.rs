//! Sending video to the apps: the file as it is (direct play, with
//! seeking), or converted on the fly by ffmpeg for slow connections.

use std::path::PathBuf;
use std::process::Stdio;

use axum::body::Body;
use axum::extract::Request;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::process::Command;
use tokio_util::io::ReaderStream;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::error::ApiError;
use crate::subtitles;

/// How conversions are done on this server, worked out once at start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hw {
    Cpu,
    /// Intel (incl. Arc) or AMD through VA-API. Arc only has the
    /// low-power encoder.
    Vaapi {
        low_power: bool,
    },
    Qsv,
    Nvenc,
}

impl Hw {
    pub fn label(self) -> &'static str {
        match self {
            Hw::Cpu => "CPU",
            Hw::Vaapi { .. } => "GPU (VA-API)",
            Hw::Qsv => "Intel Quick Sync",
            Hw::Nvenc => "NVIDIA NVENC",
        }
    }
}

static HW: std::sync::OnceLock<Hw> = std::sync::OnceLock::new();

pub fn hardware(config: &crate::Config) -> Hw {
    *HW.get().unwrap_or(&match config.hwaccel.as_str() {
        "qsv" => Hw::Qsv,
        "nvenc" | "nvidia" | "cuda" => Hw::Nvenc,
        "vaapi" => Hw::Vaapi { low_power: false },
        _ => Hw::Cpu,
    })
}

/// Tries the GPU with a one-second test encode. PALANTIRI_HWACCEL:
/// "auto" (default) uses VA-API when the render device is there,
/// "vaapi"/"qsv"/"nvenc" force one, "none" always uses the CPU.
pub async fn detect_hardware(config: &crate::Config) -> Hw {
    let want = config.hwaccel.as_str();
    let hw = match want {
        "none" | "cpu" | "off" => Hw::Cpu,
        "qsv" => Hw::Qsv,
        "nvenc" | "nvidia" | "cuda" => Hw::Nvenc,
        _ => {
            let dev = std::path::Path::new(&config.render_device);
            if !dev.exists() {
                if want == "vaapi" {
                    tracing::warn!(
                        "PALANTIRI_HWACCEL=vaapi but {} is missing: pass the GPU to the container (--device=/dev/dri)",
                        config.render_device
                    );
                }
                Hw::Cpu
            } else if vaapi_works(&config.render_device, false).await {
                Hw::Vaapi { low_power: false }
            } else if vaapi_works(&config.render_device, true).await {
                Hw::Vaapi { low_power: true }
            } else {
                tracing::warn!(
                    "{} is there but VA-API encoding failed; converting on the CPU",
                    config.render_device
                );
                Hw::Cpu
            }
        }
    };
    tracing::info!("converting video with: {}", hw.label());
    let _ = HW.set(hw);
    hw
}

async fn vaapi_works(device: &str, low_power: bool) -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        .args([
            "-init_hw_device",
            &format!("vaapi=va:{device}"),
            "-filter_hw_device",
            "va",
        ])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=25",
            "-t",
            "1",
        ])
        .args(["-vf", "format=nv12,hwupload", "-c:v", "h264_vaapi"]);
    if low_power {
        cmd.args(["-low_power", "1"]);
    }
    cmd.args(["-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(20), cmd.status()).await,
        Ok(Ok(s)) if s.success()
    )
}

pub async fn direct(path: String, req: Request) -> Result<Response, ApiError> {
    let res = ServeFile::new(path)
        .oneshot(req)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    Ok(res.into_response())
}

#[derive(Deserialize)]
pub struct ConvertQuery {
    /// Picture height: 1080, 720 or 480.
    pub height: Option<u32>,
    /// Start this many seconds in (seeking restarts the conversion).
    pub start: Option<f64>,
    pub audio: Option<u32>,
}

/// H.264 + AAC in an MPEG-TS stream, which mpv plays while it arrives.
pub async fn convert(
    config: &crate::Config,
    path: String,
    q: ConvertQuery,
) -> Result<Response, ApiError> {
    let height = q.height.unwrap_or(720).clamp(240, 2160);
    let bitrate = match height {
        h if h >= 1080 => "6000k",
        h if h >= 720 => "3000k",
        _ => "1200k",
    };
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    let hw = hardware(config);
    match hw {
        Hw::Vaapi { .. } => {
            // Decode on the GPU when it can (AV1 on Intel Arc, newer AMD);
            // if it can't, ffmpeg decodes on the CPU and the frames are
            // uploaded for scaling and encoding.
            cmd.args([
                "-init_hw_device",
                &format!("vaapi=va:{}", config.render_device),
                "-hwaccel",
                "vaapi",
                "-hwaccel_device",
                "va",
                "-hwaccel_output_format",
                "vaapi",
                "-filter_hw_device",
                "va",
            ]);
        }
        Hw::Qsv => {
            cmd.args(["-hwaccel", "qsv", "-hwaccel_output_format", "qsv"]);
        }
        Hw::Nvenc => {
            cmd.args(["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
        }
        Hw::Cpu => {}
    }
    if let Some(s) = q.start.filter(|s| *s > 0.0) {
        cmd.args(["-ss", &format!("{s:.2}")]);
    }
    cmd.arg("-i").arg(&path);
    cmd.args([
        "-map",
        "0:v:0",
        "-map",
        &format!("0:a:{}?", q.audio.unwrap_or(0)),
    ]);
    // Video: H.264 that every TV and phone plays. With a GPU, decoding the
    // AV1, scaling and encoding all happen on it.
    let mut video: Vec<String> = match hw {
        Hw::Vaapi { low_power } => {
            let mut v = vec![
                "-vf".into(),
                format!(
                    "format=nv12|vaapi,hwupload,scale_vaapi=w=-2:h='min({height},ih)':format=nv12"
                ),
                "-c:v".into(),
                "h264_vaapi".into(),
                "-rc_mode".into(),
                "VBR".into(),
                "-b:v".into(),
                bitrate.into(),
            ];
            if low_power {
                v.extend(["-low_power".into(), "1".into()]);
            }
            v
        }
        Hw::Qsv => vec![
            "-vf".into(),
            format!("scale_qsv=w=-1:h={height}:format=nv12"),
            "-c:v".into(),
            "h264_qsv".into(),
            "-preset".into(),
            "veryfast".into(),
            "-b:v".into(),
            bitrate.into(),
        ],
        Hw::Nvenc => vec![
            "-vf".into(),
            format!("scale_cuda=-2:{height}:format=yuv420p"),
            "-c:v".into(),
            "h264_nvenc".into(),
            "-preset".into(),
            "p4".into(),
            "-b:v".into(),
            bitrate.into(),
        ],
        Hw::Cpu => vec![
            "-vf".into(),
            format!("scale=-2:'min({height},ih)'"),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "veryfast".into(),
            "-crf".into(),
            "23".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
        ],
    };
    // A keyframe every 2 seconds, so playback starts quickly.
    video.extend(["-g".into(), "48".into()]);
    cmd.args(&video);
    cmd.args(["-maxrate", bitrate, "-bufsize", "8000k"]);
    // Audio: Opus is kept as Opus (mpv plays it everywhere), only the
    // channels are kept as they are.
    cmd.args(["-c:a", "copy", "-f", "mpegts", "pipe:1"]);
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("could not start ffmpeg: {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("no ffmpeg output"))?;
    // The child is moved into the stream so ffmpeg stops when the player hangs up.
    let stream = futures_util::stream::unfold(
        (ReaderStream::new(stdout), child),
        |(mut r, c)| async move {
            use futures_util::StreamExt;
            r.next().await.map(|chunk| (chunk, (r, c)))
        },
    );
    Ok((
        [(header::CONTENT_TYPE, "video/mp2t")],
        Body::from_stream(stream),
    )
        .into_response())
}

/// Side files first, then the text subtitles inside the file.
pub async fn subtitle_list(path: &str) -> Vec<subtitles::Subtitle> {
    let mut list = subtitles::find(&PathBuf::from(path));
    let mut next = list.len();
    for (i, s) in embedded_subtitles(path).await.into_iter().enumerate() {
        // Pictures (PGS, DVD) can't become text; mpv still shows them
        // when the original file plays.
        if !matches!(
            s.codec_name.as_deref(),
            Some("subrip" | "ass" | "ssa" | "webvtt" | "mov_text" | "text")
        ) {
            continue;
        }
        let title = s.tags.get("title").map(|t| t.to_ascii_lowercase());
        list.push(subtitles::Subtitle {
            index: next,
            language: s.tags.get("language").cloned(),
            forced: s.disposition.forced == 1
                || title.as_deref().is_some_and(|t| t.contains("forced")),
            sdh: s.disposition.hearing_impaired == 1
                || title.as_deref().is_some_and(crate::subcheck::sdh_title),
            format: "vtt".into(),
            embedded: true,
            path: PathBuf::from(path),
            stream: Some(i),
        });
        next += 1;
    }
    list
}

pub(crate) async fn embedded_subtitles(path: &str) -> Vec<ProbeStream> {
    let Ok(out) = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "s",
            "-show_entries",
            "stream=codec_name:stream_disposition=forced,hearing_impaired:stream_tags=language,title",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .await
    else {
        return Vec::new();
    };
    serde_json::from_slice::<Probe>(&out.stdout)
        .map(|p| p.streams)
        .unwrap_or_default()
}

pub async fn subtitle_file(
    config: &crate::Config,
    path: &str,
    index: usize,
) -> Result<Response, ApiError> {
    let sub = subtitle_list(path)
        .await
        .into_iter()
        .find(|s| s.index == index)
        .ok_or(ApiError::NotFound)?;
    let bytes = match sub.stream {
        None => tokio::fs::read(&sub.path)
            .await
            .map_err(|_| ApiError::NotFound)?,
        Some(stream) => extract_subtitle(config, path, stream).await?,
    };
    Ok((
        [(header::CONTENT_TYPE, subtitles::content_type(&sub.format))],
        bytes,
    )
        .into_response())
}

/// Pulls one subtitle stream out of the file as WebVTT. ffmpeg has to read
/// the whole file for it, so the result is kept until the file changes.
async fn extract_subtitle(
    config: &crate::Config,
    path: &str,
    stream: usize,
) -> Result<Vec<u8>, ApiError> {
    use std::hash::{Hash, Hasher};
    let modified = tokio::fs::metadata(path)
        .await
        .ok()
        .and_then(|m| m.modified().ok());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, stream, modified).hash(&mut h);
    let dir = config.data_dir.join("subtitles");
    let cached = dir.join(format!("{:016x}.vtt", h.finish()));
    if let Ok(b) = tokio::fs::read(&cached).await {
        return Ok(b);
    }
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", &format!("0:s:{stream}"), "-f", "webvtt", "pipe:1"])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("ffmpeg: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(ApiError::NotFound);
    }
    let _ = tokio::fs::create_dir_all(&dir).await;
    let _ = tokio::fs::write(&cached, &out.stdout).await;
    Ok(out.stdout)
}

#[derive(serde::Serialize)]
pub struct AudioStream {
    /// Position among the audio streams (what `audio=` in /convert takes).
    pub index: u32,
    pub codec: Option<String>,
    pub channels: Option<u32>,
    pub language: Option<String>,
    pub title: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Probe {
    #[serde(default)]
    pub streams: Vec<ProbeStream>,
}

#[derive(Deserialize)]
pub(crate) struct ProbeStream {
    pub codec_name: Option<String>,
    pub channels: Option<u32>,
    #[serde(default)]
    pub tags: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub disposition: Disposition,
}

#[derive(Deserialize, Default)]
pub(crate) struct Disposition {
    #[serde(default)]
    pub forced: i32,
    #[serde(default)]
    pub hearing_impaired: i32,
}

/// The audio streams in a file, so the app can pick 7.1, 5.1 or stereo
/// before a conversion starts.
pub async fn audio_streams(path: &str) -> Result<Vec<AudioStream>, ApiError> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=codec_name,channels:stream_tags=language,title",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("ffprobe: {e}"))?;
    let probe: Probe = serde_json::from_slice(&out.stdout).unwrap_or(Probe { streams: vec![] });
    Ok(probe
        .streams
        .into_iter()
        .enumerate()
        .map(|(i, s)| AudioStream {
            index: i as u32,
            codec: s.codec_name,
            channels: s.channels,
            language: s.tags.get("language").cloned(),
            title: s.tags.get("title").cloned(),
        })
        .collect())
}
