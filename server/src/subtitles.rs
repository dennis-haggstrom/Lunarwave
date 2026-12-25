//! Subtitle files that sit next to a video (`Film.en.srt`,
//! `Film.sv.forced.srt`). Subtitles inside the video file need nothing
//! here: mpv in the apps reads them directly.

use std::path::{Path, PathBuf};

use serde::Serialize;

const EXTS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub"];

#[derive(Debug, Serialize, Clone)]
pub struct Subtitle {
    pub index: usize,
    /// Language code or name from the file name, e.g. "en", "Swedish".
    pub language: Option<String>,
    pub forced: bool,
    /// For the deaf and hard of hearing (SDH / HI / CC).
    #[serde(default)]
    pub sdh: bool,
    pub format: String,
    /// Inside the video file rather than next to it. The apps read these
    /// themselves when playing the original file; the server only hands
    /// them out (as WebVTT) for converted streams, which carry no subtitles.
    #[serde(default)]
    pub embedded: bool,
    #[serde(skip)]
    pub path: PathBuf,
    /// Position among the file's subtitle streams, for embedded ones.
    #[serde(skip)]
    pub stream: Option<usize>,
    /// A picture subtitle (PGS, DVD) that the web player and the Samsung
    /// page show by asking the converted stream to burn it in:
    /// `/convert?burn=<this>`. Only listed with `?pictures=true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub burn: Option<usize>,
}

pub fn find(video: &Path) -> Vec<Subtitle> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem().and_then(|s| s.to_str()))
    else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            ext.is_some_and(|e| EXTS.contains(&e.as_str()))
                // A bad track the fixer took out, on its way to the recycle bin.
                && !name.contains(".replaced.")
                // "Film 1" must not take what belongs to "Film 10".
                && name.strip_prefix(stem).is_some_and(|r| !r.starts_with(char::is_alphanumeric))
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .enumerate()
        .map(|(index, path)| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let middle = name[stem.len()..].trim_start_matches(['.', '_', '-', ' ']);
            let parts: Vec<&str> = middle.split('.').collect();
            let format = parts
                .last()
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            let tags: Vec<String> = parts[..parts.len().saturating_sub(1)]
                .iter()
                .map(|t| t.to_ascii_lowercase())
                .collect();
            let forced = tags.iter().any(|t| t == "forced");
            let sdh = tags
                .iter()
                .any(|t| matches!(t.as_str(), "sdh" | "cc" | "hi"));
            let language = tags
                .iter()
                .find(|t| !matches!(t.as_str(), "forced" | "sdh" | "cc" | "hi" | "default"))
                .cloned();
            Subtitle {
                burn: None,
                index,
                language,
                forced,
                sdh,
                format,
                embedded: false,
                path,
                stream: None,
            }
        })
        .collect()
}

pub fn content_type(format: &str) -> &'static str {
    match format {
        "vtt" => "text/vtt; charset=utf-8",
        "srt" => "application/x-subrip; charset=utf-8",
        _ => "text/plain; charset=utf-8",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_side_files() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("Alien (1979).mkv");
        for f in [
            "Alien (1979).mkv",
            "Alien (1979).en.srt",
            "Alien (1979).sv.forced.srt",
            "Other.srt",
            "Alien (1979)2.en.srt",
            "Alien (1979).nfo",
            "Alien (1979).replaced.en.srt",
        ] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        let subs = find(&v);
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].language.as_deref(), Some("en"));
        assert!(!subs[0].forced);
        assert_eq!(subs[1].language.as_deref(), Some("sv"));
        assert!(subs[1].forced);
    }
}
