mod digest_tool;
mod leaderboard_tool;
mod slm_relay;

use anyhow::Result;
use chrono::Utc;
use hadron_cerebro::build_memory_adapter;
use hadron_core::{
    BroadcastEventBus, CerebroMemoryType, EnergyVector, EventSink, FlightRecordEnvelope,
    FlightTailReader, HadronConfig, HadronEvent, HudRunPhase, HudState, InterventionAction,
    MemoryScope, OrganismCoordinator, Polarity, RememberRequest, RingKind, RunReport, RunRequest,
    RunStateSnapshot, SandboxPackageScope, SandboxPort, list_run_snapshots, load_run_snapshot,
    resolve_flight_jsonl_path, save_run_snapshot,
};
use hadron_llm::MultiProviderLlmClient;
use hadron_sandbox::LocalSandboxAdapter;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;
use uuid::Uuid;

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

struct JobRecord {
    workspace_path: PathBuf,
    workspace_events_path: Option<PathBuf>,
    data_events_path: PathBuf,
    coordinator: Option<Arc<OrganismCoordinator>>,
    terminal_result: Option<std::result::Result<RunReport, String>>,
}

struct ServerState {
    config: HadronConfig,
    profile: slm_relay::McpProfile,
    jobs: Mutex<HashMap<Uuid, JobRecord>>,
    pending_confirms: Mutex<HashMap<String, slm_relay::PendingSlmConfirm>>,
    stdout_tx: Arc<Mutex<tokio::io::Stdout>>,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Sacred stdout invariant (D6): ALL tracing goes strictly to stderr!
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli_args: Vec<String> = std::env::args().collect();
    let env_prof = std::env::var("HADRON_MCP_PROFILE").ok();
    let profile = slm_relay::McpProfile::from_args_and_env(&cli_args, env_prof.as_deref())
        .map_err(|e| anyhow::anyhow!(e))?;

    let config = HadronConfig::load(None)?;
    let state = Arc::new(ServerState {
        config,
        profile,
        jobs: Mutex::new(HashMap::new()),
        pending_confirms: Mutex::new(HashMap::new()),
        stdout_tx: Arc::new(Mutex::new(tokio::io::stdout())),
    });

    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut initialized = false;
    let mut line = String::new();

    // Main loop handles `initialize` and `ping` inside the loop so Antigravity CLI's
    // `server/discover` fallback probe works cleanly.
    loop {
        line.clear();
        let n = match stdin.read_line(&mut line).await {
            Ok(0) => break,
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::error!(error = %e, "hadron-mcp stdin read error");
                break;
            }
        };

        if n > MAX_FRAME_BYTES {
            write_frame(
                &state.stdout_tx,
                &json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": "Oversized JSON-RPC frame" }
                }),
            )
            .await?;
            continue;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "dropping malformed JSON-RPC frame");
                write_frame(
                    &state.stdout_tx,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": "Parse error" }
                    }),
                )
                .await?;
                continue;
            }
        };

        // Notifications have no `id` — never emit a JSON-RPC response for them.
        let is_notification = msg.get("id").is_none()
            || msg["id"].is_null()
            || msg["method"]
                .as_str()
                .is_some_and(|m| m.starts_with("notifications/"));
        if is_notification {
            continue;
        }

        let id = msg["id"].clone();
        let method = msg["method"].as_str().unwrap_or("");

        let resp = match method {
            "initialize" => {
                initialized = true;
                let client_proto = msg["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or("2024-11-05");
                let negotiated = if client_proto == "2025-03-26" {
                    "2025-03-26"
                } else {
                    "2024-11-05"
                };
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": negotiated,
                        "capabilities": {
                            "tools": {}
                        },
                        "serverInfo": {
                            "name": "hadron-mcp",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }
                })
            }
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            _ if !initialized => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method '{method}' unavailable before initialize")
                }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": match state.profile {
                        slm_relay::McpProfile::Full => advertised_tools(),
                        slm_relay::McpProfile::Slm => slm_relay::advertised_slm_tools(),
                    }
                }
            }),
            "tools/call" => dispatch_tool_call(&state, &id, &msg["params"]).await,
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {method}")
                }
            }),
        };

        write_frame(&state.stdout_tx, &resp).await?;
    }

    Ok(())
}

async fn write_frame(stdout_tx: &Mutex<tokio::io::Stdout>, val: &Value) -> Result<()> {
    let encoded = serde_json::to_string(val)?;
    let mut out = stdout_tx.lock().await;
    out.write_all(encoded.as_bytes()).await?;
    out.write_all(b"\n").await?;
    out.flush().await?;
    Ok(())
}

pub(crate) fn tool_ok(id: &Value, payload: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{
                "type": "text",
                "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
            }],
            "isError": false
        }
    })
}

pub(crate) fn tool_err(id: &Value, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{
                "type": "text",
                "text": message.into()
            }],
            "isError": true
        }
    })
}

async fn dispatch_tool_call(state: &Arc<ServerState>, id: &Value, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let args = &params["arguments"];
    let progress_token = params["_meta"]["progressToken"].clone();

    match name {
        "hadron_dispatch" => handle_slm_dispatch(state, id, args).await,
        "hadron_watch" => handle_slm_watch(state, id, args).await,
        "hadron_steer" => handle_slm_steer(state, id, args).await,
        "hadron_accelerate" => handle_accelerate(state, id, args, progress_token).await,
        "hadron_start" => handle_start(state, id, args).await,
        "hadron_poll" => handle_poll(state, id, args).await,
        "hadron_abort" => handle_abort(state, id, args).await,
        "hadron_status" => handle_status(state, id, args),
        "hadron_inspect_particle" => handle_inspect_particle(state, id, args),
        "hadron_intervene" => handle_intervene(state, id, args).await,
        "hadron_collide_verify" => handle_collide_verify(state, id, args).await,
        "hadron_dream" => handle_dream(state, id, args).await,
        other => tool_err(id, format!("unknown tool: '{other}'")),
    }
}

fn parse_target_ring(args: &Value) -> RingKind {
    match args["target_ring"].as_str().unwrap_or("lhc") {
        "linac" => RingKind::Linac,
        "ps" => RingKind::Ps,
        "sps" => RingKind::Sps,
        _ => RingKind::Lhc,
    }
}

fn parse_target_package(args: &Value) -> Option<String> {
    args["target_package"]
        .as_str()
        .or_else(|| args["package"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_target_packages(args: &Value) -> Vec<String> {
    for key in ["target_packages", "packages"] {
        if let Some(arr) = args[key].as_array() {
            return arr
                .iter()
                .filter_map(Value::as_str)
                .flat_map(|s| s.split(','))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
        if let Some(csv) = args[key].as_str() {
            return csv
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
    }
    Vec::new()
}

fn parse_wavefront_auto(args: &Value) -> bool {
    args["wavefront_auto"].as_bool().unwrap_or(false)
        || args["wavefront"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto"))
}

fn parse_focus_paths(args: &Value) -> Vec<PathBuf> {
    args["focus_paths"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

fn apply_mcp_harvest_override(cfg: &mut HadronConfig, args: &Value) {
    if let Some(hdir) = args["harvest_dir"].as_str().map(str::trim) {
        if !hdir.is_empty() {
            cfg.distill.enabled = true;
            if !hdir.eq_ignore_ascii_case("auto") {
                cfg.distill.harvest_dir = Some(hadron_core::config::expand_tilde(Path::new(hdir)));
            }
        }
    } else if args["harvest"].as_bool() == Some(true) {
        cfg.distill.enabled = true;
    }
}

fn parse_reaction(args: &Value) -> Option<String> {
    args["reaction"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_run_or_bunch_id(args: &Value) -> std::result::Result<Uuid, String> {
    let raw = args["run_id"]
        .as_str()
        .or_else(|| args["bunch_id"].as_str())
        .ok_or_else(|| "missing required string parameter 'run_id' (or 'bunch_id')".to_string())?;
    Uuid::parse_str(raw).map_err(|_| format!("invalid run_id UUID: '{raw}'"))
}

fn build_coordinator_for_job(
    cfg: &HadronConfig,
) -> std::result::Result<(Arc<OrganismCoordinator>, Arc<BroadcastEventBus>), String> {
    let memory = build_memory_adapter(cfg).map_err(|e| e.to_string())?;
    let sandbox = Arc::new(
        LocalSandboxAdapter::new(
            cfg.data_dir.clone(),
            cfg.sandbox.clone(),
            cfg.vsm.forbid_unsafe,
        )
        .with_ts_any_policy(cfg.vsm.forbid_ts_any),
    );
    let llm = MultiProviderLlmClient::new(cfg.llm.clone())
        .map(Arc::new)
        .map_err(|e| e.to_string())?;
    let bus = Arc::new(BroadcastEventBus::default());
    let coord = Arc::new(OrganismCoordinator::new(
        cfg.clone(),
        memory,
        sandbox,
        llm,
        bus.clone(),
    ));
    Ok((coord, bus))
}

/// Pre-initializes `.hadron/runs/<run_id>/events.jsonl` (with `.hadron/.gitignore = "*\n"`)
/// and `$HADRON_DATA_DIR/runs/<run_id>/{events.jsonl,state.json}` synchronously before
/// `tokio::spawn` returns so an immediate `< 1 ms` `hadron_poll(run_id)` never hits ENOENT.
fn precreate_flight_and_snapshot(
    cfg: &HadronConfig,
    run_id: Uuid,
    task: &str,
    workspace_path: &Path,
    target_ring: RingKind,
) -> std::result::Result<(Option<PathBuf>, PathBuf), String> {
    let data_run_dir = cfg.data_dir.join("runs").join(run_id.to_string());
    std::fs::create_dir_all(&data_run_dir).map_err(|e| {
        format!(
            "failed creating run data dir '{}': {e}",
            data_run_dir.display()
        )
    })?;
    let data_events_path = data_run_dir.join("events.jsonl");
    let _ = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&data_events_path)
        .map_err(|e| format!("failed opening '{}': {e}", data_events_path.display()))?;

    let mut ws_events_path = None;
    if workspace_path.is_dir() {
        let ws_hadron = workspace_path.join(".hadron");
        if std::fs::create_dir_all(&ws_hadron).is_ok() {
            let gi = ws_hadron.join(".gitignore");
            if !gi.exists() {
                let _ = std::fs::write(&gi, "*\n");
            }
            let ws_run_dir = ws_hadron.join("runs").join(run_id.to_string());
            if std::fs::create_dir_all(&ws_run_dir).is_ok() {
                let cand = ws_run_dir.join("events.jsonl");
                if OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&cand)
                    .is_ok()
                {
                    ws_events_path = Some(cand);
                }
            }
        }
    }

    let snap = RunStateSnapshot {
        run_id,
        task: task.to_string(),
        workspace_path: workspace_path.to_path_buf(),
        target_ring,
        reaction: Some(cfg.topology.default_reaction.clone()),
        status: "circulating".to_string(),
        bunches: Vec::new(),
        particles: Vec::new(),
        pid_output: 0.0,
        active_permits: cfg.vsm.max_concurrent_permits,
        current_diff_cap: cfg.vsm.initial_diff_line_cap,
        total_tokens_used: 0,
        extracted_branch: None,
        algedonic_alerts: Vec::new(),
        updated_at: Utc::now(),
    };
    save_run_snapshot(&cfg.data_dir, &snap).map_err(|e| e.to_string())?;

    Ok((ws_events_path, data_events_path))
}

async fn launch_async_job(
    state: &Arc<ServerState>,
    args: &Value,
) -> std::result::Result<Value, String> {
    let task = args["task"]
        .as_str()
        .ok_or_else(|| "missing required string parameter 'task'".to_string())?;
    let ws = args["workspace_path"]
        .as_str()
        .ok_or_else(|| "missing required string parameter 'workspace_path'".to_string())?;
    let target_ring = parse_target_ring(args);
    let apply_on_extract = args["apply_on_extract"]
        .as_bool()
        .or_else(|| args["apply"].as_bool())
        .unwrap_or(false);

    let mut cfg = state.config.clone();
    if let Some(ceiling) = args["mass_ceiling_loc"].as_u64() {
        cfg.morphogens.mass_ceiling_loc = (ceiling as usize).max(20);
    }
    apply_mcp_harvest_override(&mut cfg, args);

    let run_id = Uuid::new_v4();
    let workspace_path = PathBuf::from(ws);
    let (coord, _bus) = build_coordinator_for_job(&cfg)?;
    let (workspace_events_path, data_events_path) =
        precreate_flight_and_snapshot(&cfg, run_id, task, &workspace_path, target_ring)?;

    let primary_events = workspace_events_path
        .clone()
        .unwrap_or_else(|| data_events_path.clone());

    state.jobs.lock().await.insert(
        run_id,
        JobRecord {
            workspace_path: workspace_path.clone(),
            workspace_events_path: workspace_events_path.clone(),
            data_events_path: data_events_path.clone(),
            coordinator: Some(coord.clone()),
            terminal_result: None,
        },
    );

    let req = RunRequest {
        run_id: Some(run_id),
        task: task.to_string(),
        workspace_path,
        target_ring,
        apply_on_extract,
        target_package: parse_target_package(args),
        target_packages: parse_target_packages(args),
        wavefront_auto: parse_wavefront_auto(args),
        focus_paths: parse_focus_paths(args),
        reaction: parse_reaction(args),
    };
    let st_clone = state.clone();
    tokio::spawn(async move {
        let res = coord.inject_and_run(req).await.map_err(|e| e.to_string());
        let mut jobs = st_clone.jobs.lock().await;
        if let Some(rec) = jobs.get_mut(&run_id) {
            rec.coordinator = None;
            rec.terminal_result = Some(res);
        }
    });

    Ok(json!({
        "run_id": run_id,
        "bunch_id": run_id,
        "handle_id": run_id,
        "status": "circulating",
        "events_path": primary_events,
        "workspace_events_path": workspace_events_path,
        "data_events_path": data_events_path,
    }))
}

async fn handle_start(state: &Arc<ServerState>, id: &Value, args: &Value) -> Value {
    match launch_async_job(state, args).await {
        Ok(payload) => tool_ok(id, payload),
        Err(msg) => tool_err(id, msg),
    }
}

async fn handle_accelerate(
    state: &Arc<ServerState>,
    id: &Value,
    args: &Value,
    progress_token: Value,
) -> Value {
    let wait = args["wait"].as_bool().unwrap_or(true);
    if !wait {
        return handle_start(state, id, args).await;
    }

    let Some(task) = args["task"].as_str() else {
        return tool_err(id, "missing required string parameter 'task'");
    };
    let Some(ws) = args["workspace_path"].as_str() else {
        return tool_err(id, "missing required string parameter 'workspace_path'");
    };
    let target_ring = parse_target_ring(args);
    let apply_on_extract = args["apply_on_extract"]
        .as_bool()
        .or_else(|| args["apply"].as_bool())
        .unwrap_or(false);
    let mut cfg = state.config.clone();
    if let Some(ceiling) = args["mass_ceiling_loc"].as_u64() {
        cfg.morphogens.mass_ceiling_loc = (ceiling as usize).max(20);
    }
    apply_mcp_harvest_override(&mut cfg, args);

    let (coord, bus) = match build_coordinator_for_job(&cfg) {
        Ok(pair) => pair,
        Err(e) => return tool_err(id, e),
    };

    let run_id = Uuid::new_v4();
    let workspace_path = PathBuf::from(ws);
    let (ws_ev, data_ev) =
        match precreate_flight_and_snapshot(&cfg, run_id, task, &workspace_path, target_ring) {
            Ok(paths) => paths,
            Err(e) => return tool_err(id, e),
        };

    state.jobs.lock().await.insert(
        run_id,
        JobRecord {
            workspace_path: workspace_path.clone(),
            workspace_events_path: ws_ev,
            data_events_path: data_ev,
            coordinator: Some(coord.clone()),
            terminal_result: None,
        },
    );

    // Stream MCP `notifications/progress` frames as orbits complete!
    let mut rx = bus.subscribe();
    let stdout_clone = state.stdout_tx.clone();
    let token_val = if progress_token.is_null() {
        json!(id)
    } else {
        progress_token
    };
    let progress_task = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            match ev {
                HadronEvent::OrbitCompleted {
                    ring,
                    orbit,
                    module_name,
                    composite,
                    ..
                } => {
                    let _ = write_frame(
                        &stdout_clone,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/progress",
                            "params": {
                                "progressToken": token_val,
                                "progress": orbit,
                                "message": format!("[{}] `{}` orbit {} -> E_comp={:.2}", ring.as_str(), module_name, orbit, composite)
                            }
                        }),
                    )
                    .await;
                }
                HadronEvent::WavefrontTransition {
                    wavefront_idx,
                    total_wavefronts,
                    packages,
                    ..
                } => {
                    let _ = write_frame(
                        &stdout_clone,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/progress",
                            "params": {
                                "progressToken": token_val,
                                "progress": wavefront_idx + 1,
                                "message": format!("[TT10 Wavefront {}/{}] packages=[{}]", wavefront_idx + 1, total_wavefronts, packages.join(", "))
                            }
                        }),
                    )
                    .await;
                }
                HadronEvent::RunCompleted { .. } => break,
                _ => {}
            }
        }
    });

    let req = RunRequest {
        run_id: Some(run_id),
        task: task.to_string(),
        workspace_path,
        target_ring,
        apply_on_extract,
        target_package: parse_target_package(args),
        target_packages: parse_target_packages(args),
        wavefront_auto: parse_wavefront_auto(args),
        focus_paths: parse_focus_paths(args),
        reaction: parse_reaction(args),
    };
    let res = coord.inject_and_run(req).await;
    let _ = progress_task.await;

    {
        let mut jobs = state.jobs.lock().await;
        if let Some(rec) = jobs.get_mut(&run_id) {
            rec.coordinator = None;
            rec.terminal_result = Some(res.as_ref().cloned().map_err(|e| e.to_string()));
        }
    }

    match res {
        Ok(rep) => tool_ok(id, serde_json::to_value(rep).unwrap_or(Value::Null)),
        Err(e) => tool_err(id, e.to_string()),
    }
}

async fn handle_poll(state: &ServerState, id: &Value, args: &Value) -> Value {
    let run_id = match parse_run_or_bunch_id(args) {
        Ok(uid) => uid,
        Err(msg) => return tool_err(id, msg),
    };
    let since_seq = args["since_seq"].as_u64().unwrap_or(0);
    let max_events = (args["max_events"].as_u64().unwrap_or(100) as usize).clamp(1, 1000);

    let (is_active, job_ws_opt, events_path_opt, terminal_result) = {
        let jobs = state.jobs.lock().await;
        if let Some(rec) = jobs.get(&run_id) {
            let ev_path = rec
                .workspace_events_path
                .clone()
                .filter(|p| p.is_file())
                .unwrap_or_else(|| rec.data_events_path.clone());
            (
                rec.coordinator.is_some(),
                Some(rec.workspace_path.clone()),
                Some(ev_path),
                rec.terminal_result.clone(),
            )
        } else {
            let resolved =
                resolve_flight_jsonl_path(&state.config.data_dir, None, Some(&run_id.to_string()))
                    .ok();
            (false, None, resolved, None)
        }
    };

    let snapshot_opt = load_run_snapshot(&state.config.data_dir, run_id).ok();
    if events_path_opt.is_none() && snapshot_opt.is_none() {
        return tool_err(id, format!("run '{run_id}' not found"));
    }

    let all_envelopes: Vec<FlightRecordEnvelope> = if let Some(ref ev_path) = events_path_opt {
        let mut reader = FlightTailReader::new(ev_path.clone());
        reader.poll_next_batch().unwrap_or_default()
    } else {
        Vec::new()
    };

    let mut hud = if !all_envelopes.is_empty() {
        let mut h = HudState::new();
        for env in &all_envelopes {
            h.apply_envelope(env);
        }
        h
    } else if let Some(ref snap) = snapshot_opt {
        HudState::from_snapshot(snap)
    } else {
        HudState::new()
    };

    // If the background task exited without an envelope flush, synchronize terminal phase from snapshot.
    if !is_active
        && hud.phase == HudRunPhase::Circulating
        && let Some(ref snap) = snapshot_opt
    {
        hud.phase = match snap.status.as_str() {
            "extracted" => HudRunPhase::Extracted,
            "circulating" => HudRunPhase::Circulating,
            _ => HudRunPhase::BeamDumped,
        };
    }

    let new_events: Vec<&FlightRecordEnvelope> = all_envelopes
        .iter()
        .filter(|e| e.seq > since_seq)
        .take(max_events)
        .collect();
    let next_seq = new_events
        .last()
        .map(|e| e.seq)
        .unwrap_or_else(|| since_seq.max(hud.last_seq));
    let has_more_events = hud.last_seq > next_seq;

    let status = if is_active {
        "circulating".to_string()
    } else if let Some(ref snap) = snapshot_opt {
        snap.status.clone()
    } else {
        match hud.phase {
            HudRunPhase::Extracted => "extracted".to_string(),
            HudRunPhase::BeamDumped => "beam_dumped".to_string(),
            _ => "circulating".to_string(),
        }
    };

    let active_particles: Vec<&hadron_core::HudParticleRow> = hud
        .particles
        .iter()
        .filter(|p| p.polarity != Polarity::Neutral && !p.fissioned)
        .collect();
    let sample_rows: Vec<&hadron_core::HudParticleRow> = if active_particles.is_empty() {
        hud.particles.iter().collect()
    } else {
        active_particles
    };
    let mean_energy = if sample_rows.is_empty() {
        EnergyVector::default()
    } else {
        let n = sample_rows.len() as f32;
        EnergyVector {
            kinetic: sample_rows.iter().map(|p| p.energy.kinetic).sum::<f32>() / n,
            focus: sample_rows.iter().map(|p| p.energy.focus).sum::<f32>() / n,
            luminosity: sample_rows.iter().map(|p| p.energy.luminosity).sum::<f32>() / n,
            coherence: sample_rows.iter().map(|p| p.energy.coherence).sum::<f32>() / n,
        }
    };
    let min_composite = sample_rows
        .iter()
        .map(|p| p.composite)
        .reduce(f32::min)
        .unwrap_or(0.0);

    let particles_summary: Vec<Value> = hud
        .particles
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "package_name": p.package_name,
                "wavefront_idx": p.wavefront_idx,
                "module_name": p.module_name,
                "polarity": p.polarity,
                "ring": p.ring,
                "octant": p.octant,
                "station_badge": p.station_badge,
                "phase_locked": p.phase_locked,
                "quarantined": p.quarantined,
                "extracted": p.extracted,
                "apoptosed": p.apoptosed,
                "fissioned": p.fissioned,
                "orbit": p.orbit,
                "energy": p.energy,
                "composite": p.composite,
                "morphogens": p.morphogens,
                "loc": p.loc,
                "max_file_loc": p.max_file_loc,
                "cytokinesis_subtree": p.cytokinesis_subtree,
                "element_tier": p.element_tier,
                "coulomb_active": p.coulomb_active,
                "last_pool_name": p.last_pool_name,
                "last_locality": p.last_locality,
                "last_diagnostic": p.last_diagnostic,
                "last_detail": p.last_detail,
            })
        })
        .collect();

    let feed_tail: Vec<&hadron_core::HudFeedEntry> = hud.feed.iter().rev().take(32).rev().collect();

    let (report_val, terminal_error, extracted_diff) = match terminal_result {
        Some(Ok(rep)) => {
            let diff = rep.extracted_diff.clone();
            (
                serde_json::to_value(rep).unwrap_or(Value::Null),
                Value::Null,
                diff.map(Value::String).unwrap_or(Value::Null),
            )
        }
        Some(Err(err_msg)) => (
            snapshot_opt
                .as_ref()
                .and_then(|s| serde_json::to_value(s).ok())
                .unwrap_or(Value::Null),
            Value::String(err_msg),
            Value::Null,
        ),
        None => {
            let rep_fallback = if !is_active {
                snapshot_opt
                    .as_ref()
                    .and_then(|s| serde_json::to_value(s).ok())
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            (rep_fallback, Value::Null, Value::Null)
        }
    };

    tool_ok(
        id,
        json!({
            "run_id": run_id,
            "bunch_id": run_id,
            "task": hud.task,
            "workspace_path": hud.workspace_path.or(job_ws_opt),
            "reaction": hud.reaction,
            "coulomb_ignitions": hud.coulomb_ignitions,
            "status": status,
            "phase": hud.phase,
            "current_ring": hud.current_ring,
            "target_ring": hud.target_ring,
            "since_seq": since_seq,
            "next_seq": next_seq,
            "latest_seq": hud.last_seq,
            "has_more_events": has_more_events,
            "total_orbits": hud.total_orbits,
            "total_tokens": hud.total_tokens,
            "cloud_tokens": hud.cloud_tokens,
            "local_tokens": hud.local_tokens,
            "wavefronts": hud.wavefronts,
            "active_wavefront_idx": hud.active_wavefront_idx,
            "cross_crate_backtracks": hud.cross_crate_backtracks,
            "extracted_branch": hud.extracted_branch,
            "active_neutral": hud.active_neutral,
            "active_matter": hud.active_matter,
            "active_antimatter": hud.active_antimatter,
            "energy_summary": {
                "mean_energy": mean_energy,
                "min_composite": min_composite,
                "bunch_spread": hud.bunch_spread,
                "last_collision_passed": hud.last_collision_passed,
                "collision_passed_tests": hud.collision_passed_tests,
                "collision_total_tests": hud.collision_total_tests,
            },
            "s3_homeostat": {
                "wave": hud.s3_wave,
                "u": hud.s3_u,
                "ema_failure": hud.s3_ema_failure,
                "setpoint": hud.s3_setpoint,
                "permits": hud.s3_permits,
                "max_permits": hud.s3_max_permits,
                "diff_cap": hud.s3_diff_cap,
                "green_waves": hud.s3_green_waves,
                "s3_ema_sparkline": hud.s3_ema_sparkline,
            },
            "s3_ema_sparkline": hud.s3_ema_sparkline,
            "cognitive": {
                "l5_it_tokens": hud.l5_it_tokens,
                "l5_pt_tokens": hud.l5_pt_tokens,
                "l5_apical_active": hud.l5_apical_active,
                "schemas_matched": hud.schemas_matched,
                "schemas_minted": hud.schemas_minted,
                "btsp_plateaus": hud.btsp_plateaus,
                "rpe_alerts": hud.rpe_alerts,
                "peak_surprise_z": hud.peak_surprise_z,
                "jepa_steps": hud.jepa_steps,
                "cerebellum_steps": hud.cerebellum_steps,
                "jepa_maturity_gamma": hud.jepa_maturity_gamma,
                "micro_dreams": hud.micro_dreams,
            },
            "feed": feed_tail,
            "particles": particles_summary,
            "events": new_events,
            "extracted_diff": extracted_diff,
            "error": terminal_error,
            "report": report_val,
        }),
    )
}

async fn handle_abort(state: &ServerState, id: &Value, args: &Value) -> Value {
    let run_id = match parse_run_or_bunch_id(args) {
        Ok(uid) => uid,
        Err(msg) => return tool_err(id, msg),
    };
    let note = args["note"]
        .as_str()
        .unwrap_or("System 5 manual abort via hadron_abort")
        .to_string();

    let active_coord = {
        let jobs = state.jobs.lock().await;
        jobs.get(&run_id).and_then(|rec| rec.coordinator.clone())
    };

    if let Some(coord) = active_coord {
        let mut rx = coord.events().subscribe();
        coord.intervene(run_id, InterventionAction::Abort, Some(note.clone()));

        // Wait up to 3s (typically < 10ms via tokio::select! preemption) for clean worktree
        // teardown, Episodic abort trace persistence, and `RunCompleted` flight emission.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while let Ok(ev) = rx.recv().await {
                if matches!(ev, HadronEvent::RunCompleted { .. }) {
                    break;
                }
            }
        })
        .await;

        return tool_ok(
            id,
            json!({
                "run_id": run_id,
                "bunch_id": run_id,
                "status": "aborted",
                "note": note,
                "episodic_trace_recorded": true,
            }),
        );
    }

    // Fallback for already-stopped or out-of-process runs persisted on disk:
    let mut found_on_disk = false;
    let mut task_desc = String::new();
    if let Ok(mut snap) = load_run_snapshot(&state.config.data_dir, run_id) {
        found_on_disk = true;
        task_desc = snap.task.clone();
        snap.status = "aborted".to_string();
        if !snap.algedonic_alerts.iter().any(|a| a == &note) {
            snap.algedonic_alerts.push(note.clone());
        }
        snap.updated_at = Utc::now();
        let _ = save_run_snapshot(&state.config.data_dir, &snap);
    }

    if !found_on_disk && !state.jobs.lock().await.contains_key(&run_id) {
        return tool_err(id, format!("run '{run_id}' not found"));
    }

    let mut episodic_recorded = false;
    if let Ok(adapter) = build_memory_adapter(&state.config) {
        episodic_recorded = adapter
            .remember(RememberRequest {
                content: format!(
                    "CRITICAL ANOMALY: Run {run_id} aborted via hadron_abort: {note} (task: '{task_desc}')!"
                ),
                memory_type: CerebroMemoryType::Episodic,
                salience: None,
                tags: vec!["hadron:abort".to_string(), "hadron:p6_dump".to_string()],
                scope: MemoryScope::shared_cortex(),
                link_to_ids: Vec::new(),
            })
            .await
            .is_ok();
    }

    tool_ok(
        id,
        json!({
            "run_id": run_id,
            "bunch_id": run_id,
            "status": "aborted",
            "note": note,
            "episodic_trace_recorded": episodic_recorded,
        }),
    )
}

fn handle_status(state: &ServerState, id: &Value, args: &Value) -> Value {
    if args["digest"].as_bool().unwrap_or(false) {
        return digest_tool::handle_digest_status(&state.config.data_dir, id, args);
    }

    if args["leaderboard"].as_bool().unwrap_or(false) {
        return leaderboard_tool::handle_leaderboard_status(&state.config.data_dir, id, args);
    }

    if args["dossier"].as_bool().unwrap_or(false) {
        let ws_opt = args["workspace_path"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(Path::new);
        let run_opt = args["run_id"]
            .as_str()
            .or_else(|| args["bunch_id"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let ev_path = match resolve_flight_jsonl_path(&state.config.data_dir, ws_opt, run_opt) {
            Ok(p) => p,
            Err(e) => return tool_err(id, format!("failed to resolve flight log: {e}")),
        };
        let mut reader = FlightTailReader::new(ev_path);
        let envelopes = match reader.poll_next_batch() {
            Ok(envs) => envs,
            Err(e) => return tool_err(id, format!("failed to read flight log: {e}")),
        };
        let dossier = hadron_core::RunDossier::from_envelopes(&envelopes);
        let markdown = dossier.to_markdown();
        return tool_ok(
            id,
            json!({
                "run_id": dossier.run_id,
                "dossier": dossier,
                "markdown": markdown,
            }),
        );
    }

    if let Some(run_str) = args["run_id"]
        .as_str()
        .or_else(|| args["bunch_id"].as_str())
    {
        let Ok(run_uuid) = Uuid::parse_str(run_str) else {
            return tool_err(id, format!("invalid run_id UUID: '{run_str}'"));
        };
        return match load_run_snapshot(&state.config.data_dir, run_uuid) {
            Ok(snap) => tool_ok(id, serde_json::to_value(snap).unwrap_or(Value::Null)),
            Err(e) => tool_err(id, e.to_string()),
        };
    }

    match list_run_snapshots(&state.config.data_dir) {
        Ok(snaps) => tool_ok(
            id,
            json!({
                "data_dir": state.config.data_dir,
                "run_count": snaps.len(),
                "latest_run": snaps.first(),
                "distill": {
                    "enabled": state.config.distill.enabled,
                    "harvest_dir": state.config.distill.harvest_dir,
                    "default_envelope": state.config.distill.default_envelope,
                    "export_bundles": state.config.distill.export_bundles,
                }
            }),
        ),
        Err(e) => tool_err(id, e.to_string()),
    }
}

fn handle_inspect_particle(state: &ServerState, id: &Value, args: &Value) -> Value {
    let Some(pid_str) = args["particle_id"].as_str() else {
        return tool_err(id, "missing required string parameter 'particle_id'");
    };
    let Ok(pid) = Uuid::parse_str(pid_str) else {
        return tool_err(id, format!("invalid particle_id UUID: '{pid_str}'"));
    };

    match list_run_snapshots(&state.config.data_dir) {
        Ok(snaps) => {
            for s in snaps {
                if let Some(p) = s.particles.into_iter().find(|p| p.id == pid) {
                    return tool_ok(id, serde_json::to_value(p).unwrap_or(Value::Null));
                }
            }
            tool_err(id, format!("particle '{pid}' not found"))
        }
        Err(e) => tool_err(id, e.to_string()),
    }
}

async fn handle_intervene(state: &ServerState, id: &Value, args: &Value) -> Value {
    let action_str = args["action"].as_str().unwrap_or("abort");
    if action_str == "abort" {
        return handle_abort(state, id, args).await;
    }

    let run_id = match parse_run_or_bunch_id(args) {
        Ok(uid) => uid,
        Err(msg) => return tool_err(id, msg),
    };
    let note = args["note"].as_str().map(str::to_string);

    if let Some(coord) = state
        .jobs
        .lock()
        .await
        .get(&run_id)
        .and_then(|r| r.coordinator.clone())
    {
        let action = match action_str {
            "amend_contract" => InterventionAction::AmendContract,
            "force_extract" => InterventionAction::ForceExtract,
            "trigger_s4_pivot" => InterventionAction::TriggerS4Pivot,
            _ => InterventionAction::Abort,
        };
        coord.intervene(run_id, action, note.clone());
    }

    if let Ok(mut snap) = load_run_snapshot(&state.config.data_dir, run_id) {
        snap.status = format!("intervened:{action_str}");
        if let Some(n) = note {
            snap.algedonic_alerts.push(n);
        }
        let _ = save_run_snapshot(&state.config.data_dir, &snap);
        return tool_ok(
            id,
            json!({
                "run_id": run_id,
                "action": action_str,
                "status": snap.status,
            }),
        );
    }

    tool_ok(
        id,
        json!({
            "run_id": run_id,
            "action": action_str,
            "status": "dispatched",
        }),
    )
}

async fn handle_collide_verify(state: &ServerState, id: &Value, args: &Value) -> Value {
    let Some(ws_str) = args["workspace_path"].as_str() else {
        return tool_err(id, "missing required string parameter 'workspace_path'");
    };
    let Some(mod_str) = args["module_path"].as_str() else {
        return tool_err(id, "missing required string parameter 'module_path'");
    };

    let ws_path = PathBuf::from(ws_str);
    let mod_rel = PathBuf::from(mod_str);
    let sandbox = LocalSandboxAdapter::new(
        state.config.data_dir.clone(),
        state.config.sandbox.clone(),
        state.config.vsm.forbid_unsafe,
    )
    .with_ts_any_policy(state.config.vsm.forbid_ts_any);
    let target_dir = state.config.data_dir.join("verify_target_cache");
    let inferred_lang = hadron_core::LanguageKind::from_path(&mod_rel).unwrap_or_else(|| {
        if ws_path.join("Cargo.toml").is_file() {
            hadron_core::LanguageKind::Rust
        } else if ws_path.join("package.json").is_file() || ws_path.join("tsconfig.json").is_file()
        {
            hadron_core::LanguageKind::TypeScript
        } else if ws_path.join("pyproject.toml").is_file() {
            hadron_core::LanguageKind::Python
        } else if ws_path.join("go.mod").is_file() {
            hadron_core::LanguageKind::Go
        } else if ws_path.join("CMakeLists.txt").is_file()
            || ws_path.join("Makefile").is_file()
            || ws_path.join("include").is_dir()
        {
            hadron_core::LanguageKind::C
        } else {
            hadron_core::LanguageKind::Rust
        }
    });
    let pkg_scope = SandboxPackageScope {
        target_package: parse_target_package(args),
        language: inferred_lang,
        ..Default::default()
    };

    let col = match sandbox
        .run_collimator_scoped(
            &ws_path,
            &target_dir,
            std::slice::from_ref(&mod_rel),
            Polarity::Matter,
            0,
            &pkg_scope,
        )
        .await
    {
        Ok(r) => r,
        Err(e) => return tool_err(id, e.to_string()),
    };

    let det = if col.compiled {
        sandbox
            .run_detector_scoped(&ws_path, &target_dir, RingKind::Sps, &pkg_scope)
            .await
            .unwrap_or_default()
    } else {
        Default::default()
    };

    tool_ok(
        id,
        json!({
            "landlock": sandbox.landlock_status(),
            "kinetic": col.ast_audit.kinetic_score(col.compiled),
            "collimator": col,
            "detector": det,
        }),
    )
}

async fn handle_dream(state: &ServerState, id: &Value, args: &Value) -> Value {
    let agent_id = args["agent_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(Some(hadron_core::HADRON_DREAM_AGENT_ID));
    let adapter = match build_memory_adapter(&state.config) {
        Ok(a) => a,
        Err(e) => return tool_err(id, e.to_string()),
    };
    match adapter.trigger_dream(agent_id).await {
        Ok(rep) => tool_ok(id, serde_json::to_value(rep).unwrap_or(Value::Null)),
        Err(e) => tool_err(id, e.to_string()),
    }
}

async fn resolve_slm_run_id(
    state: &ServerState,
    args: &Value,
) -> std::result::Result<Uuid, String> {
    if let Some(raw) = args["run_id"]
        .as_str()
        .or_else(|| args["bunch_id"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("latest"))
    {
        return Uuid::parse_str(raw).map_err(|_| format!("invalid run_id UUID: '{raw}'"));
    }

    {
        let jobs = state.jobs.lock().await;
        if let Some((&uid, _)) = jobs.iter().find(|(_, rec)| rec.coordinator.is_some()) {
            return Ok(uid);
        }
        if let Some(&uid) = jobs.keys().next() {
            return Ok(uid);
        }
    }

    if let Ok(snaps) = list_run_snapshots(&state.config.data_dir)
        && let Some(first) = snaps.first()
    {
        return Ok(first.run_id);
    }

    Err("no active or recorded Hadron runs found; launch one with hadron_dispatch first".into())
}

async fn handle_slm_dispatch(state: &Arc<ServerState>, id: &Value, args: &Value) -> Value {
    let cwd = std::env::current_dir().ok();
    let norm = match slm_relay::normalize_slm_dispatch_args(args, cwd.as_deref()) {
        Ok(v) => v,
        Err(msg) => return tool_err(id, msg),
    };

    if norm["apply_on_extract"].as_bool() == Some(true) {
        let ws = norm["workspace_path"].as_str().unwrap_or("");
        let task = norm["task"].as_str().unwrap_or("");
        let rx = norm["reaction"].as_str().unwrap_or("default");
        let pkgs = args["packages"].as_str().unwrap_or("-");
        let fp = format!("ws={ws}|task={task}|rx={rx}|pkgs={pkgs}|apply=true");
        let preview = format!(
            "hadron_dispatch(apply=true, workspace='{ws}', reaction='{rx}', packages='{pkgs}')"
        );
        let mut guard = state.pending_confirms.lock().await;
        if let Some(challenge) =
            slm_relay::check_or_issue_confirm(&mut guard, "hadron_dispatch", fp, preview, args)
        {
            return tool_ok(id, challenge);
        }
    }

    match launch_async_job(state, &norm).await {
        Ok(launched) => {
            let run_id = launched["run_id"].as_str().unwrap_or("");
            let ws = norm["workspace_path"].as_str().unwrap_or("");
            tool_ok(
                id,
                json!({
                    "status": "circulating",
                    "run_id": run_id,
                    "workspace": ws,
                    "answer": format!(
                        "Hadron run {run_id} started on '{ws}' (status=circulating). Call hadron_watch(run_id=\"{run_id}\") to monitor progress."
                    )
                }),
            )
        }
        Err(msg) => tool_err(id, msg),
    }
}

async fn handle_slm_watch(state: &ServerState, id: &Value, args: &Value) -> Value {
    let run_id = match resolve_slm_run_id(state, args).await {
        Ok(uid) => uid,
        Err(msg) => return tool_err(id, msg),
    };
    let wait_secs = slm_relay::clamp_watch_wait_secs(args["wait_secs"].as_u64());
    let detail = args["detail"].as_str().unwrap_or("summary");

    // Subscribe to live coordinator events BEFORE reading current state so no transition is missed!
    let live_rx_opt = {
        let jobs = state.jobs.lock().await;
        jobs.get(&run_id)
            .and_then(|rec| rec.coordinator.as_ref().map(|c| c.events().subscribe()))
    };

    if wait_secs > 0
        && let Some(mut rx) = live_rx_opt
    {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(wait_secs), async {
            while let Ok(ev) = rx.recv().await {
                if matches!(
                    ev,
                    HadronEvent::OrbitCompleted { .. }
                        | HadronEvent::RingTransition { .. }
                        | HadronEvent::WavefrontTransition { .. }
                        | HadronEvent::CoulombBarrierIgnited { .. }
                        | HadronEvent::ContractAmended { .. }
                        | HadronEvent::DetectorCompleted { .. }
                        | HadronEvent::RunCompleted { .. }
                ) {
                    break;
                }
            }
        })
        .await;
    }

    let (is_active, events_path_opt, terminal_result) = {
        let jobs = state.jobs.lock().await;
        if let Some(rec) = jobs.get(&run_id) {
            let ev_path = rec
                .workspace_events_path
                .clone()
                .filter(|p| p.is_file())
                .unwrap_or_else(|| rec.data_events_path.clone());
            (
                rec.coordinator.is_some(),
                Some(ev_path),
                rec.terminal_result.clone(),
            )
        } else {
            let resolved =
                resolve_flight_jsonl_path(&state.config.data_dir, None, Some(&run_id.to_string()))
                    .ok();
            (false, resolved, None)
        }
    };

    let snapshot_opt = load_run_snapshot(&state.config.data_dir, run_id).ok();
    if events_path_opt.is_none() && snapshot_opt.is_none() {
        return tool_err(id, format!("run '{run_id}' not found"));
    }

    let envelopes: Vec<FlightRecordEnvelope> = if let Some(ev_path) = events_path_opt {
        let mut reader = FlightTailReader::new(ev_path);
        reader.poll_next_batch().unwrap_or_default()
    } else {
        Vec::new()
    };

    let (hud, status) = slm_relay::fold_hud_from_envelopes_or_snapshot(
        &envelopes,
        snapshot_opt.as_ref(),
        is_active,
    );
    let term_err = match &terminal_result {
        Some(Err(e)) => Some(e.as_str()),
        _ => None,
    };
    let card = slm_relay::format_slm_watch_card(run_id, &hud, &status, detail, term_err);

    tool_ok(
        id,
        json!({
            "status": status,
            "run_id": run_id,
            "ring": hud.current_ring,
            "orbits": hud.total_orbits,
            "answer": card,
        }),
    )
}

async fn handle_slm_steer(state: &ServerState, id: &Value, args: &Value) -> Value {
    let Some(action) = args["action"].as_str().map(str::trim) else {
        return tool_err(id, "missing required string parameter 'action'");
    };

    if action == "dream" {
        let raw = handle_dream(state, id, &json!({})).await;
        if raw["result"]["isError"].as_bool() == Some(true) {
            return raw;
        }
        return tool_ok(
            id,
            json!({
                "status": "ok",
                "action": "dream",
                "answer": "Hadron $0 memory consolidation (hadron:dream) completed."
            }),
        );
    }

    let run_id = match resolve_slm_run_id(state, args).await {
        Ok(uid) => uid,
        Err(msg) => return tool_err(id, msg),
    };

    if action == "abort" {
        let mut abort_args = json!({ "run_id": run_id.to_string() });
        if let Some(n) = args["note"].as_str() {
            abort_args["note"] = Value::String(n.to_string());
        }
        let _ = handle_abort(state, id, &abort_args).await;
        return tool_ok(
            id,
            json!({
                "status": "aborted",
                "run_id": run_id,
                "answer": format!("Aborted Hadron run {run_id} and cleaned up ephemeral worktrees.")
            }),
        );
    }

    let mapped_action = match action {
        "amend" | "amend_contract" => "amend_contract",
        "force_extract" => "force_extract",
        "pivot" | "trigger_s4_pivot" => "trigger_s4_pivot",
        other => {
            return tool_err(
                id,
                format!(
                    "invalid action '{other}'; expected 'abort', 'amend', 'force_extract', 'pivot', or 'dream'"
                ),
            );
        }
    };

    let note = args["note"].as_str().unwrap_or("");
    let fp = format!("run={run_id}|act={mapped_action}|note={note}");
    let preview = format!("hadron_steer(run_id='{run_id}', action='{mapped_action}')");
    {
        let mut guard = state.pending_confirms.lock().await;
        if let Some(challenge) =
            slm_relay::check_or_issue_confirm(&mut guard, "hadron_steer", fp, preview, args)
        {
            return tool_ok(id, challenge);
        }
    }

    let mut int_args = json!({
        "run_id": run_id.to_string(),
        "action": mapped_action,
    });
    if !note.is_empty() {
        int_args["note"] = Value::String(note.to_string());
    }
    let _ = handle_intervene(state, id, &int_args).await;
    tool_ok(
        id,
        json!({
            "status": "dispatched",
            "run_id": run_id,
            "action": mapped_action,
            "answer": format!("Dispatched '{mapped_action}' intervention to Hadron run {run_id}.")
        }),
    )
}

fn advertised_tools() -> Value {
    json!([
        {
            "name": "hadron_accelerate",
            "description": "Inject a coding task into Hadron's 4-ring cybernetic particle accelerator (Linac -> PS -> SPS -> LHC). Use `hadron_start` + `hadron_poll` for non-blocking daemon supervision.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "task": { "type": "string", "description": "Engineering task specification" },
                    "workspace_path": { "type": "string", "description": "Target Rust repository or workspace path" },
                    "target_package": { "type": "string", "description": "Optional Cargo `[package]` name inside a multi-crate workspace (`D16` RFQ brownfield mode)" },
                    "target_packages": { "type": "array", "items": { "type": "string" }, "description": "Optional list of Cargo workspace package names for Multi-Bunch Cross-Crate Wavefronts (`D19`, bounded by `max_wavefront_crates = 4`)" },
                    "wavefront": { "type": "string", "enum": ["single", "auto"], "description": "Multi-crate wavefront planner mode (`auto` runs `SuperBunchPlanner` over `WorkspaceDag` — `D19`)" },
                    "focus_paths": { "type": "array", "items": { "type": "string" }, "description": "Optional existing focus files (`<= 4`) hydrated for Linac SpecArchitect" },
                    "reaction": { "type": "string", "description": "Optional nucleosynthesis reaction preset (`triple_alpha`, `dory_local`, `oxygen`, `cno_cycle`, `magnesium`, `heavy_ion`, `argon_forge` — `D18`/`D25.1`)" },
                    "target_ring": { "type": "string", "enum": ["linac", "ps", "sps", "lhc"] },
                    "apply_on_extract": { "type": "boolean" },
                    "mass_ceiling_loc": { "type": "integer", "description": "Optional single-file LOC ceiling before Stage-1 Subtree Cytokinesis unlocks (default 600)" },
                    "harvest_dir": { "type": "string", "description": "Optional opt-in directory for D25 RLVR trajectory & RolloutBundle harvesting (pass \"auto\" for .hadron/runs/<run_id>/harvest)" },
                    "wait": { "type": "boolean", "description": "Stream progress and wait for completion (default true)" }
                },
                "required": ["task", "workspace_path"]
            }
        },
        {
            "name": "hadron_start",
            "description": "Non-blocking supervisor launch (< 50 ms): starts OrganismCoordinator on a background tokio task, creates `.hadron/runs/<run_id>/events.jsonl`, and returns `{ run_id, status: \"circulating\", events_path }`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "task": { "type": "string", "description": "Engineering task specification" },
                    "workspace_path": { "type": "string", "description": "Target Rust repository or workspace path" },
                    "target_package": { "type": "string", "description": "Optional Cargo `[package]` name inside a multi-crate workspace (`D16` RFQ brownfield mode)" },
                    "target_packages": { "type": "array", "items": { "type": "string" }, "description": "Optional list of Cargo workspace package names for Multi-Bunch Cross-Crate Wavefronts (`D19`, bounded by `max_wavefront_crates = 4`)" },
                    "wavefront": { "type": "string", "enum": ["single", "auto"], "description": "Multi-crate wavefront planner mode (`auto` runs `SuperBunchPlanner` over `WorkspaceDag` — `D19`)" },
                    "focus_paths": { "type": "array", "items": { "type": "string" }, "description": "Optional existing focus files (`<= 4`) hydrated for Linac SpecArchitect" },
                    "reaction": { "type": "string", "description": "Optional nucleosynthesis reaction preset (`triple_alpha`, `dory_local`, `oxygen`, `cno_cycle`, `magnesium`, `heavy_ion`, `argon_forge` — `D18`/`D25.1`)" },
                    "target_ring": { "type": "string", "enum": ["linac", "ps", "sps", "lhc"] },
                    "apply_on_extract": { "type": "boolean" },
                    "mass_ceiling_loc": { "type": "integer", "description": "Optional single-file LOC ceiling before Stage-1 Subtree Cytokinesis unlocks (default 600)" },
                    "harvest_dir": { "type": "string", "description": "Optional opt-in directory for D25 RLVR trajectory & RolloutBundle harvesting (pass \"auto\" for .hadron/runs/<run_id>/harvest)" }
                },
                "required": ["task", "workspace_path"]
            }
        },
        {
            "name": "hadron_poll",
            "description": "Cursor-based incremental poll for a background Hadron run: returns current ring, particle & EnergyVector summary, VSM S3 Homeostat telemetry, new FlightRecordEnvelope events after `since_seq`, and final artifact report once Extracted or BeamDumped.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string", "description": "Run UUID returned by hadron_start" },
                    "bunch_id": { "type": "string", "description": "Alias for run_id" },
                    "since_seq": { "type": "integer", "description": "Return only events with seq > since_seq (default 0)" },
                    "max_events": { "type": "integer", "description": "Max events per poll page (default 100, max 1000)" }
                }
            }
        },
        {
            "name": "hadron_abort",
            "description": "Preemptively trigger VSM System 5 P6 manual beam dump via CancellationToken, clean up worktrees, and record a shared Episodic abort trace in CerebroCortex-RS.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string", "description": "Run UUID returned by hadron_start" },
                    "bunch_id": { "type": "string", "description": "Alias for run_id" },
                    "note": { "type": "string", "description": "Optional supervisor reason recorded in state.json and CerebroCortex" }
                }
            }
        },
        {
            "name": "hadron_status",
            "description": "Inspect active or most recent Hadron accelerator run, rings, EnergyVectors, Morphogens, VSM S3 PID state, deterministic multi-run leaderboard, or fleet and isotope digest.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string", "description": "Optional UUID of specific run" },
                    "dossier": { "type": "boolean", "description": "When true, fold events.jsonl into a full deterministic RunDossier (JSON + Markdown)" },
                    "leaderboard": { "type": "boolean", "description": "When true, return deterministic multi-run leaderboard across recorded flight logs" },
                    "digest": { "type": "boolean", "description": "When true, return deterministic multi-run fleet and isotope digest across recorded flight logs" },
                    "limit": { "type": "integer", "description": "Optional top-N row truncation limit when leaderboard is true" },
                    "workspace_path": { "type": "string", "description": "Optional workspace path whose `.hadron/runs` flight logs are merged and preferred on run_id collision" }
                }
            }
        },
        {
            "name": "hadron_inspect_particle",
            "description": "Inspect a specific Neutral, Matter, or Antimatter particle's orbit snapshots, AST hashes, and diagnostics.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "particle_id": { "type": "string" }
                },
                "required": ["particle_id"]
            }
        },
        {
            "name": "hadron_intervene",
            "description": "VSM System 5 supervisory control hook (abort, amend_contract, force_extract, trigger_s4_pivot).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string" },
                    "action": { "type": "string", "enum": ["abort", "amend_contract", "force_extract", "trigger_s4_pivot"] },
                    "note": { "type": "string" }
                },
                "required": ["run_id", "action"]
            }
        },
        {
            "name": "hadron_collide_verify",
            "description": "Run standalone VSM S3* AST betrayal audit + Landlock-sandboxed Collimator & Detector test verification against an existing Rust module.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace_path": { "type": "string" },
                    "target_package": { "type": "string", "description": "Optional Cargo `[package]` name inside a multi-crate workspace" },
                    "module_path": { "type": "string", "description": "Relative Rust source path, e.g. src/lib.rs" }
                },
                "required": ["workspace_path", "module_path"]
            }
        },
        {
            "name": "hadron_dream",
            "description": "Trigger CerebroCortex-RS memory consolidation via Hadron's companion brain adapter.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agent_id": { "type": "string" }
                }
            }
        }
    ])
}
