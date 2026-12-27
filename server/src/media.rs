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

/// Tries the GPU with a one-second test encode. LUNARWAVE_HWACCEL:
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
                        "LUNARWAVE_HWACCEL=vaapi but {} is missing: pass the GPU to the container (--device=/dev/dri)",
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
    mark_play();
    let res = ServeFile::new(path)
        .oneshot(req)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    Ok(res.into_response())
}

/// When someone last fetched a film or episode, or saved progress (Unix
/// seconds). Background work (subtitle fixes) waits while anyone watches.
static LAST_PLAY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Someone is playing something now.
pub fn mark_play() {
    LAST_PLAY.store(unix_now(), std::sync::atomic::Ordering::Relaxed);
}

/// Something played in the last 45 seconds, or a conversion is running.
pub fn playing_now() -> bool {
    unix_now().saturating_sub(LAST_PLAY.load(std::sync::atomic::Ordering::Relaxed)) < 45
        || STREAMS.lock().map(|v| !v.is_empty()).unwrap_or(false)
}

#[derive(Deserialize)]
pub struct ConvertQuery {
    /// Picture height: 1080, 720 or 480.
    pub height: Option<u32>,
    /// Start this many seconds in (seeking restarts the conversion).
    pub start: Option<f64>,
    pub audio: Option<u32>,
    /// Speakers on the device: 6 or 8 keeps surround (as AAC 5.1), else stereo.
    pub channels: Option<u32>,
    /// "mp4": fragmented MP4 that browsers play in a <video> tag (the web
    /// player); otherwise MPEG-TS for mpv.
    pub format: Option<String>,
    /// "copy": the picture stays as it is (4K HDR included), only the
    /// sound becomes AAC, in a Matroska stream (Google TV's own player,
    /// which can't play DTS or TrueHD).
    pub video: Option<String>,
    /// A picture subtitle (position among the file's subtitle streams) to
    /// draw into the picture, for the web player and the Samsung page,
    /// which can't show PGS themselves.
    pub burn: Option<usize>,
    /// "1": night mode, quieter bangs and clearer voices (see night_filter).
    /// The apps do this themselves; it is for players that can't (the web
    /// player, the Samsung page, Google Cast, the Chromecast 4K).
    pub night: Option<String>,
    /// Stop after this many seconds (the moving Home picture).
    #[serde(default)]
    pub length: Option<f64>,
}

/// H.264 + AAC in an MPEG-TS stream, which mpv plays while it arrives.
/// A conversion that is running now, for the web Overview and the
/// player's Playback info.
#[derive(Clone, serde::Serialize)]
pub struct LiveStream {
    pub id: u64,
    pub user_id: i64,
    pub user: String,
    pub file: String,
    pub height: u32,
    pub converter: String,
    pub started: String,
    /// How fast ffmpeg works compared with playing (1.0 = just in time).
    pub speed: Option<f32>,
    pub fps: Option<f32>,
    /// Seconds of film converted so far (from the start point).
    pub done_secs: Option<f64>,
    pub start: f64,
}

static STREAMS: std::sync::LazyLock<std::sync::Mutex<Vec<LiveStream>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));
static NEXT_STREAM: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn live_streams() -> Vec<LiveStream> {
    STREAMS.lock().map(|v| v.clone()).unwrap_or_default()
}

/// Removes the stream from the list when the player hangs up.
struct StreamGuard(u64);
impl Drop for StreamGuard {
    fn drop(&mut self) {
        if let Ok(mut v) = STREAMS.lock() {
            v.retain(|x| x.id != self.0);
        }
    }
}

/// Night mode: voices up, effects and rumble down, then a compressor that
/// evens out what is left and a limiter that catches sudden bangs. Every
/// layout becomes 5.1 first (a stereo track then has nothing in the centre
/// and its voices stay in the fronts), so one mix fits all films.
///
/// The computer app has the same stereo graph (app/lib/src/night_sound.dart)
/// and Google TV the same steps in Kotlin (NightSound.kt): change all three.
pub(crate) fn night_filter(surround: bool) -> String {
    let mix = if surround {
        "pan=5.1|FL=0.6*FL|FR=0.6*FR|FC=1.25*FC|LFE=0.3*LFE|BL=0.5*BL|BR=0.5*BR"
    } else {
        "pan=stereo|FL=FC+0.55*FL+0.2*FR+0.3*BL|FR=FC+0.55*FR+0.2*FL+0.3*BR"
    };
    format!(
        "aformat=sample_fmts=fltp:channel_layouts=5.1,{mix},\
         highpass=f=60,lowshelf=f=140:g=-6,equalizer=f=2800:t=q:w=0.9:g=3.5,\
         acompressor=threshold=0.022:ratio=4:attack=8:release=280:knee=6:makeup=2.4:detection=rms:link=maximum,\
         alimiter=limit=0.35:attack=5:release=120:level=disabled"
    )
}

/// The sound of a converted stream: AAC in 5.1 or stereo, with night mode
/// when asked for.
fn audio_args(q: &ConvertQuery, surround_rate: &str) -> Vec<String> {
    let surround = q.channels.unwrap_or(2) >= 6;
    let mut a: Vec<String> = Vec::new();
    if q.night.as_deref() == Some("1") {
        a.extend(["-af".into(), night_filter(surround)]);
    }
    let (channels, rate) = if surround { ("6", surround_rate) } else { ("2", "192k") };
    a.extend(["-c:a", "aac", "-ac", channels, "-b:a", rate].map(String::from));
    a
}

/// The ffmpeg command for a converted stream. `tonemap`: the film is HDR
/// and the stream is SDR H.264, so the colours are mapped down (without it
/// HDR looks grey and washed out).
/// The picture copied as it is, the sound as AAC: no GPU, little CPU.
fn copy_cmd(path: &str, q: &ConvertQuery) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if let Some(s) = q.start.filter(|s| *s > 0.0) {
        cmd.args(["-ss", &format!("{s:.2}")]);
    }
    cmd.arg("-i").arg(path);
    cmd.args(["-map", "0:v:0", "-map", &format!("0:a:{}?", q.audio.unwrap_or(0)), "-c:v", "copy"]);
    cmd.args(audio_args(q, "448k"));
    cmd.args(["-progress", "pipe:2", "-stats_period", "2", "-f", "matroska", "-live", "1", "pipe:1"]);
    cmd
}

/// The filter graph that draws subtitle stream `n` over the converted
/// picture. `chain` is the usual video filter; `down`/`up` move the frames
/// off the GPU and back for the overlay.
fn burn_graph(chain: &str, n: usize, down: &str, up: &str) -> String {
    format!(
        "[0:v:0]{chain}{down}[m0];[0:s:{n}][m0]scale2ref=w=iw:h=ih[s][m];[m][s]overlay=eof_action=pass:repeatlast=0{up}[v]"
    )
}

pub(crate) fn convert_cmd(config: &crate::Config, path: &str, q: &ConvertQuery, height: u32, bitrate: &str, hw: Hw, tonemap: bool) -> Command {
    let mut cmd = picture_cmd(config, path, &[], q, height, bitrate, hw, tonemap);
    cmd.args(["-map", &format!("0:a:{}?", q.audio.unwrap_or(0))]);
    // Audio: AAC, which every TV decodes in hardware (Opus 7.1 in a TS
    // stream played badly or silently on the Chromecast 4K). Stereo unless
    // the device has surround speakers.
    cmd.args(audio_args(q, "384k"));
    let mp4 = q.format.as_deref() == Some("mp4");
    cmd.args(["-progress", "pipe:2", "-stats_period", "2"]);
    if mp4 {
        cmd.args(["-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"]);
    } else {
        cmd.args(["-f", "mpegts", "pipe:1"]);
    }
    cmd
}

/// The part of it that makes the picture: H.264 at that height and rate.
/// `beside`: more files to read from (subtitles), as inputs 1, 2 and so on.
#[allow(clippy::too_many_arguments)]
pub(crate) fn picture_cmd(config: &crate::Config, path: &str, beside: &[PathBuf], q: &ConvertQuery, height: u32, bitrate: &str, hw: Hw, tonemap: bool) -> Command {
    // Burning a picture subtitle in needs the frames in memory for a moment;
    // that's only set up for VA-API (Intel Arc, AMD) and the CPU.
    let hw = if q.burn.is_some() && matches!(hw, Hw::Qsv | Hw::Nvenc) { Hw::Cpu } else { hw };
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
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
    cmd.arg("-i").arg(path);
    for b in beside {
        cmd.arg("-i").arg(b);
    }
    if let Some(t) = q.length.filter(|t| *t > 0.0) {
        cmd.args(["-t", &format!("{t:.1}")]);
    }
    // Video: H.264 that every TV and phone plays. With a GPU, decoding the
    // AV1, scaling and encoding all happen on it.
    let mut video: Vec<String> = match hw {
        Hw::Vaapi { low_power } => {
            let mut v = vec![
                "-vf".into(),
                if tonemap {
                    format!(
                        "format=p010|vaapi,hwupload,scale_vaapi=w=-2:h='min({height},ih)':format=p010,tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709"
                    )
                } else {
                    format!(
                        "format=nv12|vaapi,hwupload,scale_vaapi=w=-2:h='min({height},ih)':format=nv12"
                    )
                },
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
            if tonemap {
                format!("vpp_qsv=w=-1:h={height}:format=nv12:tonemap=1")
            } else {
                format!("scale_qsv=w=-1:h={height}:format=nv12")
            },
            "-c:v".into(),
            "h264_qsv".into(),
            "-preset".into(),
            "veryfast".into(),
            "-b:v".into(),
            bitrate.into(),
        ],
        Hw::Nvenc => vec![
            "-vf".into(),
            if tonemap {
                format!("scale_cuda=-2:{height}:format=p010,tonemap_cuda=format=yuv420p:p=bt709:t=bt709:m=bt709:tonemap=bt2390")
            } else {
                format!("scale_cuda=-2:{height}:format=yuv420p")
            },
            "-c:v".into(),
            "h264_nvenc".into(),
            "-preset".into(),
            "p4".into(),
            "-b:v".into(),
            bitrate.into(),
        ],
        Hw::Cpu => vec![
            "-vf".into(),
            if tonemap {
                format!("zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p,scale=-2:'min({height},ih)'")
            } else {
                format!("scale=-2:'min({height},ih)'")
            },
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
    if let Some(n) = q.burn {
        // The picture is scaled (and tone-mapped) first, then the subtitle
        // pictures are scaled to it and laid on top, so they keep their
        // colours and their place whatever the film's size.
        let chain = video[1].clone();
        let (down, up) = match hw {
            Hw::Vaapi { .. } => (",hwdownload,format=nv12", ",format=nv12,hwupload"),
            _ => ("", ""),
        };
        video[0] = "-filter_complex".into();
        video[1] = burn_graph(&chain, n, down, up);
        cmd.args(["-map", "[v]"]);
    } else {
        cmd.args(["-map", "0:v:0"]);
    }
    cmd.args(&video);
    cmd.args(["-maxrate", bitrate, "-bufsize", "8000k"]);
    cmd
}

pub async fn convert(
    config: &crate::Config,
    path: String,
    q: ConvertQuery,
    who: &crate::auth::User,
) -> Result<Response, ApiError> {
    let slot = crate::limits::CONVERSIONS.take(who.id, "converted films").await?;
    let height = q.height.unwrap_or(720).clamp(240, 2160);
    let bitrate = match height {
        h if h >= 1080 => "6000k",
        h if h >= 720 => "3000k",
        _ => "1200k",
    };
    let hw = hardware(config);
    let mp4 = q.format.as_deref() == Some("mp4");
    // HDR films become SDR with proper colours; if the tone-mapping
    // filter fails on this GPU, the plain conversion takes over.
    let copy = q.video.as_deref() == Some("copy");
    let hdr = !copy && video_info(&path).await.hdr;
    let mut child = None;
    for tonemap in if hdr { vec![true, false] } else { vec![false] } {
        let mut cmd = if copy { copy_cmd(&path, &q) } else { convert_cmd(config, &path, &q, height, bitrate, hw, tonemap) };
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut c = cmd.spawn().map_err(|e| anyhow::anyhow!("could not start ffmpeg: {e}"))?;
        if tonemap {
            // A filter this GPU lacks makes ffmpeg stop at once.
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            if let Ok(Some(st)) = c.try_wait() {
                let mut err = String::new();
                if let Some(mut e) = c.stderr.take() {
                    use tokio::io::AsyncReadExt;
                    let _ = e.read_to_string(&mut err).await;
                }
                tracing::warn!("HDR tone-mapping failed ({st}): {}", err.lines().filter(|l| !l.contains('=')).last().unwrap_or(""));
                continue;
            }
        }
        child = Some(c);
        break;
    }
    let mut child = child.ok_or_else(|| anyhow::anyhow!("ffmpeg could not convert this file"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("no ffmpeg output"))?;
    let id = NEXT_STREAM.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let start = q.start.unwrap_or(0.0).max(0.0);
    if let Ok(mut v) = STREAMS.lock() {
        v.push(LiveStream {
            id,
            user_id: who.id,
            user: who.name.clone(),
            file: PathBuf::from(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            height,
            converter: if copy { "Sound only".to_string() } else { hw.label().to_string() },
            started: crate::now(),
            speed: None,
            fps: None,
            done_secs: None,
            start,
        });
    }
    // ffmpeg's progress (speed, fps) every 2 s; anything else is an error message.
    if let Some(err) = child.stderr.take() {
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(err).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let Some((k, v)) = l.split_once('=') else {
                    tracing::warn!("convert: {l}");
                    continue;
                };
                let v = v.trim();
                if let Ok(mut all) = STREAMS.lock() {
                    let Some(x) = all.iter_mut().find(|x| x.id == id) else { break };
                    match k {
                        "speed" => x.speed = v.trim_end_matches('x').parse().ok(),
                        "fps" => x.fps = v.parse().ok(),
                        "out_time_us" | "out_time_ms" => {
                            x.done_secs = v.parse::<f64>().ok().filter(|n| *n > 0.0).map(|n| n / 1_000_000.0)
                        }
                        _ => {}
                    }
                }
            }
        });
    }
    // The child is moved into the stream so ffmpeg stops when the player hangs up.
    let stream = futures_util::stream::unfold(
        (ReaderStream::new(stdout), child, StreamGuard(id), slot),
        |(mut r, c, g, slot)| async move {
            use futures_util::StreamExt;
            r.next().await.map(|chunk| (chunk, (r, c, g, slot)))
        },
    );
    Ok((
        [(header::CONTENT_TYPE, if copy { "video/x-matroska" } else if mp4 { "video/mp4" } else { "video/mp2t" })],
        Body::from_stream(stream),
    )
        .into_response())
}

/// Side files first, then the text subtitles inside the file.
pub async fn subtitle_list(path: &str) -> Vec<subtitles::Subtitle> {
    subtitle_list_with(path, false).await
}

/// As subtitle_list; with `pictures`, the picture subtitles inside the file
/// come last (format "pgs"/"dvd", `burn` set), for players that can only
/// show them burnt into a converted stream.
pub async fn subtitle_list_with(path: &str, pictures: bool) -> Vec<subtitles::Subtitle> {
    // The film's folder may be on a disk that has to spin up: not on the async threads.
    let p = PathBuf::from(path);
    let mut list = tokio::task::spawn_blocking(move || subtitles::find(&p)).await.unwrap_or_default();
    let mut next = list.len();
    let mut pics = Vec::new();
    for (i, s) in embedded_subtitles(path).await.into_iter().enumerate() {
        // Pictures (PGS, DVD) can't become text; mpv still shows them
        // when the original file plays.
        if !matches!(
            s.codec_name.as_deref(),
            Some("subrip" | "ass" | "ssa" | "webvtt" | "mov_text" | "text")
        ) {
            if matches!(s.codec_name.as_deref(), Some("hdmv_pgs_subtitle" | "dvd_subtitle")) {
                pics.push((i, s));
            }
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
            burn: None,
        });
        next += 1;
    }
    if pictures {
        for (i, s) in pics {
            let title = s.tags.get("title").map(|t| t.to_ascii_lowercase());
            list.push(subtitles::Subtitle {
                index: next,
                language: s.tags.get("language").cloned(),
                forced: s.disposition.forced == 1
                    || title.as_deref().is_some_and(|t| t.contains("forced")),
                sdh: s.disposition.hearing_impaired == 1
                    || title.as_deref().is_some_and(crate::subcheck::sdh_title),
                format: if s.codec_name.as_deref() == Some("dvd_subtitle") { "dvd" } else { "pgs" }.into(),
                embedded: true,
                path: PathBuf::from(path),
                stream: Some(i),
                burn: Some(i),
            });
            next += 1;
        }
    }
    list
}

/// Everything ffprobe knows about a file (streams with tags, disposition
/// and side data, and chapters), read once and shared: starting a film
/// asks for its audio, subtitles, video and chapters at the same time,
/// which used to run ffprobe four times on a disk that may be asleep.
pub async fn probe_all(path: &str) -> Option<std::sync::Arc<serde_json::Value>> {
    use std::sync::{Arc, LazyLock, Mutex};
    type Cell = Arc<tokio::sync::OnceCell<Arc<serde_json::Value>>>;
    static CACHE: LazyLock<Mutex<std::collections::HashMap<(String, u64, i64), Cell>>> = LazyLock::new(Default::default);
    let meta = tokio::fs::metadata(path).await.ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let key = (path.to_string(), meta.len(), mtime);
    let cell = {
        let mut c = CACHE.lock().unwrap();
        if c.len() > 300 {
            c.clear();
        }
        c.entry(key).or_default().clone()
    };
    // Only a file that could be read is remembered: one bad moment (a disk
    // waking up) must not leave a film without sound tracks for good.
    cell.get_or_try_init(|| async {
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-show_streams", "-show_chapters", "-show_format", "-of", "json"])
            .arg(path)
            .output()
            .await
            .map_err(|_| ())?;
        let v = serde_json::from_slice::<serde_json::Value>(&out.stdout).map_err(|_| ())?;
        if v["streams"].as_array().is_none_or(|a| a.is_empty()) {
            return Err(());
        }
        Ok(Arc::new(v))
    })
    .await
    .ok()
    .cloned()
}

/// The streams of one kind ("audio", "subtitle", "video") from probe_all.
pub async fn streams_of(path: &str, kind: &str) -> Vec<serde_json::Value> {
    let Some(p) = probe_all(path).await else { return Vec::new() };
    p["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["codec_type"].as_str() == Some(kind))
        .cloned()
        .collect()
}

pub(crate) async fn embedded_subtitles(path: &str) -> Vec<ProbeStream> {
    streams_of(path, "subtitle")
        .await
        .into_iter()
        .filter_map(|s| serde_json::from_value(s).ok())
        .collect()
}

#[derive(Deserialize, Default)]
pub struct ListQuery {
    /// Also list the picture subtitles (see subtitle_list_with).
    pub pictures: Option<bool>,
}

#[derive(Deserialize, Default)]
pub struct SubQuery {
    /// Give WebVTT whose cues are this many seconds earlier, for a
    /// converted stream that starts part-way in (Google Cast can't delay
    /// subtitles itself). Any format becomes WebVTT when it is set.
    pub shift: Option<f64>,
}

pub async fn subtitle_file(
    config: &crate::Config,
    path: &str,
    index: usize,
    q: SubQuery,
) -> Result<Response, ApiError> {
    let sub = subtitle_list(path)
        .await
        .into_iter()
        .find(|s| s.index == index)
        .ok_or(ApiError::NotFound)?;
    let bytes = match sub.stream {
        // Players expect UTF-8; many older Swedish files aren't.
        None => crate::subfix::as_utf8(tokio::fs::read(&sub.path).await.map_err(|_| ApiError::NotFound)?),
        Some(stream) => extract_subtitle(config, path, stream).await?,
    };
    if let Some(shift) = q.shift {
        let vtt = if sub.format == "vtt" {
            String::from_utf8_lossy(&bytes).into_owned()
        } else if sub.format == "srt" {
            srt_to_vtt(&String::from_utf8_lossy(&bytes))
        } else {
            let out = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
                .arg(&sub.path)
                .args(["-f", "webvtt", "pipe:1"])
                .kill_on_drop(true)
                .output()
                .await
                .map_err(|e| anyhow::anyhow!("ffmpeg: {e}"))?;
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        return Ok((
            [
                (header::CONTENT_TYPE, "text/vtt; charset=utf-8"),
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            ],
            shift_vtt(&vtt, shift),
        )
            .into_response());
    }
    Ok((
        [(header::CONTENT_TYPE, subtitles::content_type(&sub.format))],
        bytes,
    )
        .into_response())
}

/// A picture subtitle (Blu-ray PGS) of the file as DVD pictures in a small
/// Matroska file: players whose libmpv leaves out the PGS decoder (media_kit's
/// Android build) can still draw DVD pictures. `stream` counts the file's
/// subtitle streams from 0. Kept until the file changes.
pub async fn picture_subtitle(
    config: &crate::Config,
    path: &str,
    stream: usize,
) -> Result<Response, ApiError> {
    use std::hash::{Hash, Hasher};
    let streams = embedded_subtitles(path).await;
    let s = streams.get(stream).ok_or(ApiError::NotFound)?;
    if !matches!(s.codec_name.as_deref(), Some("hdmv_pgs_subtitle")) {
        return Err(ApiError::NotFound);
    }
    let modified = tokio::fs::metadata(path)
        .await
        .ok()
        .and_then(|m| m.modified().ok());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, stream, modified, "dvd").hash(&mut h);
    let dir = config.data_dir.join("subtitles");
    let cached = dir.join(format!("{:016x}.mks", h.finish()));
    if tokio::fs::metadata(&cached).await.is_err() {
        let _ = tokio::fs::create_dir_all(&dir).await;
        // Two people may ask at once: a file of its own for each.
        let part = cached.with_extension(format!("{}.part.mks", crate::unique()));
        let ok = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
            .arg(path)
            .args(["-map", &format!("0:s:{stream}"), "-c:s", "dvdsub", "-f", "matroska"])
            .arg(&part)
            .kill_on_drop(true)
            .status()
            .await
            .map_err(|e| anyhow::anyhow!("ffmpeg: {e}"))?
            .success();
        if !ok || tokio::fs::rename(&part, &cached).await.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(ApiError::NotFound);
        }
    }
    let bytes = tokio::fs::read(&cached).await.map_err(|_| ApiError::NotFound)?;
    Ok(([(header::CONTENT_TYPE, "video/x-matroska")], bytes).into_response())
}

/// Reads a film's own text subtitles out of the file before anybody asks,
/// so they are there at once when it plays. One film at a time: it is only
/// a head start and must not get in the way of what is playing.
pub async fn read_ahead(config: &crate::Config, path: &str) {
    static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let Ok(_one) = ONE.acquire().await else { return };
    read_subtitles(config, path).await;
}

async fn read_subtitles(config: &crate::Config, path: &str) {
    for (i, s) in embedded_subtitles(path).await.iter().enumerate() {
        if matches!(s.codec_name.as_deref(), Some("subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text")) {
            let _ = extract_subtitle(config, path, i).await;
        }
    }
}

/// The same for the whole library, after a scan, newest first: whatever is
/// played has its subtitles from the first line. It goes on while someone
/// watches (Dennis wants both at once), one file at a time, and each file is
/// done once, until it changes.
pub fn read_library_ahead(s: &crate::AppState) {
    static BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let s = s.clone();
    tokio::spawn(async move {
        // The scan before is still at it; the next one takes what it missed.
        let Ok(_busy) = BUSY.try_lock() else { return };
        read_library(&s).await;
    });
}

pub(crate) async fn read_library(s: &crate::AppState) {
    let all: Vec<(String,)> = sqlx::query_as(
        "SELECT path FROM (SELECT path, added_at FROM movies WHERE missing = 0 UNION ALL SELECT path, added_at FROM episodes WHERE missing = 0) \
         ORDER BY julianday(added_at) DESC",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    for (path,) in all {
        let Some(mark) = ahead_mark(&s.config, &path).await else { continue };
        if tokio::fs::try_exists(&mark).await.unwrap_or(false) {
            continue;
        }
        // Not in the queue of read_ahead: a film someone is about to
        // play must not wait behind the library.
        read_subtitles(&s.config, &path).await;
        if let Some(dir) = mark.parent() {
            let _ = tokio::fs::create_dir_all(dir).await;
        }
        let _ = tokio::fs::write(&mark, b"").await;
    }
}

/// The empty file that says the subtitles of `path`, as it is now, were read.
async fn ahead_mark(config: &crate::Config, path: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let modified = tokio::fs::metadata(path).await.ok()?.modified().ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, modified).hash(&mut h);
    Some(config.data_dir.join("subtitles").join(format!("{:016x}.read", h.finish())))
}

/// Pulls one subtitle stream out of the file as WebVTT, and keeps it until
/// the file changes. Where the film's index doesn't say where its lines are,
/// ffmpeg has to read the whole film. That can take minutes, and a player
/// that stopped waiting must not stop it: the next try would start over.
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
    let path = path.to_string();
    tokio::spawn(async move {
        // One at a time for each: who asks meanwhile gets the same answer.
        static BUSY: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, std::sync::Weak<tokio::sync::Mutex<()>>>>> =
            std::sync::LazyLock::new(Default::default);
        let lock = {
            let mut b = BUSY.lock().unwrap();
            b.retain(|_, l| l.strong_count() > 0);
            b.get(&cached).and_then(|l| l.upgrade()).unwrap_or_else(|| {
                let l = std::sync::Arc::new(tokio::sync::Mutex::new(()));
                b.insert(cached.clone(), std::sync::Arc::downgrade(&l));
                l
            })
        };
        let _one = lock.lock().await;
        if let Ok(b) = tokio::fs::read(&cached).await {
            return Ok(b);
        }
        let _ = tokio::fs::create_dir_all(&dir).await;
        let p = path.clone();
        let lines = tokio::task::spawn_blocking(move || crate::keyframes::subtitle_lines(&p, stream)).await.ok().flatten();
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"]);
        let srt = cached.with_extension(format!("{}.srt", crate::unique()));
        match lines {
            Some(l) => {
                tokio::fs::write(&srt, crate::subfix::write_srt(&l)).await.map_err(anyhow::Error::from)?;
                cmd.arg(&srt);
            }
            None => {
                cmd.arg(&path).args(["-map", &format!("0:s:{stream}")]);
            }
        }
        let out = cmd.args(["-f", "webvtt", "pipe:1"]).kill_on_drop(true).output().await;
        let _ = tokio::fs::remove_file(&srt).await;
        let out = out.map_err(|e| anyhow::anyhow!("ffmpeg: {e}"))?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err(ApiError::NotFound);
        }
        // Whole or not at all: half a subtitle would be kept for good.
        let part = cached.with_extension(format!("{}.part", crate::unique()));
        if tokio::fs::write(&part, &out.stdout).await.is_err() || tokio::fs::rename(&part, &cached).await.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        Ok(out.stdout)
    })
    .await
    .map_err(|e| anyhow::anyhow!("subtitle: {e}"))?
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

/// The picture of a file: codec, size and whether it is HDR (HDR10/HLG;
/// Dolby Vision files carry an HDR10 base layer in practice).
#[derive(serde::Serialize, Clone, Default)]
pub struct VideoInfo {
    pub codec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// "smpte2084" (PQ, HDR10), "arib-std-b67" (HLG) or SDR names.
    pub transfer: Option<String>,
    pub hdr: bool,
    pub dolby_vision: bool,
    pub primaries: Option<String>,
    pub pix_fmt: Option<String>,
    /// Dolby Vision profile and its fallback (0 = none: DV-only).
    pub dv_profile: Option<i64>,
    pub dv_compat: Option<i64>,
    /// What the film's page shows as badges: the picture ("4K", "Dolby
    /// Vision", "HDR10") and the sound
    /// ("Dolby Atmos", "Dolby Digital Plus 5.1").
    pub badges: Vec<String>,
    /// How big the file is, in bytes.
    pub size: Option<u64>,
    /// How long it really is.
    pub secs: Option<f64>,
}

#[derive(Deserialize)]
struct VideoProbeStream {
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    pix_fmt: Option<String>,
    #[serde(default)]
    side_data_list: Vec<serde_json::Value>,
}

pub async fn video_info(path: &str) -> VideoInfo {
    // The first real picture stream (not cover art).
    let Some(v) = streams_of(path, "video")
        .await
        .into_iter()
        .find(|s| s["disposition"]["attached_pic"].as_i64() != Some(1))
        .and_then(|s| serde_json::from_value::<VideoProbeStream>(s).ok())
    else {
        return VideoInfo::default();
    };
    let dovi = v.side_data_list.iter().find(|d| {
        d.get("side_data_type")
            .and_then(|t| t.as_str())
            .is_some_and(|t| t.contains("DOVI"))
    });
    let dv = dovi.is_some();
    // HDR by its transfer; also Dolby Vision without an HDR10 layer, and
    // 10-bit BT.2020 pictures whose transfer tag was lost in a conversion.
    // All of these looked green and blocky in mpv on the Google TV Streamer.
    let ten_bit = v.pix_fmt.as_deref().is_some_and(|f| f.contains("10"));
    let unknown = matches!(v.color_transfer.as_deref(), None | Some("unknown" | "unspecified" | "reserved"));
    let sound: Vec<crate::processing::probe::Stream> =
        streams_of(path, "audio").await.into_iter().filter_map(|s| serde_json::from_value(s).ok()).collect();
    let hdr = matches!(v.color_transfer.as_deref(), Some("smpte2084" | "arib-std-b67"))
        || dv
        || (ten_bit && unknown && v.color_primaries.as_deref() == Some("bt2020"));
    VideoInfo {
        codec: v.codec_name,
        width: v.width,
        height: v.height,
        transfer: v.color_transfer,
        hdr,
        dolby_vision: dv,
        dv_profile: dovi.and_then(|d| d["dv_profile"].as_i64()),
        dv_compat: dovi.and_then(|d| d["dv_bl_signal_compatibility_id"].as_i64()),
        primaries: v.color_primaries,
        pix_fmt: v.pix_fmt,
        badges: sound_badges(&sound),
        size: tokio::fs::metadata(path).await.ok().map(|m| m.len()),
        secs: length(path).await,
    }
}

/// video_info for a film's page: the badges start with the picture's. HDR10+
/// is only told inside the pictures, so this looks at the first one too.
pub async fn film_info(path: &str) -> VideoInfo {
    let mut v = video_info(path).await;
    let plus = v.transfer.as_deref() == Some("smpte2084") && has_hdr10_plus(path).await;
    let mut badges = picture_badges(&v, plus);
    badges.append(&mut v.badges);
    v.badges = badges;
    v
}

async fn has_hdr10_plus(path: &str) -> bool {
    let look = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-read_intervals", "%+#1", "-show_frames"])
        .args(["-show_entries", "frame=side_data_list", "-of", "json"])
        .arg(path)
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(std::time::Duration::from_secs(8), look).await {
        Ok(Ok(out)) => String::from_utf8_lossy(&out.stdout).contains("SMPTE2094-40"),
        _ => false,
    }
}

/// The picture's size and HDR formats. A Dolby Vision film usually has HDR10
/// under it, for screens without Dolby Vision: then both are told.
fn picture_badges(v: &VideoInfo, hdr10_plus: bool) -> Vec<String> {
    let (w, h) = (v.width.unwrap_or(0), v.height.unwrap_or(0));
    // By the width too: a wide film in 4K is not 2160 lines high.
    let size = match () {
        _ if w > 3000 || h > 1600 => "4K",
        _ if w > 1700 || h > 900 => "1080p",
        _ if w > 1100 || h > 600 => "720p",
        _ => "",
    };
    // Profile 5 and the like: nothing a screen without Dolby Vision can use.
    let only_dv = v.dolby_vision && v.dv_compat == Some(0);
    let hdr = match v.transfer.as_deref() {
        _ if only_dv => "",
        Some("smpte2084") if hdr10_plus => "HDR10+",
        Some("smpte2084") => "HDR10",
        Some("arib-std-b67") => "HLG",
        _ if v.hdr && !v.dolby_vision => "HDR",
        _ => "",
    };
    let dv = if v.dolby_vision { "Dolby Vision" } else { "" };
    [size, dv, hdr].into_iter().filter(|b| !b.is_empty()).map(String::from).collect()
}

/// The best sound of a film as badges, in its first track's language and
/// never a commentary. Atmos and DTS:X get a badge of their own, before the
/// format that carries them.
fn sound_badges(audio: &[crate::processing::probe::Stream]) -> Vec<String> {
    use crate::processing::flows::is_commentary;
    let film: Vec<_> = audio.iter().filter(|s| !is_commentary(s)).collect();
    let Some(first) = film.first() else { return Vec::new() };
    let profile = |s: &crate::processing::probe::Stream| s.profile.clone().unwrap_or_default().to_lowercase();
    // Older ffprobes don't tell Atmos; the track's name often does.
    let objects = |s: &crate::processing::probe::Stream| {
        let said = format!("{} {}", profile(s), s.title().unwrap_or_default().to_lowercase());
        match s.codec_name.as_deref() {
            Some("eac3" | "truehd") if said.contains("atmos") => Some("Dolby Atmos"),
            Some("dts") if said.contains("dts:x") => Some("DTS:X"),
            _ => None,
        }
    };
    let lossless = |s: &crate::processing::probe::Stream| {
        let codec = s.codec_name.as_deref().unwrap_or_default();
        matches!(codec, "truehd" | "mlp" | "flac" | "alac") || codec.starts_with("pcm_") || profile(s).contains("dts-hd ma")
    };
    let best = film
        .iter()
        .enumerate()
        .filter(|(_, s)| s.language() == first.language())
        .max_by_key(|(i, s)| (objects(s).is_some(), s.channels.unwrap_or(2), lossless(s), std::cmp::Reverse(*i)))
        .map_or(first, |(_, s)| s);
    let codec = best.codec_name.as_deref().unwrap_or_default();
    let name = match codec {
        "ac3" => "Dolby Digital".to_string(),
        "eac3" => "Dolby Digital Plus".into(),
        "truehd" => "Dolby TrueHD".into(),
        "dts" => match profile(best) {
            p if p.contains("dts-hd ma") => "DTS-HD Master Audio",
            p if p.contains("dts-hd hra") => "DTS-HD High Resolution",
            _ => "DTS",
        }
        .into(),
        "opus" => "Opus".into(),
        "vorbis" => "Vorbis".into(),
        c if c.starts_with("pcm_") => "PCM".into(),
        c => c.to_uppercase(),
    };
    let speakers = match best.channels {
        Some(8..) => "7.1",
        Some(7) => "6.1",
        Some(6) => "5.1",
        Some(2) => "Stereo",
        Some(1) => "Mono",
        _ => "",
    };
    let format = format!("{name} {speakers}").trim().to_string();
    objects(best).map(String::from).into_iter().chain((!format.is_empty()).then_some(format)).collect()
}

/// How long the file really is (TMDB's runtime can be minutes off).
pub async fn length(path: &str) -> Option<f64> {
    probe_all(path).await?["format"]["duration"].as_str()?.parse().ok().filter(|d| *d > 0.0)
}

/// The audio streams in a file, so the app can pick 7.1, 5.1 or stereo
/// before a conversion starts.
pub async fn audio_streams(path: &str) -> Result<Vec<AudioStream>, ApiError> {
    let probe = Probe {
        streams: streams_of(path, "audio").await.into_iter().filter_map(|s| serde_json::from_value(s).ok()).collect(),
    };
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

/// SubRip to WebVTT: a header, and dots in the times.
pub(crate) fn srt_to_vtt(srt: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for line in srt.trim_start_matches('\u{feff}').lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

fn vtt_secs(t: &str) -> Option<f64> {
    let t = t.trim();
    let parts: Vec<&str> = t.split(':').collect();
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (h.parse::<f64>().ok()?, m.parse::<f64>().ok()?, *s),
        [m, s] => (0.0, m.parse::<f64>().ok()?, *s),
        _ => return None,
    };
    Some(h * 3600.0 + m * 60.0 + s.replace(',', ".").parse::<f64>().ok()?)
}

fn vtt_time(secs: f64) -> String {
    let ms = (secs.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// Moves every cue `shift` seconds earlier and drops the ones that are
/// over before the new start.
pub(crate) fn shift_vtt(vtt: &str, shift: f64) -> String {
    let text = vtt.replace("\r\n", "\n");
    let mut blocks = text.split("\n\n");
    let mut out = String::from("WEBVTT\n\n");
    let _ = blocks.next(); // the header
    for block in blocks {
        let lines: Vec<&str> = block.lines().collect();
        let Some(i) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let (a, rest) = lines[i].split_once("-->").unwrap_or_default();
        let rest = rest.trim();
        let (b, settings) = rest.split_once(' ').unwrap_or((rest, ""));
        let (Some(a), Some(b)) = (vtt_secs(a), vtt_secs(b)) else {
            continue;
        };
        if b - shift <= 0.0 {
            continue;
        }
        out.push_str(&format!("{} --> {}", vtt_time(a - shift), vtt_time(b - shift)));
        if !settings.is_empty() {
            out.push(' ');
            out.push_str(settings);
        }
        out.push('\n');
        for l in &lines[i + 1..] {
            out.push_str(l);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod shift_tests {
    #[test]
    fn burn_graph_scales_the_subtitle_to_the_picture() {
        let g = super::burn_graph("scale=-2:720", 1, "", "");
        assert_eq!(g, "[0:v:0]scale=-2:720[m0];[0:s:1][m0]scale2ref=w=iw:h=ih[s][m];[m][s]overlay=eof_action=pass:repeatlast=0[v]");
        let g = super::burn_graph("x", 0, ",hwdownload,format=nv12", ",format=nv12,hwupload");
        assert!(g.contains("x,hwdownload,format=nv12[m0]") && g.ends_with("repeatlast=0,format=nv12,hwupload[v]"));
    }

    use super::*;

    #[test]
    fn srt_becomes_shifted_vtt() {
        let srt = "1\r\n00:00:05,000 --> 00:00:07,500\r\nHello\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,000\r\nWorld\r\n";
        let out = shift_vtt(&srt_to_vtt(srt), 30.0);
        assert!(!out.contains("Hello"));
        assert!(out.contains("00:00:30.000 --> 00:00:32.000\nWorld"));
        assert!(out.starts_with("WEBVTT"));
    }
}

/// Rows of flat green at the bottom of the picture (none = 0). A hardware
/// AV1 encoder can leave its padding there: rows of zeros, which every
/// player shows as a dark green strip. One keyframe near `at` seconds is
/// decoded; the bottom 128 rows are narrowed to 64 columns and read as RGB.
pub async fn green_rows(path: &str, at: f64) -> Option<u32> {
    const H: usize = 128;
    const W: usize = 64;
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-skip_frame", "nokey"])
        .args(["-ss", &format!("{:.1}", at.max(0.0))])
        .arg("-i")
        .arg(path)
        .args([
            "-map", "0:v:0", "-frames:v", "1",
            "-vf", &format!("crop=iw:'min({H},ih)':0:ih-'min({H},ih)',scale={W}:{H}:flags=neighbor,format=rgb24"),
            "-f", "rawvideo", "pipe:1",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if out.stdout.len() < W * H * 3 {
        return None;
    }
    Some(count_green_rows(&out.stdout[..W * H * 3], W, H))
}

/// Counts flat dark-green rows from the bottom of an RGB picture.
fn count_green_rows(rgb: &[u8], w: usize, h: usize) -> u32 {
    let mut n = 0;
    for row in (0..h).rev() {
        let px = &rgb[row * w * 3..(row + 1) * w * 3];
        let green = px
            .chunks(3)
            .filter(|p| p[0] < 40 && p[2] < 40 && p[1] > 60 && p[1] as i32 - (p[0].max(p[2]) as i32) > 40)
            .count();
        if green * 10 >= w * 9 {
            n += 1;
        } else {
            break;
        }
    }
    n
}

#[cfg(test)]
mod night_tests {
    use super::*;

    /// Loudness (dB RMS, all channels) of `from`..`from + secs` of a file.
    fn level(path: &std::path::Path, from: &str, secs: &str) -> f64 {
        let out = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-nostats", "-ss", from, "-t", secs, "-i"])
            .arg(path)
            .args(["-af", "volumedetect", "-f", "null", "-"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stderr).into_owned();
        let at = text.find("mean_volume: ").expect("no level") + 13;
        text[at..].split(' ').next().unwrap().parse().unwrap()
    }

    /// Four seconds of quiet talk (a tone in the centre, or in both sides of
    /// a stereo track), then four of loud noise.
    fn film(dir: &std::path::Path, layout: &str) -> PathBuf {
        let f = dir.join(format!("{layout}.wav"));
        let talk = "0.05*sin(2*PI*900*t)*lt(t,4)";
        let bang = "0.7*(random(0)*2-1)*gte(t,4)";
        let (n, expr) = match layout {
            "stereo" => (2, vec![format!("{talk}+{bang}"); 2]),
            _ => {
                let mut v = vec![bang.to_string(); if layout == "7.1" { 8 } else { 6 }];
                v[2] = talk.to_string();
                (v.len(), v)
            }
        };
        let ok = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("aevalsrc='{}':c={layout}:s=48000:d=8", expr.join("|")))
            .args(["-ac", &n.to_string()])
            .arg(&f)
            .status()
            .unwrap();
        assert!(ok.success());
        f
    }

    #[test]
    #[ignore = "needs ffmpeg"]
    fn night_brings_talk_and_bangs_closer() {
        let dir = std::env::temp_dir().join(format!("palantiri-night-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for layout in ["stereo", "5.1", "5.1(side)", "7.1"] {
            let src = film(&dir, layout);
            for channels in [2, 6] {
                let gap = |night: Option<&str>| {
                    let q = ConvertQuery {
                        channels: Some(channels),
                        night: night.map(String::from),
                        height: None, start: None, audio: None, format: None, video: None, burn: None, length: None,
                    };
                    let out = dir.join("out.mka");
                    let ok = std::process::Command::new("ffmpeg")
                        .args(["-loglevel", "error", "-y", "-i"])
                        .arg(&src)
                        .args(audio_args(&q, "384k"))
                        .arg(&out)
                        .status()
                        .unwrap();
                    assert!(ok.success(), "{layout} to {channels}");
                    let (talk, bang) = (level(&out, "1", "2"), level(&out, "5", "2"));
                    (talk, bang)
                };
                let (day, night) = (gap(None), gap(Some("1")));
                println!("{layout} to {channels}: {day:?} -> {night:?}");
                assert!(night.1 < day.1 - 3.0, "bangs aren't quieter: {layout} to {channels}");
                assert!(night.0 > day.0 - 1.0, "voices got quieter: {layout} to {channels}");
                assert!((night.1 - night.0) < (day.1 - day.0) - 8.0, "not closer: {layout} to {channels}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_filter_unless_asked() {
        let q = ConvertQuery {
            channels: None, night: Some("0".into()),
            height: None, start: None, audio: None, format: None, video: None, burn: None, length: None,
        };
        assert_eq!(audio_args(&q, "384k"), ["-c:a", "aac", "-ac", "2", "-b:a", "192k"]);
    }
}

#[cfg(test)]
mod green_tests {
    #[test]
    fn counts_padding_rows_only() {
        let (w, h) = (4, 6);
        let mut px = vec![0u8; w * h * 3];
        // Rows 0-2 picture (grey), row 3 black letterbox... rows 4-5 green.
        for r in 0..3 {
            for c in 0..w { px[(r * w + c) * 3..(r * w + c) * 3 + 3].copy_from_slice(&[120, 120, 120]); }
        }
        for r in 4..6 {
            for c in 0..w { px[(r * w + c) * 3..(r * w + c) * 3 + 3].copy_from_slice(&[0, 100, 0]); }
        }
        assert_eq!(super::count_green_rows(&px, w, h), 2);
        let black = vec![0u8; w * h * 3];
        assert_eq!(super::count_green_rows(&black, w, h), 0);
    }
}

#[cfg(test)]
mod badge_tests {
    use super::{picture_badges, sound_badges, VideoInfo};
    use serde_json::{json, Value};

    fn badges(audio: Value) -> Vec<String> {
        sound_badges(&serde_json::from_value::<Vec<_>>(audio).unwrap())
    }

    fn track(codec: &str, profile: Option<&str>, channels: u32, title: &str) -> Value {
        json!({"index": 1, "codec_type": "audio", "codec_name": codec, "profile": profile, "channels": channels,
            "tags": {"language": "eng", "title": title}})
    }

    #[test]
    fn names_what_the_film_has() {
        let one = |c, p, n| badges(json!([track(c, p, n, "English")]));
        assert_eq!(one("ac3", None, 6), ["Dolby Digital 5.1"]);
        assert_eq!(one("eac3", Some("Dolby Digital Plus"), 6), ["Dolby Digital Plus 5.1"]);
        assert_eq!(one("eac3", Some("Dolby Digital Plus + Dolby Atmos"), 6), ["Dolby Atmos", "Dolby Digital Plus 5.1"]);
        assert_eq!(one("truehd", Some("Dolby TrueHD + Dolby Atmos"), 8), ["Dolby Atmos", "Dolby TrueHD 7.1"]);
        assert_eq!(one("dts", Some("DTS-HD MA + DTS:X"), 8), ["DTS:X", "DTS-HD Master Audio 7.1"]);
        assert_eq!(one("dts", Some("DTS"), 6), ["DTS 5.1"]);
        assert_eq!(one("aac", Some("LC"), 2), ["AAC Stereo"]);
        assert_eq!(one("opus", None, 8), ["Opus 7.1"]);
        assert!(badges(json!([])).is_empty());
    }

    #[test]
    fn names_the_picture() {
        let of = |width, transfer: &str, dv: Option<i64>, plus| {
            let v = VideoInfo {
                width: Some(width),
                height: Some(800),
                transfer: Some(transfer.into()),
                hdr: transfer != "bt709",
                dolby_vision: dv.is_some(),
                dv_compat: dv,
                ..Default::default()
            };
            picture_badges(&v, plus)
        };
        assert_eq!(of(3840, "smpte2084", None, false), ["4K", "HDR10"]);
        assert_eq!(of(3840, "smpte2084", None, true), ["4K", "HDR10+"]);
        assert_eq!(of(3840, "smpte2084", Some(1), false), ["4K", "Dolby Vision", "HDR10"]);
        assert_eq!(of(3840, "smpte2084", Some(0), false), ["4K", "Dolby Vision"]);
        assert_eq!(of(1920, "arib-std-b67", None, false), ["1080p", "HLG"]);
        assert_eq!(of(1920, "bt709", None, false), ["1080p"]);
        assert_eq!(of(3840, "unknown", None, false), ["4K", "HDR"]);
        assert!(picture_badges(&VideoInfo::default(), false).is_empty());
    }

    #[test]
    fn picks_the_best_track_but_no_commentary_or_other_language() {
        let mut dub = track("truehd", Some("Dolby TrueHD + Dolby Atmos"), 8, "German");
        dub["tags"]["language"] = json!("ger");
        let all = json!([
            track("opus", None, 2, "English"),
            track("opus", None, 6, "English"),
            track("eac3", Some("Dolby Digital Plus + Dolby Atmos"), 8, "Director's commentary"),
            dub,
        ]);
        assert_eq!(badges(all), ["Opus 5.1"]);
        // An older ffprobe: only the track's name tells.
        assert_eq!(badges(json!([track("ac3", None, 6, "English"), track("eac3", None, 6, "DDP Atmos")])), ["Dolby Atmos", "Dolby Digital Plus 5.1"]);
    }
}
