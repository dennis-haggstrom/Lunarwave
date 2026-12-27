//! Finds films in the movie folders and fetches their details from TMDB.
//! Media folders are only ever read, never changed.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;
use walkdir::WalkDir;

use crate::names::{self, ParsedName};
use crate::{AppState, now};

pub const SKIP_DIRS: &[&str] = &[
    "extras",
    "featurettes",
    "behind the scenes",
    "deleted scenes",
    "trailers",
    "samples",
    "sample",
    "interviews",
    "shorts",
    "@eadir",
    ".recycle.bin",
    "#recycle",
];

#[derive(Debug, Default, Serialize, Clone)]
pub struct ScanReport {
    pub found: usize,
    pub added: usize,
    pub removed: usize,
    pub matched: usize,
    pub unmatched: usize,
    pub episodes_found: usize,
    pub shows_added: usize,
    pub skipped_folders: Vec<String>,
}

fn has_year_or_tag(p: &ParsedName) -> bool {
    p.year.is_some() || p.tmdb_id.is_some() || p.imdb_id.is_some()
}

/// Works out the film's name: the folder name when the file sits in its
/// own folder (`Movies/Alien (1979)/alien.mkv`), else the file name.
pub fn name_for(root: &Path, file: &Path) -> ParsedName {
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let from_file = names::parse(stem);
    let parent = file.parent().filter(|p| *p != root);
    if let Some(folder) = parent.and_then(|p| p.file_name()).and_then(|s| s.to_str()) {
        let from_folder = names::parse(folder);
        if has_year_or_tag(&from_folder) || !has_year_or_tag(&from_file) {
            return ParsedName {
                tmdb_id: from_folder.tmdb_id.or(from_file.tmdb_id),
                imdb_id: from_folder.imdb_id.clone().or(from_file.imdb_id),
                ..from_folder
            };
        }
    }
    from_file
}

pub async fn scan(state: &AppState) -> anyhow::Result<ScanReport> {
    let _guard = state.scan_lock.lock().await;
    let mut report = ScanReport::default();
    let mut seen = HashSet::new();
    let mut scanned_roots = Vec::new();

    for root in &state.config.movie_dirs {
        if !root.is_dir() {
            // An unmounted share must not wipe the library.
            tracing::warn!("movie folder {} is not available, skipping", root.display());
            report.skipped_folders.push(root.display().to_string());
            continue;
        }
        scanned_roots.push(root.clone());
        let root_path = root;
        let root = root.clone();
        let files = tokio::task::spawn_blocking(move || {
            WalkDir::new(&root)
                .follow_links(true)
                .into_iter()
                .filter_entry(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    !(e.file_type().is_dir()
                        && (SKIP_DIRS.contains(&n.as_str()) || n.starts_with('.')))
                })
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_file() && names::is_video(e.path()))
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    !n.contains("sample") && !n.contains("-trailer") && !n.starts_with('.')
                })
                .map(|e| {
                    let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                    let parsed = name_for(&root, e.path());
                    (e.path().to_string_lossy().to_string(), size, parsed)
                })
                .collect::<Vec<_>>()
        })
        .await?;

        if files.is_empty() && gone_quiet(state, "movies", root_path).await? {
            report.skipped_folders.push(root_path.display().to_string());
            scanned_roots.pop();
            continue;
        }

        let on_disk: HashSet<String> = files.iter().map(|f| f.0.clone()).collect();
        // What the database says already; a film that is the same is not
        // written again (nearly all of them, every hour).
        let before: HashMap<String, (Option<i64>, bool)> =
            sqlx::query_as::<_, (String, Option<i64>, bool)>("SELECT path, size_bytes, missing FROM movies")
                .fetch_all(&state.db)
                .await?
                .into_iter()
                .map(|(p, size, gone)| (p, (size, gone)))
                .collect();
        // New ones are finished before they are shown (prepare.rs), but not
        // when a whole collection comes in at once.
        let hold = !before.is_empty() && files.iter().filter(|f| !before.contains_key(&f.0)).count() <= crate::prepare::MANY_FILMS;
        for (path, size, parsed) in files {
            if before.get(&path) == Some(&(Some(size as i64), false)) {
                report.found += 1;
                seen.insert(path);
                continue;
            }
            crate::processing::library_changed();
            report.found += 1;
            seen.insert(path.clone());
            // Another file under the same name. (The same one, back again:
            // its disk was away for a while.)
            let old = before.get(&path);
            let mut gone = old.is_some_and(|b| b.1);
            let mut better = old.is_some_and(|b| b.0 != Some(size as i64)) && crate::prepare::replaced(state, &path).await;
            let mut existing: Option<(i64,)> =
                sqlx::query_as("SELECT id FROM movies WHERE path = ?")
                    .bind(&path)
                    .fetch_optional(&state.db)
                    .await?;
            if existing.is_none() {
                // An upgrade (Radarr swaps the file for a better one with a
                // new name): keep the film, its progress and its date, and
                // point it at the new file.
                if let Some(id) = replaced_film(state, &path, &on_disk).await? {
                    gone = sqlx::query_scalar("SELECT missing FROM movies WHERE id = ?").bind(id).fetch_one(&state.db).await?;
                    sqlx::query("UPDATE movies SET path = ? WHERE id = ?")
                        .bind(&path)
                        .bind(id)
                        .execute(&state.db)
                        .await?;
                    tracing::info!("film {id} now plays {path}");
                    existing = Some((id,));
                    better = crate::prepare::replaced(state, &path).await;
                }
            }
            if let Some((id,)) = existing {
                if better && hold {
                    crate::prepare::add(&state.db, "movie", id, gone).await?;
                }
                sqlx::query("UPDATE movies SET size_bytes = ?, missing = 0 WHERE path = ?")
                    .bind(size as i64)
                    .bind(&path)
                    .execute(&state.db)
                    .await?;
            } else {
                let id = sqlx::query(
                    "INSERT INTO movies (path, title, year, tmdb_id, size_bytes, added_at) VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(&path)
                .bind(&parsed.title)
                .bind(parsed.year)
                .bind(parsed.tmdb_id)
                .bind(size as i64)
                .bind(now())
                .execute(&state.db)
                .await?
                .last_insert_rowid();
                if hold {
                    crate::prepare::add(&state.db, "movie", id, true).await?;
                }
                report.added += 1;
            }
        }
    }

    // Films whose files are gone (only inside folders we could read).
    let known: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM movies WHERE missing = 0")
        .fetch_all(&state.db)
        .await?;
    for (id, path) in known {
        let under_scanned = scanned_roots
            .iter()
            .any(|r| Path::new(&path).starts_with(r));
        if under_scanned && !seen.contains(&path) {
            sqlx::query("UPDATE movies SET missing = 1 WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await?;
            report.removed += 1;
        }
    }

    if let Some(tmdb) = &state.tmdb {
        let todo: Vec<(i64, String, Option<i32>, Option<i64>, String)> = sqlx::query_as(
            "SELECT id, title, year, tmdb_id, path FROM movies WHERE matched = 0 AND missing = 0",
        )
        .fetch_all(&state.db)
        .await?;
        for (id, title, year, tmdb_id, path) in todo {
            let imdb = state.config.movie_dirs.iter().find(|d| Path::new(&path).starts_with(d)).and_then(|d| name_for(d, Path::new(&path)).imdb_id);
            match match_movie(state, tmdb, id, &title, year, tmdb_id, imdb).await {
                Ok(true) => {
                    report.matched += 1;
                    crate::extras::MATCHED.notify_one();
                }
                Ok(false) => report.unmatched += 1,
                Err(e) => {
                    tracing::warn!("TMDB lookup for {title:?} failed: {e:#}");
                    report.unmatched += 1;
                }
            }
        }
    }

    if let Some(tmdb) = &state.tmdb {
        // Films matched before release dates were kept.
        let todo: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT id, tmdb_id FROM movies WHERE matched = 1 AND release_date IS NULL AND tmdb_id IS NOT NULL AND missing = 0",
        )
        .fetch_all(&state.db)
        .await?;
        for (id, tmdb_id) in todo {
            match tmdb.details(tmdb_id).await {
                Ok(d) => {
                    sqlx::query("UPDATE movies SET release_date = ? WHERE id = ?")
                        .bind(d.release_date.unwrap_or_default())
                        .bind(id)
                        .execute(&state.db)
                        .await?;
                }
                Err(e) => {
                    tracing::warn!("TMDB release date for film {id}: {e:#}");
                    break;
                }
            }
        }
    }

    crate::shows::scan(state, &mut report).await?;
    if let Err(e) = crate::api_requests::mark_arrived(state).await {
        tracing::warn!("marking arrived requests: {e:#}");
    }
    crate::subcheck::spawn(state, false);
    crate::media::read_library_ahead(state);
    crate::processing::audio_check::after_scan(state);
    crate::prepare::wake();

    tracing::info!(?report, "library scan finished");
    if report.added > 0 || report.shows_added > 0 || report.removed > 0 {
        let mut parts = Vec::new();
        if report.added > 0 { parts.push(format!("{} new film{}", report.added, if report.added == 1 { "" } else { "s" })); }
        if report.shows_added > 0 { parts.push(format!("{} new show{}", report.shows_added, if report.shows_added == 1 { "" } else { "s" })); }
        if report.removed > 0 { parts.push(format!("{} film{} gone", report.removed, if report.removed == 1 { "" } else { "s" })); }
        crate::activity::log(&state.db, "scan", format!("Library scan: {}.", parts.join(", "))).await;
    }
    *state.last_scan.lock().await = Some((now(), report.clone()));
    Ok(report)
}

/// A folder that is there but empty, while the library knows several films
/// or episodes in it: the disk behind it isn't mounted (yet), so nothing is
/// called gone.
pub(crate) async fn gone_quiet(state: &AppState, table: &str, root: &Path) -> anyhow::Result<bool> {
    let paths: Vec<String> = sqlx::query_scalar(&format!("SELECT path FROM {table} WHERE missing = 0")).fetch_all(&state.db).await?;
    let known = paths.iter().filter(|p| Path::new(p).starts_with(root)).count();
    if known >= 5 {
        tracing::warn!("{} is empty, but the library has {known} files in it: skipping", root.display());
    }
    Ok(known >= 5)
}

async fn match_movie(
    state: &AppState,
    tmdb: &crate::tmdb::Tmdb,
    id: i64,
    title: &str,
    year: Option<i32>,
    tmdb_id: Option<i64>,
    imdb: Option<String>,
) -> anyhow::Result<bool> {
    let by_imdb = match (&tmdb_id, &imdb) {
        (None, Some(i)) => tmdb.find_imdb(i, "movie").await?,
        _ => None,
    };
    let tmdb_id = match tmdb_id.or(by_imdb) {
        Some(t) => t,
        None => match tmdb.find_movie(title, year).await? {
            Some(t) => t,
            None => return Ok(false),
        },
    };
    let d = tmdb.details(tmdb_id).await?;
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
        "UPDATE movies SET title = ?, year = COALESCE(?, year), overview = ?, tagline = ?, tmdb_id = ?, \
         runtime_min = ?, rating = ?, genres = ?, poster = ?, backdrop = ?, release_date = ?, matched = 1 WHERE id = ?",
    )
    .bind(&d.title)
    .bind(d.year())
    .bind(&d.overview)
    .bind(d.tagline.as_deref().filter(|t| !t.is_empty()))
    .bind(d.id)
    .bind(d.runtime)
    .bind(d.vote_average)
    .bind(genres)
    .bind(poster)
    .bind(backdrop)
    .bind(d.release_date.clone().unwrap_or_default())
    .bind(id)
    .execute(&state.db)
    .await?;
    Ok(true)
}

/// A film in the same folder whose file is gone: the file was replaced.
async fn replaced_film(
    state: &AppState,
    path: &str,
    on_disk: &HashSet<String>,
) -> anyhow::Result<Option<i64>> {
    let Some(dir) = Path::new(path).parent() else {
        return Ok(None);
    };
    let dir_s = dir.to_string_lossy();
    let prefix = format!("{}/", dir_s.trim_end_matches('/'));
    let rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, path FROM movies WHERE substr(path, 1, ?) = ?")
            .bind(prefix.len() as i64)
            .bind(&prefix)
            .fetch_all(&state.db)
            .await?;
    // Only when it is clear: one film in that folder, and its file is gone.
    let gone: Vec<i64> = rows
        .iter()
        .filter(|(_, p)| Path::new(p).parent() == Some(dir) && !on_disk.contains(p))
        .map(|r| r.0)
        .collect();
    let in_dir = rows
        .iter()
        .filter(|(_, p)| Path::new(p).parent() == Some(dir))
        .count();
    Ok(if gone.len() == 1 && in_dir == 1 && dir != Path::new("/") {
        Some(gone[0])
    } else {
        None
    })
}
