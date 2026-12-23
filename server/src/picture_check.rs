//! Picture check (web Processing › Picture check): reads every film and
//! episode's picture (HDR10, HLG, Dolby Vision, SDR) and says which player
//! the Google TV Streamer uses for it, so HDR films that would end up in
//! the normal player (green picture) are found before someone presses Play.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::{AppState, auth::AdminUser};

static RUNNING: AtomicBool = AtomicBool::new(false);
static RESULT: LazyLock<Mutex<Report>> = LazyLock::new(Default::default);

#[derive(Serialize, Clone, Default)]
struct Report {
    running: bool,
    done: usize,
    total: usize,
    finished_at: Option<String>,
    items: Vec<Row>,
}

#[derive(Serialize, Clone)]
struct Row {
    kind: String,
    id: i64,
    title: String,
    /// "HDR10", "HLG", "Dolby Vision", "HDR (tag lost)", "SDR", "Unreadable".
    picture: String,
    /// What the Streamer plays it with: "HDR player" or "Normal player".
    player: String,
    /// Something looks off (an HDR-looking picture marked SDR, unreadable).
    warn: Option<String>,
    detail: String,
    path: String,
    /// The picture has a green strip at the bottom.
    green: bool,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/picture-check", get(report))
        .route("/api/admin/picture-check/run", post(run))
}

#[derive(Deserialize)]
struct ReportQ {
    /// "all" lists every file, "warn" only warnings, a picture name
    /// ("SDR", "HDR10", ...) only those; empty = HDR ones and warnings.
    #[serde(default)]
    show: String,
}

async fn report(_: AdminUser, Query(q): Query<ReportQ>) -> Json<serde_json::Value> {
    let r = RESULT.lock().map(|r| r.clone()).unwrap_or_default();
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for x in &r.items {
        *counts.entry(x.picture.clone()).or_default() += 1;
    }
    let warnings = r.items.iter().filter(|x| x.warn.is_some()).count();
    let mut items: Vec<Row> = r
        .items
        .into_iter()
        .filter(|x| match q.show.as_str() {
            "all" => true,
            "warn" => x.warn.is_some(),
            "" => x.warn.is_some() || x.picture != "SDR",
            p => x.picture == p,
        })
        .collect();
    items.sort_by(|a, b| b.warn.is_some().cmp(&a.warn.is_some()).then(a.title.cmp(&b.title)));
    Json(serde_json::json!({
        "running": RUNNING.load(Ordering::SeqCst),
        "done": r.done, "total": r.total, "finished_at": r.finished_at,
        "counts": counts, "warnings": warnings, "items": items,
    }))
}

async fn run(State(s): State<AppState>, _: AdminUser) -> StatusCode {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return StatusCode::ACCEPTED;
    }
    tokio::spawn(async move {
        let list: Vec<(String, i64, String, String)> = sqlx::query_as(
            "SELECT 'movie', id, title || COALESCE(' (' || year || ')', ''), path FROM movies WHERE missing = 0 \
             UNION ALL SELECT 'episode', e.id, s.title || printf(' S%02dE%02d', e.season, e.episode), e.path \
             FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.missing = 0",
        )
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
        if let Ok(mut r) = RESULT.lock() {
            *r = Report { running: true, total: list.len(), ..Default::default() };
        }
        // One file at a time: it only reads the file's header, and never
        // competes with someone watching.
        for (kind, id, title, path) in list {
            let row = check(kind, id, title, &path).await;
            if let Ok(mut r) = RESULT.lock() {
                r.done += 1;
                r.items.push(row);
            }
        }
        if let Ok(mut r) = RESULT.lock() {
            r.running = false;
            r.finished_at = Some(crate::now());
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
    StatusCode::ACCEPTED
}

async fn check(kind: String, id: i64, title: String, path: &str) -> Row {
    let v = crate::media::video_info(path).await;
    let tr = v.transfer.as_deref().unwrap_or("");
    let prim = v.primaries.as_deref().unwrap_or("");
    let ten = v.pix_fmt.as_deref().is_some_and(|f| f.contains("10"));
    let picture = if v.codec.is_none() {
        "Unreadable"
    } else if v.dolby_vision {
        "Dolby Vision"
    } else if tr == "smpte2084" {
        "HDR10"
    } else if tr == "arib-std-b67" {
        "HLG"
    } else if v.hdr {
        "HDR (tag lost)"
    } else {
        "SDR"
    };
    let green = if v.codec.is_some() {
        match crate::media::green_rows(path, 300.0).await {
            Some(n) => n,
            None => crate::media::green_rows(path, 10.0).await.unwrap_or(0),
        }
    } else {
        0
    };
    let warn = if v.codec.is_none() {
        Some("The file couldn't be read".to_string())
    } else if green > 0 {
        Some(format!("Green strip at the bottom ({green} rows): the conversion left its padding in the picture. Get the film again"))
    } else if !v.hdr && prim == "bt2020" {
        Some(format!("BT.2020 colours but marked {} — may look washed out or green", if tr.is_empty() { "without a transfer" } else { tr }))
    } else if v.hdr && !ten {
        Some("HDR but only 8-bit — probably a broken conversion".to_string())
    } else if v.dolby_vision && v.dv_compat == Some(0) && tr != "smpte2084" {
        Some("Dolby Vision only (no HDR10 layer): fine on the Streamer, wrong colours on players without Dolby Vision".to_string())
    } else {
        None
    };
    let mut detail = format!(
        "{} {}p · {} · {} · {}",
        v.codec.as_deref().unwrap_or("?").to_uppercase(),
        v.height.unwrap_or(0),
        v.pix_fmt.as_deref().unwrap_or("?"),
        if prim.is_empty() { "?" } else { prim },
        if tr.is_empty() { "?" } else { tr },
    );
    if let Some(p) = v.dv_profile {
        detail.push_str(&format!(" · DV profile {p}{}", v.dv_compat.map(|c| format!(".{c}")).unwrap_or_default()));
    }
    Row {
        kind,
        id,
        title,
        picture: picture.into(),
        player: if v.hdr { "HDR player" } else { "Normal player" }.into(),
        warn,
        detail,
        path: path.to_string(),
        green: green > 0,
    }
}
