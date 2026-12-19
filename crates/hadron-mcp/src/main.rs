use anyhow::Result;
use hadron_cerebro::build_memory_adapter;
use hadron_core::{
    BroadcastEventBus, EventSink, HadronConfig, HadronEvent, OrganismCoordinator, Polarity,
    RingKind, RunRequest, SandboxPort, list_run_snapshots, load_run_snapshot, save_run_snapshot,
};
use hadron_llm::MultiProviderLlmClient;
use hadron_sandbox::LocalSandboxAdapter;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;
use uuid::Uuid;

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

struct ServerState {
    config: HadronConfig,
    active_coordinators: Mutex<HashMap<Uuid, Arc<OrganismCoordinator>>>,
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

    let config = HadronConfig::load(None)?;
    let state = Arc::new(ServerState {
        config,
        active_coordinators: Mutex::new(HashMap::new()),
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
                    "tools": advertised_tools()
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

fn tool_ok(id: &Value, payload: Value) -> Value {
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

fn tool_err(id: &Value, message: impl Into<String>) -> Value {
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
        "hadron_accelerate" => handle_accelerate(state, id, args, progress_token).await,
        "hadron_status" => handle_status(state, id, args),
        "hadron_inspect_particle" => handle_inspect_particle(state, id, args),
        "hadron_intervene" => handle_intervene(state, id, args).await,
        "hadron_collide_verify" => handle_collide_verify(state, id, args).await,
        "hadron_dream" => handle_dream(state, id, args).await,
        other => tool_err(id, format!("unknown tool: '{other}'")),
    }
}

async fn handle_accelerate(
    state: &Arc<ServerState>,
    id: &Value,
    args: &Value,
    progress_token: Value,
) -> Value {
    let Some(task) = args["task"].as_str() else {
        return tool_err(id, "missing required string parameter 'task'");
    };
    let Some(ws) = args["workspace_path"].as_str() else {
        return tool_err(id, "missing required string parameter 'workspace_path'");
    };
    let target_ring = match args["target_ring"].as_str().unwrap_or("lhc") {
        "linac" => RingKind::Linac,
        "ps" => RingKind::Ps,
        "sps" => RingKind::Sps,
        _ => RingKind::Lhc,
    };
    let apply_on_extract = args["apply_on_extract"].as_bool().unwrap_or(false);
    let wait = args["wait"].as_bool().unwrap_or(true);
    let mut cfg = state.config.clone();
    if let Some(ceiling) = args["mass_ceiling_loc"].as_u64() {
        cfg.morphogens.mass_ceiling_loc = (ceiling as usize).max(20);
    }

    let memory = match build_memory_adapter(&cfg) {
        Ok(m) => m,
        Err(e) => return tool_err(id, e.to_string()),
    };
    let sandbox = Arc::new(LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let llm = match MultiProviderLlmClient::new(cfg.llm.clone()) {
        Ok(c) => Arc::new(c),
        Err(e) => return tool_err(id, e.to_string()),
    };
    let bus = Arc::new(BroadcastEventBus::default());
    let coord = Arc::new(OrganismCoordinator::new(
        cfg,
        memory,
        sandbox,
        llm,
        bus.clone(),
    ));

    let req = RunRequest {
        task: task.to_string(),
        workspace_path: PathBuf::from(ws),
        target_ring,
        apply_on_extract,
    };

    if !wait {
        let handle_id = Uuid::new_v4();
        state
            .active_coordinators
            .lock()
            .await
            .insert(handle_id, coord.clone());
        let st_clone = state.clone();
        tokio::spawn(async move {
            let _ = coord.inject_and_run(req).await;
            st_clone.active_coordinators.lock().await.remove(&handle_id);
        });
        return tool_ok(
            id,
            json!({
                "handle_id": handle_id,
                "status": "circulating",
                "note": "Poll `hadron_status` to inspect live ring progress"
            }),
        );
    }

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
                HadronEvent::RunCompleted { .. } => break,
                _ => {}
            }
        }
    });

    let res = coord.inject_and_run(req).await;
    let _ = progress_task.await;

    match res {
        Ok(rep) => tool_ok(id, serde_json::to_value(rep).unwrap_or(Value::Null)),
        Err(e) => tool_err(id, e.to_string()),
    }
}

fn handle_status(state: &ServerState, id: &Value, args: &Value) -> Value {
    if let Some(run_str) = args["run_id"].as_str() {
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
    let Some(run_str) = args["run_id"].as_str() else {
        return tool_err(id, "missing required string parameter 'run_id'");
    };
    let Ok(run_id) = Uuid::parse_str(run_str) else {
        return tool_err(id, format!("invalid run_id UUID: '{run_str}'"));
    };
    let action_str = args["action"].as_str().unwrap_or("abort");
    let note = args["note"].as_str().map(str::to_string);

    if let Some(coord) = state.active_coordinators.lock().await.get(&run_id).cloned() {
        coord.intervene(run_id, hadron_core::InterventionAction::Abort, note.clone());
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
    );
    let target_dir = state.config.data_dir.join("verify_target_cache");

    let col = match sandbox
        .run_collimator(
            &ws_path,
            &target_dir,
            std::slice::from_ref(&mod_rel),
            Polarity::Matter,
            0,
        )
        .await
    {
        Ok(r) => r,
        Err(e) => return tool_err(id, e.to_string()),
    };

    let det = if col.compiled {
        sandbox
            .run_detector(&ws_path, &target_dir, RingKind::Sps)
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
    let agent_id = args["agent_id"].as_str();
    let adapter = match build_memory_adapter(&state.config) {
        Ok(a) => a,
        Err(e) => return tool_err(id, e.to_string()),
    };
    match adapter.trigger_dream(agent_id).await {
        Ok(rep) => tool_ok(id, serde_json::to_value(rep).unwrap_or(Value::Null)),
        Err(e) => tool_err(id, e.to_string()),
    }
}

fn advertised_tools() -> Value {
    json!([
        {
            "name": "hadron_accelerate",
            "description": "Inject a coding task into Hadron's 4-ring cybernetic particle accelerator (Linac -> PS -> SPS -> LHC).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "task": { "type": "string", "description": "Engineering task specification" },
                    "workspace_path": { "type": "string", "description": "Target Rust repository path" },
                    "target_ring": { "type": "string", "enum": ["linac", "ps", "sps", "lhc"] },
                    "apply_on_extract": { "type": "boolean" },
                    "mass_ceiling_loc": { "type": "integer", "description": "Optional single-file LOC ceiling before Stage-1 Subtree Cytokinesis unlocks (default 600)" },
                    "wait": { "type": "boolean", "description": "Stream progress and wait for completion (default true)" }
                },
                "required": ["task", "workspace_path"]
            }
        },
        {
            "name": "hadron_status",
            "description": "Inspect active or most recent Hadron accelerator run, rings, EnergyVectors, Morphogens, and VSM S3 PID state.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string", "description": "Optional UUID of specific run" }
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
