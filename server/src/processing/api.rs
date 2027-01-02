//! The Processing page: queue, progress, history, flows, libraries and
//! the commentary check. Admin only.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::flows::{Flow, Graph, Kind, Step};
use super::{Library, Live};
use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::{AppState, now};

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/processing", get(overview))
        .route("/api/admin/processing/pause", post(pause))
        .route("/api/admin/processing/workers", post(set_workers))
        .route("/api/admin/processing/originals", post(set_originals))
        .route("/api/admin/processing/scan", post(scan))
        .route(
            "/api/admin/processing/history",
            axum::routing::delete(clear_history),
        )
        .route("/api/admin/processing/jobs/{id}", get(job))
        .route("/api/admin/processing/jobs/{id}/cancel", post(cancel))
        .route("/api/admin/processing/jobs/{id}/retry", post(retry))
        .route("/api/admin/processing/jobs/{id}/next", post(do_next))
        .route("/api/admin/flows", get(list_flows).post(add_flow))
        .route("/api/admin/flows/{id}", put(save_flow).delete(remove_flow))
        .route("/api/admin/flows/test", post(test_flow))
        .route("/api/admin/flows/boxes", get(flow_boxes))
        .route("/api/admin/flows/{id}/run", post(run_flow))
        .route(
            "/api/admin/libraries",
            get(list_libraries).post(add_library),
        )
        .route(
            "/api/admin/libraries/{id}",
            put(save_library).delete(remove_library),
        )
        .route("/api/admin/audio-checks", get(audio_list))
        .route("/api/admin/audio-checks/run", post(audio_run))
        .route("/api/admin/audio-checks/fix", post(audio_fix))
        .route("/api/admin/audio-checks/refetch", post(audio_refetch))
        .route("/api/admin/folders", get(folders))
}

#[derive(Serialize, sqlx::FromRow)]
struct JobRow {
    id: i64,
    path: String,
    status: String,
    note: Option<String>,
    flows_used: Option<String>,
    size_before: Option<i64>,
    size_after: Option<i64>,
    library: Option<String>,
    action: String,
    created_at: String,
    started_at: Option<String>,
    finished_at: Option<String>,
}

const JOB_COLS: &str = "j.id, j.path, j.status, replace(j.note, 'by the Keeper', 'by the Admin') AS note, j.flows_used, j.size_before, j.size_after, \
    l.name AS library, j.action, j.created_at, j.started_at, j.finished_at \
    FROM jobs j LEFT JOIN libraries l ON l.id = j.library_id";

#[derive(Serialize)]
struct Overview {
    paused: bool,
    live: Vec<Live>,
    workers: usize,
    queued: Vec<JobRow>,
    queued_count: i64,
    history: Vec<JobRow>,
    counts: Counts,
    recycle_bin: Option<String>,
    delete_originals: Originals,
}

#[derive(Serialize, Default)]
struct Counts {
    done: i64,
    skipped: i64,
    failed: i64,
    saved_bytes: i64,
}

async fn overview(State(s): State<AppState>, _: AdminUser) -> ApiResult<Overview> {
    let queued = sqlx::query_as::<_, JobRow>(&format!(
        "SELECT {JOB_COLS} WHERE j.status = 'queued' ORDER BY j.priority DESC, j.id LIMIT 200"
    ))
    .fetch_all(&s.db)
    .await?;
    let (queued_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM jobs WHERE status = 'queued'")
            .fetch_one(&s.db)
            .await?;
    let history = sqlx::query_as::<_, JobRow>(&format!(
        "SELECT {JOB_COLS} WHERE j.status NOT IN ('queued', 'running') ORDER BY j.finished_at DESC, j.id DESC LIMIT 200"
    ))
    .fetch_all(&s.db)
    .await?;
    let mut counts = Counts::default();
    for (st, n) in
        sqlx::query_as::<_, (String, i64)>("SELECT status, COUNT(*) FROM jobs GROUP BY status")
            .fetch_all(&s.db)
            .await?
    {
        match st.as_str() {
            "done" => counts.done = n,
            "skipped" => counts.skipped = n,
            "failed" => counts.failed = n,
            _ => {}
        }
    }
    let (saved,): (Option<i64>,) = sqlx::query_as(
        "SELECT SUM(size_before - size_after) FROM jobs WHERE status = 'done' AND size_after IS NOT NULL",
    )
    .fetch_one(&s.db)
    .await?;
    counts.saved_bytes = saved.unwrap_or(0);
    let (films, episodes) = crate::originals::on(&s).await;
    Ok(Json(Overview {
        paused: super::paused(&s).await,
        live: s.processing.live.lock().await.clone(),
        workers: super::workers(&s).await,
        queued,
        queued_count,
        history,
        counts,
        recycle_bin: s
            .config
            .recycle_dir
            .as_ref()
            .map(|p| p.display().to_string()),
        delete_originals: Originals { films, episodes },
    }))
}

#[derive(Deserialize)]
struct Pause {
    paused: bool,
}

async fn pause(
    State(s): State<AppState>,
    _: AdminUser,
    Json(p): Json<Pause>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("INSERT INTO settings (key, value) VALUES ('processing_paused', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(if p.paused { "1" } else { "0" })
        .execute(&s.db)
        .await?;
    s.processing.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

/// Whose originals are deleted once the new version is ready.
#[derive(Serialize, Deserialize)]
struct Originals {
    films: bool,
    episodes: bool,
}

async fn set_originals(State(s): State<AppState>, _: AdminUser, Json(o): Json<Originals>) -> Result<StatusCode, ApiError> {
    crate::originals::set(&s, o.films, o.episodes).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize)]
struct Workers {
    workers: usize,
}

/// How many files to convert at the same time.
async fn set_workers(
    State(s): State<AppState>,
    _: AdminUser,
    Json(w): Json<Workers>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("INSERT INTO settings (key, value) VALUES ('processing_workers', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(w.workers.clamp(1, 4).to_string())
        .execute(&s.db)
        .await?;
    s.processing.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

async fn scan(
    State(s): State<AppState>,
    _: AdminUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let n = super::find_work(&s).await?;
    Ok(Json(serde_json::json!({ "queued": n })))
}

async fn clear_history(State(s): State<AppState>, _: AdminUser) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM jobs WHERE status NOT IN ('queued', 'running')")
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct JobFull {
    #[serde(flatten)]
    job: JobRow,
    log: String,
    output: Option<String>,
}

async fn job(State(s): State<AppState>, _: AdminUser, Path(id): Path<i64>) -> ApiResult<JobFull> {
    let job = sqlx::query_as::<_, JobRow>(&format!("SELECT {JOB_COLS} WHERE j.id = ?"))
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let (log, output): (String, Option<String>) =
        sqlx::query_as("SELECT log, output FROM jobs WHERE id = ?")
            .bind(id)
            .fetch_one(&s.db)
            .await?;
    Ok(Json(JobFull { job, log, output }))
}

async fn cancel(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let running = s
        .processing
        .live
        .lock()
        .await
        .iter()
        .any(|l| l.job_id == id);
    if running {
        s.processing.stop(id);
    } else {
        let path: Option<(String,)> =
            sqlx::query_as("UPDATE jobs SET status = 'cancelled', finished_at = ? WHERE id = ? AND status = 'queued' RETURNING path")
                .bind(now())
                .bind(id)
                .fetch_optional(&s.db)
                .await?;
        // Or the next look through the folders puts it right back.
        if let Some((path,)) = path {
            super::mark_processed(&s, &path).await;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// "Do next": this waiting job goes before every other.
async fn do_next(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query(
        "UPDATE jobs SET priority = (SELECT COALESCE(MAX(priority), 0) + 1 FROM jobs WHERE status = 'queued') \
         WHERE id = ? AND status = 'queued'",
    )
    .bind(id)
    .execute(&s.db)
    .await?;
    crate::activity::changed("jobs");
    Ok(StatusCode::NO_CONTENT)
}

async fn retry(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let (path, flow, lib, action): (String, Option<i64>, Option<i64>, String) =
        sqlx::query_as("SELECT path, flow_id, library_id, action FROM jobs WHERE id = ?")
            .bind(id)
            .fetch_optional(&s.db)
            .await?
            .ok_or(ApiError::NotFound)?;
    if !is_address(&path) && tokio::fs::metadata(&path).await.is_err() {
        return Err(ApiError::BadRequest(
            "that file is not there any more".into(),
        ));
    }
    sqlx::query("DELETE FROM processed WHERE path = ?")
        .bind(&path)
        .execute(&s.db)
        .await?;
    super::queue(&s.db, lib, flow, &action, &path).await?;
    s.processing.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

// ---------- flows ----------

async fn list_flows(State(s): State<AppState>, _: AdminUser, headers: axum::http::HeaderMap, uri: axum::http::Uri) -> ApiResult<Vec<Flow>> {
    let mut flows = super::load_flows(&s.db).await?;
    // Boxes can have passwords and keys in them: not for the read-only key.
    if crate::auth::token_of(&headers, &uri).is_some_and(|t| crate::auth::is_read_only(&t)) {
        flows.iter_mut().for_each(super::boxes::hide_secrets);
    }
    Ok(Json(flows))
}

#[derive(Deserialize)]
struct FlowIn {
    name: String,
    #[serde(default)]
    description: String,
    /// Old clients still send a list.
    #[serde(default)]
    steps: Vec<Step>,
    #[serde(default)]
    graph: Option<Graph>,
}

impl FlowIn {
    /// The boxes to store: the drawn graph, else the list drawn as one.
    fn graph(&self) -> Graph {
        match &self.graph {
            Some(g) if !g.nodes.is_empty() => g.clone(),
            _ if !self.steps.is_empty() => Graph::from_steps(&self.steps),
            _ => Graph::start(),
        }
    }
}

fn check_graph(g: &Graph) -> Result<(), ApiError> {
    let bad = |m: String| Err(ApiError::BadRequest(m));
    let inputs = g
        .nodes
        .iter()
        .filter(|n| n.kind.is_start())
        .count();
    if inputs != 1 {
        return bad("a flow needs exactly one start box".into());
    }
    let mut ids = std::collections::HashSet::new();
    for n in &g.nodes {
        if !ids.insert(n.id.as_str()) {
            return bad(format!("two boxes are called {}", n.id));
        }
    }
    for n in &g.nodes {
        if n.next.len() > n.kind.outputs() {
            return bad(format!("box {} has more wires than outputs", n.id));
        }
        if let Some(t) = n.next.iter().flatten().find(|t| !ids.contains(t.as_str())) {
            return bad(format!("a wire goes to a box that is gone ({t})"));
        }
        match &n.kind {
            Kind::SubtitlesRemove { pattern } | Kind::PathMatches { pattern } => {
                regex::Regex::new(pattern).map_err(|_| {
                    ApiError::BadRequest(format!("{pattern:?} is not a valid pattern"))
                })?;
            }
            Kind::More(m) => {
                if super::boxes::spec(&m.kind).is_none() {
                    return bad(format!("this server has no box called {}", m.kind));
                }
                m.check().map_err(|p| ApiError::BadRequest(format!("{p:?} is not a valid pattern")))?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_flow(f: &FlowIn) -> Result<Graph, ApiError> {
    if f.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a flow needs a name".into()));
    }
    let g = f.graph();
    check_graph(&g)?;
    Ok(g)
}

async fn add_flow(
    State(s): State<AppState>,
    _: AdminUser,
    Json(f): Json<FlowIn>,
) -> ApiResult<Flow> {
    let graph = check_flow(&f)?;
    let id = sqlx::query(
        "INSERT INTO flows (name, description, steps, graph, updated_at) VALUES (?, ?, '[]', ?, ?)",
    )
    .bind(f.name.trim())
    .bind(&f.description)
    .bind(serde_json::to_string(&graph).map_err(anyhow::Error::from)?)
    .bind(now())
    .execute(&s.db)
    .await?
    .last_insert_rowid();
    Ok(Json(Flow {
        id,
        name: f.name.trim().into(),
        description: f.description,
        steps: Vec::new(),
        graph,
    }))
}

async fn save_flow(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(f): Json<FlowIn>,
) -> ApiResult<Flow> {
    let graph = check_flow(&f)?;
    let r = sqlx::query(
        "UPDATE flows SET name = ?, description = ?, steps = '[]', graph = ?, updated_at = ? WHERE id = ?",
    )
    .bind(f.name.trim())
    .bind(&f.description)
    .bind(serde_json::to_string(&graph).map_err(anyhow::Error::from)?)
    .bind(now())
    .bind(id)
    .execute(&s.db)
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(Flow {
        id,
        name: f.name.trim().into(),
        description: f.description,
        steps: Vec::new(),
        graph,
    }))
}

#[derive(Deserialize)]
struct FlowTest {
    /// The flow as it is in the editor (maybe not saved yet).
    id: Option<i64>,
    #[serde(default)]
    name: String,
    graph: Graph,
    path: String,
}

#[derive(Serialize)]
struct FlowTestOut {
    trail: Vec<(i64, String)>,
    flows_used: Vec<String>,
    changes: Vec<String>,
    skipped: Option<String>,
    failed: Option<String>,
    arr_import: bool,
    file: String,
}

/// The boxes beside Lunarwave's own, for the editor to draw.
async fn flow_boxes(State(s): State<AppState>, _: AdminUser) -> ApiResult<serde_json::Value> {
    Ok(Json(super::boxes::for_the_editor(&s.config)))
}

#[derive(Deserialize)]
struct RunOn {
    path: String,
}

/// Runs a saved flow on one file, folder or web address now.
async fn run_flow(State(s): State<AppState>, _: AdminUser, Path(id): Path<i64>, Json(r): Json<RunOn>) -> Result<StatusCode, ApiError> {
    let path = r.path.trim().to_string();
    if !super::load_flows(&s.db).await?.iter().any(|f| f.id == id) {
        return Err(ApiError::NotFound);
    }
    if !is_address(&path) {
        if !std::path::Path::new(&path).exists() {
            return Err(ApiError::BadRequest(format!("there is no file at {path}")));
        }
        if !super::boxes::inside(&s, std::path::Path::new(&path)).await? {
            return Err(ApiError::BadRequest("flows only work on files in the libraries' folders".into()));
        }
    }
    sqlx::query("DELETE FROM processed WHERE path = ?").bind(&path).execute(&s.db).await?;
    super::queue(&s.db, None, Some(id), "flow", &path).await?;
    s.processing.wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

fn is_address(p: &str) -> bool {
    p.starts_with("http://") || p.starts_with("https://")
}

/// Runs a flow on a file without changing anything: which boxes it goes
/// through and what it would do.
async fn test_flow(
    State(s): State<AppState>,
    _: AdminUser,
    Json(t): Json<FlowTest>,
) -> ApiResult<FlowTestOut> {
    check_graph(&t.graph)?;
    let path = t.path.trim();
    if !is_address(path) && !std::path::Path::new(path).exists() {
        return Err(ApiError::BadRequest(format!("there is no file at {path}")));
    }
    let mut all = super::load_flows(&s.db).await?;
    let id = t.id.unwrap_or(-1);
    all.retain(|f| f.id != id);
    all.push(Flow {
        id,
        name: if t.name.trim().is_empty() {
            "This flow".into()
        } else {
            t.name.trim().into()
        },
        description: String::new(),
        steps: Vec::new(),
        graph: t.graph,
    });
    let start = all.last().expect("just pushed").clone();
    let known = super::probe::probe(path).await;
    let (plan, probe) = if super::boxes::wanted(&start, &all) {
        if !is_address(path) && !super::boxes::inside(&s, std::path::Path::new(path)).await? {
            return Err(ApiError::BadRequest("flows only work on files in the libraries' folders".into()));
        }
        let job = super::Job { id: 0, path: path.into(), action: "flow".into(), flow_id: Some(id), library: super::library_of(&s, path).await };
        let mut log = super::Log(String::new());
        (super::boxes::run(&s, &job, &all, &start, &mut log, true).await?.0, known.unwrap_or_default())
    } else {
        let probe = known.map_err(|e| ApiError::BadRequest(e.to_string()))?;
        let mut plan = super::flows::plan_at(&start, &all, &probe, path);
        super::choose_subtitles(&mut plan, &probe, path).await;
        (plan, probe)
    };
    let file = {
        let mut parts = Vec::new();
        if let Some(v) = probe.video() {
            parts.push(format!(
                "{} {}x{}",
                v.codec_name.as_deref().unwrap_or("?"),
                v.width.unwrap_or(0),
                v.height.unwrap_or(0)
            ));
        }
        parts.extend(probe.audio().iter().map(|a| a.describe()));
        parts.join(" · ")
    };
    Ok(Json(FlowTestOut {
        trail: plan.trail,
        flows_used: plan.flows_used,
        changes: plan.changes,
        skipped: plan.skipped,
        failed: plan.failed,
        arr_import: plan.arr_import,
        file,
    }))
}

async fn remove_flow(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM flows WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- libraries ----------

async fn list_libraries(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<Library>> {
    Ok(Json(super::libraries(&s.db).await?))
}

#[derive(Deserialize)]
struct LibraryIn {
    name: String,
    path: String,
    flow_id: Option<i64>,
    #[serde(default)]
    enabled: bool,
    arr: Option<String>,
    arr_path: Option<String>,
    #[serde(default = "two")]
    settle_min: i64,
}

fn two() -> i64 {
    2
}

fn check_library(l: &LibraryIn) -> Result<(Option<String>, Option<String>), ApiError> {
    if l.name.trim().is_empty() || !l.path.starts_with('/') {
        return Err(ApiError::BadRequest(
            "a library needs a name and a folder starting with /".into(),
        ));
    }
    let arr = l.arr.clone().filter(|a| a == "radarr" || a == "sonarr");
    let arr_path = l.arr_path.clone().filter(|p| !p.trim().is_empty());
    if arr.is_some() && arr_path.is_none() {
        return Err(ApiError::BadRequest(
            "say where Radarr/Sonarr see this folder (e.g. /downloads/movies)".into(),
        ));
    }
    Ok((arr, arr_path))
}

async fn add_library(
    State(s): State<AppState>,
    _: AdminUser,
    Json(l): Json<LibraryIn>,
) -> ApiResult<Library> {
    let (arr, arr_path) = check_library(&l)?;
    let id = sqlx::query(
        "INSERT INTO libraries (name, path, flow_id, enabled, arr, arr_path, settle_min, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(l.name.trim())
    .bind(l.path.trim_end_matches('/'))
    .bind(l.flow_id)
    .bind(l.enabled)
    .bind(&arr)
    .bind(&arr_path)
    .bind(l.settle_min.max(0))
    .bind(now())
    .execute(&s.db)
    .await?
    .last_insert_rowid();
    let lib = super::libraries(&s.db)
        .await?
        .into_iter()
        .find(|x| x.id == id)
        .ok_or(ApiError::NotFound)?;
    Ok(Json(lib))
}

async fn save_library(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(l): Json<LibraryIn>,
) -> ApiResult<Library> {
    let (arr, arr_path) = check_library(&l)?;
    sqlx::query(
        "UPDATE libraries SET name = ?, path = ?, flow_id = ?, enabled = ?, arr = ?, arr_path = ?, settle_min = ?, updated_at = ? WHERE id = ?",
    )
    .bind(l.name.trim())
    .bind(l.path.trim_end_matches('/'))
    .bind(l.flow_id)
    .bind(l.enabled)
    .bind(&arr)
    .bind(&arr_path)
    .bind(l.settle_min.max(0))
    .bind(now())
    .bind(id)
    .execute(&s.db)
    .await?;
    let lib = super::libraries(&s.db)
        .await?
        .into_iter()
        .find(|x| x.id == id)
        .ok_or(ApiError::NotFound)?;
    if lib.enabled {
        let s2 = s.clone();
        tokio::spawn(async move {
            let _ = super::find_work(&s2).await;
        });
    }
    Ok(Json(lib))
}

async fn remove_library(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM libraries WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- commentary check ----------

#[derive(Serialize)]
struct AudioItem {
    kind: String,
    id: i64,
    title: String,
    path: String,
    status: String,
    detail: serde_json::Value,
}

#[derive(Serialize)]
struct AudioOverview {
    running: bool,
    counts: std::collections::HashMap<String, i64>,
    total: i64,
    items: Vec<AudioItem>,
    /// Put right without anyone doing anything, newest first.
    fixed: Vec<FixedItem>,
    /// Checked the old way, or not yet.
    waiting: i64,
    /// Whether the server can listen (needs the newest image).
    listens: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct FixedItem {
    kind: String,
    title: String,
    path: String,
    /// "rebuild_stereo:…" or "drop_audio:…"
    action: String,
    at: Option<String>,
}

async fn audio_list(State(s): State<AppState>, _: AdminUser) -> ApiResult<AudioOverview> {
    let listens = super::listen::installed().is_some();
    let method = if listens { super::audio_check::LISTENED as i64 } else { 0 };
    let counts: std::collections::HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT status, COUNT(*) FROM audio_checks WHERE COALESCE(json_extract(detail, '$.method'), 0) >= ? GROUP BY status",
    )
    .bind(method)
    .fetch_all(&s.db)
    .await?
    .into_iter()
    .collect();
    let (total,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM movies WHERE missing = 0) + (SELECT COUNT(*) FROM episodes WHERE missing = 0)",
    )
    .fetch_one(&s.db)
    .await?;
    let rows: Vec<(String, i64, Option<String>, String, String, String)> = sqlx::query_as(
        "SELECT c.kind, c.item_id, \
           CASE c.kind WHEN 'movie' THEN (SELECT m.title || COALESCE(' (' || m.year || ')', '') FROM movies m WHERE m.id = c.item_id) \
             ELSE (SELECT sh.title || ' · S' || printf('%02d', e.season) || 'E' || printf('%02d', e.episode) \
                   FROM episodes e JOIN shows sh ON sh.id = e.show_id WHERE e.id = c.item_id) END, \
           c.path, CASE WHEN EXISTS (SELECT 1 FROM jobs j WHERE j.path = c.path AND j.action != 'flow' \
               AND (j.status IN ('queued', 'running') OR (j.status = 'done' AND j.finished_at > c.checked_at))) \
             THEN 'fixing' ELSE c.status END, c.detail \
         FROM audio_checks c WHERE c.status = 'mismatch' AND COALESCE(json_extract(c.detail, '$.method'), 0) >= ? ORDER BY 3 LIMIT 500",
    )
    .bind(method)
    .fetch_all(&s.db)
    .await?;
    let fixed: Vec<FixedItem> = sqlx::query_as(
        "SELECT l.kind, l.title, l.path, j.action, j.finished_at AS at FROM jobs j JOIN \
           (SELECT 'movie' AS kind, m.path, m.title || COALESCE(' (' || m.year || ')', '') AS title FROM movies m WHERE m.missing = 0 \
            UNION ALL SELECT 'episode', e.path, sh.title || ' · S' || printf('%02d', e.season) || 'E' || printf('%02d', e.episode) \
            FROM episodes e JOIN shows sh ON sh.id = e.show_id WHERE e.missing = 0) l ON l.path = COALESCE(j.output, j.path) \
         WHERE j.status = 'done' AND (j.action LIKE 'rebuild_stereo:%' OR j.action LIKE 'drop_audio:%') ORDER BY j.finished_at DESC LIMIT 100",
    )
    .fetch_all(&s.db)
    .await?;
    let waiting = (total - counts.values().sum::<i64>()).max(0);
    Ok(Json(AudioOverview {
        fixed,
        waiting,
        listens,
        running: s.audiocheck_lock.try_lock().is_err(),
        counts,
        total,
        items: rows
            .into_iter()
            .map(|(kind, id, title, path, status, detail)| AudioItem {
                kind,
                id,
                title: title.unwrap_or_default(),
                path,
                status,
                detail: serde_json::from_str(&detail).unwrap_or_default(),
            })
            .collect(),
    }))
}

#[derive(Deserialize)]
struct RunAll {
    #[serde(default)]
    all: bool,
}

/// `?all=true` checks every file again, also ones already checked.
async fn audio_run(State(s): State<AppState>, _: AdminUser, Query(q): Query<RunAll>) -> Result<StatusCode, ApiError> {
    super::audio_check::spawn(&s, q.all);
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct Fix {
    path: String,
    /// 1-based audio track to remove.
    track: usize,
}

async fn audio_fix(
    State(s): State<AppState>,
    _: AdminUser,
    Json(f): Json<Fix>,
) -> Result<StatusCode, ApiError> {
    let known: Option<(String,)> = sqlx::query_as("SELECT stamp FROM audio_checks WHERE path = ?")
        .bind(&f.path)
        .fetch_optional(&s.db)
        .await?;
    let Some((stamp,)) = known.filter(|_| f.track > 0) else {
        return Err(ApiError::NotFound);
    };
    // The track's number is from the check: in a file that has changed
    // since, it may be another track.
    if stamp != super::audio_check::stamp(&f.path) {
        return Err(ApiError::BadRequest("this file has changed since it was checked. Run the check again first".into()));
    }
    if !super::queue(&s.db, None, None, &format!("drop_audio:{}", f.track - 1), &f.path).await? {
        return Err(ApiError::BadRequest("this file is in the queue already".into()));
    }
    s.processing.wake.notify_one();
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct Refetch {
    path: String,
}

async fn audio_refetch(
    State(s): State<AppState>,
    _: AdminUser,
    Json(r): Json<Refetch>,
) -> Result<StatusCode, ApiError> {
    let film: Option<(Option<i64>,)> = sqlx::query_as("SELECT tmdb_id FROM movies WHERE path = ?")
        .bind(&r.path)
        .fetch_optional(&s.db)
        .await?;
    let Some((Some(tmdb),)) = film else {
        return Err(ApiError::BadRequest(
            "only films can be fetched again for now".into(),
        ));
    };
    if crate::media_arr::movies_active(&s).await {
        crate::media_arr::refetch_movie(&s, tmdb)
            .await
            .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
        return Ok(StatusCode::ACCEPTED);
    }
    let radarr = s
        .radarr
        .as_ref()
        .ok_or_else(|| ApiError::BadRequest("Radarr is not set up".into()))?;
    radarr
        .refetch_movie(tmdb)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(StatusCode::ACCEPTED)
}

// ---------- folder picker ----------

#[derive(Deserialize)]
struct FolderQuery {
    path: Option<String>,
}

#[derive(Serialize)]
struct Folder {
    path: String,
    name: String,
    /// Videos in it and below (counting stops at 999).
    videos: usize,
}

#[derive(Serialize)]
struct Folders {
    path: String,
    parent: Option<String>,
    folders: Vec<Folder>,
    videos_here: usize,
}

/// What is inside a folder, so the Admin can pick a library folder
/// instead of guessing it.
async fn folders(
    _: AdminUser,
    axum::extract::Query(q): axum::extract::Query<FolderQuery>,
) -> ApiResult<Folders> {
    let path = q.path.unwrap_or_else(|| "/media".into());
    let root = std::path::PathBuf::from(&path);
    if !root.is_absolute() || path.contains("..") {
        return Err(ApiError::BadRequest("not a folder".into()));
    }
    let out = tokio::task::spawn_blocking(move || {
        let count = |dir: &std::path::Path| {
            walkdir::WalkDir::new(dir)
                .max_depth(4)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_file() && crate::names::is_video(e.path()))
                .take(999)
                .count()
        };
        let mut folders: Vec<Folder> = std::fs::read_dir(&root)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                    .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                    .take(300)
                    .map(|e| Folder {
                        path: e.path().to_string_lossy().into_owned(),
                        name: e.file_name().to_string_lossy().into_owned(),
                        videos: count(&e.path()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        folders.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let videos_here = std::fs::read_dir(&root)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| crate::names::is_video(&e.path()))
                    .count()
            })
            .unwrap_or(0);
        Folders {
            parent: root
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|p| p != "/" && !p.is_empty()),
            path: root.to_string_lossy().into_owned(),
            folders,
            videos_here,
        }
    })
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(out))
}
