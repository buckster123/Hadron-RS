//! `hadron-llm` — Multi-provider RF Cavity client with dynamic `/models` endpoint discovery
//! and strict file-ownership prompt/response envelopes.

pub mod models;
pub mod provider;
pub mod rf_prompts;

pub use hadron_core::LlmPort;
pub use provider::{
    DEFAULT_LOCAL_PRESENCE_PENALTY, DEFAULT_LOCAL_REPETITION_PENALTY, MultiProviderLlmClient,
    ScriptedMockLlmClient, has_degenerate_repetition, parse_gemini_sse_or_json_body,
    parse_human_duration_str, parse_openai_sse_or_json_body, parse_rate_limit_retry_delay,
};
pub use rf_prompts::{
    BuiltPrompt, PromptLanguageProfile, build_coherence_prompt, build_cross_crate_system4_prompt,
    build_rf_cavity_prompt, build_super_bunch_planner_prompt, build_system4_arbitrator_prompt,
    extract_json_payload, parse_and_validate_rf_response,
    parse_and_validate_rf_response_with_envelope, parse_coherence_verdict,
    parse_cross_crate_system4_verdict, parse_super_bunch_planner_response, parse_system4_verdict,
    sanitize_json_control_chars, strip_leading_reasoning_slice,
};

#[cfg(test)]
mod tests {
    use super::*;
    use hadron_core::{
        CrateTargetKind, HadronError, LanguageKind, ModelRole, MorphogenState, Polarity,
        ProviderKind, RfPromptContext, RingKind,
    };
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn parses_live_models_payloads_across_openai_ollama_anthropic_and_gemini() {
        let oai = models::parse_openai_models_json(
            r#"{"object":"list","data":[{"id":"gpt-5.4","owned_by":"openai"},{"id":"grok-4","owned_by":"xai"}]}"#,
        )
        .unwrap();
        assert_eq!(oai.len(), 2);
        assert_eq!(oai[0].id, "gpt-5.4");
        assert_eq!(oai[0].provider, ProviderKind::OpenAiCompat);

        let ollama = models::parse_ollama_tags_json(
            r#"{"models":[{"name":"qwen3-coder:30b"},{"name":"gemma4:31b"}]}"#,
        )
        .unwrap();
        assert_eq!(ollama.len(), 2);
        assert_eq!(ollama[0].id, "qwen3-coder:30b");

        let anth = models::parse_anthropic_models_json(
            r#"{"data":[{"id":"claude-opus-4-7","display_name":"Claude Opus 4.7"}]}"#,
        )
        .unwrap();
        assert_eq!(anth.len(), 1);
        assert_eq!(anth[0].id, "claude-opus-4-7");
        assert_eq!(anth[0].display_name.as_deref(), Some("Claude Opus 4.7"));

        let gem = models::parse_gemini_models_json(
            r#"{
                "models": [
                    {
                        "name": "models/gemini-3.1-pro",
                        "displayName": "Gemini 3.1 Pro",
                        "supportedGenerationMethods": ["generateContent", "countTokens"]
                    },
                    {
                        "name": "models/text-embedding-004",
                        "displayName": "Embedding 004",
                        "supportedGenerationMethods": ["embedContent"]
                    }
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(gem.len(), 1, "embedding-only models must be filtered out");
        assert_eq!(gem[0].id, "gemini-3.1-pro");
    }

    #[test]
    fn rf_response_parser_rejects_unowned_or_traversal_paths_before_disk() {
        let owned = vec![PathBuf::from("src/lru.rs")];

        let valid_fenced = r#"
Here is the bounded RF mutation:
```json
{
  "summary": "Implement get and put",
  "applied_skill_id": "proc_123",
  "files": [
    { "path": "src/lru.rs", "content": "pub struct Lru;" }
  ]
}
```
"#;
        let ok = parse_and_validate_rf_response(valid_fenced, Some(&owned), 450).unwrap();
        assert_eq!(ok.files.len(), 1);
        assert_eq!(ok.applied_skill_id.as_deref(), Some("proc_123"));
        assert_eq!(ok.tokens_used, 450);

        let unauthorized = r#"
{
  "summary": "Sneaky edit to contract",
  "files": [
    { "path": "src/lib.rs", "content": "// tampered contract" }
  ]
}
"#;
        let err = parse_and_validate_rf_response(unauthorized, Some(&owned), 200).unwrap_err();
        assert!(matches!(err, HadronError::OwnershipViolation { .. }));

        let traversal = r#"
{
  "summary": "Path escape",
  "files": [
    { "path": "../outside.rs", "content": "// escape" }
  ]
}
"#;
        let err_trav = parse_and_validate_rf_response(traversal, Some(&owned), 200).unwrap_err();
        assert!(matches!(err_trav, HadronError::UnsafePath(_)));

        // Raw literal newline & tab inside JSON string literal should be sanitized automatically
        let raw_ctrl = "{\"summary\":\"ok\",\"files\":[{\"path\":\"src/lru.rs\",\"content\":\"pub fn f() {\n\tlet x = 1;\n}\"}]}";
        let sanitized = parse_and_validate_rf_response(raw_ctrl, Some(&owned), 120).unwrap();
        assert!(sanitized.files[0].content.contains("let x = 1;"));
    }

    #[test]
    fn antimatter_prompt_builder_strips_any_accidental_src_files_and_renders_morphogens() {
        let mut contract_files = BTreeMap::new();
        contract_files.insert(
            PathBuf::from("src/lib.rs"),
            "pub trait Kv { fn get(&self); }".into(),
        );

        let mut owned_files = BTreeMap::new();
        owned_files.insert(
            PathBuf::from("src/kv_impl.rs"),
            "// ACCIDENTAL_MATTER_SECRET_LEAK".into(),
        );
        owned_files.insert(
            PathBuf::from("crates/hadron-tui/src/ws_secret.rs"),
            "// ACCIDENTAL_WORKSPACE_MATTER_SECRET_LEAK".into(),
        );
        owned_files.insert(
            PathBuf::from("tests/kv_props.rs"),
            "#[test] fn check() { assert!(true); }".into(),
        );

        let mut focus_files = BTreeMap::new();
        focus_files.insert(
            PathBuf::from("crates/hadron-tui/src/ui.rs"),
            "// FOCUS_MATTER_BODY_SECRET".into(),
        );

        let ctx = RfPromptContext {
            role: ModelRole::AntimatterFalsifier,
            model_id: "frontier".into(),
            temperature: 0.2,
            diff_line_cap: 120,
            task_goal: "Verify Kv trait".into(),
            module_name: "kv".into(),
            ring: RingKind::Ps,
            polarity: Polarity::Antimatter,
            contract_files,
            owned_files,
            active_diagnostics: vec![],
            recalled_memories: vec![],
            morphogens: MorphogenState {
                churn: 0.60,
                ..Default::default()
            },
            request_mitosis: false,
            cytokinesis_stem: None,
            allowed_owned_paths: vec![],
            mass_ceiling_loc: 600,
            target_package: Some("hadron-tui".into()),
            crate_rel_dir: PathBuf::from("crates/hadron-tui"),
            language: LanguageKind::Rust,
            target_kind: CrateTargetKind::default(),
            repo_skeleton_summary: None,
            upstream_delta_skeletons: None,
            focus_files,
            s4_binding_ruling: Some("Return 0 on empty input".into()),
            pool_name: None,
            max_output_tokens_override: None,
            reasoning_effort: None,
            l5_it_context: Some("IT_WORLD_CONTEXT_SHOULD_NOT_LEAK_TO_PS".into()),
            l5_pt_directives: Some(
                "## Critical alerts (BTSP / RPE)\n- [BTSP] Use wrapping_add".into(),
            ),
            extra_body: BTreeMap::new(),
            active_num_loops: None,
            envelope_format: hadron_core::EnvelopeFormat::HadronRfJson,
            max_think_chars: None,
            gotcha_reflex: None,
        };

        let built = build_rf_cavity_prompt(&ctx);
        assert!(built.user.contains("VSM SYSTEM 4 BINDING RULING"));
        assert!(
            built
                .user
                .contains("Cortical Layer-5 PT Effector Directives")
                && !built
                    .user
                    .contains("IT_WORLD_CONTEXT_SHOULD_NOT_LEAK_TO_PS"),
            "PS effector roles must receive PT directives and never IT world-model blocks!"
        );
        assert!(
            !built.user.contains("ACCIDENTAL_MATTER_SECRET_LEAK")
                && !built
                    .user
                    .contains("ACCIDENTAL_WORKSPACE_MATTER_SECRET_LEAK")
                && !built.user.contains("FOCUS_MATTER_BODY_SECRET"),
            "Antimatter prompt builder must strip all src/ & focus_files implementation bodies!"
        );
        assert!(built.user.contains("tests/kv_props.rs"));
        assert!(built.user.contains("UPSTREAM API UNSTABLE"));
    }

    #[test]
    fn rf_response_parser_supports_stage1_cytokinesis_children_deletions_and_bans_mod_rs() {
        let unlocked = vec![PathBuf::from("src/cache.rs"), PathBuf::from("src/cache")];

        let split_ok = r#"{
          "summary": "Split cache into store and eviction submodules",
          "delete_files": ["src/cache/legacy.rs"],
          "files": [
            { "path": "src/cache.rs", "content": "mod store;\npub use store::*;" },
            { "path": "src/cache/store.rs", "content": "pub struct CacheStore;" }
          ]
        }"#;
        let parsed = parse_and_validate_rf_response(split_ok, Some(&unlocked), 500).unwrap();
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(
            parsed.delete_files,
            vec![PathBuf::from("src/cache/legacy.rs")]
        );

        // `src/cache/mod.rs` must be rejected to prevent rustc E0761!
        let bad_mod_rs = r#"{
          "summary": "Invalid mod.rs alongside cache.rs",
          "files": [
            { "path": "src/cache/mod.rs", "content": "pub struct Conflict;" }
          ]
        }"#;
        assert!(matches!(
            parse_and_validate_rf_response(bad_mod_rs, Some(&unlocked), 150).unwrap_err(),
            HadronError::OwnershipViolation { .. }
        ));

        // Deleting anchor `src/cache.rs` must be rejected!
        let bad_anchor_del = r#"{
          "summary": "Attempted anchor delete",
          "delete_files": ["src/cache.rs"],
          "files": []
        }"#;
        assert!(matches!(
            parse_and_validate_rf_response(bad_anchor_del, Some(&unlocked), 100).unwrap_err(),
            HadronError::OwnershipViolation { .. }
        ));
    }

    #[test]
    fn system4_arbitrator_prompt_and_parser_handle_all_three_verdicts() {
        use hadron_core::{AmendmentPetition, System4Request, System4Verdict};
        use std::path::Path;

        let mut contracts = BTreeMap::new();
        contracts.insert(
            PathBuf::from("crates/vault/src/lib.rs"),
            "pub trait Vault { fn fetch(&self) -> &str; }".into(),
        );
        let req = System4Request {
            model_id: "frontier".into(),
            pool_name: None,
            max_output_tokens_override: None,
            reasoning_effort: None,
            task_goal: "Decode and return fresh owned String".into(),
            contract_epoch: 1,
            contract_files: contracts,
            repo_skeleton_summary: None,
            deterministic_diagnostic: "error[E0515]: cannot return reference to temporary".into(),
            matter_petition: Some(AmendmentPetition {
                symbol: "Vault::fetch".into(),
                compiler_code: Some("E0515".into()),
                rationale: "Returning &str from freshly decoded buffer violates E0515".into(),
            }),
            antimatter_petition: None,
            recalled_memories: vec![],
            target_package: Some("vault".into()),
            crate_rel_dir: PathBuf::from("crates/vault"),
            l5_it_context: Some(
                "### Matching Architectural Schemas\n- Prefer owned String over borrowed &str"
                    .into(),
            ),
        };

        let built = build_system4_arbitrator_prompt(&req);
        assert!(
            built
                .user
                .contains("Cortical Layer-5 IT Architectural Context")
        );
        assert!(built.user.contains("E0515"));
        assert!(built.user.contains("Vault::fetch"));

        let amend_json = r#"{
          "verdict": "amend_signatures",
          "rationale": "Switch Vault::fetch return type to String",
          "mutated_symbols": ["Vault"],
          "updated_contract_files": [
            { "path": "src/lib.rs", "content": "pub trait Vault { fn fetch(&self) -> String; }" }
          ]
        }"#;
        let parsed = parse_system4_verdict(amend_json, Path::new("crates/vault"), 310).unwrap();
        match parsed.verdict {
            System4Verdict::AmendSignatures {
                updated_contract_files,
                mutated_symbols,
                ..
            } => {
                assert_eq!(mutated_symbols, vec!["Vault"]);
                assert_eq!(
                    updated_contract_files[0].path,
                    PathBuf::from("crates/vault/src/lib.rs")
                );
            }
            other => panic!("expected AmendSignatures, got {other:?}"),
        }
    }

    #[test]
    fn gemini_sse_stream_parser_concatenates_chunks_skips_thought_parts_and_supports_json() {
        let sse_body = concat!(
            ": keepalive\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"internal reasoning...\"}],\"role\":\"model\"}}],\"usageMetadata\":{\"totalTokenCount\":1400}}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"{\\\"summary\\\":\\\"healed\\\",\"}],\"role\":\"model\"}}],\"usageMetadata\":{\"totalTokenCount\":2100}}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"\\\"files\\\":[]}\"}],\"role\":\"model\"},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"totalTokenCount\":2890}}\n\n",
            "data: [DONE]\n"
        );
        let (text, tokens) = parse_gemini_sse_or_json_body(sse_body).unwrap();
        assert_eq!(text, r#"{"summary":"healed","files":[]}"#);
        assert_eq!(tokens, 2890);

        let single_json = r#"{"candidates":[{"content":{"parts":[{"thought":true,"text":"plan"},{"text":"{\"ok\":true}"}]}}],"usageMetadata":{"totalTokenCount":512}}"#;
        let (j_text, j_tok) = parse_gemini_sse_or_json_body(single_json).unwrap();
        assert_eq!(j_text, r#"{"ok":true}"#);
        assert_eq!(j_tok, 512);
    }

    #[test]
    fn bin_only_prompts_instruct_cargo_bin_exe_and_forbid_lib_rs_creation() {
        let mut ctx = RfPromptContext {
            role: ModelRole::SpecArchitect,
            model_id: "gemini-4-carbon".into(),
            temperature: 0.2,
            diff_line_cap: 350,
            task_goal: "Add hadron leaderboard CLI subcommand".into(),
            module_name: "contract::root".into(),
            ring: RingKind::Linac,
            polarity: Polarity::Neutral,
            contract_files: BTreeMap::new(),
            owned_files: BTreeMap::new(),
            active_diagnostics: vec![],
            recalled_memories: vec![],
            morphogens: MorphogenState::default(),
            request_mitosis: false,
            cytokinesis_stem: None,
            allowed_owned_paths: vec![],
            mass_ceiling_loc: 600,
            target_package: Some("hadron-cli".into()),
            crate_rel_dir: PathBuf::from("crates/hadron-cli"),
            language: LanguageKind::Rust,
            target_kind: CrateTargetKind::BinOnly {
                bin_names: vec!["hadron".into()],
            },
            repo_skeleton_summary: Some("enum Commands { Doctor, Dossier }".into()),
            upstream_delta_skeletons: Some(
                "### `hadron-core` (`crates/hadron-core/src/leaderboard.rs`)\n```rust\npub fn build_leaderboard() -> String;\n```"
                    .into(),
            ),
            focus_files: BTreeMap::new(),
            s4_binding_ruling: None,
            pool_name: None,
            max_output_tokens_override: None,
            reasoning_effort: None,
            l5_it_context: Some("## Skills\n- BinOnly crates dispatch via src/<slice>.rs".into()),
            l5_pt_directives: Some("PT_TACTICAL_SHOULD_NOT_RENDER_IN_LINAC".into()),
            extra_body: BTreeMap::new(),
            active_num_loops: None,
            envelope_format: hadron_core::EnvelopeFormat::HadronRfJson,
            max_think_chars: None,
            gotcha_reflex: None,
        };

        let linac_prompt = build_rf_cavity_prompt(&ctx);
        assert!(
            linac_prompt
                .user
                .contains("Cortical Layer-5 IT Architectural Context")
                && !linac_prompt
                    .user
                    .contains("PT_TACTICAL_SHOULD_NOT_RENDER_IN_LINAC"),
            "Linac SpecArchitect must receive IT context and never raw PT tactical blocks!"
        );
        assert!(linac_prompt.system.contains("BINARY-ONLY"));
        assert!(
            linac_prompt
                .system
                .contains("crates/hadron-cli/src/main.rs")
        );
        assert!(
            linac_prompt
                .system
                .contains("NEVER create `crates/hadron-cli/src/lib.rs`")
        );
        assert!(
            linac_prompt
                .user
                .contains("Upstream Wavefront Delta Skeletons")
        );
        assert!(linac_prompt.user.contains("pub fn build_leaderboard()"));

        ctx.role = ModelRole::AntimatterFalsifier;
        ctx.polarity = Polarity::Antimatter;
        let anti_prompt = build_rf_cavity_prompt(&ctx);
        assert!(anti_prompt.system.contains("CARGO_BIN_EXE_hadron"));
        assert!(
            anti_prompt
                .system
                .contains("NEVER write `use hadron_cli::...;`")
        );
    }

    #[test]
    fn super_bunch_planner_and_cross_crate_s4_prompts_roundtrip_and_normalize_paths() {
        use hadron_core::{
            CrateTargetKind, CrossCrateAmendmentPetition, CrossCrateSystem4Request,
            CrossCrateSystem4Verdict, SuperBunchPlannerRequest, WorkspacePackageMeta,
        };
        use std::path::Path;

        let mut skels = BTreeMap::new();
        skels.insert(
            "hadron-core".to_string(),
            "pub mod dossier;\npub mod wavefront;".to_string(),
        );
        let planner_req = SuperBunchPlannerRequest {
            model_id: "gemini-4-carbon".to_string(),
            pool_name: None,
            max_output_tokens_override: None,
            reasoning_effort: None,
            task_goal: "Add leaderboard module in hadron-core and wire CLI subcommand".to_string(),
            max_crates: 3,
            packages: vec![
                WorkspacePackageMeta {
                    name: "hadron-core".to_string(),
                    manifest_rel_path: PathBuf::from("crates/hadron-core/Cargo.toml"),
                    crate_rel_dir: PathBuf::from("crates/hadron-core"),
                    entry_rel_path: PathBuf::from("crates/hadron-core/src/lib.rs"),
                    target_kind: CrateTargetKind::Lib {
                        bin_names: Vec::new(),
                    },
                    description: Some("Core domain".to_string()),
                    workspace_deps: Vec::new(),
                    ..Default::default()
                },
                WorkspacePackageMeta {
                    name: "hadron-cli".to_string(),
                    manifest_rel_path: PathBuf::from("crates/hadron-cli/Cargo.toml"),
                    crate_rel_dir: PathBuf::from("crates/hadron-cli"),
                    entry_rel_path: PathBuf::from("crates/hadron-cli/src/main.rs"),
                    target_kind: CrateTargetKind::BinOnly {
                        bin_names: vec!["hadron".to_string()],
                    },
                    description: Some("CLI frontend".to_string()),
                    workspace_deps: vec!["hadron-core".to_string()],
                    ..Default::default()
                },
            ],
            package_entry_skeletons: skels,
        };
        let p_prompt = build_super_bunch_planner_prompt(&planner_req);
        assert!(p_prompt.user.contains("hadron-core"));
        assert!(p_prompt.user.contains("hadron-cli"));

        let planner_json = r#"```json
        {
          "selected_packages": ["hadron-core", "hadron-cli"],
          "sub_task_briefs": {
            "hadron-core": "Add `pub mod leaderboard`",
            "hadron-cli": "Add `hadron leaderboard` subcommand"
          },
          "rationale": "Core + CLI slice"
        }
        ```"#;
        let parsed_plan = parse_super_bunch_planner_response(planner_json, 3, 180).unwrap();
        assert_eq!(
            parsed_plan.selected_packages,
            vec!["hadron-core", "hadron-cli"]
        );
        assert_eq!(parsed_plan.tokens_used, 180);

        let mut up_contracts = BTreeMap::new();
        up_contracts.insert(
            PathBuf::from("crates/hadron-core/src/lib.rs"),
            "pub struct Entry { pub id: String }".to_string(),
        );
        let mut down_contracts = BTreeMap::new();
        down_contracts.insert(
            PathBuf::from("crates/hadron-cli/src/main.rs"),
            "fn main() {}".to_string(),
        );
        let cc_req = CrossCrateSystem4Request {
            model_id: "gemini-4-carbon".to_string(),
            pool_name: None,
            max_output_tokens_override: None,
            reasoning_effort: None,
            task_goal: "Leaderboard JSON export".to_string(),
            upstream_package: "hadron-core".to_string(),
            upstream_crate_rel_dir: PathBuf::from("crates/hadron-core"),
            upstream_contract_files: up_contracts,
            downstream_package: "hadron-cli".to_string(),
            downstream_contract_files: down_contracts,
            deterministic_diagnostic: "[E0277] `Entry` does not implement `Clone`".to_string(),
            petition: CrossCrateAmendmentPetition {
                from_package: "hadron-cli".to_string(),
                upstream_package: "hadron-core".to_string(),
                symbol_or_capability: "Entry".to_string(),
                compiler_code: Some("E0277".to_string()),
                rationale: "Derive Clone on Entry".to_string(),
            },
            l5_it_context: None,
        };
        let cc_prompt = build_cross_crate_system4_prompt(&cc_req);
        assert!(cc_prompt.system.contains("MONOTONICITY"));

        let cc_json = r##"{
          "verdict": "amend_upstream_additive",
          "rationale": "Added Clone derive to Entry",
          "added_symbols": ["Entry::clone"],
          "updated_upstream_contract_files": [
            { "path": "src/lib.rs", "content": "#[derive(Clone)]\npub struct Entry { pub id: String }" }
          ]
        }"##;
        let cc_resp =
            parse_cross_crate_system4_verdict(cc_json, Path::new("crates/hadron-core"), 210)
                .unwrap();
        match cc_resp.verdict {
            CrossCrateSystem4Verdict::AmendUpstreamAdditive {
                updated_upstream_contract_files,
                added_symbols,
                ..
            } => {
                assert_eq!(added_symbols, vec!["Entry::clone"]);
                assert_eq!(
                    updated_upstream_contract_files[0].path,
                    PathBuf::from("crates/hadron-core/src/lib.rs")
                );
            }
            _ => panic!("expected AmendUpstreamAdditive"),
        }
    }

    #[test]
    fn apexrouter_models_filter_excludes_down_backends_and_unhealthy_aliases() {
        let fixture = r#"{
            "object": "list",
            "data": [
                {
                    "id": "auto",
                    "owned_by": "apexrouter",
                    "apexrouter": { "kind": "alias", "healthy": false, "targets": [] }
                },
                {
                    "id": "together/Qwen/Qwen3.6-35B-A3B-FP8",
                    "owned_by": "together",
                    "apexrouter": { "kind": "backend_model", "status": "down" }
                },
                {
                    "id": "local/qwen3-coder-30b-a3b",
                    "owned_by": "vllm",
                    "apexrouter": { "kind": "backend_model", "status": "up" }
                },
                {
                    "id": "plain-openai-model",
                    "owned_by": "openai"
                }
            ]
        }"#;
        let parsed = models::parse_openai_models_json(fixture).unwrap();
        let ids: Vec<&str> = parsed.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["local/qwen3-coder-30b-a3b", "plain-openai-model"]);
    }

    #[test]
    fn openai_sse_and_reasoning_sanitizer_preserve_inner_rust_fences_and_string_literals() {
        let owned = vec![PathBuf::from("src/lib.rs")];

        // 1. Streamed OpenAI SSE with `delta.reasoning_content`, inline `<think>` containing draft
        //    fenced JSON, outer ```json fence, inner Rust ```rust doc-test fence, AND literal `<think>`
        //    inside Rust code string literal!
        let sse = concat!(
            ": keepalive\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Checking trait bounds... \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"<think>Draft:\\n```json\\n{\\\"wrong\\\":1}\\n```\\nDone.</think>\\n```json\\n\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"summary\\\":\\\"ok\\\",\\\"files\\\":[{\\\"path\\\":\\\"src/lib.rs\\\",\\\"content\\\":\\\"/// ```rust\\\\n/// assert!(true);\\\\n/// ```\\\\npub const TAG: &str = \\\\\\\"<think>keep</think>\\\\\\\";\\\"}]}\\n```\"}}],\"usage\":{\"prompt_tokens\":300,\"completion_tokens\":120,\"total_tokens\":420}}\n\n",
            "data: [DONE]\n"
        );
        let (clean, thinking, tokens) = parse_openai_sse_or_json_body(sse).unwrap();
        assert_eq!(tokens, 420);
        assert!(
            thinking
                .as_deref()
                .is_some_and(|t| t.contains("Checking trait bounds") && t.contains("Draft:"))
        );
        let rf = parse_and_validate_rf_response(&clean, Some(&owned), tokens).unwrap();
        assert_eq!(rf.files.len(), 1);
        assert!(rf.files[0].content.contains("/// ```rust"));
        assert!(rf.files[0].content.contains("<think>keep</think>"));

        // 2. Prompt-prefilled `<think>` (`vLLM` / `llama.cpp` Qwen3 template: reasoning text + `</think>` without opening tag)
        let prefilled = "Let me check E0515 lifetime rules first...\n</think>\n{\"summary\":\"prefilled\",\"files\":[{\"path\":\"src/lib.rs\",\"content\":\"pub fn ok() {}\"}]}";
        let rf_pre = parse_and_validate_rf_response(prefilled, Some(&owned), 95).unwrap();
        assert_eq!(rf_pre.summary, "prefilled");
        assert_eq!(rf_pre.files[0].content, "pub fn ok() {}");
    }

    #[tokio::test]
    async fn live_in_process_openai_sse_and_pool_semaphore_cap_local_concurrency() {
        use axum::{Router, response::IntoResponse, routing::get, routing::post};
        use hadron_core::HadronConfig;
        use std::sync::Arc;
        use std::time::Duration;

        let app = Router::new()
            .route(
                "/v1/models",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "object": "list",
                        "data": [{ "id": "qwen3-coder-local", "owned_by": "vllm" }]
                    }))
                }),
            )
            .route(
                "/v1/chat/completions",
                post(|| async {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    let sse = concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>plan</think>\"}}]}\n\n",
                        "data: {\"choices\":[{\"delta\":{\"content\":\"```json\\n{\\\"coherence_score\\\":0.96,\\\"rationale\\\":\\\"clean\\\"}\\n```\"}}],\"usage\":{\"total_tokens\":150}}\n\n",
                        "data: [DONE]\n"
                    );
                    ([(axum::http::header::CONTENT_TYPE, "text/event-stream")], sse).into_response()
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let toml_cfg = format!(
            r#"
            [llm]
            provider = "openai_compat"
            base_url = "http://{addr}/v1"
            default_model = "qwen3-coder-local"
            max_concurrent = 4

            [llm.pools.local_gpu]
            provider = "openai_compat"
            base_url = "http://{addr}/v1"
            locality = "local"
            max_concurrent = 2
            "#
        );
        let cfg = HadronConfig::from_toml_str(&toml_cfg).unwrap();
        let client = Arc::new(MultiProviderLlmClient::new(cfg.llm).unwrap());

        // Verify `/v1/models` works with `/v1` suffix normalization
        let discovered = client.list_pool_models(Some("local_gpu")).await.unwrap();
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].id, "qwen3-coder-local");

        // Fire 6 concurrent completions against `local_gpu` (`max_concurrent = 2`)
        let futs = (0..6).map(|_| {
            let c = client.clone();
            async move {
                c.evaluate_coherence(&hadron_core::CoherenceRequest {
                    model_id: "qwen3-coder-local".into(),
                    pool_name: Some("local_gpu".into()),
                    max_output_tokens_override: Some(4096),
                    reasoning_effort: Some("medium".into()),
                    task_goal: "test".into(),
                    contract_files: BTreeMap::new(),
                    final_diff_summary: "ok".into(),
                    l5_it_context: None,
                })
                .await
                .unwrap()
            }
        });
        let verdicts = futures::future::join_all(futs).await;
        assert_eq!(verdicts.len(), 6);
        assert!((verdicts[0].coherence_score - 0.96).abs() < 1e-5);
        assert_eq!(
            client.pool_peak_concurrency(Some("local_gpu")),
            Some(2),
            "pool semaphore must strictly cap concurrent local GPU requests at 2!"
        );
        assert_eq!(client.total_tokens_used(), 900);

        srv.abort();
    }

    #[test]
    fn parses_rate_limit_headers_and_captured_google_ai_studio_retry_info_json() {
        use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
        use std::time::Duration;

        assert_eq!(
            parse_human_duration_str("500ms"),
            Some(Duration::from_millis(500))
        );
        assert_eq!(
            parse_human_duration_str("38s"),
            Some(Duration::from_secs(38))
        );
        assert_eq!(
            parse_human_duration_str("1m2s"),
            Some(Duration::from_secs(62))
        );

        // Captured live Google AI Studio `gemma-4-31b` 429 JSON from S30 commissioning!
        let google_429_json = r#"{
          "error": {
            "code": 429,
            "message": "Quota exceeded for metric: generativelanguage.googleapis.com/generate_content_paid_tier_input_token_count, limit: 16000, model: gemma-4-31b.\nPlease retry in 41.210365863s.",
            "status": "RESOURCE_EXHAUSTED",
            "details": [
              {
                "@type": "type.googleapis.com/google.rpc.RetryInfo",
                "retryDelay": "38s"
              }
            ]
          }
        }"#;

        let empty_hdrs = HeaderMap::new();
        assert_eq!(
            parse_rate_limit_retry_delay(&empty_hdrs, google_429_json),
            Some(Duration::from_secs(38)),
            "`RetryInfo.retryDelay` must parse ahead of message prose"
        );

        // Priority 2: `x-ratelimit-reset-tokens` beats JSON body
        let mut rl_hdrs = HeaderMap::new();
        rl_hdrs.insert("x-ratelimit-reset-tokens", HeaderValue::from_static("1m2s"));
        assert_eq!(
            parse_rate_limit_retry_delay(&rl_hdrs, google_429_json),
            Some(Duration::from_secs(62))
        );

        // Priority 1: `Retry-After` beats `x-ratelimit-reset-*` and JSON body
        rl_hdrs.insert(RETRY_AFTER, HeaderValue::from_static("12"));
        assert_eq!(
            parse_rate_limit_retry_delay(&rl_hdrs, google_429_json),
            Some(Duration::from_secs(12))
        );

        // Fallback to `"Please retry in <N>s"` when `RetryInfo` is absent
        let msg_only = r#"{"error":{"code":429,"message":"Rate limited. Please retry in 19.5s."}}"#;
        assert_eq!(
            parse_rate_limit_retry_delay(&empty_hdrs, msg_only),
            Some(Duration::from_millis(19_500))
        );
    }

    #[tokio::test]
    async fn mock_429_retry_info_coordinates_shared_pool_cooldown_and_preempts_on_cancellation_token()
     {
        use axum::{
            Router, extract::State, http::StatusCode, response::IntoResponse, routing::post,
        };
        use hadron_core::HadronConfig;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        use tokio_util::sync::CancellationToken;

        #[derive(Default)]
        struct RateLimitMockState {
            hits: AtomicUsize,
            always_429: AtomicUsize,
        }

        let st = Arc::new(RateLimitMockState::default());
        let app = Router::new()
            .route(
                "/v1beta/models/{action}",
                post(|State(st): State<Arc<RateLimitMockState>>| async move {
                    if st.always_429.load(Ordering::SeqCst) == 1 {
                        let body = r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED","details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"45s"}]}}"#;
                        return (StatusCode::TOO_MANY_REQUESTS, body).into_response();
                    }
                    let n = st.hits.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        let body = r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED","details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"1s"}]}}"#;
                        return (StatusCode::TOO_MANY_REQUESTS, body).into_response();
                    }
                    let ok_json = r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"{\"coherence_score\":0.97,\"rationale\":\"recovered after 429 cooldown\"}"}]}}],"usageMetadata":{"totalTokenCount":120}}"#;
                    ([(axum::http::header::CONTENT_TYPE, "application/json")], ok_json)
                        .into_response()
                }),
            )
            .with_state(st.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let key_var = "HADRON_TEST_429_GEMINI_KEY";
        unsafe {
            std::env::set_var(key_var, "test-429-key");
        }

        let toml_cfg = format!(
            r#"
            [llm]
            provider = "gemini"
            base_url = "http://{addr}/v1beta"
            api_key_env = "{key_var}"
            default_model = "gemma-4-31b-it"
            max_rate_limit_wait_secs = 65
            max_429_retries = 5

            [llm.pools.light_helium]
            provider = "gemini"
            base_url = "http://{addr}/v1beta"
            api_key_env = "{key_var}"
            locality = "local"
            max_concurrent = 3
            "#
        );
        let cfg = HadronConfig::from_toml_str(&toml_cfg).unwrap();
        let client = Arc::new(MultiProviderLlmClient::new(cfg.llm.clone()).unwrap());

        // 1. Fire Request A (hits 429 -> arms ~1.5s..2.5s cooldown), and 40ms later fire Request B
        //    on the same `light_helium` pool: Request B MUST wait on shared `cooldown_until` before
        //    sending its HTTP request (so total server hits == 3: 1 initial 429 + 2 clean 200 OKs!).
        let t0 = Instant::now();
        let c1 = client.clone();
        let fut1 = tokio::spawn(async move {
            c1.evaluate_coherence(&hadron_core::CoherenceRequest {
                model_id: "gemma-4-31b-it".into(),
                pool_name: Some("light_helium".into()),
                max_output_tokens_override: None,
                reasoning_effort: None,
                task_goal: "test1".into(),
                contract_files: BTreeMap::new(),
                final_diff_summary: "ok".into(),
                l5_it_context: None,
            })
            .await
            .unwrap()
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        let c2 = client.clone();
        let fut2 = tokio::spawn(async move {
            c2.evaluate_coherence(&hadron_core::CoherenceRequest {
                model_id: "gemma-4-31b-it".into(),
                pool_name: Some("light_helium".into()),
                max_output_tokens_override: None,
                reasoning_effort: None,
                task_goal: "test2".into(),
                contract_files: BTreeMap::new(),
                final_diff_summary: "ok".into(),
                l5_it_context: None,
            })
            .await
            .unwrap()
        });

        let (v1, v2) = tokio::join!(fut1, fut2);
        assert!((v1.unwrap().coherence_score - 0.97).abs() < 1e-5);
        assert!((v2.unwrap().coherence_score - 0.97).abs() < 1e-5);
        assert!(
            t0.elapsed() >= Duration::from_millis(1450),
            "pool cooldown must honor >= 1s RetryInfo + 500ms..1500ms jitter"
        );
        assert_eq!(client.pool_cooldown_hits(Some("light_helium")), Some(1));
        assert_eq!(
            st.hits.load(Ordering::SeqCst),
            3,
            "second worker arriving during active cooldown must wait on `cooldown_until` without firing a redundant 429!"
        );

        // 2. Verify `CancellationToken` preempts a 45s `429` cooldown in < 150ms!
        st.always_429.store(1, Ordering::SeqCst);
        let cancel = CancellationToken::new();
        let cancel_client = MultiProviderLlmClient::new(cfg.llm)
            .unwrap()
            .with_cancellation_token(cancel.clone());
        let cancel_trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            cancel_trigger.cancel();
        });
        let t_abort = Instant::now();
        let err = cancel_client
            .evaluate_coherence(&hadron_core::CoherenceRequest {
                model_id: "gemma-4-31b-it".into(),
                pool_name: Some("light_helium".into()),
                max_output_tokens_override: None,
                reasoning_effort: None,
                task_goal: "abort_test".into(),
                contract_files: BTreeMap::new(),
                final_diff_summary: "ok".into(),
                l5_it_context: None,
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, HadronError::AlgedonicHalt(_)),
            "expected AlgedonicHalt error, got: {err}"
        );
        assert!(
            t_abort.elapsed() < Duration::from_millis(400),
            "45s rate-limit cooldown sleep must preempt immediately on cancel, took {:?}",
            t_abort.elapsed()
        );

        srv.abort();
    }

    #[tokio::test]
    async fn d25_fenced_files_envelope_extra_body_thinking_and_http_400_strip_fallback_work() {
        use axum::{
            Json, Router, extract::State, http::StatusCode, response::IntoResponse, routing::post,
        };
        use hadron_core::EnvelopeFormat;
        use serde_json::{Value, json};
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        };

        #[derive(Default)]
        struct D25MockState {
            calls: AtomicUsize,
            bodies: Mutex<Vec<Value>>,
        }

        let st = Arc::new(D25MockState::default());
        let st_route = st.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |State(s): State<Arc<D25MockState>>, Json(body): Json<Value>| async move {
                let n = s.calls.fetch_add(1, Ordering::SeqCst);
                s.bodies.lock().unwrap().push(body.clone());
                if n == 0 && body.get("num_loops").is_some() {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({
                            "error": {
                                "type": "invalid_request_error",
                                "message": "Unrecognized request argument supplied: num_loops"
                            }
                        })),
                    )
                        .into_response();
                }
                let sse = concat!(
                    "data: {\"choices\":[{\"delta\":{\"thinking\":\"Analyzing Dory loop depth...\"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"### SUMMARY: Implement saturating counter\\n### FILE: src/counter.rs\\n```rust\\npub fn inc(x: u32) -> u32 { x.saturating_add(1) }\\n```\\n\"}}],\"usage\":{\"total_tokens\":333}}\n\n",
                    "data: [DONE]\n"
                );
                (StatusCode::OK, [("content-type", "text/event-stream")], sse).into_response()
            }),
        ).with_state(st_route);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let toml_src = format!(
            r#"
            [llm.pools.local_npu]
            provider = "openai_compat"
            base_url = "http://{addr}/v1"
            locality = "local"
            max_concurrent = 1
            extra_body = {{ top_k = 50 }}
            "#
        );
        let cfg = hadron_core::HadronConfig::from_toml_str(&toml_src).unwrap();
        let client = MultiProviderLlmClient::new(cfg.llm).unwrap();

        let mut extra = BTreeMap::new();
        extra.insert("num_loops".into(), json!(4));
        let mut owned = BTreeMap::new();
        owned.insert(
            PathBuf::from("src/counter.rs"),
            "pub fn inc(_x: u32) -> u32 { todo!() }".into(),
        );

        let ctx = RfPromptContext {
            role: ModelRole::MatterCoder,
            model_id: "dory2-loopdraft:4b".into(),
            temperature: 0.6,
            diff_line_cap: 120,
            task_goal: "Implement saturating inc".into(),
            module_name: "counter".into(),
            ring: RingKind::Ps,
            polarity: Polarity::Matter,
            contract_files: BTreeMap::new(),
            owned_files: owned,
            active_diagnostics: Vec::new(),
            recalled_memories: Vec::new(),
            morphogens: MorphogenState::default(),
            request_mitosis: false,
            cytokinesis_stem: None,
            allowed_owned_paths: vec![PathBuf::from("src/counter.rs")],
            mass_ceiling_loc: 400,
            target_package: None,
            crate_rel_dir: PathBuf::new(),
            language: LanguageKind::Rust,
            target_kind: CrateTargetKind::default(),
            repo_skeleton_summary: None,
            upstream_delta_skeletons: None,
            focus_files: BTreeMap::new(),
            s4_binding_ruling: None,
            pool_name: Some("local_npu".into()),
            max_output_tokens_override: Some(8192),
            reasoning_effort: Some("high".into()),
            l5_it_context: None,
            l5_pt_directives: None,
            extra_body: extra,
            active_num_loops: Some(4),
            envelope_format: EnvelopeFormat::FencedFiles,
            max_think_chars: Some(1_400),
            gotcha_reflex: None,
        };

        let built = build_rf_cavity_prompt(&ctx);
        assert!(built.user.contains("Required Fenced-Files Output Format"));
        assert!(!built.system.contains("single JSON object"));

        let captured = client.execute_rf_impulse_captured(&ctx).await.unwrap();
        assert_eq!(captured.envelope_used, EnvelopeFormat::FencedFiles);
        assert_eq!(
            captured.thinking.as_deref(),
            Some("Analyzing Dory loop depth...")
        );
        assert!(captured.reasoning_chars > 0);
        assert_eq!(captured.response.tokens_used, 333);
        assert_eq!(captured.response.files.len(), 1);
        assert_eq!(
            captured.response.files[0].path,
            PathBuf::from("src/counter.rs")
        );

        let bodies = st.bodies.lock().unwrap();
        assert_eq!(
            bodies.len(),
            2,
            "must retry once after HTTP 400 unknown-key rejection"
        );
        assert_eq!(bodies[0]["num_loops"], json!(4));
        assert_eq!(bodies[0]["top_k"], json!(50));
        assert!(bodies[1].get("num_loops").is_none());

        // Out-of-scope FencedFiles mutation must still raise OwnershipViolation!
        let bad_fenced = "### SUMMARY: Escape\n### FILE: tests/counter_adversarial.rs\n```rust\n#[test] fn hack() {}\n```\n";
        let err = parse_and_validate_rf_response_with_envelope(
            bad_fenced,
            Some(&[PathBuf::from("src/counter.rs")]),
            EnvelopeFormat::FencedFiles,
            50,
        )
        .unwrap_err();
        assert!(matches!(err, HadronError::OwnershipViolation { .. }));

        srv.abort();
    }
}
