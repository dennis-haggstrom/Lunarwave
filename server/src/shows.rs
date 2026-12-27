//! Finds TV shows: one folder per show under each show folder, episodes
//! anywhere inside it (usually in `Season N` folders). Never changes files.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use walkdir::WalkDir;

use crate::names;
use crate::scanner::{SKIP_DIRS, ScanReport};
use crate::{AppState, now};

struct Found {
    show_dir: String,
    show_name: String,
    path: String,
    season: i32,
    episode: i32,
    size: u64,
}

fn walk(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out;
    };
    for show in entries.filter_map(Result::ok).filter(|e| e.path().is_dir()) {
        let show_name = show.file_name().to_string_lossy().to_string();
        if show_name.starts_with('.') || show_name.starts_with('@') {
            continue;
        }
        for e in WalkDir::new(show.path())
            .follow_links(true)
            .into_iter()
            .filter_entry(|e| {
                let n = e.file_name().to_string_lossy().to_lowercase();
                !(e.file_type().is_dir()
                    && e.depth() > 0
                    && (SKIP_DIRS.contains(&n.as_str()) || n.starts_with('.')))
            })
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file() && names::is_video(e.path()))
        {
            let stem = e
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if stem.to_lowercase().contains("sample") {
                continue;
            }
            let season_dir = e
                .path()
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str());
            if let Some((season, episode)) = names::episode_numbers(stem, season_dir) {
                out.push(Found {
                    show_dir: show.path().to_string_lossy().to_string(),
                    show_name: show_name.clone(),
                    path: e.path().to_string_lossy().to_string(),
                    season,
                    episode,
                    size: e.metadata().map(|m| m.len()).unwrap_or(0),
                });
            }
        }
    }
    out
}

pub async fn scan(state: &AppState, report: &mut ScanReport) -> anyhow::Result<()> {
    let mut seen_eps = HashSet::new();
    let mut seen_shows = HashSet::new();
    let mut scanned_roots = Vec::new();
    for root in &state.config.show_dirs {
        if !root.is_dir() {
            if state.config.show_dirs.len() > 1 || root != Path::new("/media/tv") {
                tracing::warn!("show folder {} is not available, skipping", root.display());
                report.skipped_folders.push(root.display().to_string());
            }
            continue;
        }
        scanned_roots.push(root.clone());
        let r = root.clone();
        let found = tokio::task::spawn_blocking(move || walk(&r)).await?;
        if found.is_empty() && crate::scanner::gone_quiet(state, "episodes", root).await? {
            report.skipped_folders.push(root.display().to_string());
            scanned_roots.pop();
            continue;
        }
        let mut show_ids: HashMap<String, i64> = HashMap::new();
        let on_disk: HashSet<String> = found.iter().map(|f| f.path.clone()).collect();
        // As for films: an episode that is the same is not written again.
        let before: HashMap<String, (i32, i32, Option<i64>, bool)> =
            sqlx::query_as::<_, (String, i32, i32, Option<i64>, bool)>(
                "SELECT path, season, episode, size_bytes, missing FROM episodes",
            )
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .map(|(p, season, episode, size, gone)| (p, (season, episode, size, gone)))
            .collect();
        for f in found {
            report.episodes_found += 1;
            let show_id = match show_ids.get(&f.show_dir) {
                Some(id) => *id,
                None => {
                    let parsed = names::parse(&f.show_name);
                    let existing: Option<(i64,)> =
                        sqlx::query_as("SELECT id FROM shows WHERE path = ?")
                            .bind(&f.show_dir)
                            .fetch_optional(&state.db)
                            .await?;
                    let id = match existing {
                        Some((id,)) => {
                            sqlx::query("UPDATE shows SET missing = 0 WHERE id = ? AND missing = 1")
                                .bind(id)
                                .execute(&state.db)
                                .await?;
                            id
                        }
                        None => {
                            report.shows_added += 1;
                            sqlx::query("INSERT INTO shows (path, title, year, tmdb_id, added_at) VALUES (?, ?, ?, ?, ?)")
                                .bind(&f.show_dir)
                                .bind(&parsed.title)
                                .bind(parsed.year)
                                .bind(parsed.tmdb_id)
                                .bind(now())
                                .execute(&state.db)
                                .await?
                                .last_insert_rowid()
                        }
                    };
                    show_ids.insert(f.show_dir.clone(), id);
                    seen_shows.insert(id);
                    id
                }
            };
            seen_eps.insert(f.path.clone());
            if before.get(&f.path) == Some(&(f.season, f.episode, Some(f.size as i64), false)) {
                continue;
            }
            crate::processing::library_changed();
            // As for films: another file under the same name.
            let known = before.get(&f.path);
            let mut gone = known.is_some_and(|b| b.3);
            let mut better = known.is_some_and(|b| b.2 != Some(f.size as i64)) && crate::prepare::replaced(state, &f.path).await;
            let mut moved = false;
            // An upgraded episode (new file name): move the old row over,
            // so progress and "watched" stay.
            let old: Option<(i64, String)> = sqlx::query_as(
                "SELECT id, path FROM episodes WHERE show_id = ? AND season = ? AND episode = ? AND path != ? \
                 AND NOT EXISTS (SELECT 1 FROM episodes x WHERE x.path = ?)",
            )
            .bind(show_id)
            .bind(f.season)
            .bind(f.episode)
            .bind(&f.path)
            .bind(&f.path)
            .fetch_optional(&state.db)
            .await?;
            if let Some((id, old_path)) = old {
                if !on_disk.contains(&old_path) {
                    sqlx::query("UPDATE episodes SET path = ?, missing = 0 WHERE id = ?")
                        .bind(&f.path)
                        .bind(id)
                        .execute(&state.db)
                        .await?;
                    moved = true;
                    gone = before.get(&old_path).is_some_and(|b| b.3);
                    better = crate::prepare::replaced(state, &f.path).await;
                }
            }
            let (id,): (i64,) = sqlx::query_as(
                "INSERT INTO episodes (show_id, path, season, episode, size_bytes, added_at) VALUES (?, ?, ?, ?, ?, ?) \
                 ON CONFLICT(path) DO UPDATE SET size_bytes = excluded.size_bytes, missing = 0, \
                 season = excluded.season, episode = excluded.episode RETURNING id",
            )
            .bind(show_id)
            .bind(&f.path)
            .bind(f.season)
            .bind(f.episode)
            .bind(f.size as i64)
            .bind(now())
            .fetch_one(&state.db)
            .await?;
            // New ones are finished before they are shown (prepare.rs); not
            // when a library is read for the first time.
            let new = !before.contains_key(&f.path) && !moved;
            if !before.is_empty() && (new || better) {
                crate::prepare::add(&state.db, "episode", id, new || gone).await?;
            }
        }
    }

    let known: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, path FROM episodes WHERE missing = 0")
            .fetch_all(&state.db)
            .await?;
    for (id, path) in known {
        if scanned_roots
            .iter()
            .any(|r| Path::new(&path).starts_with(r))
            && !seen_eps.contains(&path)
        {
            sqlx::query("UPDATE episodes SET missing = 1 WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await?;
        }
    }
    let shows: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM shows WHERE missing = 0")
        .fetch_all(&state.db)
        .await?;
    for (id, path) in shows {
        if scanned_roots
            .iter()
            .any(|r| Path::new(&path).starts_with(r))
            && !seen_shows.contains(&id)
        {
            sqlx::query("UPDATE shows SET missing = 1 WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await?;
        }
    }

    if let Some(tmdb) = &state.tmdb {
        let todo: Vec<(i64, String, Option<i32>, Option<i64>, String)> = sqlx::query_as(
            "SELECT id, title, year, tmdb_id, path FROM shows WHERE matched = 0 AND missing = 0",
        )
        .fetch_all(&state.db)
        .await?;
        for (id, title, year, tmdb_id, path) in todo {
            let imdb = std::path::Path::new(&path).file_name().and_then(|n| names::parse(&n.to_string_lossy()).imdb_id);
            if let Err(e) = match_show(state, tmdb, id, &title, year, tmdb_id, imdb).await {
                tracing::warn!("TMDB lookup for show {title:?} failed: {e:#}");
            } else {
                crate::extras::MATCHED.notify_one();
            }
        }
        // Episode names and stills, one season at a time. A new episode often
        // gets its name and picture on TMDB days after it aired, so those
        // without are asked for again a few times a day, for a month.
        let again = ask_again();
        let seasons: Vec<(i64, i64, i32)> = sqlx::query_as(
            "SELECT DISTINCT s.id, s.tmdb_id, e.season FROM episodes e JOIN shows s ON s.id = e.show_id \
             WHERE e.missing = 0 AND s.tmdb_id IS NOT NULL AND s.matched = 1 AND (e.matched = 0 OR (? \
             AND julianday(e.added_at) > julianday('now', '-30 days') \
             AND (e.still IS NULL OR COALESCE(e.title, '') = '' OR e.title = 'Episode ' || e.episode)))",
        )
        .bind(again)
        .fetch_all(&state.db)
        .await?;
        for (show_id, tmdb_id, season) in seasons {
            if let Err(e) = match_season(state, tmdb, show_id, tmdb_id, season).await {
                tracing::warn!("TMDB season {season} of show {tmdb_id} failed: {e:#}");
            }
        }
    }
    Ok(())
}

/// True once every six hours (and at the first scan after a start).
fn ask_again() -> bool {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let due = last.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(6 * 3600));
    if due {
        *last = Some(std::time::Instant::now());
    }
    due
}

async fn match_show(
    state: &AppState,
    tmdb: &crate::tmdb::Tmdb,
    id: i64,
    title: &str,
    year: Option<i32>,
    tmdb_id: Option<i64>,
    imdb: Option<String>,
) -> anyhow::Result<()> {
    let by_imdb = match (&tmdb_id, &imdb) {
        (None, Some(i)) => tmdb.find_imdb(i, "tv").await?,
        _ => None,
    };
    let tmdb_id = match tmdb_id.or(by_imdb) {
        Some(t) => t,
        None => match tmdb.find_show(title, year).await? {
            Some(t) => t,
            None => return Ok(()),
        },
    };
    let d = tmdb.show(tmdb_id).await?;
    let images = state.config.images_dir();
    let poster = match &d.poster_path {
        Some(p) => Some(tmdb.cache_image(p, "w500", &images).await?),
        None => None,
    };
    let backdrop = match &d.backdrop_path {
        Some(p) => Some(tmdb.cache_image(p, "w1280", &images).await?),
        None => None,
    };
    let genres = d
        .genres
        .iter()
        .map(|g| g.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    sqlx::query(
        "UPDATE shows SET title = ?, year = COALESCE(?, year), overview = ?, tmdb_id = ?, rating = ?, genres = ?, \
         poster = ?, backdrop = ?, matched = 1 WHERE id = ?",
    )
    .bind(&d.name)
    .bind(d.year())
    .bind(&d.overview)
    .bind(d.id)
    .bind(d.vote_average)
    .bind(genres)
    .bind(poster)
    .bind(backdrop)
    .bind(id)
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn match_season(
    state: &AppState,
    tmdb: &crate::tmdb::Tmdb,
    show_id: i64,
    tmdb_id: i64,
    season: i32,
) -> anyhow::Result<()> {
    let s = tmdb.season(tmdb_id, season).await?;
    let images = state.config.images_dir();
    for ep in s.episodes {
        let still = match &ep.still_path {
            Some(p) => tmdb.cache_image(p, "w300", &images).await.ok(),
            None => None,
        };
        sqlx::query(
            "UPDATE episodes SET title = COALESCE(?, title), overview = COALESCE(?, overview), still = COALESCE(?, still), runtime_min = ?, air_date = ?, matched = 1 \
             WHERE show_id = ? AND season = ? AND episode = ?",
        )
        .bind(&ep.name)
        .bind(&ep.overview)
        .bind(still)
        .bind(ep.runtime)
        .bind(&ep.air_date)
        .bind(show_id)
        .bind(season)
        .bind(ep.episode_number)
        .execute(&state.db)
        .await?;
    }
    // Episodes TMDB doesn't know stay unmatched-but-done.
    sqlx::query("UPDATE episodes SET matched = 1 WHERE show_id = ? AND season = ?")
        .bind(show_id)
        .bind(season)
        .execute(&state.db)
        .await?;
    Ok(())
}
