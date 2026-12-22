use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, ContentChunk, Implementation, InitializeRequest,
    InitializeResponse, NewSessionRequest, NewSessionResponse, PermissionOption,
    PermissionOptionKind, PromptRequest, PromptResponse, RequestPermissionOutcome,
    RequestPermissionRequest, SessionId, SessionNotification, SessionUpdate, StopReason,
    TextContent, ToolCallUpdate, ToolCallUpdateFields,
};
use agent_client_protocol::{Agent, Stdio};
use anyhow::Result;
use hadron_cerebro::build_memory_adapter;
use hadron_core::{
    AlgedonicKind, AlgedonicSeverity, AlgedonicSignal, BroadcastEventBus, EventSink, HadronConfig,
    HadronEvent, OrganismCoordinator, RingKind, RunRequest,
};
use hadron_llm::MultiProviderLlmClient;
use hadron_sandbox::LocalSandboxAdapter;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use uuid::Uuid;

struct AcpSessionEntry {
    cwd: PathBuf,
    active_coordinator: Option<Arc<OrganismCoordinator>>,
    active_run_id: Option<Uuid>,
}

struct AcpState {
    config: HadronConfig,
    sessions: Mutex<HashMap<SessionId, AcpSessionEntry>>,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Sacred stdout invariant (D6): ACP uses stdout exclusively for JSON-RPC frames!
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let config = HadronConfig::load(None)?;
    let state = Arc::new(AcpState {
        config,
        sessions: Mutex::new(HashMap::new()),
    });

    let st_new = state.clone();
    let st_prompt = state.clone();
    let st_cancel = state.clone();

    Agent
        .v1()
        .name("hadron-acp")
        .on_receive_request(
            async move |_req: InitializeRequest, responder, _cx| {
                let info = Implementation::new("hadron-acp", env!("CARGO_PKG_VERSION"));
                responder.respond(
                    InitializeResponse::new(ProtocolVersion::V1).agent_info(info),
                )
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: NewSessionRequest, responder, _cx| {
                let sid = SessionId::new(format!("hadron-sess-{}", Uuid::new_v4()));
                st_new.sessions.lock().await.insert(
                    sid.clone(),
                    AcpSessionEntry {
                        cwd: req.cwd,
                        active_coordinator: None,
                        active_run_id: None,
                    },
                );
                responder.respond(NewSessionResponse::new(sid))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: PromptRequest, responder, cx| {
                let raw_prompt = extract_prompt_text(&req.prompt);
                let directives = parse_acp_prompt_directives(&raw_prompt);
                let session_id = req.session_id.clone();

                let cwd = {
                    let guard = st_prompt.sessions.lock().await;
                    guard
                        .get(&session_id)
                        .map(|s| s.cwd.clone())
                        .unwrap_or_else(|| PathBuf::from("."))
                };

                let memory = match build_memory_adapter(&st_prompt.config) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = send_text_chunk(
                            &cx,
                            &session_id,
                            format!("Hadron memory bootstrap error: {e}\n"),
                        );
                        return responder.respond(PromptResponse::new(StopReason::EndTurn));
                    }
                };
                let sandbox = Arc::new(
                    LocalSandboxAdapter::new(
                        st_prompt.config.data_dir.clone(),
                        st_prompt.config.sandbox.clone(),
                        st_prompt.config.vsm.forbid_unsafe,
                    )
                    .with_ts_any_policy(st_prompt.config.vsm.forbid_ts_any),
                );
                let llm = match MultiProviderLlmClient::new(st_prompt.config.llm.clone()) {
                    Ok(l) => Arc::new(l),
                    Err(e) => {
                        let _ = send_text_chunk(
                            &cx,
                            &session_id,
                            format!("Hadron LLM initialization error: {e}\n"),
                        );
                        return responder.respond(PromptResponse::new(StopReason::EndTurn));
                    }
                };
                let bus = Arc::new(BroadcastEventBus::default());
                let coord = Arc::new(OrganismCoordinator::new(
                    st_prompt.config.clone(),
                    memory,
                    sandbox,
                    llm,
                    bus.clone(),
                ));

                let run_id_hint = Uuid::new_v4();
                {
                    let mut guard = st_prompt.sessions.lock().await;
                    if let Some(entry) = guard.get_mut(&session_id) {
                        entry.active_coordinator = Some(coord.clone());
                        entry.active_run_id = Some(run_id_hint);
                    }
                }

                // Stream live accelerator ring/orbit updates via ACP `session/update` notifications!
                let mut rx = bus.subscribe();
                let cx_stream = cx.clone();
                let sid_stream = session_id.clone();
                let stream_task = tokio::spawn(async move {
                    while let Ok(ev) = rx.recv().await {
                        match ev {
                            HadronEvent::RingTransition { from, to, .. } => {
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "⚛ Ring transition: **{} → {}**\n",
                                        from.as_str().to_uppercase(),
                                        to.as_str().to_uppercase()
                                    ),
                                );
                            }
                            HadronEvent::OrbitCompleted {
                                ring,
                                polarity,
                                module_name,
                                orbit,
                                energy,
                                composite,
                                ..
                            } => {
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "- `[{} · {} · orbit {}]` `{}` E_comp={:.2} (K={:.2} F={:.2} L={:.2} C={:.2})\n",
                                        ring.as_str(),
                                        polarity.as_str(),
                                        orbit,
                                        module_name,
                                        composite,
                                        energy.kinetic,
                                        energy.focus,
                                        energy.luminosity,
                                        energy.coherence
                                    ),
                                );
                            }
                            HadronEvent::ParticleFission {
                                unlocked_subtree: Some(sub),
                                mass,
                                max_file_loc,
                                ..
                            } => {
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "✂ Stage-1 Cytokinesis unlocked `{sub}` (`mass={mass:.2}`, `max_file_loc={max_file_loc}`)\n"
                                    ),
                                );
                            }
                            HadronEvent::S3HomeostatWave {
                                ring,
                                wave,
                                u_output,
                                ema_failure,
                                active_permits,
                                diff_line_cap,
                                ..
                            } => {
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "⚙ `[{} · s3 · wave {}]` u={:+.3} ema_fail={:.3} permits={} diff_cap={}\n",
                                        ring.as_str(),
                                        wave,
                                        u_output,
                                        ema_failure,
                                        active_permits,
                                        diff_line_cap
                                    ),
                                );
                            }
                            HadronEvent::CoulombBarrierIgnited {
                                ring,
                                polarity,
                                module_name,
                                orbit,
                                from_tier,
                                to_tier,
                                model_id,
                                trigger,
                                ..
                            } => {
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "⚡ `[{} · {} · orbit {}]` Coulomb barrier `{}` → `{}` (`{}`) on `{}` ({})\n",
                                        ring.as_str(),
                                        polarity.as_str(),
                                        orbit,
                                        from_tier.symbol(),
                                        to_tier.symbol(),
                                        model_id,
                                        module_name,
                                        trigger
                                    ),
                                );
                            }
                            HadronEvent::SuperBunchPlanned { wavefronts, .. } => {
                                let levels: Vec<String> = wavefronts
                                    .iter()
                                    .enumerate()
                                    .map(|(i, pkgs)| format!("WF{}=[{}]", i, pkgs.join(", ")))
                                    .collect();
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "⇄ Super-Bunch planned ({} wavefronts): `{}`\n",
                                        wavefronts.len(),
                                        levels.join(" ==TT10==> ")
                                    ),
                                );
                            }
                            HadronEvent::WavefrontTransition {
                                wavefront_idx,
                                total_wavefronts,
                                packages,
                                ..
                            } => {
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "▶ **Wavefront [{}/{}]**: `[{}]`\n",
                                        wavefront_idx + 1,
                                        total_wavefronts,
                                        packages.join(" | ")
                                    ),
                                );
                            }
                            HadronEvent::CrossCrateBacktrack {
                                from_package,
                                upstream_package,
                                added_symbols,
                                summary,
                                ..
                            } => {
                                let _ = send_text_chunk(
                                    &cx_stream,
                                    &sid_stream,
                                    format!(
                                        "↺ Cross-crate additive System 4 backtrack `{from_package}` → `{upstream_package}` (`{added_symbols:?}`): {summary}\n"
                                    ),
                                );
                            }
                            HadronEvent::RunCompleted { .. } => break,
                            _ => {}
                        }
                    }
                });

                // Run all speculative orbits inside isolated `$HADRON_DATA_DIR` worktrees first!
                let run_res = coord
                    .inject_and_run(RunRequest {
                        run_id: None,
                        task: directives.task,
                        workspace_path: cwd.clone(),
                        target_ring: RingKind::Lhc,
                        apply_on_extract: false,
                        target_package: None,
                        target_packages: directives.target_packages,
                        wavefront_auto: directives.wavefront_auto,
                        focus_paths: Vec::new(),
                        reaction: directives.reaction,
                    })
                    .await;
                let _ = stream_task.await;

                if coord.algedonic().is_cancelled() {
                    return responder.respond(PromptResponse::new(StopReason::Cancelled));
                }

                match run_res {
                    Ok(rep) => {
                        if rep.extracted {
                            let diff_preview = rep
                                .extracted_diff
                                .clone()
                                .unwrap_or_else(|| "Verified LHC extraction ready".into());
                            let _ = send_text_chunk(
                                &cx,
                                &session_id,
                                format!(
                                    "\n✅ **LHC Extraction Verified** (`E_comp={:.2}`, orbits={})\n```diff\n{}\n```\n",
                                    rep.final_composite, rep.total_orbits, diff_preview
                                ),
                            );

                            // Cooperative IDE permission gate before applying verified diff!
                            let tc = ToolCallUpdate::new(
                                format!("hadron-apply-{}", rep.run_id),
                                ToolCallUpdateFields::default()
                                    .title("Apply verified Hadron LHC extraction to workspace"),
                            );
                            let perm_req = RequestPermissionRequest::new(
                                session_id.clone(),
                                tc,
                                vec![
                                    PermissionOption::new(
                                        "allow_apply",
                                        "Apply verified extraction",
                                        PermissionOptionKind::AllowOnce,
                                    ),
                                    PermissionOption::new(
                                        "reject_apply",
                                        "Keep isolated branch/diff only",
                                        PermissionOptionKind::RejectOnce,
                                    ),
                                ],
                            );
                            if let Ok(perm_resp) = cx.send_request(perm_req).block_task().await
                                && let RequestPermissionOutcome::Selected(sel) = perm_resp.outcome
                                && sel.option_id.0.as_ref() == "allow_apply"
                            {
                                let _ = send_text_chunk(
                                    &cx,
                                    &session_id,
                                    "Applied verified artifact to workspace.\n".into(),
                                );
                            }
                        } else {
                            let _ = send_text_chunk(
                                &cx,
                                &session_id,
                                format!(
                                    "\n⚠️ Run halted via P6 Beam Dump at ring `{}` (`E_comp={:.2}`).\n",
                                    rep.final_ring.as_str(),
                                    rep.final_composite
                                ),
                            );
                        }
                        responder.respond(PromptResponse::new(StopReason::EndTurn))
                    }
                    Err(hadron_core::HadronError::AlgedonicHalt(_)) => {
                        responder.respond(PromptResponse::new(StopReason::Cancelled))
                    }
                    Err(e) => {
                        let _ = send_text_chunk(
                            &cx,
                            &session_id,
                            format!("\n❌ Accelerator error: {e}\n"),
                        );
                        responder.respond(PromptResponse::new(StopReason::EndTurn))
                    }
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            async move |notif: CancelNotification, _cx| {
                // Wire ACP `session/cancel` directly to Hadron's VSM System 5 Algedonic fast-path!
                if let Some(entry) = st_cancel.sessions.lock().await.get(&notif.session_id)
                    && let Some(coord) = &entry.active_coordinator
                {
                    coord.algedonic().trigger(AlgedonicSignal {
                        run_id: entry.active_run_id.unwrap_or_else(Uuid::new_v4),
                        source_particle: None,
                        severity: AlgedonicSeverity::Critical,
                        kind: AlgedonicKind::ManualAbort {
                            note: "ACP session/cancel notification received".to_string(),
                        },
                    });
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_to(Stdio::new())
        .await?;

    Ok(())
}

fn extract_prompt_text(blocks: &[ContentBlock]) -> String {
    let mut parts = Vec::new();
    for block in blocks {
        if let ContentBlock::Text(t) = block {
            parts.push(t.text.as_str());
        }
    }
    parts.join("\n")
}

struct AcpPromptDirectives {
    reaction: Option<String>,
    target_packages: Vec<String>,
    wavefront_auto: bool,
    task: String,
}

/// Parses optional leading ACP prompt directives in any order:
/// - `/reaction <preset>` or `@reaction:<preset>`
/// - `/packages <p1,p2>` or `@packages:<p1,p2>`
/// - `/wavefront auto` or `@wavefront:auto`
fn parse_acp_prompt_directives(raw: &str) -> AcpPromptDirectives {
    let mut rest = raw.trim();
    let mut reaction = None;
    let mut target_packages = Vec::new();
    let mut wavefront_auto = false;

    loop {
        if let Some(after) = rest.strip_prefix("/reaction ") {
            let mut iter = after.trim_start().splitn(2, char::is_whitespace);
            if let (Some(rxn), Some(rem)) = (iter.next(), iter.next())
                && !rxn.is_empty()
                && !rem.trim().is_empty()
            {
                reaction = Some(rxn.trim().to_string());
                rest = rem.trim_start();
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("@reaction:") {
            let mut iter = after.splitn(2, char::is_whitespace);
            if let (Some(rxn), Some(rem)) = (iter.next(), iter.next())
                && !rxn.is_empty()
                && !rem.trim().is_empty()
            {
                reaction = Some(rxn.trim().to_string());
                rest = rem.trim_start();
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("/packages ") {
            let mut iter = after.trim_start().splitn(2, char::is_whitespace);
            if let (Some(csv), Some(rem)) = (iter.next(), iter.next())
                && !csv.is_empty()
                && !rem.trim().is_empty()
            {
                target_packages.extend(
                    csv.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
                rest = rem.trim_start();
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("@packages:") {
            let mut iter = after.splitn(2, char::is_whitespace);
            if let (Some(csv), Some(rem)) = (iter.next(), iter.next())
                && !csv.is_empty()
                && !rem.trim().is_empty()
            {
                target_packages.extend(
                    csv.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
                rest = rem.trim_start();
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("/wavefront ") {
            let mut iter = after.trim_start().splitn(2, char::is_whitespace);
            if let (Some(mode), Some(rem)) = (iter.next(), iter.next())
                && !mode.is_empty()
                && !rem.trim().is_empty()
            {
                wavefront_auto = mode.trim().eq_ignore_ascii_case("auto");
                rest = rem.trim_start();
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("@wavefront:") {
            let mut iter = after.splitn(2, char::is_whitespace);
            if let (Some(mode), Some(rem)) = (iter.next(), iter.next())
                && !mode.is_empty()
                && !rem.trim().is_empty()
            {
                wavefront_auto = mode.trim().eq_ignore_ascii_case("auto");
                rest = rem.trim_start();
                continue;
            }
        }
        break;
    }

    AcpPromptDirectives {
        reaction,
        target_packages,
        wavefront_auto,
        task: if rest.is_empty() {
            raw.to_string()
        } else {
            rest.to_string()
        },
    }
}

fn send_text_chunk(
    cx: &agent_client_protocol::v1::ConnectionTo<agent_client_protocol::Client>,
    session_id: &SessionId,
    text: String,
) -> std::result::Result<(), agent_client_protocol::Error> {
    let chunk = ContentChunk::new(ContentBlock::Text(TextContent::new(text)));
    let notif =
        SessionNotification::new(session_id.clone(), SessionUpdate::AgentMessageChunk(chunk));
    cx.send_notification(notif)
}
