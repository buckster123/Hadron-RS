//! Localhost-default `axum` HTTP & live SSE server for the 3D Synchrotron Observatory (`D20`).
//!
//! Default bind: `127.0.0.1:7520` (avoiding `apex-tts` `:8770`).
//! Sacred stdout (`D6`): never calls `println!`; callers print startup banners in `hadron-cli`.

use crate::raster::render_svg_to_png;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures::stream::Stream;
use hadron_core::{
    CameraPose, FlightRecordEnvelope, FlightTailReader, HudRunPhase, HudState, RunDossier,
    RunLeaderboard, SceneSnapshot, build_run_dossier, build_run_leaderboard,
    load_dossiers_from_runs_dir, project_hud_scene, render_scene_svg, resolve_flight_jsonl_path,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

pub const DEFAULT_VIZ_BIND: &str = "127.0.0.1:7520";

const INDEX_HTML: &str = include_str!("../assets/index.html");
const OBSERVATORY_CSS: &str = include_str!("../assets/observatory.css");
const OBSERVATORY_JS: &str = include_str!("../assets/observatory.js");

const AIRGAP_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'";

#[derive(Debug, Clone)]
pub struct VizServerConfig {
    pub workspace_path: Option<PathBuf>,
    pub data_dir: PathBuf,
    pub default_run: Option<String>,
    pub bearer_token: Option<String>,
}

#[derive(Clone)]
pub struct VizAppState {
    pub cfg: Arc<VizServerConfig>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AuthQuery {
    pub token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct SnapshotQuery {
    pub seq: Option<u64>,
    pub elapsed_ms: Option<u64>,
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
    pub distance: Option<f32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct EventsQuery {
    pub since_seq: Option<u64>,
    pub token: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RunsApiResponse {
    pub default_run_id: Option<String>,
    pub leaderboard: RunLeaderboard,
}

#[derive(Debug, Serialize)]
pub struct SnapshotApiResponse {
    pub run_id: Option<Uuid>,
    pub events_path: String,
    pub total_envelopes: usize,
    pub max_seq: u64,
    pub applied_seq: u64,
    pub scene: SceneSnapshot,
    pub hud: HudState,
}

/// Builds the full `axum::Router` for `hadron viz` (directly testable on ephemeral `127.0.0.1:0` sockets).
pub fn build_observatory_router(cfg: VizServerConfig) -> Router {
    let state = VizAppState { cfg: Arc::new(cfg) };
    Router::new()
        .route("/", get(handle_index_html))
        .route("/assets/observatory.css", get(handle_css))
        .route("/assets/observatory.js", get(handle_js))
        .route("/api/runs", get(handle_list_runs))
        .route("/api/runs/{id}/snapshot", get(handle_run_snapshot))
        .route("/api/runs/{id}/events", get(handle_run_events_sse))
        .route("/api/runs/{id}/frame.svg", get(handle_run_frame_svg))
        .route("/api/runs/{id}/frame.png", get(handle_run_frame_png))
        .with_state(state)
}

/// Binds `listener` and serves the 3D Observatory HTTP + SSE endpoints until `ctrl_c` or error.
pub async fn serve_observatory_on_listener(
    listener: tokio::net::TcpListener,
    cfg: VizServerConfig,
) -> anyhow::Result<()> {
    let local_addr = listener.local_addr()?;
    if !local_addr.ip().is_loopback() && cfg.bearer_token.as_deref().unwrap_or("").is_empty() {
        tracing::warn!(
            %local_addr,
            "hadron viz bound to non-loopback address without --token; consider passing --token <secret>"
        );
    }
    let app = build_observatory_router(cfg);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

/// Parses `bind_addr` (defaulting to `127.0.0.1:7520`) and starts the Observatory server.
pub async fn serve_observatory(
    bind_addr: SocketAddr,
    cfg: VizServerConfig,
) -> anyhow::Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    let actual = listener.local_addr()?;
    serve_observatory_on_listener(listener, cfg).await?;
    Ok(actual)
}

fn verify_bearer_token(
    expected: Option<&str>,
    headers: &HeaderMap,
    query_token: Option<&str>,
) -> Result<(), Response> {
    let Some(secret) = expected.filter(|s| !s.is_empty()) else {
        return Ok(());
    };

    let candidate = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            s.strip_prefix("Bearer ")
                .or_else(|| s.strip_prefix("bearer "))
        })
        .map(str::trim)
        .or(query_token);

    if let Some(provided) = candidate
        && constant_time_eq(secret.as_bytes(), provided.as_bytes())
    {
        return Ok(());
    }

    Err((
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer realm=\"hadron-viz\"")],
        Json(serde_json::json!({ "error": "unauthorized: valid bearer token required" })),
    )
        .into_response())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn with_security_headers(content_type: &'static str, body: impl IntoResponse) -> Response {
    let mut resp = body.into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(AIRGAP_CSP),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn handle_index_html() -> Response {
    with_security_headers("text/html; charset=utf-8", INDEX_HTML)
}

async fn handle_css() -> Response {
    with_security_headers("text/css; charset=utf-8", OBSERVATORY_CSS)
}

async fn handle_js() -> Response {
    with_security_headers("application/javascript; charset=utf-8", OBSERVATORY_JS)
}

async fn handle_list_runs(
    State(state): State<VizAppState>,
    headers: HeaderMap,
    Query(q): Query<AuthQuery>,
) -> Response {
    if let Err(unauth) = verify_bearer_token(
        state.cfg.bearer_token.as_deref(),
        &headers,
        q.token.as_deref(),
    ) {
        return unauth;
    }

    let dossiers =
        collect_deduped_dossiers(state.cfg.workspace_path.as_deref(), &state.cfg.data_dir);
    let leaderboard = build_run_leaderboard(&dossiers);

    let default_run_id = resolve_requested_run_path(
        state.cfg.workspace_path.as_deref(),
        &state.cfg.data_dir,
        state.cfg.default_run.as_deref(),
    )
    .and_then(|p| read_first_run_id(&p))
    .or_else(|| {
        leaderboard
            .rows
            .first()
            .and_then(|r| r.run_id.map(|id| id.to_string()))
    });

    with_security_headers(
        "application/json",
        Json(RunsApiResponse {
            default_run_id,
            leaderboard,
        }),
    )
}

async fn handle_run_snapshot(
    State(state): State<VizAppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Query(q): Query<SnapshotQuery>,
) -> Response {
    if let Err(unauth) = verify_bearer_token(
        state.cfg.bearer_token.as_deref(),
        &headers,
        q.token.as_deref(),
    ) {
        return unauth;
    }

    match load_projected_run(&state.cfg, Some(&id), &q) {
        Ok(loaded) => with_security_headers(
            "application/json",
            Json(SnapshotApiResponse {
                run_id: loaded.hud.run_id,
                events_path: loaded.events_path.display().to_string(),
                total_envelopes: loaded.total_envelopes,
                max_seq: loaded.max_seq,
                applied_seq: loaded.hud.last_seq,
                scene: loaded.scene,
                hud: loaded.hud,
            }),
        ),
        Err(msg) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response(),
    }
}

async fn handle_run_frame_svg(
    State(state): State<VizAppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Query(q): Query<SnapshotQuery>,
) -> Response {
    if let Err(unauth) = verify_bearer_token(
        state.cfg.bearer_token.as_deref(),
        &headers,
        q.token.as_deref(),
    ) {
        return unauth;
    }

    match load_projected_run(&state.cfg, Some(&id), &q) {
        Ok(loaded) => {
            let svg = render_scene_svg(&loaded.scene, &loaded.camera);
            with_security_headers("image/svg+xml; charset=utf-8", svg)
        }
        Err(msg) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response(),
    }
}

async fn handle_run_frame_png(
    State(state): State<VizAppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Query(q): Query<SnapshotQuery>,
) -> Response {
    if let Err(unauth) = verify_bearer_token(
        state.cfg.bearer_token.as_deref(),
        &headers,
        q.token.as_deref(),
    ) {
        return unauth;
    }

    match load_projected_run(&state.cfg, Some(&id), &q) {
        Ok(loaded) => {
            let svg = render_scene_svg(&loaded.scene, &loaded.camera);
            match render_svg_to_png(&svg) {
                Ok(png_bytes) => with_security_headers("image/png", png_bytes),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response(),
            }
        }
        Err(msg) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response(),
    }
}

async fn handle_run_events_sse(
    State(state): State<VizAppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Query(q): Query<EventsQuery>,
) -> Response {
    if let Err(unauth) = verify_bearer_token(
        state.cfg.bearer_token.as_deref(),
        &headers,
        q.token.as_deref(),
    ) {
        return unauth;
    }

    let Some(events_path) = resolve_requested_run_path(
        state.cfg.workspace_path.as_deref(),
        &state.cfg.data_dir,
        Some(&id),
    ) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": format!("flight log not found for run '{id}'") })),
        )
            .into_response();
    };

    let since_seq = q.since_seq.unwrap_or(0);
    let stream = build_flight_sse_stream(events_path, since_seq);
    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(10))
                .text("synchrotron-heartbeat"),
        )
        .into_response()
}

fn build_flight_sse_stream(
    events_path: PathBuf,
    since_seq: u64,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures::stream::unfold(
        (
            FlightTailReader::new(events_path),
            since_seq,
            std::collections::VecDeque::<FlightRecordEnvelope>::new(),
            false,
        ),
        |(mut reader, min_seq, mut pending, mut reached_terminal)| async move {
            loop {
                if let Some(env) = pending.pop_front() {
                    let is_done =
                        matches!(env.event, hadron_core::HadronEvent::RunCompleted { .. });
                    if is_done {
                        reached_terminal = true;
                    }
                    let json = serde_json::to_string(&env).unwrap_or_else(|_| "{}".to_string());
                    let ev = Event::default()
                        .id(env.seq.to_string())
                        .event("envelope")
                        .data(json);
                    return Some((Ok(ev), (reader, min_seq, pending, reached_terminal)));
                }

                if reached_terminal {
                    return None;
                }

                if let Ok(batch) = reader.poll_next_batch() {
                    let filtered: Vec<FlightRecordEnvelope> =
                        batch.into_iter().filter(|e| e.seq > min_seq).collect();
                    if !filtered.is_empty() {
                        pending.extend(filtered);
                        continue;
                    }
                }

                tokio::time::sleep(Duration::from_millis(120)).await;
            }
        },
    )
}

pub struct LoadedProjectedRun {
    pub events_path: PathBuf,
    pub total_envelopes: usize,
    pub max_seq: u64,
    pub hud: HudState,
    pub scene: SceneSnapshot,
    pub camera: CameraPose,
}

pub fn load_projected_run(
    cfg: &VizServerConfig,
    run_selector: Option<&str>,
    q: &SnapshotQuery,
) -> Result<LoadedProjectedRun, String> {
    let selector = match run_selector {
        Some("latest") | None => cfg.default_run.as_deref(),
        other => other,
    };

    let events_path =
        resolve_requested_run_path(cfg.workspace_path.as_deref(), &cfg.data_dir, selector)
            .ok_or_else(|| {
                format!(
                    "no recorded Hadron flight log found (selector: {:?}, data_dir: {})",
                    selector,
                    cfg.data_dir.display()
                )
            })?;

    let mut reader = FlightTailReader::new(events_path.clone());
    let envelopes = reader
        .poll_next_batch()
        .map_err(|e| format!("failed reading '{}': {e}", events_path.display()))?;

    let total_envelopes = envelopes.len();
    let max_seq = envelopes.last().map(|e| e.seq).unwrap_or(0);

    let mut hud = HudState::new();
    for env in &envelopes {
        if let Some(limit_seq) = q.seq
            && env.seq > limit_seq
        {
            break;
        }
        hud.apply_envelope(env);
    }

    let default_elapsed = if hud.phase == HudRunPhase::Circulating {
        hud.elapsed_secs().saturating_mul(1000).max(1_200)
    } else {
        4_200
    };
    let elapsed_ms = q.elapsed_ms.unwrap_or(default_elapsed);
    let scene = project_hud_scene(&hud, elapsed_ms);

    let mut camera = CameraPose::auto_frame(&scene);
    if let Some(y) = q.yaw.filter(|v| v.is_finite()) {
        camera.yaw_rad = y;
    }
    if let Some(p) = q.pitch.filter(|v| v.is_finite()) {
        camera.pitch_rad = p.clamp(-1.45, 1.45);
    }
    if let Some(d) = q.distance.filter(|v| v.is_finite() && *v >= 12.0) {
        camera.distance = d.clamp(12.0, 420.0);
    }
    if let Some(w) = q.width {
        camera.viewport_width = w.clamp(320, 4096);
    }
    if let Some(h) = q.height {
        camera.viewport_height = h.clamp(240, 2160);
    }

    Ok(LoadedProjectedRun {
        events_path,
        total_envelopes,
        max_seq,
        hud,
        scene,
        camera,
    })
}

pub fn resolve_requested_run_path(
    workspace_path: Option<&Path>,
    data_dir: &Path,
    selector: Option<&str>,
) -> Option<PathBuf> {
    let cleaned = match selector.map(str::trim) {
        Some("") | Some("latest") | None => None,
        Some(s) => Some(s),
    };
    if let Ok(p) = resolve_flight_jsonl_path(data_dir, workspace_path, cleaned)
        && p.is_file()
    {
        return Some(p);
    }

    // Fallback: pick first non-empty flight log across workspace/.hadron/runs or data_dir/runs.
    for root in [
        workspace_path.map(|w| w.join(".hadron/runs")),
        Some(data_dir.join("runs")),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            dirs.sort();
            dirs.reverse();
            for d in dirs {
                let candidate = d.join("events.jsonl");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn collect_deduped_dossiers(workspace_path: Option<&Path>, data_dir: &Path) -> Vec<RunDossier> {
    let mut seen_ids: BTreeSet<Uuid> = BTreeSet::new();
    let mut out = Vec::new();

    let mut roots = Vec::new();
    if let Some(ws) = workspace_path {
        let ws_runs = ws.join(".hadron/runs");
        if let Some(ext) = hadron_core::external_runs_dir_from_latest(&ws_runs) {
            roots.push(ext);
        }
        roots.push(ws_runs);
    }
    let data_runs = data_dir.join("runs");
    if let Some(ext) = hadron_core::external_runs_dir_from_latest(&data_runs) {
        roots.push(ext);
    }
    roots.push(data_runs);

    for runs_dir in roots {
        if let Ok(dossiers) = load_dossiers_from_runs_dir(&runs_dir) {
            for d in dossiers {
                if let Some(id) = d.run_id {
                    if seen_ids.insert(id) {
                        out.push(d);
                    }
                } else {
                    out.push(d);
                }
            }
        }
    }
    out
}

fn read_first_run_id(events_path: &Path) -> Option<String> {
    let mut reader = FlightTailReader::new(events_path.to_path_buf());
    let batch = reader.poll_next_batch().ok()?;
    let dossier = build_run_dossier(&batch);
    dossier.run_id.map(|id| id.to_string())
}
