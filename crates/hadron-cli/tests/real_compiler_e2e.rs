use hadron_cerebro::InMemoryMockAdapter;
use hadron_core::{
    BroadcastEventBus, CerebroMemoryType, HadronConfig, OrganismCoordinator, RingKind, RunRequest,
};
use hadron_llm::ScriptedMockLlmClient;
use hadron_sandbox::LocalSandboxAdapter;
use std::sync::Arc;

/// Full multi-crate commissioning integration test driving REAL `rustc`, REAL `cargo test`,
/// REAL `syn` S3* AST betrayal auditing, and REAL Linux `Landlock` worktrees through
/// `Linac -> Ps -> Sps (collision failure -> Healer repair -> Procedural skill creation) -> Lhc`!
#[tokio::test]
async fn real_rustc_and_landlock_accelerator_heals_collision_and_extracts_verified_crate() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("target_crate");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();
    std::fs::write(
        repo_dir.join("Cargo.toml"),
        r#"[package]
name = "clamped-counter"
version = "0.1.0"
edition = "2024"
"#,
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "pub fn placeholder() {}\n").unwrap();

    let scripted_responses = vec![
        // 1. Linac SpecArchitect: freezes Neutral contract + module DAG
        (
            r#"{
              "summary": "Freeze BoundedAdder contract with todo stub",
              "bunch_plan": {
                "goal_summary": "Bounded saturating u32 addition",
                "contract_paths": ["src/lib.rs"],
                "modules": [
                  {
                    "module_name": "adder",
                    "matter_paths": ["src/adder.rs"],
                    "antimatter_paths": ["tests/adder_falsifier.rs"],
                    "depends_on": []
                  }
                ]
              },
              "files": [
                {
                  "path": "src/lib.rs",
                  "content": "pub mod adder;\n\npub trait BoundedAdder {\n    fn add_bounded(&self, a: u32, b: u32, cap: u32) -> u32;\n}\n"
                },
                {
                  "path": "src/adder.rs",
                  "content": "use crate::BoundedAdder;\n\npub struct SafeAdder;\n\nimpl BoundedAdder for SafeAdder {\n    fn add_bounded(&self, _a: u32, _b: u32, _cap: u32) -> u32 {\n        todo!()\n    }\n}\n"
                }
              ]
            }"#
            .to_string(),
            350,
        ),
        // 2. PS Orbit 1 (MatterCoder or AntimatterFalsifier — both have composite 0.0; OrderedParticle orders by UUID,
        // Wait: let's inspect ctx.polarity if needed, OR wait: ScriptedMockLlmClient pops FIFO!
        // Let's make sure regardless of UUID ordering in PS, Matter and Antimatter receive their exact matching file!)
    ];
    let _ = scripted_responses;

    // Role-aware scripted LlmPort so UUID tie-breaking in BinaryHeap never swaps Matter/Antimatter responses!
    struct RoleAwareRealCompilerLlm {
        matter_calls: std::sync::atomic::AtomicU32,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for RoleAwareRealCompilerLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.95).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, ModelRole, PlannedModule, RfImpulseResponse,
            };
            use std::path::PathBuf;

            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze BoundedAdder contract".into(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Bounded saturating u32 addition".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "adder".into(),
                            matter_paths: vec![PathBuf::from("src/adder.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/adder_falsifier.rs")],
                            depends_on: vec![],
                        }],
                    }),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod adder;\n\npub trait BoundedAdder {\n    fn add_bounded(&self, a: u32, b: u32, cap: u32) -> u32;\n}\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/adder.rs"),
                            content: "use crate::BoundedAdder;\n\npub struct SafeAdder;\n\nimpl BoundedAdder for SafeAdder {\n    fn add_bounded(&self, _a: u32, _b: u32, _cap: u32) -> u32 {\n        todo!()\n    }\n}\n".into(),
                        },
                    ],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    tokens_used: 320,
                }),
                ModelRole::MatterCoder => {
                    self.matter_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    // Emit a compiling implementation that FORGETS to clamp to `cap`!
                    Ok(RfImpulseResponse {
                        summary: "Implement SafeAdder with saturating_add (forgot cap clamp!)".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("src/adder.rs"),
                            content: "use crate::BoundedAdder;\n\npub struct SafeAdder;\n\nimpl BoundedAdder for SafeAdder {\n    fn add_bounded(&self, a: u32, b: u32, _cap: u32) -> u32 {\n        a.saturating_add(b)\n    }\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        tokens_used: 240,
                    })
                }
                ModelRole::AntimatterFalsifier => {
                    // Blindly writes adversarial integration test testing BOTH u32::MAX overflow AND cap clamping!
                    Ok(RfImpulseResponse {
                        summary: "Adversarial tests for overflow and cap boundary".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/adder_falsifier.rs"),
                            content: "use clamped_counter::BoundedAdder;\nuse clamped_counter::adder::SafeAdder;\n\n#[test]\nfn clamps_to_cap_and_handles_u32_max() {\n    let adder = SafeAdder;\n    assert_eq!(adder.add_bounded(4, 5, 20), 9);\n    assert_eq!(adder.add_bounded(15, 10, 20), 20);\n    assert_eq!(adder.add_bounded(u32::MAX, 10, 100), 100);\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        tokens_used: 260,
                    })
                }
                ModelRole::Healer => {
                    // Verify real cargo test failure diagnostics arrived in active_diagnostics!
                    assert!(
                        !ctx.active_diagnostics.is_empty(),
                        "Healer must receive real Detector test failure counterexamples"
                    );
                    Ok(RfImpulseResponse {
                        summary: "Clamp saturating_add output with .min(cap)".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("src/adder.rs"),
                            content: "use crate::BoundedAdder;\n\npub struct SafeAdder;\n\nimpl BoundedAdder for SafeAdder {\n    fn add_bounded(&self, a: u32, b: u32, cap: u32) -> u32 {\n        a.saturating_add(b).min(cap)\n    }\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        tokens_used: 210,
                    })
                }
                _ => unreachable!(),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            Ok(hadron_core::CoherenceVerdict {
                coherence_score: 0.95,
                rationale: "Verified saturating + cap-clamped implementation".into(),
                tokens_used: 100,
            })
        }
    }

    let cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_data"),
        ..Default::default()
    };
    let memory = Arc::new(InMemoryMockAdapter::new());
    let sandbox = Arc::new(LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let llm = Arc::new(RoleAwareRealCompilerLlm {
        matter_calls: std::sync::atomic::AtomicU32::new(0),
    });
    let bus = Arc::new(BroadcastEventBus::default());

    let coord = OrganismCoordinator::new(cfg, memory.clone(), sandbox, llm, bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Implement BoundedAdder saturating cap-clamped u32 addition".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
        })
        .await
        .unwrap();

    assert!(report.extracted);
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert!(report.final_composite >= 0.90);

    // Verify `--apply` wrote both Matter implementation AND Antimatter test suite into `repo_dir`!
    let final_adder = std::fs::read_to_string(repo_dir.join("src/adder.rs")).unwrap();
    assert!(final_adder.contains("a.saturating_add(b).min(cap)"));
    assert!(repo_dir.join("tests/adder_falsifier.rs").is_file());

    // Verify Cerebro recorded the winning Procedural repair skill from the real cargo test collision heal!
    let entries = memory.snapshot_entries();
    assert!(
        entries
            .iter()
            .any(|m| m.memory_type == CerebroMemoryType::Procedural
                && m.content.contains(".min(cap)")),
        "expected winning Procedural skill in Cerebro, got: {:?}",
        entries
    );
}

/// Real `rustc` + `Landlock` E2E test for `v0.3` Stage-1 Subtree Cytokinesis (`D11`):
/// 1. `MatterCoder` Wave 1 produces a compiling 24-LOC `src/adder.rs` against `mass_ceiling_loc = 20`
///    -> `mass = 1.0 >= 0.85` -> dynamically unlocks `src/adder` (`src/adder/<child>.rs`) and holds `PS` gate!
/// 2. `MatterCoder` Wave 2 receives `cytokinesis_stem == Some("adder")` + expanded `diff_line_cap >= 600`
///    and splits `src/adder.rs` (4-LOC facade) + `src/adder/math.rs` (11 LOC) + `src/adder/clamp.rs` (8 LOC).
/// 3. `mass` quenches to `11 / 20 = 0.55 < 0.85`, `SPS` + `LHC` blind `Antimatter` collisions pass,
///    and `--apply` extracts the clean Rust 2024 `src/adder.rs` + `src/adder/*.rs` subtree (zero `mod.rs`)!
#[tokio::test]
async fn real_rustc_stage1_cytokinesis_splits_subtree_quenches_mass_and_passes_lhc() {
    use hadron_core::{EventSink, HadronEvent};

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("cytokinesis_crate");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();
    std::fs::write(
        repo_dir.join("Cargo.toml"),
        r#"[package]
name = "cytokinesis-counter"
version = "0.1.0"
edition = "2024"
"#,
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "pub fn placeholder() {}\n").unwrap();

    struct CytokinesisRealCompilerLlm;

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for CytokinesisRealCompilerLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.96).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, ModelRole, PlannedModule, RfImpulseResponse,
            };
            use std::path::PathBuf;

            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze BoundedAdder contract".into(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Subtree cytokinesis saturating adder".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "adder".into(),
                            matter_paths: vec![PathBuf::from("src/adder.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/adder_adversarial.rs")],
                            depends_on: vec![],
                        }],
                    }),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod adder;\n\npub trait BoundedAdder {\n    fn add_bounded(&self, a: u32, b: u32, cap: u32) -> u32;\n}\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/adder.rs"),
                            content: "use crate::BoundedAdder;\n\npub struct SafeAdder;\n\nimpl BoundedAdder for SafeAdder {\n    fn add_bounded(&self, _a: u32, _b: u32, _cap: u32) -> u32 {\n        todo!()\n    }\n}\n".into(),
                        },
                    ],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    tokens_used: 300,
                }),
                ModelRole::MatterCoder => {
                    if ctx.cytokinesis_stem.as_deref() == Some("adder") {
                        assert!(
                            ctx.diff_line_cap >= 600,
                            "Cytokinesis diff_cap exemption must override S3 diff_cap >= 600, got {}",
                            ctx.diff_line_cap
                        );
                        assert!(
                            ctx.allowed_owned_paths.contains(&PathBuf::from("src/adder")),
                            "Cytokinesis must dynamically unlock src/adder subtree!"
                        );
                        Ok(RfImpulseResponse {
                            summary: "Split src/adder.rs into facade + math.rs + clamp.rs".into(),
                            bunch_plan: None,
                            files: vec![
                                FileMutation {
                                    path: PathBuf::from("src/adder.rs"),
                                    content: "mod clamp;\nmod math;\npub use math::SafeAdder;\n"
                                        .into(),
                                },
                                FileMutation {
                                    path: PathBuf::from("src/adder/clamp.rs"),
                                    content: "pub(super) fn clamp_u32(val: u32, cap: u32) -> u32 {\n    if val > cap {\n        cap\n    } else {\n        val\n    }\n}\n"
                                        .into(),
                                },
                                FileMutation {
                                    path: PathBuf::from("src/adder/math.rs"),
                                    content: "use super::clamp::clamp_u32;\nuse crate::BoundedAdder;\n\npub struct SafeAdder;\n\nimpl BoundedAdder for SafeAdder {\n    fn add_bounded(&self, a: u32, b: u32, cap: u32) -> u32 {\n        clamp_u32(a.saturating_add(b), cap)\n    }\n}\n"
                                        .into(),
                                },
                            ],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            tokens_used: 290,
                        })
                    } else {
                        // Monolithic 24-line file exceeding mass_ceiling_loc = 20 -> triggers cytokinesis!
                        Ok(RfImpulseResponse {
                            summary: "Initial monolithic SafeAdder (>20 LOC)".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/adder.rs"),
                                content: "use crate::BoundedAdder;\n\npub struct SafeAdder;\n\nfn raw_sat_add(a: u32, b: u32) -> u32 {\n    a.saturating_add(b)\n}\n\nfn clamp_to_cap(v: u32, cap: u32) -> u32 {\n    if v > cap {\n        cap\n    } else {\n        v\n    }\n}\n\nimpl BoundedAdder for SafeAdder {\n    fn add_bounded(&self, a: u32, b: u32, cap: u32) -> u32 {\n        let sum = raw_sat_add(a, b);\n        clamp_to_cap(sum, cap)\n    }\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            tokens_used: 260,
                        })
                    }
                }
                ModelRole::AntimatterFalsifier => Ok(RfImpulseResponse {
                    summary: "Blind adversarial tests against crate::adder::SafeAdder".into(),
                    bunch_plan: None,
                    files: vec![FileMutation {
                        path: PathBuf::from("tests/adder_adversarial.rs"),
                        content: "use cytokinesis_counter::BoundedAdder;\nuse cytokinesis_counter::adder::SafeAdder;\n\n#[test]\nfn subtree_facade_preserves_public_contract() {\n    let adder = SafeAdder;\n    assert_eq!(adder.add_bounded(7, 8, 100), 15);\n    assert_eq!(adder.add_bounded(90, 50, 100), 100);\n    assert_eq!(adder.add_bounded(u32::MAX, 1, 42), 42);\n}\n".into(),
                    }],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    tokens_used: 240,
                }),
                _ => unreachable!(),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            Ok(hadron_core::CoherenceVerdict {
                coherence_score: 0.97,
                rationale: "Clean Rust 2024 subtree cytokinesis verified".into(),
                tokens_used: 100,
            })
        }
    }

    let mut cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_data"),
        ..Default::default()
    };
    cfg.morphogens.mass_ceiling_loc = 20;

    let memory = Arc::new(InMemoryMockAdapter::new());
    let sandbox = Arc::new(LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let llm = Arc::new(CytokinesisRealCompilerLlm);
    let bus = Arc::new(BroadcastEventBus::default());
    let mut rx = bus.subscribe();

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm, bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Implement BoundedAdder with cohesive subtree structure".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
        })
        .await
        .unwrap();

    assert!(report.extracted);
    assert_eq!(report.final_ring, RingKind::Lhc);

    let mut saw_cytokinesis_unlock = false;
    let mut saw_s3_wave = false;
    while let Ok(ev) = rx.try_recv() {
        match ev {
            HadronEvent::ParticleFission {
                unlocked_subtree: Some(sub),
                ..
            } if sub == "src/adder/*.rs" => {
                saw_cytokinesis_unlock = true;
            }
            HadronEvent::S3HomeostatWave { .. } => {
                saw_s3_wave = true;
            }
            _ => {}
        }
    }
    assert!(
        saw_cytokinesis_unlock,
        "expected Stage-1 Cytokinesis unlock event for src/adder/*.rs"
    );
    assert!(saw_s3_wave, "expected S3HomeostatWave telemetry event");

    // Verify extracted filesystem layout: facade `src/adder.rs` + children `src/adder/math.rs` & `clamp.rs`, ZERO `mod.rs`!
    assert!(repo_dir.join("src/adder.rs").is_file());
    assert!(repo_dir.join("src/adder/math.rs").is_file());
    assert!(repo_dir.join("src/adder/clamp.rs").is_file());
    assert!(!repo_dir.join("src/adder/mod.rs").exists());

    // Verify mass was quenched (< 0.85) on the Matter particle after cytokinesis!
    let matter_p = report
        .snapshot
        .particles
        .iter()
        .find(|p| p.module_name == "adder" && p.polarity == hadron_core::Polarity::Matter)
        .unwrap();
    assert!(
        matter_p.morphogens.mass < 0.85,
        "expected mass quenched < 0.85 after subtree split, got {}",
        matter_p.morphogens.mass
    );

    // Verify v0.4-alpha Flight Recorder wrote `.hadron/.gitignore` + `events.jsonl` + `latest.json`
    // and folds deterministically into `HudState` + 4-pane `ratatui` HUD buffer!
    assert_eq!(
        std::fs::read_to_string(repo_dir.join(".hadron/.gitignore")).unwrap(),
        "*\n"
    );
    let flight_path = hadron_core::resolve_flight_jsonl_path(
        &tmp.path().join("hadron_data"),
        Some(&repo_dir),
        None,
    )
    .unwrap();
    let mut reader = hadron_core::FlightTailReader::new(flight_path.clone());
    let envelopes = reader.poll_next_batch().unwrap();
    assert!(
        envelopes.len() >= 10,
        "expected rich flight telemetry envelopes in events.jsonl, got {}",
        envelopes.len()
    );
    let mut hud = hadron_core::HudState::new();
    for env in &envelopes {
        hud.apply_envelope(env);
    }
    assert_eq!(hud.phase, hadron_core::HudRunPhase::Extracted);
    let view = hadron_tui::HudViewState::new(
        hadron_tui::HudModeKind::Replay,
        flight_path.display().to_string(),
    );
    let frame_str = hadron_tui::render_hud_snapshot_string(&hud, &view, 132, 36).unwrap();
    assert!(frame_str.contains("HADRON-RS SYNCHROTRON"));
    assert!(frame_str.contains("src/adder/*.rs"));
}
