//! `hadron-cerebro` — Out-of-process `CerebroCortex-RS` memory adapters (`McpStdioAdapter`,
//! `HttpApiAdapter`, and `InMemoryMockAdapter`) with SQL-enforced beam blindness.

pub mod adapter;
pub mod mcp_client;
pub mod provision;

pub use adapter::{
    AutoMemoryAdapter, CerebroProbeResult, HttpApiAdapter, InMemoryMockAdapter, McpStdioAdapter,
    StoredMockMemory, build_memory_adapter, probe_auto_transport,
};
pub use hadron_core::MemoryPort;
pub use mcp_client::McpStdioClient;
pub use provision::{discover_cerebro_binary, install_cerebro_from_git, verify_cerebro_roundtrip};

#[cfg(test)]
mod tests {
    use super::*;
    use hadron_core::{
        CerebroMemoryType, MemoryScope, Polarity, RecallQuery, RememberRequest, StoreSkillRequest,
    };
    use uuid::Uuid;

    #[tokio::test]
    async fn mock_adapter_enforces_strict_beam_blindness_and_shared_visibility() {
        let mock = InMemoryMockAdapter::new();
        let bunch_id = Uuid::new_v4();

        let shared_scope = MemoryScope::Shared {
            role_agent_id: "hadron:spec".to_string(),
        };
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

        // 2. Matter private trace
        let _matter_trace = mock
            .remember(RememberRequest {
                content: "SECRET_MATTER_HASHMAP_BUCKET_IMPL details".into(),
                memory_type: CerebroMemoryType::Episodic,
                salience: Some(0.40),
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
                salience: Some(0.40),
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
    }

    #[tokio::test]
    async fn skill_outcome_ledger_tracks_wins_and_losses() {
        let mock = InMemoryMockAdapter::new();
        let proc_id = mock
            .store_repair_skill(StoreSkillRequest {
                content: "Split &mut self borrow into disjoint field borrows for E0499".into(),
                tags: vec!["hadron:repair".into(), "err:E0499".into()],
                derived_from: vec![],
            })
            .await
            .unwrap();

        mock.record_skill_outcome(&proc_id, true).await.unwrap();
        assert_eq!(mock.skill_tallies(&proc_id), (2, 0));

        let hits = mock
            .recall(RecallQuery {
                query: "E0499 borrow".into(),
                scope: MemoryScope::Shared {
                    role_agent_id: "hadron:healer".into(),
                },
                shared_only: true,
                memory_types: Some(vec![CerebroMemoryType::Procedural]),
                tags_filter: vec!["err:E0499".into()],
                limit: 5,
            })
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].is_skill_champion);
    }

    #[tokio::test]
    async fn live_cerebro_mcp_roundtrip_and_sql_beam_isolation_when_present() {
        let Some(bin) = discover_cerebro_binary(None) else {
            // Cleanly skip on bare GitHub Actions runners where cerebro-mcp isn't installed.
            return;
        };

        let tmp = tempfile::tempdir().unwrap();
        let adapter = McpStdioAdapter::new(bin.clone(), tmp.path().join("cerebro_test_db"));

        // Verify tools/list discovers CerebroCortex-RS's full tool surface
        let tools = adapter.client().list_tool_names().await.unwrap();
        assert!(
            tools.len() >= 50,
            "expected >= 50 cerebro-mcp tools, got {}",
            tools.len()
        );
        assert!(tools.contains(&"remember".to_string()));
        assert!(tools.contains(&"recall".to_string()));
        assert!(tools.contains(&"store_procedure".to_string()));
        assert!(tools.contains(&"record_procedure_outcome".to_string()));

        let bunch_id = Uuid::new_v4();
        let matter_scope = MemoryScope::BeamIsolated {
            bunch_id,
            polarity: Polarity::Matter,
        };
        let antimatter_scope = MemoryScope::BeamIsolated {
            bunch_id,
            polarity: Polarity::Antimatter,
        };
        let shared_scope = MemoryScope::Shared {
            role_agent_id: "hadron:spec".into(),
        };

        // Store shared contract + Matter private secret in real SQLite via cerebro-mcp!
        let contract_id = adapter
            .remember(RememberRequest {
                content: "Shared Trait LruCache capacity eviction invariant".into(),
                memory_type: CerebroMemoryType::Semantic,
                salience: Some(0.85),
                tags: vec!["hadron:contract".into()],
                scope: shared_scope,
                link_to_ids: vec![],
            })
            .await
            .unwrap();

        let _ = adapter
            .remember(RememberRequest {
                content: "MATTER_ONLY_POINTER_IMPLEMENTATION LruCache capacity".into(),
                memory_type: CerebroMemoryType::Episodic,
                salience: Some(0.60),
                tags: vec!["hadron:orbit".into()],
                scope: matter_scope.clone(),
                link_to_ids: vec![contract_id],
            })
            .await
            .unwrap();

        // Query live cerebro-mcp as Antimatter -> MUST NOT see MATTER_ONLY_POINTER_IMPLEMENTATION!
        let anti_recall = adapter
            .recall(RecallQuery {
                query: "MATTER_ONLY_POINTER_IMPLEMENTATION LruCache capacity".into(),
                scope: antimatter_scope,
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
                .any(|m| m.content.contains("Shared Trait LruCache")),
            "Antimatter should recall Shared contract from live cerebro-mcp"
        );
        assert!(
            anti_recall
                .iter()
                .all(|m| !m.content.contains("MATTER_ONLY_POINTER_IMPLEMENTATION")),
            "SQLite visibility isolation failed: Matter private memory leaked to Antimatter!"
        );

        // Query live cerebro-mcp as Matter -> MUST see its own private memory!
        let matter_recall = adapter
            .recall(RecallQuery {
                query: "MATTER_ONLY_POINTER_IMPLEMENTATION LruCache".into(),
                scope: matter_scope,
                shared_only: false,
                memory_types: None,
                tags_filter: vec![],
                limit: 10,
            })
            .await
            .unwrap();
        assert!(
            matter_recall
                .iter()
                .any(|m| m.content.contains("MATTER_ONLY_POINTER_IMPLEMENTATION")),
            "Matter must recall its own private beam memory"
        );
    }

    /// Minimal in-process HTTP/1.1 mock mirroring `cerebro-api` (`crates/cerebro-api/src/main.rs`)
    /// including bearer-token auth middleware on `/health` and wholesale `tags` replacement on `PUT /memory/{id}`.
    async fn spawn_fake_cerebro_api(
        required_token: Option<&'static str>,
    ) -> (
        String,
        std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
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
        let assoc_out = associations.clone();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let store = store.clone();
                let associations = associations.clone();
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

                    // Mirror standalone `cerebro-api`: `/health` is unauthenticated while `/stats`
                    // and memory endpoints enforce bearer auth when `required_token` is configured.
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
                        ("GET", "/stats") => ("200 OK", json!({ "total_memories": 0 })),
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
                            });
                            store.lock().unwrap().insert(id, node.clone());
                            ("200 OK", node)
                        }
                        ("POST", "/associate") => {
                            let src = body_json["source_id"].as_str().unwrap_or("").to_string();
                            let dst = body_json["target_id"].as_str().unwrap_or("").to_string();
                            associations.lock().unwrap().push((src, dst));
                            ("200 OK", json!({ "status": "ok" }))
                        }
                        ("GET", p) if p.starts_with("/memory/") => {
                            let id = p.trim_start_matches("/memory/");
                            if let Some(node) = store.lock().unwrap().get(id).cloned() {
                                ("200 OK", node)
                            } else {
                                ("404 Not Found", json!({ "error": "not found" }))
                            }
                        }
                        ("PUT", p) if p.starts_with("/memory/") => {
                            let id = p.trim_start_matches("/memory/");
                            let mut guard = store.lock().unwrap();
                            if let Some(node) = guard.get_mut(id) {
                                // Exact mirror of cerebro-api `if let Some(t) = req.tags { node.tags = t; }`
                                if let Some(t) = body_json.get("tags") {
                                    node["tags"] = t.clone();
                                }
                                if let Some(s) = body_json.get("salience") {
                                    node["salience"] = s.clone();
                                }
                                ("200 OK", node.clone())
                            } else {
                                ("404 Not Found", json!({ "error": "not found" }))
                            }
                        }
                        ("POST", "/recall") => {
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

        (format!("http://{addr}"), assoc_out)
    }

    #[tokio::test]
    async fn http_api_adapter_preserves_procedure_tags_and_links_derived_from() {
        let (base_url, associations) = spawn_fake_cerebro_api(Some("apex-shared-secret")).await;
        let http = HttpApiAdapter::new(base_url, Some("apex-shared-secret".to_string())).unwrap();
        assert!(http.probe_health().await.is_ok());

        let proc_id = http
            .store_repair_skill(StoreSkillRequest {
                content: "Split mutable borrow across helper struct fields".into(),
                tags: vec!["hadron:repair".into(), "err:E0499".into()],
                derived_from: vec!["mem_origin_42".into()],
            })
            .await
            .unwrap();

        assert_eq!(
            associations.lock().unwrap().as_slice(),
            &[(proc_id.clone(), "mem_origin_42".to_string())]
        );

        // Win outcome must preserve `"procedure"`, `"hadron:repair"`, and `"err:E0499"`!
        http.record_skill_outcome(&proc_id, true).await.unwrap();
        let recalled = http
            .recall(RecallQuery {
                query: "borrow".into(),
                scope: MemoryScope::Shared {
                    role_agent_id: "hadron:healer".into(),
                },
                shared_only: true,
                memory_types: Some(vec![CerebroMemoryType::Procedural]),
                tags_filter: vec![
                    "procedure".into(),
                    "hadron:repair".into(),
                    "err:E0499".into(),
                ],
                limit: 5,
            })
            .await
            .unwrap();
        assert_eq!(recalled.len(), 1);
        assert!(recalled[0].is_skill_champion);
        assert!(recalled[0].tags.contains(&"outcome:win".to_string()));

        // Loss outcome must flip outcome tags without wiping `"procedure"` or `"err:E0499"`!
        http.record_skill_outcome(&proc_id, false).await.unwrap();
        let after_loss = http
            .recall(RecallQuery {
                query: "borrow".into(),
                scope: MemoryScope::Shared {
                    role_agent_id: "hadron:healer".into(),
                },
                shared_only: true,
                memory_types: Some(vec![CerebroMemoryType::Procedural]),
                tags_filter: vec!["procedure".into(), "err:E0499".into()],
                limit: 5,
            })
            .await
            .unwrap();
        assert_eq!(after_loss.len(), 1);
        assert!(!after_loss[0].is_skill_champion);
        assert!(after_loss[0].tags.contains(&"outcome:loss".to_string()));
    }

    #[tokio::test]
    async fn auto_mode_requires_authenticated_200_ok_and_falls_back_on_401_or_closed_port() {
        let (unauthed_url, _) = spawn_fake_cerebro_api(None).await;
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

        // Token-protected cerebro-api without token in Hadron's env returns 401 on `/health`
        // -> MUST NOT bind broken HttpApiAdapter!
        let (protected_url, _) = spawn_fake_cerebro_api(Some("required-secret")).await;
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
            other => panic!("401 /health must NOT bind SharedHttp, got {other:?}"),
        }

        // Closed port -> unreachable fallback
        cfg.cerebro.api_url = "http://127.0.0.1:9".to_string();
        let probe_closed = probe_auto_transport(&cfg).await;
        assert!(
            !matches!(probe_closed, CerebroProbeResult::SharedHttp { .. }),
            "closed port must fall back cleanly"
        );
    }
}
