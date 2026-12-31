//! `hadron-cerebro` — Out-of-process `CerebroCortex-RS` memory adapters (`McpStdioAdapter`,
//! `HttpApiAdapter`, and `InMemoryMockAdapter`) with SQL-enforced beam blindness and
//! `D24` Micro-JEPA, Cortical Layer-5 `IT`/`PT`, and BTSP/RPE cognitive coupling.

pub mod adapter;
pub mod mcp_client;
pub mod provision;

pub use adapter::{
    AutoMemoryAdapter, CerebroProbeResult, HttpApiAdapter, InMemoryMockAdapter, McpStdioAdapter,
    StoredMockEpisode, StoredMockMemory, build_memory_adapter, cerebro_extra_env_from_config,
    probe_auto_transport,
};
pub use hadron_core::MemoryPort;
pub use mcp_client::McpStdioClient;
pub use provision::{
    CerebroDoctorProbe, discover_cerebro_binary, discover_cerebro_infer_models,
    install_cerebro_from_git, probe_cerebro_doctor, verify_cerebro_roundtrip,
};

#[cfg(test)]
mod tests {
    use super::*;
    use hadron_core::{
        BootstrapPayload, CerebroMemoryType, CreateSchemaRequest, HADRON_CORTEX_AGENT_ID,
        HADRON_DREAM_AGENT_ID, LanguageKind, MemoryScope, Polarity, ProcedureQuery, RecallQuery,
        RememberRequest, SchemaQuery, StoreSkillRequest,
    };
    use uuid::Uuid;

    #[tokio::test]
    async fn mock_adapter_enforces_strict_beam_blindness_and_shared_visibility() {
        let mock = InMemoryMockAdapter::new();
        let bunch_id = Uuid::new_v4();

        let shared_scope = MemoryScope::shared_cortex();
        let matter_scope = MemoryScope::BeamIsolated {
            bunch_id,
            polarity: Polarity::Matter,
        };
        let antimatter_scope = MemoryScope::BeamIsolated {
            bunch_id,
            polarity: Polarity::Antimatter,
        };

        // 1. Shared contract visible to both beams
        let contract_id = mock
            .remember(RememberRequest {
                content: "pub trait Cache<K, V> { fn get(&mut self, k: &K) -> Option<V>; }".into(),
                memory_type: CerebroMemoryType::Semantic,
                salience: Some(0.90),
                tags: vec!["hadron:contract".into()],
                scope: shared_scope,
                link_to_ids: vec![],
            })
            .await
            .unwrap();

        // 2. Matter private trace (`salience: Some(0.25)` per D24)
        let _matter_trace = mock
            .remember(RememberRequest {
                content: "CRITICAL SECRET_MATTER_HASHMAP_BUCKET_IMPL details!".into(),
                memory_type: CerebroMemoryType::Episodic,
                salience: Some(0.25),
                tags: vec!["ring:ps".into()],
                scope: matter_scope.clone(),
                link_to_ids: vec![contract_id.clone()],
            })
            .await
            .unwrap();

        // 3. Antimatter private trace
        let _antimatter_trace = mock
            .remember(RememberRequest {
                content: "SECRET_ANTIMATTER_PROPTEST_SHRINK_SEED details".into(),
                memory_type: CerebroMemoryType::Episodic,
                salience: Some(0.25),
                tags: vec!["ring:ps".into()],
                scope: antimatter_scope.clone(),
                link_to_ids: vec![contract_id],
            })
            .await
            .unwrap();

        // Antimatter recall MUST see Shared contract + Antimatter trace, NEVER Matter trace
        let anti_hits = mock
            .recall(RecallQuery {
                query: "Cache SECRET_MATTER_HASHMAP_BUCKET_IMPL".into(),
                scope: antimatter_scope,
                shared_only: false,
                memory_types: None,
                tags_filter: vec![],
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(anti_hits.len(), 2);
        assert!(
            anti_hits
                .iter()
                .all(|h| !h.content.contains("SECRET_MATTER_HASHMAP_BUCKET_IMPL")),
            "Matter private memory leaked into Antimatter recall!"
        );

        // Matter recall MUST see Shared contract + Matter trace, NEVER Antimatter trace
        let matter_hits = mock
            .recall(RecallQuery {
                query: "Cache SECRET_ANTIMATTER_PROPTEST_SHRINK_SEED".into(),
                scope: matter_scope,
                shared_only: false,
                memory_types: None,
                tags_filter: vec![],
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(matter_hits.len(), 2);
        assert!(
            matter_hits
                .iter()
                .all(|h| !h.content.contains("SECRET_ANTIMATTER_PROPTEST_SHRINK_SEED")),
            "Antimatter private memory leaked into Matter recall!"
        );

        // Dream consolidation under `None` must auto-sanitize to `hadron:dream` and ignore Private traces!
        let dream_rep = mock.trigger_dream_with_budget(None, 0).await.unwrap();
        assert!(dream_rep.summary.contains(HADRON_DREAM_AGENT_ID));
        assert_eq!(dream_rep.consolidated_count, 1);
    }

    #[tokio::test]
    async fn skill_outcome_ledger_rpe_and_polyglot_pt_firewall_work_offline() {
        let mock = InMemoryMockAdapter::new();
        let rs_proc_id = mock
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:rust] Split &mut self borrow into disjoint field borrows for E0499"
                    .into(),
                tags: vec![
                    "hadron:repair".into(),
                    "lang:rust".into(),
                    "diag:error:e0499".into(),
                ],
                derived_from: vec![],
            })
            .await
            .unwrap();
        let ts_proc_id = mock
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:typescript] Use `import type { Foo }` under Node 22 erasable TS"
                    .into(),
                tags: vec![
                    "hadron:repair".into(),
                    "lang:typescript".into(),
                    "diag:error:ts-import-type-required".into(),
                ],
                derived_from: vec![],
            })
            .await
            .unwrap();

        mock.record_skill_outcome(&rs_proc_id, true).await.unwrap();
        assert_eq!(mock.skill_tallies(&rs_proc_id), (2, 0));

        // TypeScript PT query MUST see `lang:typescript` and MUST exclude `lang:rust`!
        let ts_hits = mock
            .find_relevant_procedures(ProcedureQuery {
                query: "import type borrow".into(),
                tags: vec![
                    "lang:typescript".into(),
                    "diag:error:ts-import-type-required".into(),
                ],
                concepts: vec![],
                target_language: Some(LanguageKind::TypeScript),
                limit: 5,
            })
            .await
            .unwrap();
        assert_eq!(ts_hits.len(), 1);
        assert_eq!(ts_hits[0].id, ts_proc_id);
        assert!(ts_hits[0].is_skill_champion);

        // Failing an incumbent champion stamps `rpe_alert = true`!
        mock.record_skill_outcome(&ts_proc_id, false).await.unwrap();
        let ts_after_fail = mock
            .find_relevant_procedures(ProcedureQuery {
                query: "import type".into(),
                tags: vec!["lang:typescript".into()],
                concepts: vec![],
                target_language: Some(LanguageKind::TypeScript),
                limit: 5,
            })
            .await
            .unwrap();
        assert!(ts_after_fail[0].rpe_alert);

        // Auto-salience (`salience: None`) anomaly on warm `hadron:cortex` trajectory fires BTSP!
        let _seed = mock
            .remember_with_outcome(RememberRequest {
                content: "Frozen Linac Contract for TypeScript frame decoder".into(),
                memory_type: CerebroMemoryType::Semantic,
                salience: None,
                tags: vec!["hadron:contract".into(), "lang:typescript".into()],
                scope: MemoryScope::shared_cortex(),
                link_to_ids: vec![],
            })
            .await
            .unwrap();
        let anomaly = mock
            .remember_with_outcome(RememberRequest {
                content: "CRITICAL ANOMALY [lang:typescript] [diag:error:ts-import-type-required]: Node 22 ESM crashed on erased interface value import!"
                    .into(),
                memory_type: CerebroMemoryType::Affective,
                salience: None,
                tags: vec!["hadron:immune".into(), "lang:typescript".into()],
                scope: MemoryScope::shared_cortex(),
                link_to_ids: vec![],
            })
            .await
            .unwrap();
        assert!(anomaly.btsp_plateau);
        assert_eq!(anomaly.layer, "long_term");

        // Mint a polyglot IT schema and verify `find_matching_schemas` + `bootstrap_l5` split IT vs PT!
        let schema_id = mock
            .create_schema(CreateSchemaRequest {
                content:
                    "Cross-language FNV-1a 32-bit wire frames must format u64 as decimal ASCII"
                        .into(),
                tags: vec!["hadron:schema".into(), "lang:polyglot".into()],
                source_ids: vec![anomaly.id.clone()],
                salience: Some(0.85),
            })
            .await
            .unwrap();
        let matched_schemas = mock
            .find_matching_schemas(SchemaQuery {
                tags: vec!["lang:polyglot".into()],
                concepts: vec!["fnv-1a".into()],
                target_language: Some(LanguageKind::Rust),
                limit: 3,
            })
            .await
            .unwrap();
        assert_eq!(matched_schemas.len(), 1);
        assert_eq!(matched_schemas[0].id, schema_id);

        let boot: BootstrapPayload = mock
            .bootstrap_l5("TypeScript wire frame", HADRON_CORTEX_AGENT_ID)
            .await
            .unwrap();
        assert!(boot.it_context_block.contains("## Skills"));
        assert!(boot.pt_directives_block.contains("## Critical alerts"));
        let py_pt = boot.pt_directives_for_language(LanguageKind::Python);
        assert!(
            !py_pt.contains("[lang:typescript]") && !py_pt.contains("[lang:rust]"),
            "foreign concrete language directives must be stripped from Python PT block: {py_pt}"
        );
    }

    #[tokio::test]
    async fn live_cerebro_mcp_d24_jepa_btsp_l5_and_d3_dream_isolation_when_present() {
        let Some(bin) = discover_cerebro_binary(None) else {
            // Cleanly skip on bare GitHub Actions runners where cerebro-mcp isn't installed.
            return;
        };

        let tmp = tempfile::tempdir().unwrap();
        // Configure `CEREBRO_JEPA_MIN_STEPS=3` & `CEREBRO_L5_BTSP_SURPRISE_Z=1.0` on isolated test DB
        // so Episode-1 -> Dream(max_llm_calls=0) -> Episode-2 BTSP plateau & JEPA maturity verify in < 3s!
        let adapter = McpStdioAdapter::with_env(
            bin,
            tmp.path().join("cerebro_d24_db"),
            vec![
                ("CEREBRO_JEPA_MIN_STEPS".into(), "3".into()),
                ("CEREBRO_L5_BTSP_SURPRISE_Z".into(), "0.8".into()),
            ],
        );

        let tools = adapter.client().list_tool_names().await.unwrap();
        assert!(tools.len() >= 60);
        for req_tool in [
            "cognitive_bootstrap",
            "episode_start",
            "episode_add_step",
            "episode_end",
            "find_relevant_procedures",
            "create_schema",
            "find_matching_schemas",
            "cortex_stats",
            "dream_run",
        ] {
            assert!(
                tools.contains(&req_tool.to_string()),
                "missing expected cerebro-mcp tool {req_tool}"
            );
        }

        // 1. Seed Private beam memories (`D3` canary!) — `"hadron:dream"` MUST NEVER train on or link them!
        let bunch_id = Uuid::new_v4();
        for i in 0..10 {
            let _ = adapter
                .remember(RememberRequest {
                    content: format!(
                        "PRIVATE_MATTER_SECRET_{i} internal pointer table layout step {i}"
                    ),
                    memory_type: CerebroMemoryType::Episodic,
                    salience: Some(0.25),
                    tags: vec!["ring:ps".into()],
                    scope: MemoryScope::BeamIsolated {
                        bunch_id,
                        polarity: Polarity::Matter,
                    },
                    link_to_ids: vec![],
                })
                .await
                .unwrap();
        }

        // With ONLY private beam rows present, `"hadron:dream"` must harvest 0 shared JEPA pairs!
        let pre_dream = adapter.trigger_dream_with_budget(None, 0).await.unwrap();
        assert_eq!(
            pre_dream.jepa_steps, 0,
            "D3 violation: hadron:dream trained JEPA on Private Matter memories! {pre_dream:?}"
        );

        // 2. Record a D3-clean `Shared` Episode 1 causal spine (`>= 8` pairs) + polyglot repair skills!
        let ep1 = adapter
            .episode_start(
                "Episode 1: Node 22 erasable TS wire codec",
                HADRON_CORTEX_AGENT_ID,
            )
            .await
            .unwrap();
        let topics = [
            "RFQ Workspace Skeleton: TypeScript package `beacon-sdk` targeting Node 22 native strip-types",
            "Frozen Linac Contract: export interface FrameHeader { version: number; nodeId: string; seq: bigint; }",
            "Module `codec` PS Orbit 1 collimation verified pure FNV-1a 32-bit unsigned shift arithmetic",
            "Module `buffer` PS Orbit 1 collimation verified ring buffer wrap-around capacity invariants",
            "Module `framing` PS Orbit 1 collimation verified delimiter escaping and UTF-8 byte lengths",
            "SPS Collision Detector passed 12/12 adversarial node:test suites in 45ms",
            "LHC Coherence Critic verified zero runtime dependencies and strict erasable TypeScript compliance",
            "LHC Verified Diff Extracted cleanly for `beacon-sdk` with E_comp = 1.000",
            "Post-extraction telemetry archived to `.hadron/runs` flight recorder",
        ];
        let mut step_ids = Vec::new();
        for (idx, body) in topics.iter().enumerate() {
            let out = adapter
                .remember_with_outcome(RememberRequest {
                    content: (*body).to_string(),
                    memory_type: CerebroMemoryType::Episodic,
                    salience: None,
                    tags: vec!["hadron:spine".into(), "lang:typescript".into()],
                    scope: MemoryScope::shared_cortex(),
                    link_to_ids: step_ids.last().cloned().into_iter().collect(),
                })
                .await
                .unwrap();
            let _ = adapter
                .episode_add_step(
                    &ep1,
                    &format!("step_{idx}"),
                    Some(&out.id),
                    HADRON_CORTEX_AGENT_ID,
                )
                .await
                .unwrap();
            step_ids.push(out.id);
        }
        adapter
            .episode_end(&ep1, Some("Episode 1 extracted"), HADRON_CORTEX_AGENT_ID)
            .await
            .unwrap();

        // Store both a Rust and a TypeScript repair procedure + record outcomes
        let rs_skill = adapter
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:rust] Borrow-checker fix for E0499 mutable alias in iterator loop"
                    .into(),
                tags: vec![
                    "hadron:repair".into(),
                    "lang:rust".into(),
                    "diag:error:e0499".into(),
                ],
                derived_from: vec![step_ids[1].clone()],
            })
            .await
            .unwrap();
        adapter.record_skill_outcome(&rs_skill, true).await.unwrap();

        let ts_skill = adapter
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:typescript] Replace runtime value import of erased interface with `import type { FrameHeader }`"
                    .into(),
                tags: vec![
                    "hadron:repair".into(),
                    "lang:typescript".into(),
                    "diag:error:ts-import-type-required".into(),
                ],
                derived_from: vec![step_ids[1].clone()],
            })
            .await
            .unwrap();
        adapter.record_skill_outcome(&ts_skill, true).await.unwrap();

        let schema_id = adapter
            .create_schema(CreateSchemaRequest {
                content: "Node 22 native TypeScript erases `interface` and `type` declarations at runtime; consumers MUST use `import type`."
                    .into(),
                tags: vec!["hadron:schema".into(), "lang:typescript".into()],
                source_ids: vec![step_ids[1].clone(), ts_skill.clone()],
                salience: Some(0.88),
            })
            .await
            .unwrap();
        assert!(!schema_id.is_empty());

        // 3. Run $0 zero-LLM algorithmic Dream consolidation (`max_llm_calls = 0`)!
        let dream = adapter
            .trigger_dream_with_budget(Some(HADRON_DREAM_AGENT_ID), 0)
            .await
            .unwrap();
        assert!(
            dream.jepa_steps >= 3,
            "expected associative_v1 to train >= 3 steps on Episode 1 spine, got: {dream:?}"
        );

        let stats_after_ep1 = adapter.cortex_stats().await.unwrap();
        assert!(stats_after_ep1.associative_steps() >= 3);
        assert!(stats_after_ep1.maturity_gamma > 0.0);
        assert!(stats_after_ep1.procedure_outcomes >= 2);

        // 4. Episode 2: Prime `"hadron:cortex"` trajectory, then fire an orthogonal high-arousal anomaly (`salience: None`)!
        let _ep2_anchor = adapter
            .remember_with_outcome(RememberRequest {
                content: "Frozen Linac Contract: export interface FrameHeader { version: number; nodeId: string; seq: bigint; }".into(),
                memory_type: CerebroMemoryType::Semantic,
                salience: None,
                tags: vec!["hadron:contract".into(), "lang:typescript".into()],
                scope: MemoryScope::shared_cortex(),
                link_to_ids: vec![],
            })
            .await
            .unwrap();

        let shock = adapter
            .remember_with_outcome(RememberRequest {
                content: "CRITICAL PANIC BREAKTHROUGH DISASTER! PostgreSQL B-tree WAL fsync checksum corruption crash in kernel io_uring!"
                    .into(),
                memory_type: CerebroMemoryType::Affective,
                salience: None,
                tags: vec!["hadron:immune".into(), "lang:typescript".into()],
                scope: MemoryScope::shared_cortex(),
                link_to_ids: vec![],
            })
            .await
            .unwrap();
        assert!(
            shock.jepa_surprise_z.is_some(),
            "mature associative_v1 must emit jepa_surprise_z on active trajectory: {shock:?}"
        );
        assert!(
            shock.btsp_plateau,
            "high-surprise + high-arousal salience:None anomaly must trigger one-shot BTSP plateau: {shock:?}"
        );
        assert_eq!(shock.layer, "long_term");

        let stats_after_shock = adapter.cortex_stats().await.unwrap();
        assert!(stats_after_shock.btsp_memories >= 1);

        // 5. Verify Polyglot PT Firewall & Layer-5 `IT`/`PT` Bootstrap split against live `cerebro-mcp`!
        let ts_procs = adapter
            .find_relevant_procedures(ProcedureQuery {
                query: "import type Borrow-checker".into(),
                tags: vec![
                    "lang:typescript".into(),
                    "diag:error:ts-import-type-required".into(),
                ],
                concepts: vec![],
                target_language: Some(LanguageKind::TypeScript),
                limit: 5,
            })
            .await
            .unwrap();
        assert!(!ts_procs.is_empty());
        assert!(
            ts_procs
                .iter()
                .all(|p| !p.tags.iter().any(|t| t == "lang:rust")),
            "Rust procedure leaked into TypeScript PT query: {ts_procs:?}"
        );

        let boot = adapter
            .bootstrap_l5(
                "Node 22 TypeScript FrameHeader import type",
                HADRON_CORTEX_AGENT_ID,
            )
            .await
            .unwrap();
        assert!(!boot.assembled_block.is_empty());
        assert!(
            !boot.it_context_block.is_empty() || !boot.pt_directives_block.is_empty(),
            "expected non-empty IT or PT blocks from live cognitive_bootstrap: {boot:?}"
        );

        // 6. Verify Antimatter still sees ZERO Private Matter secrets after Dream + JEPA Channel B!
        let anti_recall = adapter
            .recall(RecallQuery {
                query: "PRIVATE_MATTER_SECRET_0 pointer table layout".into(),
                scope: MemoryScope::BeamIsolated {
                    bunch_id,
                    polarity: Polarity::Antimatter,
                },
                shared_only: false,
                memory_types: None,
                tags_filter: vec![],
                limit: 10,
            })
            .await
            .unwrap();
        assert!(
            anti_recall
                .iter()
                .all(|m| !m.content.contains("PRIVATE_MATTER_SECRET")),
            "D3 violation after JEPA Channel B recall: {anti_recall:?}"
        );
    }

    /// Minimal in-process HTTP/1.1 mock mirroring standalone `cerebro-api` (`crates/cerebro-api/src/main.rs`)
    /// including `POST /procedures/{id}/outcome` and strict `agent_id` capture on `POST /recall`.
    async fn spawn_fake_cerebro_api(
        required_token: Option<&'static str>,
    ) -> (
        String,
        std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
        std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>,
    ) {
        use serde_json::{Value, json};
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let store: Arc<Mutex<HashMap<String, Value>>> = Arc::new(Mutex::new(HashMap::new()));
        let associations: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let recall_agents: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
        let assoc_out = associations.clone();
        let recall_agents_out = recall_agents.clone();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let store = store.clone();
                let associations = associations.clone();
                let recall_agents = recall_agents.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::with_capacity(4096);
                    let mut chunk = [0u8; 2048];
                    let header_end = loop {
                        let Ok(n) = sock.read(&mut chunk).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos;
                        }
                    };
                    let head_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let mut lines = head_str.lines();
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let raw_target = parts.next().unwrap_or("/");
                    let path_only = raw_target.split('?').next().unwrap_or("/");

                    let mut content_len = 0usize;
                    let mut auth_header = String::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse().unwrap_or(0);
                            } else if k.eq_ignore_ascii_case("authorization") {
                                auth_header = v.trim().to_string();
                            }
                        }
                    }

                    let body_start = header_end + 4;
                    while buf.len() < body_start + content_len {
                        let Ok(n) = sock.read(&mut chunk).await else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let body_bytes = &buf[body_start..(body_start + content_len).min(buf.len())];

                    if path_only != "/health"
                        && let Some(tok) = required_token
                        && auth_header != format!("Bearer {tok}")
                    {
                        let msg = "{\"error\":\"invalid or missing token\"}";
                        let resp = format!(
                            "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            msg.len(),
                            msg
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }

                    let body_json: Value = serde_json::from_slice(body_bytes).unwrap_or(json!({}));
                    let (status, out_val) = match (method, path_only) {
                        ("GET", "/health") => ("200 OK", json!({ "status": "ok" })),
                        ("GET", "/stats") => (
                            "200 OK",
                            json!({
                                "total_memories": store.lock().unwrap().len(),
                                "total_links": 0,
                                "jepa": { "models": [], "procedure_outcomes": 1, "maturity_gamma": 0.25 },
                                "l5": { "btsp_memories": 1, "rpe_alerts": 0, "nascent_spines": 0, "mature_rem_spines": 0 }
                            }),
                        ),
                        ("POST", "/procedures") => {
                            let id = format!("proc_{}", Uuid::new_v4().simple());
                            let mut tags = vec!["procedure".to_string()];
                            if let Some(arr) = body_json["tags"].as_array() {
                                for t in arr.iter().filter_map(|v| v.as_str()) {
                                    tags.push(t.to_string());
                                }
                            }
                            let node = json!({
                                "id": id,
                                "content": body_json["content"],
                                "memory_type": "procedural",
                                "tags": tags,
                                "salience": 0.80,
                                "visibility": "shared",
                                "metadata": { "outcomes": { "successes": 0, "failures": 0 } },
                            });
                            store.lock().unwrap().insert(id, node.clone());
                            ("200 OK", node)
                        }
                        ("POST", p) if p.starts_with("/procedures/") && p.ends_with("/outcome") => {
                            let id = p
                                .trim_start_matches("/procedures/")
                                .trim_end_matches("/outcome");
                            let won = body_json["success"].as_bool().unwrap_or(false);
                            let mut guard = store.lock().unwrap();
                            if let Some(node) = guard.get_mut(id) {
                                let succ = node["metadata"]["outcomes"]["successes"]
                                    .as_u64()
                                    .unwrap_or(0);
                                let fail = node["metadata"]["outcomes"]["failures"]
                                    .as_u64()
                                    .unwrap_or(0);
                                if won {
                                    node["metadata"]["outcomes"]["successes"] = json!(succ + 1);
                                    node["metadata"]["l5_rpe_alert"] = json!(false);
                                } else {
                                    node["metadata"]["outcomes"]["failures"] = json!(fail + 1);
                                    if succ > 0 {
                                        node["metadata"]["l5_rpe_alert"] = json!(true);
                                    }
                                }
                                (
                                    "200 OK",
                                    json!({
                                        "status": "ok",
                                        "procedure_id": id,
                                        "success": won,
                                        "outcomes": node["metadata"]["outcomes"],
                                    }),
                                )
                            } else {
                                (
                                    "404 Not Found",
                                    json!({ "error": format!("not found: {id}") }),
                                )
                            }
                        }
                        ("POST", "/associate") => {
                            let src = body_json["source_id"].as_str().unwrap_or("").to_string();
                            let dst = body_json["target_id"].as_str().unwrap_or("").to_string();
                            associations.lock().unwrap().push((src, dst));
                            ("200 OK", json!({ "status": "ok" }))
                        }
                        ("POST", "/recall") => {
                            recall_agents
                                .lock()
                                .unwrap()
                                .push(body_json["agent_id"].as_str().map(str::to_string));
                            let arr: Vec<Value> = store
                                .lock()
                                .unwrap()
                                .values()
                                .map(|n| json!({ "score": 0.92, "memory": n }))
                                .collect();
                            ("200 OK", Value::Array(arr))
                        }
                        _ => ("404 Not Found", json!({ "error": "unknown route" })),
                    };

                    let encoded = serde_json::to_string(&out_val).unwrap();
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        encoded.len(),
                        encoded
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), assoc_out, recall_agents_out)
    }

    #[tokio::test]
    async fn http_api_adapter_uses_procedures_outcome_route_and_never_sends_null_agent_on_shared_recall()
     {
        let (base_url, associations, recall_agents) =
            spawn_fake_cerebro_api(Some("apex-shared-secret")).await;
        let http = HttpApiAdapter::new(base_url, Some("apex-shared-secret".to_string())).unwrap();
        assert!(http.probe_health().await.is_ok());

        let stats = http.cortex_stats().await.unwrap();
        assert_eq!(stats.btsp_memories, 1);
        assert!((stats.maturity_gamma - 0.25).abs() < 1e-5);

        let proc_id = http
            .store_repair_skill(StoreSkillRequest {
                content: "Split mutable borrow across helper struct fields".into(),
                tags: vec![
                    "hadron:repair".into(),
                    "lang:rust".into(),
                    "diag:error:e0499".into(),
                ],
                derived_from: vec!["mem_origin_42".into()],
            })
            .await
            .unwrap();

        assert_eq!(
            associations.lock().unwrap().as_slice(),
            &[(proc_id.clone(), "mem_origin_42".to_string())]
        );

        // Win outcome uses `POST /procedures/{id}/outcome` (`outcomes.successes = 1 > failures = 0`)
        http.record_skill_outcome(&proc_id, true).await.unwrap();
        let recalled = http
            .recall(RecallQuery {
                query: "borrow".into(),
                scope: MemoryScope::BeamIsolated {
                    bunch_id: Uuid::new_v4(),
                    polarity: Polarity::Matter,
                },
                shared_only: true,
                memory_types: Some(vec![CerebroMemoryType::Procedural]),
                tags_filter: vec![
                    "procedure".into(),
                    "hadron:repair".into(),
                    "lang:rust".into(),
                ],
                limit: 5,
            })
            .await
            .unwrap();
        assert_eq!(recalled.len(), 1);
        assert!(recalled[0].is_skill_champion);

        // Verify D3 HTTP guard: `shared_only: true` MUST send `Some("hadron:cortex")`, NEVER `None` (`null`)!
        assert_eq!(
            recall_agents.lock().unwrap().as_slice(),
            &[Some(HADRON_CORTEX_AGENT_ID.to_string())]
        );

        // Loss outcome after a win triggers `rpe_alert = true` and dethrones `is_skill_champion` (`1 == 1`)!
        http.record_skill_outcome(&proc_id, false).await.unwrap();
        let after_loss = http
            .recall(RecallQuery {
                query: "borrow".into(),
                scope: MemoryScope::shared_cortex(),
                shared_only: true,
                memory_types: Some(vec![CerebroMemoryType::Procedural]),
                tags_filter: vec!["procedure".into(), "lang:rust".into()],
                limit: 5,
            })
            .await
            .unwrap();
        assert_eq!(after_loss.len(), 1);
        assert!(!after_loss[0].is_skill_champion);
        assert!(after_loss[0].rpe_alert);
    }

    #[tokio::test]
    async fn auto_mode_requires_authenticated_200_ok_and_falls_back_on_401_or_closed_port() {
        let (unauthed_url, _, _) = spawn_fake_cerebro_api(None).await;
        let mut cfg = hadron_core::HadronConfig::default();
        cfg.cerebro.mode = hadron_core::CerebroMode::Auto;
        cfg.cerebro.api_url = unauthed_url.clone();
        cfg.cerebro.api_token_env = "HADRON_TEST_NONEXISTENT_CEREBRO_TOKEN".to_string();

        assert_eq!(
            probe_auto_transport(&cfg).await,
            CerebroProbeResult::SharedHttp {
                api_url: unauthed_url
            }
        );

        let (protected_url, _, _) = spawn_fake_cerebro_api(Some("required-secret")).await;
        cfg.cerebro.api_url = protected_url;
        let probe_401 = probe_auto_transport(&cfg).await;
        match probe_401 {
            CerebroProbeResult::FallbackMcpStdio { reason, .. } => {
                assert!(reason.contains("401"), "expected 401 reason, got: {reason}");
            }
            CerebroProbeResult::MissingFallbackBinary { http_reason } => {
                assert!(
                    http_reason.contains("401"),
                    "expected 401 reason, got: {http_reason}"
                );
            }
            other => panic!("401 /stats must NOT bind SharedHttp, got {other:?}"),
        }

        cfg.cerebro.api_url = "http://127.0.0.1:9".to_string();
        let probe_closed = probe_auto_transport(&cfg).await;
        assert!(
            !matches!(probe_closed, CerebroProbeResult::SharedHttp { .. }),
            "closed port must fall back cleanly"
        );
    }

    #[tokio::test]
    async fn order_a_gotcha_reflex_enforces_d3_language_firewall_and_live_cerebro_v14_roundtrip() {
        use hadron_core::{DiagnosticLevel, GotchaReflexProbe, StructuredDiagnostic};
        use std::collections::BTreeSet;
        use std::path::PathBuf;
        use std::sync::Arc;

        let mock = Arc::new(InMemoryMockAdapter::new());

        // 1. Seed a boot-injected Rust skill (must be excluded by `id ∉ boot_ids`), a foreign TypeScript
        //    skill (must be excluded by language firewall), a Private Antimatter memory (must NEVER surface),
        //    an RPE-demoted Rust skill (must be skipped), and a novel champion Rust skill!
        let boot_id = mock
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:rust] Boot skill already present in L5 PT block".into(),
                tags: vec!["hadron:repair".into(), "lang:rust".into()],
                derived_from: vec![],
            })
            .await
            .unwrap();
        let _foreign_ts = mock
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:typescript] Use import type for erased interfaces in to_be_bytes"
                    .into(),
                tags: vec!["hadron:repair".into(), "lang:typescript".into()],
                derived_from: vec![],
            })
            .await
            .unwrap();
        let demoted_id = mock
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:rust] Demoted stale to_be_bytes rule".into(),
                tags: vec![
                    "hadron:repair".into(),
                    "lang:rust".into(),
                    "diag:error:e0614".into(),
                ],
                derived_from: vec![],
            })
            .await
            .unwrap();
        mock.record_skill_outcome(&demoted_id, false).await.unwrap();

        let _private_anti = mock
            .remember(RememberRequest {
                content: "PRIVATE_ANTIMATTER_TO_BE_BYTES_ORACLE_SECRET".into(),
                memory_type: CerebroMemoryType::Procedural,
                salience: Some(0.25),
                tags: vec!["procedure".into(), "lang:rust".into()],
                scope: MemoryScope::BeamIsolated {
                    bunch_id: Uuid::new_v4(),
                    polarity: Polarity::Antimatter,
                },
                link_to_ids: vec![],
            })
            .await
            .unwrap();

        let novel_rust_id = mock
            .store_repair_skill(StoreSkillRequest {
                content: "[lang:rust] [diag:error:e0614] In Rust 2021/2024 `u64::to_be_bytes()` iterates by value (`u8`), so write `for b in seq.to_be_bytes()` without `&b`.".into(),
                tags: vec![
                    "hadron:repair".into(),
                    "lang:rust".into(),
                    "diag:error:e0614".into(),
                ],
                derived_from: vec![],
            })
            .await
            .unwrap();
        mock.record_skill_outcome(&novel_rust_id, true)
            .await
            .unwrap();

        let probe = GotchaReflexProbe {
            memory: mock.clone(),
            language: LanguageKind::Rust,
            module_name: "replay_guard".to_string(),
            active_diagnostics: vec![StructuredDiagnostic {
                code: Some("E0614".to_string()),
                level: DiagnosticLevel::Error,
                file: PathBuf::from("src/replay_guard.rs"),
                line: 42,
                message: "type `u8` cannot be dereferenced".to_string(),
                rendered_span: "┌─ src/replay_guard.rs:42:9 ── for &b in seq.to_be_bytes()"
                    .to_string(),
            }],
            excluded_ids: BTreeSet::from([boot_id]),
            min_score: 0.45,
        };

        let hit = probe
            .evaluate(
                "## Task Goal\nImplement replay_guard FNV-1a u64 hash\n## Active Diagnostics\n- `E0614` (`src/replay_guard.rs:42`): type `u8` cannot be dereferenced",
                "Looking at E0614 on `for &b in seq.to_be_bytes()`: `[u8; 8]` into_iter yields `u8` by value rather than `&u8`...",
            )
            .await
            .expect("novel champion Rust procedure must hit");
        assert_eq!(hit.procedure_id, novel_rust_id);
        assert!(!hit.hint_text.contains("PRIVATE_ANTIMATTER"));

        // Excluding `novel_rust_id` too ensures zero duplicate re-injection (`None`).
        let mut exhausted_probe = probe.clone();
        exhausted_probe.excluded_ids.insert(novel_rust_id);
        assert!(
            exhausted_probe
                .evaluate("replay_guard E0614", "to_be_bytes deref error")
                .await
                .is_none()
        );

        // 2. Live `CerebroCortex-RS v1.4.0` (`cerebro-mcp`) subprocess roundtrip when installed locally!
        if let Some(bin) = discover_cerebro_binary(None) {
            let tmp = tempfile::tempdir().unwrap();
            let live = Arc::new(McpStdioAdapter::with_env(
                bin,
                tmp.path().to_path_buf(),
                vec![("CEREBRO_EMBED_MODEL".to_string(), String::new())],
            ));
            let live_proc_id = live
                .store_repair_skill(StoreSkillRequest {
                    content: "[lang:rust] [diag:error:e0614] Iterate `u64::to_be_bytes()` by value (`for b in seq.to_be_bytes()`) instead of `&b` pattern.".into(),
                    tags: vec![
                        "hadron:repair".into(),
                        "lang:rust".into(),
                        "diag:error:e0614".into(),
                    ],
                    derived_from: vec![],
                })
                .await
                .unwrap();
            live.record_skill_outcome(&live_proc_id, true)
                .await
                .unwrap();

            let live_probe = GotchaReflexProbe {
                memory: live,
                language: LanguageKind::Rust,
                module_name: "replay_guard".to_string(),
                active_diagnostics: probe.active_diagnostics.clone(),
                excluded_ids: BTreeSet::new(),
                min_score: 0.10,
            };
            let live_hit = live_probe
                .evaluate(
                    "## Task Goal\nImplement replay_guard u64 frame hash\n- `E0614`: type `u8` cannot be dereferenced on `to_be_bytes`",
                    "Checking `for &b in seq.to_be_bytes()` dereference failure E0614 in Rust 2024...",
                )
                .await
                .expect("live Cerebro v1.4.0 FTS5/RaBitQ procedure reflex must hit");
            assert_eq!(live_hit.procedure_id, live_proc_id);
        }
    }
}
