//! `hadron-cerebro` — Out-of-process `CerebroCortex-RS` memory adapters (`McpStdioAdapter`,
//! `HttpApiAdapter`, and `InMemoryMockAdapter`) with SQL-enforced beam blindness.

pub mod adapter;
pub mod mcp_client;
pub mod provision;

pub use adapter::{
    HttpApiAdapter, InMemoryMockAdapter, McpStdioAdapter, StoredMockMemory, build_memory_adapter,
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
}
