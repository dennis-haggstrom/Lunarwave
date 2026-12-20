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
    let hw = config.hwaccel.as_str();
    match hw {
        "vaapi" => {
            cmd.args([
                "-hwaccel",
                "vaapi",
                "-hwaccel_device",
                &config.render_device,
                "-hwaccel_output_format",
                "vaapi",
            ]);
        }
        "qsv" => {
            cmd.args(["-hwaccel", "qsv", "-hwaccel_output_format", "qsv"]);
        }
        "nvenc" => {
            cmd.args(["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
        }
        _ => {}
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
    let video: Vec<String> = match hw {
        "vaapi" => vec![
            "-vf".into(),
            format!("scale_vaapi=w=-2:h='min({height},ih)':format=nv12"),
            "-c:v".into(),
            "h264_vaapi".into(),
        ],
        "qsv" => vec![
            "-vf".into(),
            format!("scale_qsv=w=-1:h={height}:format=nv12"),
            "-c:v".into(),
            "h264_qsv".into(),
            "-preset".into(),
            "veryfast".into(),
        ],
        "nvenc" => vec![
            "-vf".into(),
            format!("scale_cuda=-2:{height}:format=yuv420p"),
            "-c:v".into(),
            "h264_nvenc".into(),
            "-preset".into(),
            "p4".into(),
        ],
        _ => vec![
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

pub fn subtitle_list(path: &str) -> Vec<subtitles::Subtitle> {
    subtitles::find(&PathBuf::from(path))
}

pub async fn subtitle_file(path: &str, index: usize) -> Result<Response, ApiError> {
    let sub = subtitle_list(path)
        .into_iter()
        .find(|s| s.index == index)
        .ok_or(ApiError::NotFound)?;
    let bytes = tokio::fs::read(&sub.path)
        .await
        .map_err(|_| ApiError::NotFound)?;
    Ok((
        [(header::CONTENT_TYPE, subtitles::content_type(&sub.format))],
        bytes,
    )
        .into_response())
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
struct Probe {
    #[serde(default)]
    streams: Vec<ProbeStream>,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_name: Option<String>,
    channels: Option<u32>,
    #[serde(default)]
    tags: std::collections::HashMap<String, String>,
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
