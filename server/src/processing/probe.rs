//! Everything ffprobe says about a file that the flows need.

use std::collections::HashMap;

use serde::Deserialize;
use tokio::process::Command;

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub struct Disposition {
    #[serde(default)]
    pub default: i32,
    #[serde(default)]
    pub forced: i32,
    #[serde(default)]
    pub comment: i32,
    #[serde(default)]
    pub hearing_impaired: i32,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Stream {
    pub index: u32,
    pub codec_type: Option<String>,
    pub codec_name: Option<String>,
    /// "Dolby Digital Plus + Dolby Atmos", say.
    pub profile: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub channels: Option<u32>,
    pub channel_layout: Option<String>,
    pub bit_rate: Option<String>,
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub color_space: Option<String>,
    pub avg_frame_rate: Option<String>,
    pub pix_fmt: Option<String>,
    pub field_order: Option<String>,
    pub sample_rate: Option<String>,
    #[serde(default)]
    pub side_data_list: Vec<serde_json::Value>,
    #[serde(default)]
    pub tags: HashMap<String, String>,
    #[serde(default)]
    pub disposition: Disposition,
}

impl Stream {
    fn tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn title(&self) -> Option<&str> {
        self.tag("title")
    }
    pub fn language(&self) -> Option<&str> {
        self.tag("language").filter(|l| *l != "und")
    }
    /// Frames per second, from "24000/1001".
    pub fn fps(&self) -> Option<f64> {
        let r = self.avg_frame_rate.as_deref()?;
        let (n, d) = r.split_once('/').unwrap_or((r, "1"));
        let (n, d) = (n.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
        (n > 0.0 && d > 0.0).then(|| n / d)
    }
    /// The Dolby Vision profile (5, 7, 8 …), when the picture has it.
    pub fn dolby_vision(&self) -> Option<i64> {
        self.side_data_list.iter().find_map(|d| d["dv_profile"].as_i64())
    }
    /// Bits per colour: 8, 10 or 12.
    pub fn bits(&self) -> u32 {
        let f = self.pix_fmt.as_deref().unwrap_or_default();
        // The digits end the name but for the byte order: "yuv420p10le", "p010le".
        let f = f.trim_end_matches("le").trim_end_matches("be");
        [10, 12, 14, 16].into_iter().find(|n| f.ends_with(&format!("p{n}")) || f.ends_with(&format!("p0{n}")) || f.ends_with(&format!("gray{n}"))).unwrap_or(8)
    }
    pub fn sample_rate(&self) -> Option<u32> {
        self.sample_rate.as_deref()?.parse().ok()
    }
    pub fn is_codec(&self, c: &str) -> bool {
        self.codec_name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(c))
    }
    /// Bits per second, from the stream or mkvmerge's statistics tags.
    pub fn bps(&self) -> Option<u64> {
        self.bit_rate
            .as_deref()
            .and_then(|b| b.parse().ok())
            .or_else(|| {
                self.tags
                    .iter()
                    .find(|(k, _)| k.to_ascii_uppercase().starts_with("BPS"))
                    .and_then(|(_, v)| v.parse().ok())
            })
    }
    /// "eng, ac3 5.1, Director's commentary"
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(l) = self.language() {
            parts.push(l.to_string());
        }
        let mut c = self.codec_name.clone().unwrap_or_default();
        if let Some(ch) = self.channels {
            c.push(' ');
            c.push_str(super::flows::layout_name(ch));
        }
        parts.push(c);
        if let Some(t) = self.title() {
            parts.push(t.to_string());
        }
        parts.join(", ")
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Format {
    pub duration: Option<String>,
    #[serde(default)]
    pub size: Option<String>,
    pub bit_rate: Option<String>,
    /// "matroska,webm", say.
    pub format_name: Option<String>,
    #[serde(default)]
    pub tags: HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Chapter {
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    #[serde(default)]
    pub tags: HashMap<String, String>,
}

impl Chapter {
    pub fn start(&self) -> f64 {
        self.start_time.as_deref().and_then(|t| t.parse().ok()).unwrap_or(0.0)
    }
    pub fn end(&self) -> f64 {
        self.end_time.as_deref().and_then(|t| t.parse().ok()).unwrap_or(0.0)
    }
    pub fn title(&self) -> &str {
        self.tags.get("title").map_or("", String::as_str)
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Probe {
    #[serde(default)]
    pub streams: Vec<Stream>,
    #[serde(default)]
    pub format: Format,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
}

impl Probe {
    fn of(&self, kind: &str) -> Vec<&Stream> {
        self.streams
            .iter()
            .filter(|s| s.codec_type.as_deref() == Some(kind))
            .collect()
    }
    /// The main picture (not cover art).
    pub fn video(&self) -> Option<&Stream> {
        self.streams.iter().find(|s| {
            s.codec_type.as_deref() == Some("video")
                && !matches!(s.codec_name.as_deref(), Some("mjpeg" | "png" | "bmp"))
        })
    }
    pub fn audio(&self) -> Vec<&Stream> {
        self.of("audio")
    }
    pub fn subtitles(&self) -> Vec<&Stream> {
        self.of("subtitle")
    }
    pub fn duration(&self) -> Option<f64> {
        self.format.duration.as_deref().and_then(|d| d.parse().ok())
    }
    /// Video bitrate in kbit/s: the stream's own, else the whole file's
    /// minus the audio.
    pub fn video_kbps(&self) -> Option<u32> {
        if let Some(b) = self.video().and_then(Stream::bps) {
            return Some((b / 1000) as u32);
        }
        let total: u64 = self.format.bit_rate.as_deref()?.parse().ok()?;
        let audio: u64 = self
            .audio()
            .iter()
            .map(|a| a.bps().unwrap_or(total / 20))
            .sum();
        Some((total.saturating_sub(audio) / 1000) as u32)
    }
}

pub async fn probe(path: &str) -> anyhow::Result<Probe> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration,bit_rate,size,format_name:format_tags:chapter=start_time,end_time:chapter_tags=title:stream=index,codec_type,codec_name,profile,width,height,channels,channel_layout,bit_rate,color_primaries,color_transfer,color_space,avg_frame_rate,pix_fmt,field_order,sample_rate:stream_tags:stream_disposition:stream_side_data",
            "-show_chapters",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .await?;
    if !out.status.success() {
        anyhow::bail!(
            "ffprobe could not read the file: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}
