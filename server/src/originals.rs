//! The original of a converted film is deleted for good once the new version
//! is ready: whole in the library, its sound and subtitles checked (see
//! versions.rs). Until then it lies in the recycle bin.
//!
//! So is the copy of a converted film that putting its subtitles in leaves
//! there.
//!
//! Only files noted by one of these two are deleted. What was in the recycle bin
//! before, or came there another way, stays.

use std::path::{Path, PathBuf};

use crate::{AppState, now, prepare, processing};

/// Whether it is done for films, and for episodes.
pub async fn on(s: &AppState) -> (bool, bool) {
    let get = async |key: &str, unset: bool| {
        let v: Result<Option<String>, _> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(&s.db).await;
        match v {
            Ok(v) => v.map_or(unset, |v| v == "1"),
            // Not sure: then nothing is deleted.
            Err(_) => false,
        }
    };
    (get("delete_originals_films", true).await, get("delete_originals_episodes", false).await)
}

pub async fn set(s: &AppState, films: bool, episodes: bool) -> sqlx::Result<()> {
    for (key, v) in [("delete_originals_films", films), ("delete_originals_episodes", episodes)] {
        sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind(key).bind(if v { "1" } else { "0" }).execute(&s.db).await?;
    }
    Ok(())
}

/// A conversion moved the file it was made from to the recycle bin.
pub(crate) async fn note(s: &AppState, job: i64, path: &Path) {
    let Some(stamp) = processing::stamp(path).await else { return };
    let r = sqlx::query("INSERT INTO originals (job_id, job_at, path, stamp, at) SELECT id, created_at, ?, ?, ? FROM jobs WHERE id = ? AND action = 'flow'")
        .bind(path.to_string_lossy())
        .bind(stamp)
        .bind(now())
        .bind(job)
        .execute(&s.db)
        .await;
    if let Err(e) = r {
        tracing::warn!("{} stays in the recycle bin: {e}", path.display());
    }
}

/// The subtitle fix moved the film as it was to the recycle bin. Noted only if
/// that was a converted one: of others it is the original.
pub(crate) async fn note_copy(s: &AppState, kind: &str, item: i64, path: &Path, converted: Option<(i64, String)>) {
    let (Some(stamp), Some((job, job_at))) = (processing::stamp(path).await, converted) else { return };
    let r = sqlx::query("INSERT INTO originals (job_id, job_at, path, stamp, at, copy) VALUES (?, ?, ?, ?, ?, 1)")
        .bind(job)
        .bind(job_at)
        .bind(path.to_string_lossy())
        .bind(stamp)
        .bind(now())
        .execute(&s.db)
        .await;
    if let Err(e) = r {
        tracing::warn!("the copy of {kind} {item} stays in the recycle bin: {e}");
    }
}

/// The conversion that the film in the library came from, if it did.
pub(crate) async fn conversion_of(s: &AppState, kind: &str, item: i64, path: &str) -> Option<(i64, String)> {
    let (job, at, state, stamp): (i64, String, String, Option<String>) = sqlx::query_as(
        "SELECT job_id, job_at, state, stamp FROM new_versions WHERE kind = ? AND item_id = ? AND placed_at IS NOT NULL AND state IN ('checking', 'ready') ORDER BY id DESC LIMIT 1",
    )
    .bind(kind)
    .bind(item)
    .fetch_optional(&s.db)
    .await
    .ok()??;
    // Another file may have come from somewhere else since it was ready.
    let still = state == "checking" || stamp == processing::stamp(Path::new(path)).await || !prepare::replaced(s, path).await;
    still.then_some((job, at))
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    path: String,
    stamp: String,
    kind: String,
    item_id: i64,
    title: String,
    note: String,
    ready: Option<String>,
    copy: bool,
}

/// Deletes the originals whose new version is ready.
pub(crate) async fn clear(s: &AppState) -> anyhow::Result<()> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT o.id, o.path, o.stamp, v.kind, v.item_id, v.title, v.note, v.stamp AS ready, o.copy FROM originals o \
         JOIN new_versions v ON v.job_id = o.job_id AND v.job_at = o.job_at WHERE v.state = 'ready' AND v.item_id IS NOT NULL ORDER BY o.id",
    )
    .fetch_all(&s.db)
    .await?;
    for r in rows {
        if let Err(e) = one(s, &r).await {
            tracing::warn!("the original of {}: {e:#}", r.title);
        }
    }
    // Never came into the library, and nobody follows it any more: it stays.
    sqlx::query(
        "DELETE FROM originals WHERE julianday(at) < julianday('now', '-30 days') \
         AND NOT EXISTS (SELECT 1 FROM new_versions v WHERE v.job_id = originals.job_id AND v.job_at = originals.job_at)",
    )
    .execute(&s.db)
    .await?;
    Ok(())
}

async fn one(s: &AppState, r: &Row) -> anyhow::Result<()> {
    let (films, episodes) = on(s).await;
    let film = r.kind == "movie";
    let file = PathBuf::from(&r.path);
    let in_bin = s.config.recycle_dir.as_ref().is_some_and(|b| file.starts_with(b) && file != *b);
    let same = tokio::fs::symlink_metadata(&file).await.is_ok_and(|m| m.is_file()) && processing::stamp(&file).await.as_ref() == Some(&r.stamp);
    // Switched off, emptied by hand, or another file by now: left alone, also later.
    if !(if film { films } else { episodes }) || !in_bin || !same {
        return forget(s, r.id).await;
    }
    let Some(path) = plays(s, r, film).await? else {
        // Changed or being worked on just now: later.
        return Ok(());
    };
    // The original has all of its sound tracks, so it may be needed for this.
    // (The note, and what the check itself says: the note may be from before.)
    let said = r.note.split(", ").find(|n| n.contains("sound")).map(String::from);
    let checked: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM audio_checks WHERE path = ?)").bind(&path).fetch_one(&s.db).await?;
    let found = if checked { prepare::sound_note(s, &path).await?.map(String::from) } else { None };
    // A copy has the same sound as the new version: no use for this.
    if let Some(why) = said.or(found).filter(|_| !r.copy) {
        forget(s, r.id).await?;
        crate::activity::alert(&s.db, "convert", format!("The original of {} stays in the recycle bin, because {why}.", r.title)).await;
        return Ok(());
    }
    let size = tokio::fs::metadata(&file).await?.len();
    let gone = tokio::fs::remove_file(&file).await;
    forget(s, r.id).await?;
    let gb = size as f64 / (1u64 << 30) as f64;
    match gone {
        Ok(()) if r.copy => crate::activity::log(&s.db, "convert", format!("Deleted the copy of {} from before its subtitles were fixed ({gb:.1} GB).", r.title)).await,
        Err(e) if r.copy => crate::activity::alert(&s.db, "convert", format!("The copy of {} from before its subtitles were fixed could not be deleted from the recycle bin: {e}", r.title)).await,
        Ok(()) => crate::activity::log(&s.db, "convert", format!("Deleted the original of {} ({gb:.1} GB).", r.title)).await,
        Err(e) => crate::activity::alert(&s.db, "convert", format!("The original of {} could not be deleted from the recycle bin: {e}", r.title)).await,
    }
    Ok(())
}

/// Where the new version is, when it is in the library and nobody's work in
/// progress.
async fn plays(s: &AppState, r: &Row, film: bool) -> anyhow::Result<Option<String>> {
    let path: Option<String> = sqlx::query_scalar(if film { "SELECT path FROM movies WHERE id = ? AND missing = 0" } else { "SELECT path FROM episodes WHERE id = ? AND missing = 0" })
        .bind(r.item_id)
        .fetch_optional(&s.db)
        .await?;
    let Some(path) = path else { return Ok(None) };
    let now = processing::stamp(Path::new(&path)).await;
    let size = now.as_ref().and_then(|n| n.split_once(':')).and_then(|n| n.0.parse::<u64>().ok()).unwrap_or(0);
    if size == 0 || processing::is_waiting(s, &path).await? {
        return Ok(None);
    }
    // The very file that was found ready, or that one with new subtitles.
    Ok((now == r.ready || !prepare::replaced(s, &path).await).then_some(path))
}

async fn forget(s: &AppState, id: i64) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM originals WHERE id = ?").bind(id).execute(&s.db).await?;
    Ok(())
}
