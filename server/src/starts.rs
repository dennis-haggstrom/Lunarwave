//! Saved starts: the first minute of the newest films, already converted
//! the way the Chromecast 4K asks for them (720p, stereo). Play from the
//! start sends that minute at once while ffmpeg gets going on the rest,
//! so a converted film starts as fast as one played directly.
//!
//! Only "play from the start" uses it; resuming or seeking converts as
//! before. About 25 MB a film, 20 films, kept in data/starts.

use std::path::{Path, PathBuf};

use crate::AppState;
use crate::media::ConvertQuery;

/// Seconds saved at the start of each film.
pub const SECS: f64 = 60.0;
const FILMS: i64 = 20;
const HEIGHT: u32 = 720;

fn dir(config: &crate::Config) -> PathBuf {
    config.data_dir.join("starts")
}

/// Which saved file fits this file and these choices (a changed file
/// gets a new name, so an old start is never used for it).
async fn name(path: &str, height: u32, audio: Option<u32>, channels: Option<u32>) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let meta = tokio::fs::metadata(path).await.ok()?;
    let mtime = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, meta.len(), mtime, height, audio.unwrap_or(0), channels.unwrap_or(2) >= 6).hash(&mut h);
    Some(format!("{:016x}.ts", h.finish()))
}

/// The saved first minute for this request, opened, when there is one.
pub async fn saved(config: &crate::Config, path: &str, height: u32, audio: Option<u32>, channels: Option<u32>) -> Option<tokio::fs::File> {
    let n = name(path, height, audio, channels).await?;
    tokio::fs::File::open(dir(config).join(n)).await.ok()
}

/// The audio track the app picks on a stereo device: the first stereo
/// track that isn't commentary, else the first one.
async fn stereo_track(path: &str) -> Option<u32> {
    let tracks = crate::media::audio_streams(path).await.ok()?;
    let talk = |t: &crate::media::AudioStream| {
        t.title.as_deref().is_some_and(|x| {
            let x = x.to_ascii_lowercase();
            x.contains("commentary") || x.contains("kommentar")
        })
    };
    tracks
        .iter()
        .find(|t| t.channels.unwrap_or(2) <= 2 && !talk(t))
        .or_else(|| tracks.iter().find(|t| !talk(t)))
        .map(|t| t.index)
}

async fn make(config: &crate::Config, path: &str, out: &Path, audio: Option<u32>) -> anyhow::Result<()> {
    use std::process::Stdio;
    let q = ConvertQuery { height: Some(HEIGHT), start: None, audio, channels: None, format: None, video: None };
    let hw = crate::media::hardware(config);
    let hdr = crate::media::video_info(path).await.hdr;
    let tmp = out.with_extension("part");
    let mut last = String::new();
    for tonemap in if hdr { vec![true, false] } else { vec![false] } {
        let mut cmd = crate::media::convert_cmd_with(config, path, &q, HEIGHT, "3000k", hw, tonemap, Some(SECS), None);
        let file = std::fs::File::create(&tmp)?;
        cmd.stdout(Stdio::from(file)).stderr(Stdio::piped()).kill_on_drop(true);
        let o = cmd.spawn()?.wait_with_output().await?;
        if o.status.success() && tokio::fs::metadata(&tmp).await.map(|m| m.len() > 20_000).unwrap_or(false) {
            tokio::fs::rename(&tmp, out).await?;
            return Ok(());
        }
        let size = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
        last = format!(
            "{} ({}, {size} bytes)",
            String::from_utf8_lossy(&o.stderr).lines().filter(|l| !l.contains('=')).last().unwrap_or(""),
            o.status
        );
    }
    let _ = tokio::fs::remove_file(&tmp).await;
    anyhow::bail!("ffmpeg: {last}")
}

/// Keeps the newest films' starts saved, and drops the rest.
pub async fn run_forever(s: AppState) {
    let after = std::env::var("PALANTIRI_STARTS_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    tokio::time::sleep(std::time::Duration::from_secs(after)).await;
    loop {
        if let Err(e) = once(&s).await {
            tracing::warn!("saved starts: {e:#}");
        }
        tokio::time::sleep(std::time::Duration::from_secs(3 * 3600)).await;
    }
}

async fn once(s: &AppState) -> anyhow::Result<()> {
    let d = dir(&s.config);
    tokio::fs::create_dir_all(&d).await?;
    let films: Vec<(String,)> = sqlx::query_as("SELECT path FROM movies WHERE missing = 0 ORDER BY added_at DESC LIMIT ?")
        .bind(FILMS)
        .fetch_all(&s.db)
        .await?;
    let mut keep = std::collections::HashSet::new();
    let mut made = 0;
    for (path,) in films {
        let audio = stereo_track(&path).await;
        let Some(n) = name(&path, HEIGHT, audio, None).await else { continue };
        keep.insert(n.clone());
        let out = d.join(&n);
        if tokio::fs::try_exists(&out).await.unwrap_or(false) {
            continue;
        }
        match make(&s.config, &path, &out, audio).await {
            Ok(()) => made += 1,
            Err(e) => tracing::warn!("saved start for {path}: {e:#}"),
        }
    }
    let mut rd = tokio::fs::read_dir(&d).await?;
    while let Some(e) = rd.next_entry().await? {
        let n = e.file_name().to_string_lossy().into_owned();
        if !keep.contains(&n) {
            let _ = tokio::fs::remove_file(e.path()).await;
        }
    }
    if made > 0 {
        tracing::info!("saved the first minute of {made} films");
    }
    Ok(())
}
