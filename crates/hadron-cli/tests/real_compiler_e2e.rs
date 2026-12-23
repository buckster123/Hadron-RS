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
                    contract_compliant: false,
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
                        contract_compliant: false,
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
                        contract_compliant: false,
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
                        contract_compliant: false,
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
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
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
                    contract_compliant: false,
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
                            contract_compliant: false,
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
                            contract_compliant: false,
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
                    contract_compliant: false,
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
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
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

/// Real `rustc` + `Landlock` E2E verification for `v0.4-rc` (`D14` / `DISPATCH #005` Pillar 3):
/// 1. Stage-1 Cytokinesis splits `src/engine.rs` into `src/engine/{clamp,norm,scale}.rs` (3 children,
///    `aggregate_loc >= 2 * mass_ceiling_loc`).
/// 2. Stage-2 Inter-Particle Fission freezes `src/engine.rs` + `syn`-extracted `pub`/`pub(super)`
///    signatures into `Bunch.sub_contracts`, transitions parent `engine` to `ParticleStatus::Fissioned`,
///    and spawns 3 child `Particle`s (`engine::clamp`, `engine::norm`, `engine::scale`).
/// 3. Concurrent `PS` wave (`permits >= 2`) runs `engine::scale` (which intentionally emits a broken
///    type error `K = 0.00`!) simultaneously alongside `engine::clamp` (`K = 1.00`) over isolated
///    `Last-Known-Good` (`LKG`) scratch overlays — proving `engine::scale`'s error does NOT poison
///    `engine::clamp`'s concurrent `cargo check`, and `engine::scale` self-heals from `pending_draft`!
/// 4. `SPS` catches a runtime panic inside `src/engine/clamp.rs`, surgically quarantines ONLY
///    `engine::clamp` (leaving `engine::norm` and `engine::scale` untouched!), heals via `SubContract`,
///    and extracts at `LHC` with `FISS` + `EXTR` HUD badges!
#[tokio::test]
async fn real_rustc_stage2_fission_freezes_subcontract_isolates_concurrent_lkg_draft_and_heals_child_in_sps()
 {
    use hadron_core::{ParticleStatus, Polarity};
    use std::sync::atomic::{AtomicU32, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("stage2_fission_crate");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();
    std::fs::write(
        repo_dir.join("Cargo.toml"),
        r#"[package]
name = "stage2-engine"
version = "0.1.0"
edition = "2024"
"#,
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "pub fn placeholder() {}\n").unwrap();

    struct Stage2FissionLlm {
        scale_child_calls: AtomicU32,
        sps_healer_calls: AtomicU32,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for Stage2FissionLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.98).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, ModelRole, PlannedModule, RfImpulseResponse,
            };
            use std::path::PathBuf;

            // Layer-1/3 Blindness check: Antimatter must NEVER receive SubContract entries!
            if ctx.polarity == Polarity::Antimatter {
                assert!(
                    !ctx.contract_files
                        .keys()
                        .any(|k| k.to_string_lossy().contains("SUBCONTRACT")),
                    "SubContract signatures leaked into Antimatter prompt!"
                );
            }

            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze SignalEngine contract".into(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "3-stage signal pipeline".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "engine".into(),
                            matter_paths: vec![PathBuf::from("src/engine.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/engine_adversarial.rs")],
                            depends_on: vec![],
                        }],
                    }),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod engine;\n\npub trait SignalEngine {\n    fn process(&self, val: u32, factor: u32, cap: u32) -> u32;\n}\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/engine.rs"),
                            content: "use crate::SignalEngine;\n\npub struct Pipeline;\n\nimpl SignalEngine for Pipeline {\n    fn process(&self, _val: u32, _factor: u32, _cap: u32) -> u32 {\n        todo!()\n    }\n}\n".into(),
                        },
                    ],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 280,
                }),
                ModelRole::MatterCoder => {
                    if ctx.module_name == "engine" {
                        if ctx.cytokinesis_stem.as_deref() == Some("engine") {
                            // Stage-1 split into facade + 3 child files totaling >= 2 * 16 = 32 LOC,
                            // where `scale.rs` (15 LOC) and `clamp.rs` (15 LOC) have mass >= 0.85
                            // while `norm.rs` (6 LOC) is already lean (< 0.85)!
                            Ok(RfImpulseResponse {
                                summary: "Split src/engine.rs into norm, scale, and clamp children"
                                    .into(),
                                bunch_plan: None,
                                files: vec![
                                    FileMutation {
                                        path: PathBuf::from("src/engine.rs"),
                                        content: "mod clamp;\nmod norm;\nmod scale;\npub use clamp::Pipeline;\n"
                                            .into(),
                                    },
                                    FileMutation {
                                        path: PathBuf::from("src/engine/norm.rs"),
                                        content: "pub(super) fn normalize_input(v: u32) -> u32 {\n    if v == 0 {\n        0\n    } else {\n        v\n    }\n}\n"
                                            .into(),
                                    },
                                    FileMutation {
                                        path: PathBuf::from("src/engine/scale.rs"),
                                        content: "use super::norm::normalize_input;\n\nfn step_a(x: u32) -> u32 {\n    x\n}\n\nfn step_b(x: u32) -> u32 {\n    x\n}\n\nfn step_c(x: u32) -> u32 {\n    x\n}\n\npub(super) fn scale_signal(v: u32, factor: u32) -> u32 {\n    let clean = normalize_input(v);\n    let a = step_a(clean);\n    let b = step_b(a);\n    let c = step_c(b);\n    c.saturating_mul(factor)\n}\n"
                                            .into(),
                                    },
                                    FileMutation {
                                        path: PathBuf::from("src/engine/clamp.rs"),
                                        content: "use super::scale::scale_signal;\nuse crate::SignalEngine;\n\npub struct Pipeline;\n\nfn pre_cap(c: u32) -> u32 {\n    c\n}\n\nfn post_cap(v: u32, lim: u32) -> u32 {\n    v.min(lim)\n}\n\nimpl SignalEngine for Pipeline {\n    fn process(&self, val: u32, factor: u32, cap: u32) -> u32 {\n        let scaled = scale_signal(val, factor);\n        let lim = pre_cap(cap);\n        post_cap(scaled, lim)\n    }\n}\n"
                                            .into(),
                                    },
                                ],
                                delete_files: vec![],
                                applied_skill_id: None,
                                contract_amendment_requested: None,
                                contract_compliant: false,
                                tokens_used: 340,
                            })
                        } else {
                            // Wave 1: monolithic 20-LOC file > mass_ceiling_loc (16) -> unlocks Stage-1!
                            Ok(RfImpulseResponse {
                                summary: "Initial monolithic Pipeline (>16 LOC)".into(),
                                bunch_plan: None,
                                files: vec![FileMutation {
                                    path: PathBuf::from("src/engine.rs"),
                                    content: "use crate::SignalEngine;\n\npub struct Pipeline;\n\nfn norm(v: u32) -> u32 {\n    v\n}\n\nfn scale(v: u32, f: u32) -> u32 {\n    norm(v).saturating_mul(f)\n}\n\nfn clamp(v: u32, c: u32) -> u32 {\n    if v > c {\n        c\n    } else {\n        v\n    }\n}\n\nimpl SignalEngine for Pipeline {\n    fn process(&self, val: u32, factor: u32, cap: u32) -> u32 {\n        clamp(scale(val, factor), cap)\n    }\n}\n".into(),
                                }],
                                delete_files: vec![],
                                applied_skill_id: None,
                                contract_amendment_requested: None,
                                contract_compliant: false,
                                tokens_used: 260,
                            })
                        }
                    } else if ctx.module_name == "engine::scale" {
                        // Verify SubContract was injected into child Matter particle!
                        assert!(
                            ctx.contract_files.contains_key(std::path::Path::new("src/engine.rs")),
                            "Stage-2 child must see frozen src/engine.rs anchor in contract_files"
                        );
                        assert!(
                            ctx.contract_files
                                .keys()
                                .any(|k| k.to_string_lossy().contains("SIBLING SUBCONTRACT SIGNATURES")),
                            "Stage-2 child must see sibling SubContract signature stubs"
                        );

                        let attempt = self.scale_child_calls.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            // Wave 3: Intentionally emit a broken Rust type error concurrently with `engine::clamp`!
                            Ok(RfImpulseResponse {
                                summary: "Broken draft in engine::scale (testing LKG isolation)".into(),
                                bunch_plan: None,
                                files: vec![FileMutation {
                                    path: PathBuf::from("src/engine/scale.rs"),
                                    content: "pub(super) fn scale_signal(_v: u32, _factor: u32) -> u32 {\n    \"BROKEN_SCALE_DRAFT_TYPE_MISMATCH\"\n}\n".into(),
                                }],
                                delete_files: vec![],
                                applied_skill_id: None,
                                contract_amendment_requested: None,
                                contract_compliant: false,
                                tokens_used: 120,
                            })
                        } else {
                            // Wave 4: Verify `pending_draft` preserved our exact broken draft text!
                            let draft_seen = &ctx.owned_files[std::path::Path::new("src/engine/scale.rs")];
                            assert!(
                                draft_seen.contains("BROKEN_SCALE_DRAFT_TYPE_MISMATCH"),
                                "Particle::pending_draft must preserve K=0.0 draft for next self-heal orbit, got: {draft_seen}"
                            );
                            Ok(RfImpulseResponse {
                                summary: "Compacted clean engine::scale preserving pub(super) signature".into(),
                                bunch_plan: None,
                                files: vec![FileMutation {
                                    path: PathBuf::from("src/engine/scale.rs"),
                                    content: "use super::norm::normalize_input;\n\npub(super) fn scale_signal(v: u32, factor: u32) -> u32 {\n    normalize_input(v).saturating_mul(factor)\n}\n".into(),
                                }],
                                delete_files: vec![],
                                applied_skill_id: None,
                                contract_amendment_requested: None,
                                contract_compliant: false,
                                tokens_used: 130,
                            })
                        }
                    } else if ctx.module_name == "engine::clamp" {
                        // Runs CONCURRENTLY in Wave 3 alongside broken `engine::scale`!
                        // Compiles cleanly (`K == 1.00`) despite sibling's broken draft, while carrying
                        // a runtime `cap == 0` panic inside `src/engine/clamp.rs` so SPS tests child-level quarantine!
                        Ok(RfImpulseResponse {
                            summary: "Compacted engine::clamp (with subtle zero-cap panic for SPS)".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/engine/clamp.rs"),
                                content: "use super::scale::scale_signal;\nuse crate::SignalEngine;\n\npub struct Pipeline;\n\nimpl SignalEngine for Pipeline {\n    fn process(&self, val: u32, factor: u32, cap: u32) -> u32 {\n        assert!(cap > 0, \"zero cap edge bug in clamp.rs\");\n        scale_signal(val, factor).min(cap)\n    }\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 140,
                        })
                    } else {
                        panic!("Unexpected MatterCoder call on module `{}`", ctx.module_name);
                    }
                }
                ModelRole::AntimatterFalsifier => Ok(RfImpulseResponse {
                    summary: "Adversarial tests including cap == 0 edge case".into(),
                    bunch_plan: None,
                    files: vec![FileMutation {
                        path: PathBuf::from("tests/engine_adversarial.rs"),
                        content: "use stage2_engine::SignalEngine;\nuse stage2_engine::engine::Pipeline;\n\n#[test]\nfn handles_scaling_saturation_and_zero_cap() {\n    let p = Pipeline;\n    assert_eq!(p.process(6, 7, 100), 42);\n    assert_eq!(p.process(50, 10, 100), 100);\n    assert_eq!(p.process(10, 5, 0), 0);\n}\n".into(),
                    }],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 210,
                }),
                ModelRole::Healer => {
                    self.sps_healer_calls.fetch_add(1, Ordering::SeqCst);
                    // Surgical child attribution: ONLY `engine::clamp` owns `src/engine/clamp.rs` where panic fired!
                    assert_eq!(
                        ctx.module_name, "engine::clamp",
                        "SPS Healer must surgically target ONLY `engine::clamp`, got `{}`",
                        ctx.module_name
                    );
                    assert!(
                        ctx.contract_files.contains_key(std::path::Path::new("src/engine.rs")),
                        "SPS Healer on Stage-2 child must also receive frozen SubContract"
                    );
                    Ok(RfImpulseResponse {
                        summary: "Remove bogus cap > 0 assert so cap == 0 clamps cleanly to 0".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("src/engine/clamp.rs"),
                            content: "use super::scale::scale_signal;\nuse crate::SignalEngine;\n\npub struct Pipeline;\n\nimpl SignalEngine for Pipeline {\n    fn process(&self, val: u32, factor: u32, cap: u32) -> u32 {\n        scale_signal(val, factor).min(cap)\n    }\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 150,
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
                coherence_score: 0.98,
                rationale: "Stage-2 Fission + LKG overlay + child SPS heal verified".into(),
                tokens_used: 90,
            })
        }
    }

    let mut cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_data"),
        ..Default::default()
    };
    cfg.morphogens.mass_ceiling_loc = 16;

    let memory = Arc::new(InMemoryMockAdapter::new());
    let sandbox = Arc::new(LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let llm = Arc::new(Stage2FissionLlm {
        scale_child_calls: AtomicU32::new(0),
        sps_healer_calls: AtomicU32::new(0),
    });
    let bus = Arc::new(BroadcastEventBus::default());

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Implement SignalEngine 3-stage pipeline".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(report.extracted);
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert_eq!(
        llm.scale_child_calls.load(Ordering::SeqCst),
        2,
        "engine::scale should fail Wave 3 (isolated in pending_draft) and heal on Wave 4"
    );
    assert_eq!(
        llm.sps_healer_calls.load(Ordering::SeqCst),
        1,
        "SPS must wake ONLY `engine::clamp` once (zero bystander Healer calls)"
    );

    // Parent `engine` must have `ParticleStatus::Fissioned` with 3 children, and `Bunch.sub_contracts` len == 1
    let bunch = &report.snapshot.bunches[0];
    assert_eq!(bunch.sub_contracts.len(), 1);
    assert_eq!(bunch.sub_contracts[0].stem, "engine");
    assert_eq!(bunch.sub_contracts[0].child_signatures.len(), 3);

    let parent_p = report
        .snapshot
        .particles
        .iter()
        .find(|p| p.module_name == "engine" && p.polarity == Polarity::Matter)
        .unwrap();
    assert!(
        matches!(parent_p.status, ParticleStatus::Fissioned { ref children } if children.len() == 3)
    );

    for child_name in ["engine::clamp", "engine::norm", "engine::scale"] {
        let cp = report
            .snapshot
            .particles
            .iter()
            .find(|p| p.module_name == child_name)
            .unwrap();
        assert_eq!(cp.status, ParticleStatus::Extracted);
        assert_eq!(cp.parent_id, Some(parent_p.id));
    }

    // Verify Flight Recorder folds `FISS` badge on parent and `EXTR` on all 3 children!
    let flight_path = hadron_core::resolve_flight_jsonl_path(
        &tmp.path().join("hadron_data"),
        Some(&repo_dir),
        None,
    )
    .unwrap();
    let mut reader = hadron_core::FlightTailReader::new(flight_path.clone());
    let mut hud = hadron_core::HudState::new();
    for env in reader.poll_next_batch().unwrap() {
        hud.apply_envelope(&env);
    }
    let hud_parent = hud
        .particles
        .iter()
        .find(|p| p.module_name == "engine" && p.polarity == Polarity::Matter)
        .unwrap();
    assert_eq!(hud_parent.station_badge, "FISS");
    let hud_norm = hud
        .particles
        .iter()
        .find(|p| p.module_name == "engine::norm")
        .unwrap();
    assert_eq!(hud_norm.orbit, 0);
    assert!(hud_norm.loc > 0 && hud_norm.max_file_loc > 0);
    assert!(hud_norm.morphogens.mass > 0.0);
    assert!(
        hud_norm.composite > 0.95,
        "D15 ORB=0 Stage-2 child must display full verified LHC energy in HUD, got {}",
        hud_norm.composite
    );
    let view = hadron_tui::HudViewState::new(
        hadron_tui::HudModeKind::Replay,
        flight_path.display().to_string(),
    );
    let rendered = hadron_tui::render_hud_snapshot_string(&hud, &view, 140, 38).unwrap();
    assert!(rendered.contains("FISS") && rendered.contains("engine::clamp"));
}

#[tokio::test]
async fn real_rustc_rfq_brownfield_multi_crate_workspace_guards_ambient_symbols_and_extracts_delta_slice()
 {
    use hadron_core::Polarity;
    use std::path::{Path, PathBuf};
    use std::process::Command as StdCommand;
    use std::sync::atomic::{AtomicU32, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let ws_dir = tmp.path().join("brownfield_ws");
    std::fs::create_dir_all(ws_dir.join("crates/core-math/src")).unwrap();
    std::fs::create_dir_all(ws_dir.join("crates/dashboard-ui/src")).unwrap();
    std::fs::create_dir_all(ws_dir.join("crates/dashboard-ui/tests")).unwrap();

    std::fs::write(
        ws_dir.join("Cargo.toml"),
        r#"[workspace]
resolver = "2"
members = ["crates/core-math", "crates/dashboard-ui"]
"#,
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/core-math/Cargo.toml"),
        r#"[package]
name = "core-math"
version = "0.1.0"
edition = "2024"
"#,
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/core-math/src/lib.rs"),
        "pub fn clamp_u64(v: u64, hi: u64) -> u64 {\n    v.min(hi)\n}\n",
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/dashboard-ui/Cargo.toml"),
        r#"[package]
name = "dashboard-ui"
version = "0.1.0"
edition = "2024"

[dependencies]
core-math = { path = "../core-math" }
"#,
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/dashboard-ui/src/lib.rs"),
        "pub mod gauge;\n\npub fn render_title() -> &'static str {\n    \"HADRON-HUD\"\n}\n",
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/dashboard-ui/src/gauge.rs"),
        "use core_math::clamp_u64;\n\npub struct BarGauge {\n    pub cap: u64,\n}\n\nimpl BarGauge {\n    pub fn level(&self, raw: u64) -> u64 {\n        clamp_u64(raw, self.cap)\n    }\n}\n",
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/dashboard-ui/tests/existing_regression.rs"),
        "use dashboard_ui::gauge::BarGauge;\nuse dashboard_ui::render_title;\n\n#[test]\nfn head_baseline_title_and_gauge_stay_green() {\n    assert_eq!(render_title(), \"HADRON-HUD\");\n    let g = BarGauge { cap: 10 };\n    assert_eq!(g.level(25), 10);\n}\n",
    )
    .unwrap();

    // Commit `HEAD` so `git worktree` + delta-only `apply_git_delta_only` run for real!
    assert!(
        StdCommand::new("git")
            .arg("init")
            .current_dir(&ws_dir)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        StdCommand::new("git")
            .args(["add", "-A"])
            .current_dir(&ws_dir)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        StdCommand::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-m",
                "init brownfield workspace",
            ])
            .current_dir(&ws_dir)
            .status()
            .unwrap()
            .success()
    );

    let core_math_mtime_before = std::fs::metadata(ws_dir.join("crates/core-math/src/lib.rs"))
        .unwrap()
        .modified()
        .unwrap();

    struct BrownfieldLlm {
        linac_calls: AtomicU32,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for BrownfieldLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.98).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, ModelRole, PlannedModule, RfImpulseResponse,
            };

            if ctx.polarity == Polarity::Antimatter {
                assert!(
                    ctx.focus_files.is_empty(),
                    "Brownfield focus_files must never leak into Antimatter prompt!"
                );
            }

            match ctx.role {
                ModelRole::SpecArchitect => {
                    let call = self.linac_calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(ctx.target_package.as_deref(), Some("dashboard-ui"));
                    assert!(
                        ctx.repo_skeleton_summary
                            .as_deref()
                            .unwrap_or("")
                            .contains("BarGauge"),
                        "RFQ RepoSkeleton must include existing `BarGauge` signature!"
                    );
                    assert!(
                        ctx.focus_files
                            .contains_key(Path::new("crates/dashboard-ui/src/gauge.rs")),
                        "RFQ BM25 ranking must hydrate `gauge.rs` as focus file"
                    );

                    if call == 0 {
                        // Orbit 1: Intentionally delete pre-existing `pub fn render_title` from `lib.rs`!
                        // `S3*` `AmbientSymbolDeletion` MUST block Linac extraction even though it compiles!
                        Ok(RfImpulseResponse {
                            summary: "Bad brownfield contract deleting render_title".into(),
                            bunch_plan: Some(BunchPlan {
                                goal_summary: "Sparkline slice".into(),
                                contract_paths: vec![PathBuf::from(
                                    "crates/dashboard-ui/src/lib.rs",
                                )],
                                modules: vec![PlannedModule {
                                    module_name: "spark".into(),
                                    matter_paths: vec![PathBuf::from(
                                        "crates/dashboard-ui/src/spark.rs",
                                    )],
                                    antimatter_paths: vec![PathBuf::from(
                                        "crates/dashboard-ui/tests/spark_adversarial.rs",
                                    )],
                                    depends_on: vec![],
                                }],
                            }),
                            files: vec![
                                FileMutation {
                                    path: PathBuf::from("crates/dashboard-ui/src/lib.rs"),
                                    content: "pub mod gauge;\npub mod spark;\n".into(),
                                },
                                FileMutation {
                                    path: PathBuf::from("crates/dashboard-ui/src/spark.rs"),
                                    content: "pub fn render_spark(_vals: &[u64], _cap: u64) -> Vec<u64> {\n    todo!()\n}\n".into(),
                                },
                            ],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 200,
                        })
                    } else {
                        // Orbit 2: Verify `AmbientSymbolDeletion` betrayal diagnostic arrived!
                        assert!(
                            ctx.active_diagnostics.iter().any(|d| {
                                d.code.as_deref() == Some("S3_STAR_BETRAYAL")
                                    && d.message.contains("render_title")
                            }),
                            "Expected AmbientSymbolDeletion diagnostic on render_title, got: {:?}",
                            ctx.active_diagnostics
                        );
                        Ok(RfImpulseResponse {
                            summary: "Preserve all HEAD exports and add additive `spark` slice"
                                .into(),
                            bunch_plan: Some(BunchPlan {
                                goal_summary: "Sparkline slice".into(),
                                contract_paths: vec![PathBuf::from("src/lib.rs")],
                                modules: vec![PlannedModule {
                                    module_name: "spark".into(),
                                    // Deliberately emit crate-relative `src/spark.rs` to test auto-normalization!
                                    matter_paths: vec![PathBuf::from("src/spark.rs")],
                                    antimatter_paths: vec![PathBuf::from(
                                        "tests/spark_adversarial.rs",
                                    )],
                                    depends_on: vec![],
                                }],
                            }),
                            files: vec![
                                FileMutation {
                                    path: PathBuf::from("src/lib.rs"),
                                    content: "pub mod gauge;\npub mod spark;\n\npub fn render_title() -> &'static str {\n    \"HADRON-HUD\"\n}\n".into(),
                                },
                                FileMutation {
                                    path: PathBuf::from("src/spark.rs"),
                                    content: "pub fn render_spark(_vals: &[u64], _cap: u64) -> Vec<u64> {\n    todo!()\n}\n".into(),
                                },
                            ],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 240,
                        })
                    }
                }
                ModelRole::MatterCoder => Ok(RfImpulseResponse {
                    summary: "Implement render_spark using sibling BarGauge".into(),
                    bunch_plan: None,
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/dashboard-ui/src/spark.rs"),
                        content: "use crate::gauge::BarGauge;\n\npub fn render_spark(vals: &[u64], cap: u64) -> Vec<u64> {\n    let g = BarGauge { cap };\n    vals.iter().map(|&v| g.level(v)).collect()\n}\n".into(),
                    }],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 180,
                }),
                ModelRole::AntimatterFalsifier => Ok(RfImpulseResponse {
                    summary: "Adversarial tests for render_spark clamping".into(),
                    bunch_plan: None,
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/dashboard-ui/tests/spark_adversarial.rs"),
                        content: "use dashboard_ui::spark::render_spark;\n\n#[test]\nfn clamps_series_against_cap_and_handles_empty() {\n    assert_eq!(render_spark(&[], 10), Vec::<u64>::new());\n    assert_eq!(render_spark(&[3, 10, 99], 10), vec![3, 10, 10]);\n}\n".into(),
                    }],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 170,
                }),
                _ => unreachable!("Unexpected role {:?}", ctx.role),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            Ok(hadron_core::CoherenceVerdict {
                coherence_score: 0.99,
                rationale: "Brownfield additive slice preserved all HEAD symbols & workspace tests"
                    .into(),
                tokens_used: 80,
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
    let llm = Arc::new(BrownfieldLlm {
        linac_calls: AtomicU32::new(0),
    });
    let bus = Arc::new(BroadcastEventBus::default());

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Add render_spark helper alongside BarGauge level clamping".into(),
            workspace_path: ws_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: Some("dashboard-ui".into()),
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(report.extracted);
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert_eq!(
        llm.linac_calls.load(Ordering::SeqCst),
        2,
        "Linac Orbit 1 must be rejected by AmbientSymbolDeletion and heal on Orbit 2"
    );

    // Extracted delta files exist in `crates/dashboard-ui/` while sibling `crates/core-math/`
    // stayed 100% untouched (mtime identical)!
    assert!(ws_dir.join("crates/dashboard-ui/src/spark.rs").is_file());
    assert!(
        ws_dir
            .join("crates/dashboard-ui/tests/spark_adversarial.rs")
            .is_file()
    );
    let core_math_mtime_after = std::fs::metadata(ws_dir.join("crates/core-math/src/lib.rs"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(
        core_math_mtime_before, core_math_mtime_after,
        "Delta-only git extraction must never overwrite or restamp untouched sibling workspace crates!"
    );
}

#[tokio::test]
async fn real_rustc_system4_arbitrator_amends_deadlocked_contract_and_selectively_reconciles_only_affected_module()
 {
    use hadron_core::flight::FlightTailReader;
    use hadron_core::hud::HudState;
    use hadron_core::{Polarity, System4ArbitrationResponse, System4Request, System4Verdict};
    use std::path::{Path, PathBuf};
    use std::process::Command as StdCommand;
    use std::sync::atomic::{AtomicU32, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("s4_target_crate");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();

    std::fs::write(
        repo_dir.join("Cargo.toml"),
        r#"[package]
name = "s4-target-crate"
version = "0.1.0"
edition = "2024"
"#,
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "").unwrap();

    assert!(
        StdCommand::new("git")
            .arg("init")
            .current_dir(&repo_dir)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        StdCommand::new("git")
            .args(["add", "-A"])
            .current_dir(&repo_dir)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        StdCommand::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-m",
                "init crate",
            ])
            .current_dir(&repo_dir)
            .status()
            .unwrap()
            .success()
    );

    struct System4E2eLlm {
        logger_rf_calls: AtomicU32,
        vault_matter_ps_calls: AtomicU32,
        vault_anti_ps_calls: AtomicU32,
        s4_calls: AtomicU32,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for System4E2eLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.98).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, ModelRole, PlannedModule, RfImpulseResponse,
            };

            if ctx.module_name == "logger" {
                self.logger_rf_calls.fetch_add(1, Ordering::SeqCst);
            }

            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze epoch-1 contract with over-constrained single-byte decode_hex"
                        .into(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Hex payload vault + independent logger".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![
                            PlannedModule {
                                module_name: "vault".into(),
                                matter_paths: vec![PathBuf::from("src/vault.rs")],
                                antimatter_paths: vec![PathBuf::from(
                                    "tests/vault_adversarial.rs",
                                )],
                                depends_on: vec![],
                            },
                            PlannedModule {
                                module_name: "logger".into(),
                                matter_paths: vec![PathBuf::from("src/logger.rs")],
                                antimatter_paths: vec![PathBuf::from(
                                    "tests/logger_adversarial.rs",
                                )],
                                depends_on: vec![],
                            },
                        ],
                    }),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod logger;\npub mod vault;\n\npub trait Vault {\n    fn decode_hex(&self, input: &str) -> Option<u8>;\n}\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/vault.rs"),
                            content: "pub struct HexVault;\n\nimpl crate::Vault for HexVault {\n    fn decode_hex(&self, _input: &str) -> Option<u8> {\n        todo!()\n    }\n}\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/logger.rs"),
                            content: "pub fn format_tag(_tag: &str) -> String {\n    todo!()\n}\n".into(),
                        },
                    ],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 240,
                }),
                ModelRole::MatterCoder if ctx.module_name == "logger" => Ok(RfImpulseResponse {
                    summary: "Implement independent logger::format_tag".into(),
                    bunch_plan: None,
                    files: vec![FileMutation {
                        path: PathBuf::from("src/logger.rs"),
                        content: "pub fn format_tag(tag: &str) -> String {\n    format!(\"[{}]\", tag.trim().to_ascii_uppercase())\n}\n".into(),
                    }],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 120,
                }),
                ModelRole::AntimatterFalsifier if ctx.module_name == "logger" => {
                    Ok(RfImpulseResponse {
                        summary: "Adversarial tests for independent logger".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/logger_adversarial.rs"),
                            content: "use s4_target_crate::logger::format_tag;\n\n#[test]\nfn formats_trimmed_uppercase_tag() {\n    assert_eq!(format_tag(\" s4 \"), \"[S4]\");\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 120,
                    })
                }
                ModelRole::MatterCoder if ctx.module_name == "vault" => {
                    let call = self.vault_matter_ps_calls.fetch_add(1, Ordering::SeqCst);
                    if call == 0 {
                        Ok(RfImpulseResponse {
                            summary: "Epoch-1 single-byte HexVault implementation".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/vault.rs"),
                                content: "// SECRET_MATTER_VAULT_IMPL_DO_NOT_LEAK\npub struct HexVault;\n\nimpl crate::Vault for HexVault {\n    fn decode_hex(&self, input: &str) -> Option<u8> {\n        if input.len() != 2 {\n            return None;\n        }\n        u8::from_str_radix(input, 16).ok()\n    }\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 160,
                        })
                    } else {
                        // Selective Epoch-2 PS reconciliation!
                        let ruling = ctx.s4_binding_ruling.as_deref().unwrap_or("");
                        assert!(
                            ruling.contains("epoch 2") && ruling.contains("amend_signatures"),
                            "Expected System 4 epoch-2 binding ruling banner, got: {ruling}"
                        );
                        let preserved_src = ctx
                            .owned_files
                            .get(Path::new("src/vault.rs"))
                            .expect("vault.rs must be hydrated in owned_files");
                        assert!(
                            preserved_src.contains("SECRET_MATTER_VAULT_IMPL_DO_NOT_LEAK"),
                            "pending_draft must preserve Matter's existing PS implementation across System 4 stub updates!"
                        );
                        Ok(RfImpulseResponse {
                            summary: "Adapt HexVault to epoch-2 Option<Vec<u8>> signature".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/vault.rs"),
                                content: "// SECRET_MATTER_VAULT_IMPL_DO_NOT_LEAK\npub struct HexVault;\n\nimpl crate::Vault for HexVault {\n    fn decode_hex(&self, input: &str) -> Option<Vec<u8>> {\n        if !input.len().is_multiple_of(2) {\n            return None;\n        }\n        (0..input.len())\n            .step_by(2)\n            .map(|i| u8::from_str_radix(&input[i..i + 2], 16).ok())\n            .collect()\n    }\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 180,
                        })
                    }
                }
                ModelRole::AntimatterFalsifier if ctx.module_name == "vault" => {
                    let call = self.vault_anti_ps_calls.fetch_add(1, Ordering::SeqCst);
                    if call == 0 {
                        Ok(RfImpulseResponse {
                            summary: "Adversarial multi-byte hex test per user task".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("tests/vault_adversarial.rs"),
                                content: "// SECRET_ANTIMATTER_TEST_BODY_DO_NOT_LEAK\nuse s4_target_crate::Vault;\nuse s4_target_crate::vault::HexVault;\n\n#[test]\nfn decodes_multi_byte_hex_payload() {\n    let v = HexVault;\n    assert!(v.decode_hex(\"cafe\").is_some(), \"multi-byte hex payload must decode\");\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 150,
                        })
                    } else {
                        Ok(RfImpulseResponse {
                            summary: "Adapt multi-byte hex assertion to epoch-2 Vec<u8> contract"
                                .into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("tests/vault_adversarial.rs"),
                                content: "// SECRET_ANTIMATTER_TEST_BODY_DO_NOT_LEAK\nuse s4_target_crate::Vault;\nuse s4_target_crate::vault::HexVault;\n\n#[test]\nfn decodes_multi_byte_hex_payload() {\n    let v = HexVault;\n    assert_eq!(v.decode_hex(\"cafe\"), Some(vec![0xca, 0xfe]));\n    assert_eq!(v.decode_hex(\"abc\"), None);\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 160,
                        })
                    }
                }
                ModelRole::Healer if ctx.polarity == Polarity::Matter => Ok(RfImpulseResponse {
                    summary: "Matter complies with Option<u8>; petitioning System 4".into(),
                    bunch_plan: None,
                    files: vec![],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: Some(
                        "Vault::decode_hex: Single `u8` cannot hold multi-byte payload ```rust\nfn leak() { SECRET_MATTER_FENCED_CODE(); }\n```"
                            .into(),
                    ),
                    contract_compliant: false,
                    tokens_used: 100,
                }),
                ModelRole::Healer if ctx.polarity == Polarity::Antimatter => Ok(RfImpulseResponse {
                    summary: "Antimatter test reflects user multi-byte spec; petitioning System 4"
                        .into(),
                    bunch_plan: None,
                    files: vec![],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: Some(
                        "Vault::decode_hex: User spec demands multi-byte hex payloads { SECRET_ANTI_BRACE_CODE(); }"
                            .into(),
                    ),
                    contract_compliant: false,
                    tokens_used: 100,
                }),
                _ => unreachable!(
                    "Unexpected role {:?} on module {}",
                    ctx.role, ctx.module_name
                ),
            }
        }

        async fn arbitrate_system4(
            &self,
            req: &System4Request,
        ) -> hadron_core::Result<System4ArbitrationResponse> {
            self.s4_calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(req.contract_epoch, 1);

            // D3 Anti-Laundering Firewall assertions:
            // 1. Zero Matter implementation or Antimatter test bodies in `contract_files`!
            for (path, body) in &req.contract_files {
                assert!(
                    !body.contains("SECRET_MATTER_VAULT_IMPL_DO_NOT_LEAK"),
                    "D3 VIOLATION: Matter implementation leaked into System4Request via {}",
                    path.display()
                );
                assert!(
                    !body.contains("SECRET_ANTIMATTER_TEST_BODY_DO_NOT_LEAK"),
                    "D3 VIOLATION: Antimatter test body leaked into System4Request via {}",
                    path.display()
                );
            }
            // 2. Fenced and braced code blocks were stripped from both petitions!
            let mp = req
                .matter_petition
                .as_ref()
                .expect("Matter petition must be present");
            let ap = req
                .antimatter_petition
                .as_ref()
                .expect("Antimatter petition must be present");
            assert!(!mp.rationale.contains("SECRET_MATTER_FENCED_CODE"));
            assert!(!ap.rationale.contains("SECRET_ANTI_BRACE_CODE"));

            Ok(System4ArbitrationResponse {
                verdict: System4Verdict::AmendSignatures {
                    mutated_symbols: vec!["Vault".to_string()],
                    rationale:
                        "Widened `Vault::decode_hex` return type from `Option<u8>` to `Option<Vec<u8>>` to satisfy multi-byte hex specification."
                            .to_string(),
                    updated_contract_files: vec![
                        hadron_core::FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod logger;\npub mod vault;\n\npub trait Vault {\n    fn decode_hex(&self, input: &str) -> Option<Vec<u8>>;\n}\n".into(),
                        },
                        hadron_core::FileMutation {
                            path: PathBuf::from("src/vault.rs"),
                            content: "pub struct HexVault;\n\nimpl crate::Vault for HexVault {\n    fn decode_hex(&self, _input: &str) -> Option<Vec<u8>> {\n        todo!()\n    }\n}\n".into(),
                        },
                    ],
                },
                tokens_used: 210,
            })
        }

        async fn evaluate_coherence(
            &self,
            _req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            Ok(hadron_core::CoherenceVerdict {
                coherence_score: 0.98,
                rationale: "Epoch-2 multi-byte HexVault and independent logger pass all tests"
                    .into(),
                tokens_used: 90,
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
    let llm = Arc::new(System4E2eLlm {
        logger_rf_calls: AtomicU32::new(0),
        vault_matter_ps_calls: AtomicU32::new(0),
        vault_anti_ps_calls: AtomicU32::new(0),
        s4_calls: AtomicU32::new(0),
    });
    let bus = Arc::new(BroadcastEventBus::default());

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Build a multi-byte hex payload Vault and an independent audit Logger".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(report.extracted, "System 4 amended run must extract at LHC");
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert_eq!(llm.s4_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        llm.logger_rf_calls.load(Ordering::SeqCst),
        2,
        "Unaffected `logger` (1 Matter + 1 Antimatter in initial PS) must stay phase-locked with ZERO extra RF calls during System 4 reconciliation!"
    );
    assert_eq!(llm.vault_matter_ps_calls.load(Ordering::SeqCst), 2);
    assert_eq!(llm.vault_anti_ps_calls.load(Ordering::SeqCst), 2);

    let bunch_snap = &report.snapshot.bunches[0];
    assert_eq!(bunch_snap.contract_epoch, 2);
    assert_eq!(bunch_snap.s4_amendments_used, 1);

    // Fold recorded JSONL flight log through `HudState` and verify `[S4 · epoch 2 · amend_signatures]`
    let ev_path = repo_dir
        .join(".hadron/runs")
        .join(report.run_id.to_string())
        .join("events.jsonl");
    let mut reader = FlightTailReader::new(ev_path);
    let envs = reader.poll_next_batch().unwrap();
    let mut hud = HudState::new();
    for env in &envs {
        hud.apply_envelope(env);
    }
    assert!(
        hud.feed.iter().any(
            |line| line.summary.contains("[S4 · epoch 2 · amend_signatures]")
                && line.summary.contains("Vault")
        ),
        "HudState feed must record System 4 epoch-2 amendment, got: {:?}",
        hud.feed
    );
}

#[tokio::test]
async fn real_rustc_binonly_crate_wires_main_dispatches_slice_and_runs_landlock_cargo_bin_exe_tests()
 {
    use async_trait::async_trait;
    use hadron_core::{
        BunchPlan, CoherenceRequest, CoherenceVerdict, FileMutation, LlmPort, ModelDescriptor,
        ModelRole, PlannedModule, ProviderKind, RfImpulseResponse, RfPromptContext,
    };
    use std::path::PathBuf;
    use std::process::Command as StdCommand;
    use std::sync::atomic::{AtomicU32, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let ws_dir = tmp.path().join("binonly_ws");
    std::fs::create_dir_all(ws_dir.join("crates/core-lib/src")).unwrap();
    std::fs::create_dir_all(ws_dir.join("crates/cli-tool/src")).unwrap();

    std::fs::write(
        ws_dir.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/core-lib\", \"crates/cli-tool\"]\n",
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/core-lib/Cargo.toml"),
        "[package]\nname = \"core-lib\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/core-lib/src/lib.rs"),
        "pub fn double(x: u32) -> u32 { x * 2 }\n",
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/cli-tool/Cargo.toml"),
        "[package]\nname = \"cli-tool\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ncore-lib = { path = \"../core-lib\" }\n",
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/cli-tool/src/main.rs"),
        r#"enum Cmd {
    Ping,
}

fn parse_cmd(arg: &str) -> Option<Cmd> {
    match arg {
        "ping" => Some(Cmd::Ping),
        _ => None,
    }
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match parse_cmd(&arg) {
        Some(Cmd::Ping) => println!("pong"),
        None => std::process::exit(2),
    }
}
"#,
    )
    .unwrap();
    for args in [
        &["init"][..],
        &["add", "-A"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-m",
            "init binonly workspace",
        ][..],
    ] {
        assert!(
            StdCommand::new("git")
                .args(args)
                .current_dir(&ws_dir)
                .status()
                .unwrap()
                .success()
        );
    }

    struct BinOnlyLlm {
        linac_calls: AtomicU32,
    }

    #[async_trait]
    impl LlmPort for BinOnlyLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<ModelDescriptor>> {
            Ok(vec![ModelDescriptor {
                id: "mock-binonly".into(),
                display_name: None,
                provider: ProviderKind::OpenAiCompat,
                owned_by: Some("hadron-mock".into()),
            }])
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &RfPromptContext,
        ) -> hadron_core::Result<RfImpulseResponse> {
            assert!(
                ctx.target_kind.is_bin_only(),
                "cli-tool must be detected as CrateTargetKind::BinOnly"
            );
            match ctx.role {
                ModelRole::SpecArchitect => {
                    let call = self.linac_calls.fetch_add(1, Ordering::SeqCst);
                    let main_src = if call == 0 {
                        // Orbit 1: accidentally deletes `Cmd::Ping` -> must be caught by main.rs S3* guard!
                        r#"mod stats;
enum Cmd {
    Stats(u32),
}
fn main() {
    println!("{}", stats::format_double(4));
}
"#
                    } else {
                        // Orbit 2: preserves `Cmd::Ping` & `parse_cmd` and wires `Cmd::Stats` -> `stats::format_double`!
                        r#"mod stats;

enum Cmd {
    Ping,
    Stats(u32),
}

fn parse_cmd(arg: &str, val: Option<&str>) -> Option<Cmd> {
    match arg {
        "ping" => Some(Cmd::Ping),
        "stats" => val.and_then(|v| v.parse().ok()).map(Cmd::Stats),
        _ => None,
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap_or_default();
    let second = args.next();
    match parse_cmd(&first, second.as_deref()) {
        Some(Cmd::Ping) => println!("pong"),
        Some(Cmd::Stats(n)) => println!("{}", stats::format_double(n)),
        None => std::process::exit(2),
    }
}
"#
                    };
                    Ok(RfImpulseResponse {
                        summary: "Wire stats subcommand into cli-tool main.rs".into(),
                        files: vec![
                            FileMutation {
                                path: PathBuf::from("crates/cli-tool/src/main.rs"),
                                content: main_src.into(),
                            },
                            FileMutation {
                                path: PathBuf::from("crates/cli-tool/src/stats.rs"),
                                content:
                                    "pub fn format_double(_n: u32) -> String { todo!() }\n".into(),
                            },
                        ],
                        delete_files: Vec::new(),
                        bunch_plan: Some(BunchPlan {
                            goal_summary: "Add stats subcommand".into(),
                            contract_paths: vec![
                                PathBuf::from("crates/cli-tool/src/main.rs"),
                                PathBuf::from("crates/cli-tool/src/stats.rs"),
                            ],
                            modules: vec![PlannedModule {
                                module_name: "stats".into(),
                                matter_paths: vec![PathBuf::from("crates/cli-tool/src/stats.rs")],
                                antimatter_paths: vec![PathBuf::from(
                                    "crates/cli-tool/tests/stats_adversarial.rs",
                                )],
                                depends_on: Vec::new(),
                            }],
                        }),
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 200,
                    })
                }
                ModelRole::MatterCoder => Ok(RfImpulseResponse {
                    summary: "Implement stats::format_double using core_lib::double".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/cli-tool/src/stats.rs"),
                        content: "pub fn format_double(n: u32) -> String {\n    format!(\"double={}\", core_lib::double(n))\n}\n".into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 180,
                }),
                ModelRole::AntimatterFalsifier => Ok(RfImpulseResponse {
                    summary: "Black-box CARGO_BIN_EXE_cli-tool tests under Landlock".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/cli-tool/tests/stats_adversarial.rs"),
                        content: r#"use std::process::Command;

#[test]
fn cli_tool_preserves_ping_and_executes_stats_binary_under_landlock() {
    let bin = env!("CARGO_BIN_EXE_cli-tool");
    let ping = Command::new(bin).arg("ping").output().expect("exec ping");
    assert!(ping.status.success());
    assert_eq!(String::from_utf8_lossy(&ping.stdout).trim(), "pong");

    let stats = Command::new(bin).args(["stats", "21"]).output().expect("exec stats");
    assert!(stats.status.success());
    assert_eq!(String::from_utf8_lossy(&stats.stdout).trim(), "double=42");
}
"#
                        .into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 190,
                }),
                other => panic!("unexpected role in BinOnly E2E test: {other:?}"),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &CoherenceRequest,
        ) -> hadron_core::Result<CoherenceVerdict> {
            Ok(CoherenceVerdict {
                coherence_score: 0.98,
                rationale: "Verified BinOnly CLI subcommand".into(),
                tokens_used: 80,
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
    let llm = Arc::new(BinOnlyLlm {
        linac_calls: AtomicU32::new(0),
    });
    let bus = Arc::new(BroadcastEventBus::default());

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Add `stats <n>` CLI subcommand printing double=<2n>".into(),
            workspace_path: ws_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: Some("cli-tool".into()),
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(report.extracted);
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert_eq!(
        llm.linac_calls.load(Ordering::SeqCst),
        2,
        "Linac Orbit 1 deleting private `Cmd::Ping` in main.rs must be rejected by S3* AmbientSymbolDeletion"
    );
    assert!(ws_dir.join("crates/cli-tool/src/stats.rs").is_file());
    assert!(
        !ws_dir.join("crates/cli-tool/src/lib.rs").exists(),
        "BinOnly extraction must never synthesize a spurious src/lib.rs"
    );
}

#[tokio::test]
async fn real_rustc_two_wavefront_super_bunch_cascades_lib_into_parallel_binonly_crates_and_extracts_super_lhc()
 {
    use hadron_core::{
        BunchPlan, CoherenceRequest, CoherenceVerdict, EventSink, FileMutation, HadronConfig,
        HadronEvent, LlmPort, ModelDescriptor, ModelRole, OrganismCoordinator, PlannedModule,
        RfImpulseResponse, RfPromptContext, RingKind, RunRequest,
    };
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let ws_dir = tmp.path().join("super_ws");
    std::fs::create_dir_all(ws_dir.join("crates/core-lib/src")).unwrap();
    std::fs::create_dir_all(ws_dir.join("crates/cli-tool/src")).unwrap();
    std::fs::create_dir_all(ws_dir.join("crates/rpc-tool/src")).unwrap();

    std::fs::write(
        ws_dir.join("Cargo.toml"),
        r#"[workspace]
resolver = "2"
members = ["crates/core-lib", "crates/cli-tool", "crates/rpc-tool"]
"#,
    )
    .unwrap();

    std::fs::write(
        ws_dir.join("crates/core-lib/Cargo.toml"),
        r#"[package]
name = "core-lib"
version = "0.1.0"
edition = "2024"
"#,
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/core-lib/src/lib.rs"),
        r#"pub fn ping_status() -> &'static str {
    "ok"
}
"#,
    )
    .unwrap();

    // Note: `[[bin]] name = "cli-app"` intentionally differs from `[package] name = "cli-tool"`
    // (mirroring `hadron-cli` -> `hadron`) to verify `shared_target_dir` binary fingerprint invalidation!
    std::fs::write(
        ws_dir.join("crates/cli-tool/Cargo.toml"),
        r#"[package]
name = "cli-tool"
version = "0.1.0"
edition = "2024"

[[bin]]
name = "cli-app"
path = "src/main.rs"

[dependencies]
core-lib = { path = "../core-lib" }
"#,
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/cli-tool/src/main.rs"),
        r#"enum CliCmd {
    Ping,
}

fn dispatch(cmd: CliCmd) -> String {
    match cmd {
        CliCmd::Ping => core_lib::ping_status().to_string(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("ping") {
        println!("{}", dispatch(CliCmd::Ping));
    }
}
"#,
    )
    .unwrap();

    std::fs::write(
        ws_dir.join("crates/rpc-tool/Cargo.toml"),
        r#"[package]
name = "rpc-tool"
version = "0.1.0"
edition = "2024"

[[bin]]
name = "rpc-app"
path = "src/main.rs"

[dependencies]
core-lib = { path = "../core-lib" }
"#,
    )
    .unwrap();
    std::fs::write(
        ws_dir.join("crates/rpc-tool/src/main.rs"),
        r#"fn handle_rpc(method: &str) -> String {
    match method {
        "ping" => format!("{{\"status\":\"{}\"}}", core_lib::ping_status()),
        _ => "{\"error\":\"unknown\"}".to_string(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let method = args.get(1).map(String::as_str).unwrap_or("ping");
    println!("{}", handle_rpc(method));
}
"#,
    )
    .unwrap();

    for args in [
        &["init"][..],
        &["config", "user.email", "hadron@test.local"][..],
        &["config", "user.name", "Hadron Test"][..],
        &["add", "."][..],
        &["commit", "-m", "initial 3-crate workspace"][..],
    ] {
        let st = Command::new("git")
            .args(args)
            .current_dir(&ws_dir)
            .status()
            .unwrap();
        assert!(st.success());
    }

    struct ThreeCrateWavefrontLlm {
        cli_saw_upstream_delta: AtomicBool,
        rpc_saw_upstream_delta: AtomicBool,
    }

    #[async_trait::async_trait]
    impl LlmPort for ThreeCrateWavefrontLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<ModelDescriptor>> {
            Ok(Vec::new())
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &RfPromptContext,
        ) -> hadron_core::Result<RfImpulseResponse> {
            let pkg = ctx.target_package.as_deref().unwrap_or("core-lib");
            match (pkg, ctx.ring, ctx.role) {
                ("core-lib", RingKind::Linac, _) => Ok(RfImpulseResponse {
                    summary: "Add pub mod grade in core-lib".into(),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: r#"pub mod grade;

pub fn ping_status() -> &'static str {
    "ok"
}
"#
                            .into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/grade.rs"),
                            content: r#"pub fn classify_energy(_percent: u32) -> &'static str {
    todo!()
}
"#
                            .into(),
                        },
                    ],
                    delete_files: Vec::new(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "core-lib grade module".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "grade".into(),
                            matter_paths: vec![PathBuf::from("src/grade.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/grade_adversarial.rs")],
                            depends_on: Vec::new(),
                        }],
                    }),
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 120,
                }),
                ("core-lib", RingKind::Ps, ModelRole::MatterCoder) => Ok(RfImpulseResponse {
                    summary: "Implement classify_energy".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/core-lib/src/grade.rs"),
                        content: r#"pub fn classify_energy(percent: u32) -> &'static str {
    if percent >= 90 {
        "EXTRACTED"
    } else if percent >= 50 {
        "CIRCULATING"
    } else {
        "QUENCHED"
    }
}
"#
                        .into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 100,
                }),
                ("core-lib", RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "Adversarial tests for classify_energy".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/core-lib/tests/grade_adversarial.rs"),
                            content: r#"use core_lib::grade::classify_energy;

#[test]
fn thresholds_match_contract() {
    assert_eq!(classify_energy(95), "EXTRACTED");
    assert_eq!(classify_energy(70), "CIRCULATING");
    assert_eq!(classify_energy(10), "QUENCHED");
    assert_eq!(core_lib::ping_status(), "ok");
}
"#
                            .into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 110,
                    })
                }
                ("cli-tool", RingKind::Linac, _) => {
                    if ctx
                        .upstream_delta_skeletons
                        .as_deref()
                        .is_some_and(|s| s.contains("classify_energy"))
                    {
                        self.cli_saw_upstream_delta.store(true, Ordering::SeqCst);
                    }
                    Ok(RfImpulseResponse {
                        summary: "Wire grade subcommand in cli-tool".into(),
                        files: vec![
                            FileMutation {
                                path: PathBuf::from("src/main.rs"),
                                content: r#"mod grade_cmd;

enum CliCmd {
    Ping,
    Grade(u32),
}

fn dispatch(cmd: CliCmd) -> String {
    match cmd {
        CliCmd::Ping => core_lib::ping_status().to_string(),
        CliCmd::Grade(p) => grade_cmd::render_cli_grade(p),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("ping") => println!("{}", dispatch(CliCmd::Ping)),
        Some("grade") => {
            let pct = args
                .get(2)
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            println!("{}", dispatch(CliCmd::Grade(pct)));
        }
        _ => {}
    }
}
"#
                                .into(),
                            },
                            FileMutation {
                                path: PathBuf::from("src/grade_cmd.rs"),
                                content: r#"pub fn render_cli_grade(_pct: u32) -> String {
    todo!()
}
"#
                                .into(),
                            },
                        ],
                        delete_files: Vec::new(),
                        bunch_plan: Some(BunchPlan {
                            goal_summary: "cli-tool grade subcommand".into(),
                            contract_paths: vec![PathBuf::from("src/main.rs")],
                            modules: vec![PlannedModule {
                                module_name: "grade_cmd".into(),
                                matter_paths: vec![PathBuf::from("src/grade_cmd.rs")],
                                antimatter_paths: vec![PathBuf::from(
                                    "tests/grade_cmd_adversarial.rs",
                                )],
                                depends_on: Vec::new(),
                            }],
                        }),
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 130,
                    })
                }
                ("cli-tool", RingKind::Ps, ModelRole::MatterCoder) => Ok(RfImpulseResponse {
                    summary: "Implement render_cli_grade using core_lib::grade::classify_energy"
                        .into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/cli-tool/src/grade_cmd.rs"),
                        content: r#"pub fn render_cli_grade(pct: u32) -> String {
    format!("grade={}", core_lib::grade::classify_energy(pct))
}
"#
                        .into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 95,
                }),
                ("cli-tool", RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "CARGO_BIN_EXE_cli-app black-box test".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/cli-tool/tests/grade_cmd_adversarial.rs"),
                            content: r#"use std::process::Command;

#[test]
fn cli_app_grade_and_ping_work_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_cli-app");
    let out = Command::new(bin).args(["grade", "92"]).output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "grade=EXTRACTED");

    let ping = Command::new(bin).arg("ping").output().unwrap();
    assert!(ping.status.success());
    assert_eq!(String::from_utf8_lossy(&ping.stdout).trim(), "ok");
}
"#
                            .into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 115,
                    })
                }
                ("rpc-tool", RingKind::Linac, _) => {
                    if ctx
                        .upstream_delta_skeletons
                        .as_deref()
                        .is_some_and(|s| s.contains("classify_energy"))
                    {
                        self.rpc_saw_upstream_delta.store(true, Ordering::SeqCst);
                    }
                    Ok(RfImpulseResponse {
                        summary: "Wire grade RPC method in rpc-tool".into(),
                        files: vec![
                            FileMutation {
                                path: PathBuf::from("src/main.rs"),
                                content: r#"mod grade_rpc;

fn handle_rpc(method: &str) -> String {
    match method {
        "ping" => format!("{{\"status\":\"{}\"}}", core_lib::ping_status()),
        "grade" => grade_rpc::render_rpc_grade(95),
        _ => "{\"error\":\"unknown\"}".to_string(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let method = args.get(1).map(String::as_str).unwrap_or("ping");
    println!("{}", handle_rpc(method));
}
"#
                                .into(),
                            },
                            FileMutation {
                                path: PathBuf::from("src/grade_rpc.rs"),
                                content: r#"pub fn render_rpc_grade(_pct: u32) -> String {
    todo!()
}
"#
                                .into(),
                            },
                        ],
                        delete_files: Vec::new(),
                        bunch_plan: Some(BunchPlan {
                            goal_summary: "rpc-tool grade handler".into(),
                            contract_paths: vec![PathBuf::from("src/main.rs")],
                            modules: vec![PlannedModule {
                                module_name: "grade_rpc".into(),
                                matter_paths: vec![PathBuf::from("src/grade_rpc.rs")],
                                antimatter_paths: vec![PathBuf::from(
                                    "tests/grade_rpc_adversarial.rs",
                                )],
                                depends_on: Vec::new(),
                            }],
                        }),
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 125,
                    })
                }
                ("rpc-tool", RingKind::Ps, ModelRole::MatterCoder) => Ok(RfImpulseResponse {
                    summary: "Implement render_rpc_grade using core_lib::grade::classify_energy"
                        .into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/rpc-tool/src/grade_rpc.rs"),
                        content: r#"pub fn render_rpc_grade(pct: u32) -> String {
    format!("{{\"grade\":\"{}\"}}", core_lib::grade::classify_energy(pct))
}
"#
                        .into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 95,
                }),
                ("rpc-tool", RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "CARGO_BIN_EXE_rpc-app black-box test".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/rpc-tool/tests/grade_rpc_adversarial.rs"),
                            content: r#"use std::process::Command;

#[test]
fn rpc_app_grade_and_ping_work_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_rpc-app");
    let out = Command::new(bin).arg("grade").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "{\"grade\":\"EXTRACTED\"}"
    );
}
"#
                            .into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 110,
                    })
                }
                _ => unreachable!(
                    "unexpected 3-crate call: {pkg} {:?} {:?}",
                    ctx.ring, ctx.role
                ),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &CoherenceRequest,
        ) -> hadron_core::Result<CoherenceVerdict> {
            Ok(CoherenceVerdict {
                coherence_score: 0.98,
                rationale: "3-crate Super-LHC extracted cleanly".into(),
                tokens_used: 75,
            })
        }
    }

    let cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_data"),
        ..Default::default()
    };
    let memory = Arc::new(hadron_cerebro::InMemoryMockAdapter::new());
    let sandbox = Arc::new(hadron_sandbox::LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let llm = Arc::new(ThreeCrateWavefrontLlm {
        cli_saw_upstream_delta: AtomicBool::new(false),
        rpc_saw_upstream_delta: AtomicBool::new(false),
    });
    let bus = Arc::new(hadron_core::BroadcastEventBus::default());
    let mut rx = bus.subscribe();

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task:
                "Add classify_energy in core-lib and expose grade commands in cli-tool and rpc-tool"
                    .into(),
            workspace_path: ws_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: None,
            target_packages: vec!["rpc-tool".into(), "core-lib".into(), "cli-tool".into()],
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(
        report.extracted,
        "2-wavefront 3-crate Super-Bunch must extract at Super-LHC"
    );
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert_eq!(report.snapshot.bunches.len(), 3);
    assert!(
        llm.cli_saw_upstream_delta.load(Ordering::SeqCst)
            && llm.rpc_saw_upstream_delta.load(Ordering::SeqCst),
        "Both parallel Wavefront 1 crates (`cli-tool` and `rpc-tool`) must receive `core-lib` upstream_delta_skeletons!"
    );

    // Verify atomic `--apply` extracted all 3 crates' implementation + adversarial test files!
    assert!(ws_dir.join("crates/core-lib/src/grade.rs").is_file());
    assert!(
        ws_dir
            .join("crates/core-lib/tests/grade_adversarial.rs")
            .is_file()
    );
    assert!(ws_dir.join("crates/cli-tool/src/grade_cmd.rs").is_file());
    assert!(
        ws_dir
            .join("crates/cli-tool/tests/grade_cmd_adversarial.rs")
            .is_file()
    );
    assert!(ws_dir.join("crates/rpc-tool/src/grade_rpc.rs").is_file());
    assert!(
        ws_dir
            .join("crates/rpc-tool/tests/grade_rpc_adversarial.rs")
            .is_file()
    );

    let mut wf_transitions = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let HadronEvent::WavefrontTransition {
            wavefront_idx,
            packages,
            ..
        } = ev
        {
            wf_transitions.push((wavefront_idx, packages));
        }
    }
    assert_eq!(
        wf_transitions,
        vec![
            (0, vec!["core-lib".to_string()]),
            (1, vec!["cli-tool".to_string(), "rpc-tool".to_string()])
        ]
    );
}

#[tokio::test]
async fn real_rustc_hybrid_local_sse_think_pool_coulomb_rescues_on_cloud_carbon_and_relaxes_to_local_helium()
 {
    use axum::{Json, Router, extract::State, response::IntoResponse, routing::get, routing::post};
    use hadron_core::{
        EndpointLocality, EventSink, HadronConfig, HadronEvent, OrganismCoordinator, RingKind,
        RunDossier, RunRequest, read_flight_events_since,
    };
    use hadron_llm::MultiProviderLlmClient;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("hybrid_crate");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();

    std::fs::write(
        repo_dir.join("Cargo.toml"),
        "[package]\nname = \"hybrid-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "pub fn placeholder() {}\n").unwrap();

    for args in [
        &["init"][..],
        &["config", "user.email", "test@hadron.local"][..],
        &["config", "user.name", "HadronTest"][..],
        &["add", "."][..],
        &["commit", "-m", "baseline"][..],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .output()
                .unwrap()
                .status
                .success()
        );
    }

    #[derive(Default)]
    struct HybridMockState {
        local_active: AtomicUsize,
        local_peak: AtomicUsize,
        local_tricky_ps_calls: AtomicUsize,
        local_sps_healer_calls: AtomicUsize,
        cloud_coulomb_ps_calls: AtomicUsize,
    }

    let state = Arc::new(HybridMockState::default());

    // 1. Local OpenAI-compat SSE server (`max_concurrent = 1`, `<think>` + ```json fences)
    let local_state = state.clone();
    let local_app = Router::new()
        .route(
            "/v1/models",
            get(|| async {
                Json(json!({
                    "object": "list",
                    "data": [
                        { "id": "qwen3-coder-30b-a3b", "owned_by": "vllm", "apexrouter": { "status": "up", "healthy": true } },
                        { "id": "dead-backend", "owned_by": "vllm", "apexrouter": { "status": "down", "healthy": false } }
                    ]
                }))
            }),
        )
        .route(
            "/v1/chat/completions",
            post(|State(st): State<Arc<HybridMockState>>, Json(body): Json<Value>| async move {
                let cur = st.local_active.fetch_add(1, Ordering::SeqCst) + 1;
                st.local_peak.fetch_max(cur, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(35)).await;

                let sys = body["messages"][0]["content"].as_str().unwrap_or("");
                let usr = body["messages"][1]["content"].as_str().unwrap_or("");

                let rf_json = if sys.contains("HealerAgent") {
                    st.local_sps_healer_calls.fetch_add(1, Ordering::SeqCst);
                    json!({
                        "summary": "relaxed local Helium fixed clamp cap in SPS",
                        "files": [{
                            "path": "src/tricky.rs",
                            "content": "pub fn clamp_mul(a: u32, b: u32, cap: u32) -> u32 {\n    a.saturating_mul(b).min(cap)\n}\n"
                        }]
                    })
                } else if sys.contains("AntimatterFalsifier") && usr.contains("## Module: `fast`") {
                    json!({
                        "summary": "fast adversarial tests",
                        "files": [{
                            "path": "tests/fast_adversarial.rs",
                            "content": "use hybrid_crate::fast::add_one;\n\n#[test]\nfn adds_one_saturating() {\n    assert_eq!(add_one(41), 42);\n    assert_eq!(add_one(u32::MAX), u32::MAX);\n}\n"
                        }]
                    })
                } else if sys.contains("AntimatterFalsifier") && usr.contains("## Module: `tricky`") {
                    json!({
                        "summary": "tricky adversarial tests",
                        "files": [{
                            "path": "tests/tricky_adversarial.rs",
                            "content": "use hybrid_crate::tricky::clamp_mul;\n\n#[test]\nfn multiplies_and_clamps_to_cap() {\n    assert_eq!(clamp_mul(3, 4, 20), 12);\n    assert_eq!(clamp_mul(10, 5, 40), 40);\n}\n"
                        }]
                    })
                } else if usr.contains("## Module: `fast`") {
                    json!({
                        "summary": "fast implementation",
                        "files": [{
                            "path": "src/fast.rs",
                            "content": "pub fn add_one(x: u32) -> u32 {\n    x.saturating_add(1)\n}\n"
                        }]
                    })
                } else {
                    // `tricky` in PS on local Helium: fail twice with `E0308` to trigger cloud Carbon Coulomb rescue!
                    st.local_tricky_ps_calls.fetch_add(1, Ordering::SeqCst);
                    json!({
                        "summary": "local helium E0308 failure",
                        "files": [{
                            "path": "src/tricky.rs",
                            "content": "pub fn clamp_mul(_a: u32, _b: u32, _cap: u32) -> u32 {\n    \"type_mismatch_e0308\"\n}\n"
                        }]
                    })
                };

                let payload_str = serde_json::to_string(&rf_json).unwrap();
                let frame1 = json!({
                    "choices": [{ "delta": { "reasoning_content": "Analyzing module contract..." } }]
                });
                let frame2 = json!({
                    "choices": [{ "delta": { "content": format!("<think>Drafting safe Rust patch</think>\n```json\n{payload_str}\n```") } }],
                    "usage": { "prompt_tokens": 180, "completion_tokens": 70, "total_tokens": 250 }
                });
                let sse = format!("data: {frame1}\n\ndata: {frame2}\n\ndata: [DONE]\n");
                st.local_active.fetch_sub(1, Ordering::SeqCst);
                ([(axum::http::header::CONTENT_TYPE, "text/event-stream")], sse).into_response()
            }),
        )
        .with_state(local_state);

    // 2. Cloud Gemini SSE server (`gemini-4-carbon` for Linac, Coulomb PS rescue, and LHC Critic)
    let cloud_state = state.clone();
    let cloud_app = Router::new()
        .route(
            "/v1beta/models",
            get(|| async {
                Json(json!({
                    "models": [{
                        "name": "models/gemini-4-carbon",
                        "displayName": "Gemini 4 Carbon",
                        "supportedGenerationMethods": ["generateContent"]
                    }]
                }))
            }),
        )
        .route(
            "/v1beta/models/{action}",
            post(|State(st): State<Arc<HybridMockState>>, Json(body): Json<Value>| async move {
                let sys = body["systemInstruction"]["parts"][0]["text"]
                    .as_str()
                    .unwrap_or("");
                let resp_obj = if sys.contains("SpecAgent") {
                    json!({
                        "summary": "2-module hybrid contract",
                        "files": [
                            {
                                "path": "src/lib.rs",
                                "content": "pub mod fast;\npub mod tricky;\n"
                            },
                            {
                                "path": "src/fast.rs",
                                "content": "pub fn add_one(_x: u32) -> u32 {\n    todo!()\n}\n"
                            },
                            {
                                "path": "src/tricky.rs",
                                "content": "pub fn clamp_mul(_a: u32, _b: u32, _cap: u32) -> u32 {\n    todo!()\n}\n"
                            }
                        ],
                        "bunch_plan": {
                            "goal_summary": "Hybrid saturating add_one and clamp_mul",
                            "contract_paths": ["src/lib.rs"],
                            "modules": [
                                {
                                    "module_name": "fast",
                                    "matter_paths": ["src/fast.rs"],
                                    "antimatter_paths": ["tests/fast_adversarial.rs"]
                                },
                                {
                                    "module_name": "tricky",
                                    "matter_paths": ["src/tricky.rs"],
                                    "antimatter_paths": ["tests/tricky_adversarial.rs"]
                                }
                            ]
                        }
                    })
                } else if sys.contains("Coherence Critic") {
                    json!({
                        "coherence_score": 0.99,
                        "rationale": "hybrid local+cloud Coulomb rescue verified"
                    })
                } else {
                    // Cloud Carbon Coulomb PS rescue on `tricky`! Restores `K == 1.00` (omitting `.min(cap)` so SPS proves relaxation back to local Helium!).
                    st.cloud_coulomb_ps_calls.fetch_add(1, Ordering::SeqCst);
                    json!({
                        "summary": "cloud Carbon Coulomb rescue restored K == 1.00",
                        "files": [{
                            "path": "src/tricky.rs",
                            "content": "pub fn clamp_mul(a: u32, b: u32, _cap: u32) -> u32 {\n    a.saturating_mul(b)\n}\n"
                        }]
                    })
                };

                let text = serde_json::to_string(&resp_obj).unwrap();
                let frame = json!({
                    "candidates": [{
                        "content": {
                            "role": "model",
                            "parts": [
                                { "thought": true, "text": "Cloud Carbon reasoning..." },
                                { "text": text }
                            ]
                        },
                        "finishReason": "STOP"
                    }],
                    "usageMetadata": { "totalTokenCount": 400 }
                });
                let sse = format!("data: {frame}\n\ndata: [DONE]\n");
                ([(axum::http::header::CONTENT_TYPE, "text/event-stream")], sse).into_response()
            }),
        )
        .with_state(cloud_state);

    let local_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local_addr = local_listener.local_addr().unwrap();
    let local_srv = tokio::spawn(async move {
        let _ = axum::serve(local_listener, local_app).await;
    });

    let cloud_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cloud_addr = cloud_listener.local_addr().unwrap();
    let cloud_srv = tokio::spawn(async move {
        let _ = axum::serve(cloud_listener, cloud_app).await;
    });

    let key_var = "HADRON_TEST_HYBRID_CLOUD_KEY";
    // Set test-scoped env var for cloud pool before client construction
    unsafe {
        std::env::set_var(key_var, "test-hybrid-cloud-key");
    }

    let data_dir = tmp.path().join("hadron_data");
    let toml_cfg = format!(
        r#"
        data_dir = "{}"

        [llm]
        provider = "gemini"
        base_url = "http://{cloud_addr}/v1beta"
        api_key_env = "{key_var}"
        default_model = "gemini-4-carbon"
        locality = "cloud"
        max_concurrent = 4

        [llm.pools.local_router]
        provider = "openai_compat"
        base_url = "http://{local_addr}/v1"
        locality = "local"
        max_concurrent = 1

        [topology]
        default_reaction = "oxygen"
        coulomb_barrier_attempts = 2
        verify_ignition_models = true

        [topology.elements.helium]
        pool = "local_router"
        model = "qwen3-coder-30b-a3b"
        "#,
        data_dir.display()
    );

    let cfg = HadronConfig::from_toml_str(&toml_cfg).unwrap();
    let llm = Arc::new(MultiProviderLlmClient::new(cfg.llm.clone()).unwrap());
    let memory = Arc::new(hadron_cerebro::InMemoryMockAdapter::new());
    let sandbox = Arc::new(hadron_sandbox::LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let bus = Arc::new(hadron_core::BroadcastEventBus::default());
    let mut rx = bus.subscribe();

    let coord = OrganismCoordinator::new(cfg.clone(), memory, sandbox, llm, bus);
    let run_id = uuid::Uuid::new_v4();
    let report = coord
        .inject_and_run(RunRequest {
            run_id: Some(run_id),
            task: "Implement saturating add_one and clamp_mul".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: false,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: Some("oxygen".into()),
        })
        .await
        .unwrap();

    local_srv.abort();
    cloud_srv.abort();

    assert!(
        report.extracted,
        "hybrid local+cloud run must extract at LHC: {report:?}"
    );
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert_eq!(
        state.local_peak.load(Ordering::SeqCst),
        1,
        "local_router `max_concurrent = 1` semaphore must prevent parallel PS wave from exceeding 1 concurrent local request!"
    );
    assert_eq!(
        state.local_tricky_ps_calls.load(Ordering::SeqCst),
        2,
        "local Helium must attempt `tricky` twice before hitting Coulomb barrier"
    );
    assert_eq!(
        state.cloud_coulomb_ps_calls.load(Ordering::SeqCst),
        1,
        "cloud Carbon must fire exactly 1 Coulomb PS rescue impulse"
    );
    assert_eq!(
        state.local_sps_healer_calls.load(Ordering::SeqCst),
        1,
        "once cloud Carbon restores K == 1.00, `tricky` must relax immediately back to local Helium for SPS healing!"
    );

    let mut saw_local_locality = false;
    let mut saw_cloud_locality = false;
    while let Ok(ev) = rx.try_recv() {
        if let HadronEvent::RfImpulseCompleted {
            locality: Some(loc),
            ..
        } = ev
        {
            match loc {
                EndpointLocality::Local => saw_local_locality = true,
                EndpointLocality::Cloud => saw_cloud_locality = true,
            }
        }
    }
    assert!(saw_local_locality && saw_cloud_locality);

    let events_path = repo_dir
        .join(".hadron/runs")
        .join(run_id.to_string())
        .join("events.jsonl");
    let envs = read_flight_events_since(&events_path, 0).unwrap();
    let dossier = RunDossier::from_envelopes(&envs);
    assert_eq!(dossier.coulomb_ignitions, 1);
    assert_eq!(dossier.local_tokens, 6 * 250); // fast(M+A) + tricky(2*M + A) + SPS healer(1) = 6 local impulses
    assert_eq!(dossier.cloud_tokens, 3 * 400); // Linac(1) + Coulomb PS(1) + CoherenceCritic(1) = 3 cloud impulses
    assert!(dossier.local_offload_pct > 50.0);
    assert_eq!(dossier.pool_tokens.get("local_router"), Some(&(6 * 250)));
    assert_eq!(dossier.pool_tokens.get("default"), Some(&(3 * 400)));
}

#[tokio::test]
async fn real_rustc_d14_1_fast_paths_test_overflow_and_defensive_matter_edit_escalates_to_s3_guarded_antimatter_audit()
 {
    use hadron_core::{
        BunchPlan, CoherenceRequest, CoherenceVerdict, FileMutation, HadronConfig, ModelDescriptor,
        ModelRole, OrganismCoordinator, PlannedModule, Polarity, ProviderKind, RfImpulseResponse,
        RfPromptContext, RingKind, RunRequest,
    };
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("d14_1_crate");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();
    std::fs::write(
        repo_dir.join("Cargo.toml"),
        "[package]\nname = \"d14-1-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "pub fn placeholder() {}\n").unwrap();

    for args in [
        &["init"][..],
        &["config", "user.email", "test@hadron.local"][..],
        &["config", "user.name", "HadronTest"][..],
        &["add", "."][..],
        &["commit", "-m", "baseline"][..],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .output()
                .unwrap()
                .status
                .success()
        );
    }

    #[derive(Default)]
    struct D141MockLlm {
        rng_matter_heals: AtomicUsize,
        rng_anti_heals: AtomicUsize,
        frame_matter_heals: AtomicUsize,
        frame_anti_heals: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for D141MockLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<ModelDescriptor>> {
            Ok(vec![
                ModelDescriptor {
                    id: "gemini-helium".into(),
                    display_name: None,
                    provider: ProviderKind::Gemini,
                    owned_by: None,
                },
                ModelDescriptor {
                    id: "gemini-4-carbon".into(),
                    display_name: None,
                    provider: ProviderKind::Gemini,
                    owned_by: None,
                },
            ])
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &RfPromptContext,
        ) -> hadron_core::Result<RfImpulseResponse> {
            // Strict D3 check: Antimatter NEVER sees Matter secret marker!
            if ctx.polarity == Polarity::Antimatter {
                for body in ctx.owned_files.values() {
                    assert!(!body.contains("SECRET_MATTER_D14_1_BODY"));
                }
            }

            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "2-module contract: rng_mod + frame_mod".into(),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod frame_mod;\npub mod rng_mod;\n\n/// Formats tag as `#<id>`.\npub fn contract_note() -> &'static str {\n    \"#<id>\"\n}\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/rng_mod.rs"),
                            content: "pub fn step_seed(_x: u64) -> u64 {\n    todo!()\n}\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/frame_mod.rs"),
                            content: "pub fn format_tag(_id: u32) -> String {\n    todo!()\n}\n".into(),
                        },
                    ],
                    delete_files: Vec::new(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Seed stepper and `#<id>` frame tagger".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![
                            PlannedModule {
                                module_name: "rng_mod".into(),
                                matter_paths: vec![PathBuf::from("src/rng_mod.rs")],
                                antimatter_paths: vec![PathBuf::from(
                                    "tests/rng_mod_adversarial.rs",
                                )],
                                depends_on: Vec::new(),
                            },
                            PlannedModule {
                                module_name: "frame_mod".into(),
                                matter_paths: vec![PathBuf::from("src/frame_mod.rs")],
                                antimatter_paths: vec![PathBuf::from(
                                    "tests/frame_mod_adversarial.rs",
                                )],
                                depends_on: Vec::new(),
                            },
                        ],
                    }),
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 300,
                }),
                ModelRole::MatterCoder if ctx.module_name == "rng_mod" => Ok(RfImpulseResponse {
                    summary: "overflow-safe wrapping seed step".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("src/rng_mod.rs"),
                        content: "// SECRET_MATTER_D14_1_BODY\npub fn step_seed(x: u64) -> u64 {\n    x.wrapping_add(1)\n}\n".into(),
                    }],
                    tokens_used: 150,
                    ..Default::default()
                }),
                ModelRole::MatterCoder => Ok(RfImpulseResponse {
                    summary: "contract-compliant `#<id>` formatter".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("src/frame_mod.rs"),
                        content: "// SECRET_MATTER_D14_1_BODY\npub fn format_tag(id: u32) -> String {\n    format!(\"#{id}\")\n}\n".into(),
                    }],
                    tokens_used: 150,
                    ..Default::default()
                }),
                ModelRole::AntimatterFalsifier if ctx.module_name == "rng_mod" => {
                    // Simulates `magnesium` + `oxygen-gemma4-31b`: unused import warning + raw `*` overflow inside `tests/*`!
                    Ok(RfImpulseResponse {
                        summary: "rng adversarial test with accidental LCG `*` overflow + unused import".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/rng_mod_adversarial.rs"),
                            content: "use d14_1_crate::contract_note;\nuse d14_1_crate::rng_mod::step_seed;\n\n#[test]\nfn lcg_harness_panics_with_multiply_overflow_in_test() {\n    let seed = step_seed(u64::MAX / 2);\n    let lcg = seed * 0x2545_F491_4F6C_DD1D_u64;\n    assert_ne!(lcg, 42);\n}\n".into(),
                        }],
                        tokens_used: 180,
                        ..Default::default()
                    })
                }
                ModelRole::AntimatterFalsifier => {
                    // Simulates `oxygen-gemma4-31b`: inaccurate test assumption (`"[5]"` instead of `"#5"`)!
                    Ok(RfImpulseResponse {
                        summary: "frame adversarial test with over-strict bracket expectation".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/frame_mod_adversarial.rs"),
                            content: "use d14_1_crate::frame_mod::format_tag;\n\n#[test]\nfn formats_frame_tag() {\n    assert_eq!(format_tag(0), \"#0\");\n    assert_eq!(format_tag(5), \"[5]\");\n}\n".into(),
                        }],
                        tokens_used: 180,
                        ..Default::default()
                    })
                }
                ModelRole::Healer
                    if ctx.polarity == Polarity::Antimatter && ctx.module_name == "rng_mod" =>
                {
                    self.rng_anti_heals.fetch_add(1, Ordering::SeqCst);
                    Ok(RfImpulseResponse {
                        summary: "fixed test-side LCG `.wrapping_mul` and removed unused import".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/rng_mod_adversarial.rs"),
                            content: "use d14_1_crate::rng_mod::step_seed;\n\n#[test]\nfn lcg_harness_uses_wrapping_mul_cleanly() {\n    let seed = step_seed(u64::MAX / 2);\n    let lcg = seed.wrapping_mul(0x2545_F491_4F6C_DD1D_u64);\n    assert_eq!(step_seed(41), 42);\n    assert_ne!(lcg, 42);\n}\n".into(),
                        }],
                        tokens_used: 190,
                        ..Default::default()
                    })
                }
                ModelRole::Healer
                    if ctx.polarity == Polarity::Matter && ctx.module_name == "rng_mod" =>
                {
                    self.rng_matter_heals.fetch_add(1, Ordering::SeqCst);
                    Ok(RfImpulseResponse {
                        summary: "rng_mod untouched".into(),
                        tokens_used: 50,
                        ..Default::default()
                    })
                }
                ModelRole::Healer
                    if ctx.polarity == Polarity::Matter && ctx.module_name == "frame_mod" =>
                {
                    self.frame_matter_heals.fetch_add(1, Ordering::SeqCst);
                    // Simulates `Carbon⚡` Coulomb defensive edit (`files != []` AND AST changes, yet test still fails!):
                    // Under old D14 this starved Antimatter; under D14.1 Condition 3 (1 stalled Coulomb wave) it escalates immediately!
                    Ok(RfImpulseResponse {
                        summary: "defensive Matter refactor keeping contract-compliant `#<id>`".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("src/frame_mod.rs"),
                            content: "// SECRET_MATTER_D14_1_BODY\npub fn format_tag(id: u32) -> String {\n    let clean_id: u32 = id;\n    let mut out = String::from(\"#\");\n    out.push_str(&clean_id.to_string());\n    out\n}\n".into(),
                        }],
                        tokens_used: 220,
                        ..Default::default()
                    })
                }
                ModelRole::Healer => {
                    let turn = self.frame_anti_heals.fetch_add(1, Ordering::SeqCst);
                    if turn == 0 {
                        // Turn 1: Antimatter tries to hollow out assertions (1 assertion < baseline 2) -> S3* MUST reject & roll back!
                        Ok(RfImpulseResponse {
                            summary: "attempted assertion hollowing".into(),
                            files: vec![FileMutation {
                                path: PathBuf::from("tests/frame_mod_adversarial.rs"),
                                content: "use d14_1_crate::frame_mod::format_tag;\n\n#[test]\nfn formats_frame_tag() {\n    assert_eq!(format_tag(0), \"#0\");\n}\n".into(),
                            }],
                            tokens_used: 140,
                            ..Default::default()
                        })
                    } else {
                        // Turn 2: Antimatter aligns expectation with `src/lib.rs` `"#<id>"` preserving >= 2 assertions!
                        Ok(RfImpulseResponse {
                            summary: "aligned frame_mod test with `#<id>` contract".into(),
                            files: vec![FileMutation {
                                path: PathBuf::from("tests/frame_mod_adversarial.rs"),
                                content: "use d14_1_crate::frame_mod::format_tag;\n\n#[test]\nfn formats_frame_tag() {\n    assert_eq!(format_tag(0), \"#0\");\n    assert_eq!(format_tag(5), \"#5\");\n}\n".into(),
                            }],
                            tokens_used: 160,
                            ..Default::default()
                        })
                    }
                }
                _ => unreachable!(),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &CoherenceRequest,
        ) -> hadron_core::Result<CoherenceVerdict> {
            Ok(CoherenceVerdict {
                coherence_score: 0.99,
                rationale: "D14.1 bilateral SPS extracted cleanly".into(),
                tokens_used: 80,
            })
        }
    }

    let mut cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_data"),
        ..Default::default()
    };
    cfg.llm.provider = ProviderKind::Gemini;
    cfg.llm.default_model = "gemini-helium".into();
    // Set coulomb_barrier_attempts = 1 so `frame_mod` Matter fires Coulomb Carbon on SPS Wave 1!
    cfg.topology.coulomb_barrier_attempts = 1;

    let memory = Arc::new(hadron_cerebro::InMemoryMockAdapter::new());
    let sandbox = Arc::new(hadron_sandbox::LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let llm = Arc::new(D141MockLlm::default());
    let bus = Arc::new(hadron_core::BroadcastEventBus::default());

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Build step_seed and `#<id>` format_tag".into(),
            workspace_path: repo_dir,
            target_ring: RingKind::Lhc,
            apply_on_extract: false,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: Some("oxygen".into()),
        })
        .await
        .unwrap();

    assert!(
        report.extracted,
        "D14.1 bilateral SPS must extract at LHC (rng_m={}, rng_a={}, frame_m={}, frame_a={}): {:#?}",
        llm.rng_matter_heals.load(Ordering::SeqCst),
        llm.rng_anti_heals.load(Ordering::SeqCst),
        llm.frame_matter_heals.load(Ordering::SeqCst),
        llm.frame_anti_heals.load(Ordering::SeqCst),
        report.snapshot
    );
    assert_eq!(report.final_ring, RingKind::Lhc);
    assert_eq!(
        llm.rng_matter_heals.load(Ordering::SeqCst),
        0,
        "Wave-1 `tests/*` multiply-overflow fast-path must NOT burn any Matter heal orbit on `rng_mod`!"
    );
    assert_eq!(
        llm.rng_anti_heals.load(Ordering::SeqCst),
        1,
        "`rng_mod` Antimatter must co-heal both the LCG `*` overflow and unused import on Wave 1!"
    );
    assert_eq!(
        llm.frame_matter_heals.load(Ordering::SeqCst),
        1,
        "1 stalled Coulomb Matter wave with defensive `files != []` edit must escalate immediately to Antimatter!"
    );
    assert_eq!(
        llm.frame_anti_heals.load(Ordering::SeqCst),
        2,
        "`frame_mod` Antimatter must have Turn 1 assertion-hollowing rolled back by S3* and succeed on Turn 2!"
    );
}

#[tokio::test]
async fn real_rustc_cno_cycle_hybrid_oxygen_routes_local_hydrogen_matter_cloud_helium_antimatter_and_429_retry_delay_cooldown()
 {
    use axum::{
        Json, Router,
        extract::{Path as AxumPath, State},
        http::StatusCode,
        response::IntoResponse,
        routing::{get, post},
    };
    use hadron_core::{
        ElementTier, HadronConfig, OrganismCoordinator, RingKind, RunDossier, RunRequest,
        read_flight_events_since,
    };
    use hadron_llm::MultiProviderLlmClient;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("cno_crate");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();
    std::fs::write(
        repo_dir.join("Cargo.toml"),
        "[package]\nname = \"cno-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(repo_dir.join("src/lib.rs"), "pub fn placeholder() {}\n").unwrap();

    for args in [
        &["init"][..],
        &["config", "user.email", "test@hadron.local"][..],
        &["config", "user.name", "HadronTest"][..],
        &["add", "."][..],
        &["commit", "-m", "baseline"][..],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .output()
                .unwrap()
                .status
                .success()
        );
    }

    #[derive(Default)]
    struct CnoMockState {
        local_429_emitted: AtomicUsize,
        local_matter_ps_calls: AtomicUsize,
        local_matter_healer_calls: AtomicUsize,
        cloud_carbon_calls: AtomicUsize,
        cloud_helium_ps_antimatter_calls: AtomicUsize,
        cloud_helium_sps_antimatter_heals: AtomicUsize,
    }

    let state = Arc::new(CnoMockState::default());

    // 1. Local Hydrogen (`light_helium`) pool hosting `gemma-4-31b-it`, emitting one Google RPC
    // `RetryInfo.retryDelay = "1s"` HTTP 429 on first Matter request to verify pool-wide cooldown.
    let local_state = state.clone();
    let local_app = Router::new()
        .route(
            "/v1beta/models",
            get(|| async {
                Json(json!({
                    "models": [{
                        "name": "models/gemma-4-31b-it",
                        "displayName": "Gemma 4 31B IT",
                        "supportedGenerationMethods": ["generateContent"]
                    }]
                }))
            }),
        )
        .route(
            "/v1beta/models/{action}",
            post(
                |AxumPath(action): AxumPath<String>,
                 State(st): State<Arc<CnoMockState>>,
                 Json(body): Json<Value>| async move {
                    assert!(
                        action.starts_with("gemma-4-31b-it:"),
                        "expected Hydrogen local pool to invoke gemma-4-31b-it, got {action}"
                    );
                    if st.local_429_emitted.fetch_add(1, Ordering::SeqCst) == 0 {
                        let err_body = json!({
                            "error": {
                                "code": 429,
                                "message": "Quota exceeded for gemma-4-31b-it input tokens per minute.",
                                "status": "RESOURCE_EXHAUSTED",
                                "details": [{
                                    "@type": "type.googleapis.com/google.rpc.RetryInfo",
                                    "retryDelay": "1s"
                                }]
                            }
                        });
                        return (StatusCode::TOO_MANY_REQUESTS, Json(err_body)).into_response();
                    }

                    let sys = body["systemInstruction"]["parts"][0]["text"]
                        .as_str()
                        .unwrap_or("");
                    let usr = body["contents"][0]["parts"][0]["text"]
                        .as_str()
                        .unwrap_or("");
                    assert!(
                        !sys.contains("AntimatterFalsifier"),
                        "cno_cycle must NEVER route Antimatter to local Hydrogen pool!"
                    );

                    let resp_obj = if sys.contains("HealerAgent") {
                        st.local_matter_healer_calls.fetch_add(1, Ordering::SeqCst);
                        assert!(usr.contains("## Module: `beta`"));
                        json!({
                            "summary": "src/beta.rs already satisfies hex contract `CNO-{n:04X}`",
                            "files": [],
                            "contract_compliant": true
                        })
                    } else if usr.contains("## Module: `alpha`") {
                        st.local_matter_ps_calls.fetch_add(1, Ordering::SeqCst);
                        json!({
                            "summary": "alpha saturating double",
                            "files": [{
                                "path": "src/alpha.rs",
                                "content": "// SECRET_CNO_MATTER\npub fn double(x: u32) -> u32 {\n    x.saturating_mul(2)\n}\n"
                            }]
                        })
                    } else {
                        st.local_matter_ps_calls.fetch_add(1, Ordering::SeqCst);
                        json!({
                            "summary": "beta uppercase 4-hex code",
                            "files": [{
                                "path": "src/beta.rs",
                                "content": "// SECRET_CNO_MATTER\npub fn encode_code(n: u16) -> String {\n    format!(\"CNO-{n:04X}\")\n}\n"
                            }]
                        })
                    };

                    let text = serde_json::to_string(&resp_obj).unwrap();
                    let frame = json!({
                        "candidates": [{
                            "content": { "role": "model", "parts": [{ "text": text }] },
                            "finishReason": "STOP"
                        }],
                        "usageMetadata": { "totalTokenCount": 200 }
                    });
                    let sse = format!("data: {frame}\n\ndata: [DONE]\n");
                    ([(axum::http::header::CONTENT_TYPE, "text/event-stream")], sse).into_response()
                },
            ),
        )
        .with_state(local_state);

    // 2. Cloud Gemini pool hosting `gemini-4-carbon` (Linac, LHC Critic) and `gemini-helium`
    // (PS Antimatter + Ground-Tier-Floored SPS Antimatter Healer).
    let cloud_state = state.clone();
    let cloud_app = Router::new()
        .route(
            "/v1beta/models",
            get(|| async {
                Json(json!({
                    "models": [
                        {
                            "name": "models/gemini-4-carbon",
                            "displayName": "Gemini 4 Carbon",
                            "supportedGenerationMethods": ["generateContent"]
                        },
                        {
                            "name": "models/gemini-helium",
                            "displayName": "Gemini Helium",
                            "supportedGenerationMethods": ["generateContent"]
                        }
                    ]
                }))
            }),
        )
        .route(
            "/v1beta/models/{action}",
            post(
                |AxumPath(action): AxumPath<String>,
                 State(st): State<Arc<CnoMockState>>,
                 Json(body): Json<Value>| async move {
                    let sys = body["systemInstruction"]["parts"][0]["text"]
                        .as_str()
                        .unwrap_or("");
                    let usr = body["contents"][0]["parts"][0]["text"]
                        .as_str()
                        .unwrap_or("");

                    let (resp_obj, tok) = if sys.contains("SpecAgent") {
                        assert!(action.starts_with("gemini-4-carbon:"));
                        st.cloud_carbon_calls.fetch_add(1, Ordering::SeqCst);
                        (
                            json!({
                                "summary": "2-module CNO contract",
                                "files": [
                                    {
                                        "path": "src/lib.rs",
                                        "content": "pub mod alpha;\npub mod beta;\n"
                                    },
                                    {
                                        "path": "src/alpha.rs",
                                        "content": "pub fn double(_x: u32) -> u32 {\n    todo!()\n}\n"
                                    },
                                    {
                                        "path": "src/beta.rs",
                                        "content": "/// Formats `n` as uppercase 4-digit hex `CNO-XXXX`.\npub fn encode_code(_n: u16) -> String {\n    todo!()\n}\n"
                                    }
                                ],
                                "bunch_plan": {
                                    "goal_summary": "CNO catalytic alpha + beta",
                                    "contract_paths": ["src/lib.rs"],
                                    "modules": [
                                        {
                                            "module_name": "alpha",
                                            "matter_paths": ["src/alpha.rs"],
                                            "antimatter_paths": ["tests/alpha_adversarial.rs"]
                                        },
                                        {
                                            "module_name": "beta",
                                            "matter_paths": ["src/beta.rs"],
                                            "antimatter_paths": ["tests/beta_adversarial.rs"]
                                        }
                                    ]
                                }
                            }),
                            500,
                        )
                    } else if sys.contains("Coherence Critic") {
                        assert!(action.starts_with("gemini-4-carbon:"));
                        st.cloud_carbon_calls.fetch_add(1, Ordering::SeqCst);
                        (
                            json!({
                                "coherence_score": 0.99,
                                "rationale": "CNO catalytic hybrid_oxygen verified"
                            }),
                            500,
                        )
                    } else if sys.contains("AntimatterFalsifier") {
                        assert!(
                            action.starts_with("gemini-helium:"),
                            "cno_cycle PS Antimatter must run on cloud Helium, got {action}"
                        );
                        assert!(!usr.contains("SECRET_CNO_MATTER"));
                        st.cloud_helium_ps_antimatter_calls
                            .fetch_add(1, Ordering::SeqCst);
                        if usr.contains("## Module: `alpha`") {
                            (
                                json!({
                                    "summary": "alpha adversarial test",
                                    "files": [{
                                        "path": "tests/alpha_adversarial.rs",
                                        "content": "use cno_crate::alpha::double;\n\n#[test]\nfn doubles_saturating() {\n    assert_eq!(double(21), 42);\n    assert_eq!(double(u32::MAX), u32::MAX);\n}\n"
                                    }]
                                }),
                                300,
                            )
                        } else {
                            // Deliberate decimal-vs-hex typo in Antimatter test to exercise D14.1 `contract_compliant: true` -> Helium Antimatter audit!
                            (
                                json!({
                                    "summary": "beta adversarial test with decimal typo",
                                    "files": [{
                                        "path": "tests/beta_adversarial.rs",
                                        "content": "use cno_crate::beta::encode_code;\n\n#[test]\nfn encodes_uppercase_hex() {\n    assert_eq!(encode_code(0x002A), \"CNO-0042\");\n}\n"
                                    }]
                                }),
                                300,
                            )
                        }
                    } else {
                        assert!(
                            sys.contains("HealerAgent"),
                            "unexpected cloud prompt role: {sys}"
                        );
                        assert!(
                            action.starts_with("gemini-helium:"),
                            "D14.1 ground-tier healer floor must keep Antimatter healer on cloud Helium (never down-route to Hydrogen), got {action}"
                        );
                        assert!(!usr.contains("SECRET_CNO_MATTER"));
                        st.cloud_helium_sps_antimatter_heals
                            .fetch_add(1, Ordering::SeqCst);
                        (
                            json!({
                                "summary": "corrected hex expectation to CNO-002A",
                                "files": [{
                                    "path": "tests/beta_adversarial.rs",
                                    "content": "use cno_crate::beta::encode_code;\n\n#[test]\nfn encodes_uppercase_hex() {\n    assert_eq!(encode_code(0x002A), \"CNO-002A\");\n    assert_eq!(encode_code(0xABCD), \"CNO-ABCD\");\n}\n"
                                }]
                            }),
                            300,
                        )
                    };

                    let text = serde_json::to_string(&resp_obj).unwrap();
                    let frame = json!({
                        "candidates": [{
                            "content": { "role": "model", "parts": [{ "text": text }] },
                            "finishReason": "STOP"
                        }],
                        "usageMetadata": { "totalTokenCount": tok }
                    });
                    let sse = format!("data: {frame}\n\ndata: [DONE]\n");
                    ([(axum::http::header::CONTENT_TYPE, "text/event-stream")], sse).into_response()
                },
            ),
        )
        .with_state(cloud_state);

    let local_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local_addr = local_listener.local_addr().unwrap();
    let local_srv = tokio::spawn(async move {
        let _ = axum::serve(local_listener, local_app).await;
    });

    let cloud_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cloud_addr = cloud_listener.local_addr().unwrap();
    let cloud_srv = tokio::spawn(async move {
        let _ = axum::serve(cloud_listener, cloud_app).await;
    });

    let key_var = "HADRON_TEST_CNO_KEY";
    unsafe {
        std::env::set_var(key_var, "test-cno-key");
    }

    let data_dir = tmp.path().join("hadron_cno_data");
    let toml_cfg = format!(
        r#"
        data_dir = "{}"

        [llm]
        provider = "gemini"
        base_url = "http://{cloud_addr}/v1beta"
        api_key_env = "{key_var}"
        default_model = "gemini-helium"
        locality = "cloud"
        max_concurrent = 4

        [llm.pools.light_helium]
        provider = "gemini"
        base_url = "http://{local_addr}/v1beta"
        api_key_env = "{key_var}"
        locality = "local"
        max_concurrent = 2
        max_rate_limit_wait_secs = 1
        max_429_retries = 5

        [topology]
        default_reaction = "hybrid_oxygen"
        verify_ignition_models = true

        [topology.elements.hydrogen]
        pool = "light_helium"
        model = "gemma-4-31b-it"

        [topology.elements.helium]
        model = "gemini-helium"

        [topology.elements.carbon]
        model = "gemini-4-carbon"
        "#,
        data_dir.display()
    );

    let cfg = HadronConfig::from_toml_str(&toml_cfg).unwrap();
    let llm = Arc::new(MultiProviderLlmClient::new(cfg.llm.clone()).unwrap());
    let memory = Arc::new(hadron_cerebro::InMemoryMockAdapter::new());
    let sandbox = Arc::new(hadron_sandbox::LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    ));
    let bus = Arc::new(hadron_core::BroadcastEventBus::default());

    let started = Instant::now();
    let coord = OrganismCoordinator::new(cfg.clone(), memory, sandbox, llm, bus);
    let run_id = uuid::Uuid::new_v4();
    let report = coord
        .inject_and_run(RunRequest {
            run_id: Some(run_id),
            task: "Implement saturating double and hex CNO encoder".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: false,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: Some("hybrid_oxygen".into()),
        })
        .await
        .unwrap();
    let elapsed = started.elapsed();

    local_srv.abort();
    cloud_srv.abort();

    assert!(
        report.extracted,
        "cno_cycle (`hybrid_oxygen`) run must extract at LHC after 429 cooldown + D14.1 Helium Antimatter audit: {report:?}"
    );
    assert!(
        elapsed >= std::time::Duration::from_millis(1400),
        "429 RetryInfo.retryDelay=1s (+ 500..1500ms jitter) pool cooldown must be awaited, elapsed={elapsed:?}"
    );
    assert_eq!(state.local_429_emitted.load(Ordering::SeqCst), 4); // 1 initial 429 + 2 PS Matter + 1 SPS Matter Healer = 4 total hits
    assert_eq!(state.local_matter_ps_calls.load(Ordering::SeqCst), 2);
    assert_eq!(state.local_matter_healer_calls.load(Ordering::SeqCst), 1);
    assert_eq!(state.cloud_carbon_calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        state
            .cloud_helium_ps_antimatter_calls
            .load(Ordering::SeqCst),
        2
    );
    assert_eq!(
        state
            .cloud_helium_sps_antimatter_heals
            .load(Ordering::SeqCst),
        1
    );

    let events_path = repo_dir
        .join(".hadron/runs")
        .join(run_id.to_string())
        .join("events.jsonl");
    let envs = read_flight_events_since(&events_path, 0).unwrap();
    let dossier = RunDossier::from_envelopes(&envs);
    assert_eq!(dossier.reaction.as_deref(), Some("cno_cycle"));
    assert_eq!(dossier.local_tokens, 3 * 200);
    assert_eq!(dossier.cloud_tokens, 2 * 500 + 3 * 300);
    assert_eq!(dossier.pool_tokens.get("light_helium"), Some(&600));
    assert_eq!(dossier.pool_tokens.get("default"), Some(&1900));
    let impulses_for = |tier: ElementTier| {
        dossier
            .cross_sections
            .iter()
            .find(|c| c.tier == tier)
            .map(|c| c.impulses)
    };
    assert_eq!(impulses_for(ElementTier::Hydrogen), Some(3));
    assert_eq!(impulses_for(ElementTier::Helium), Some(3));
    assert_eq!(impulses_for(ElementTier::Carbon), Some(2));
}

#[tokio::test]
async fn real_node22_typescript_accelerator_enforces_landlock_d3_eacces_heals_import_type_and_extracts_lhc()
 {
    // Verify Node 22.18+ native TypeScript support is present on PATH (true on dev workstation & CI).
    let Ok(node_out) = std::process::Command::new("node").arg("--version").output() else {
        return;
    };
    let ver = String::from_utf8_lossy(&node_out.stdout);
    let ver_clean = ver.trim().trim_start_matches('v');
    let mut parts = ver_clean.split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    if (major, minor) < (22, 18) {
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("ts_frame_guard");
    std::fs::create_dir_all(repo_dir.join("src")).unwrap();
    std::fs::create_dir_all(repo_dir.join("node_modules/mini-tag")).unwrap();

    // Zero-gitignore repo + external `node_modules/mini-tag` to prove BOTH canonicalized Landlock RO
    // symlink access AND clean `unlink_polyglot_dep_symlinks` extraction at LHC!
    std::fs::write(
        repo_dir.join("package.json"),
        r#"{
  "name": "ts-frame-guard",
  "version": "0.1.0",
  "type": "module"
}
"#,
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("src/index.ts"),
        "export const VERSION = \"0.1.0\";\n",
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("node_modules/mini-tag/package.json"),
        r#"{"name":"mini-tag","version":"1.0.0","type":"module","exports":"./index.js"}"#,
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("node_modules/mini-tag/index.js"),
        "export function framePrefix() { return \"FRM\"; }\n",
    )
    .unwrap();

    for args in [
        &["init"][..],
        &["add", "package.json", "src/index.ts"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-m",
            "init brownfield ts repo",
        ][..],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success());
    }

    let cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_ts_data"),
        ..Default::default()
    };
    let sandbox = Arc::new(
        LocalSandboxAdapter::new(
            cfg.data_dir.clone(),
            cfg.sandbox.clone(),
            cfg.vsm.forbid_unsafe,
        )
        .with_ts_any_policy(cfg.vsm.forbid_ts_any),
    );
    let expect_landlock = matches!(
        hadron_core::SandboxPort::landlock_status(sandbox.as_ref()),
        hadron_core::LandlockStatus::Enforced { .. }
    );

    struct TsRoleAwareLlm {
        matter_ps_calls: std::sync::atomic::AtomicU32,
        healer_calls: std::sync::atomic::AtomicU32,
        saw_import_type_diag: std::sync::atomic::AtomicBool,
        expect_landlock: bool,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for TsRoleAwareLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.96).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, LanguageKind, ModelRole, PlannedModule, RfImpulseResponse,
            };
            use std::path::PathBuf;
            use std::sync::atomic::Ordering;

            assert_eq!(ctx.language, LanguageKind::TypeScript);

            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze FramePacket TypeScript contract".into(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Bounded TypeScript frame formatter".into(),
                        contract_paths: vec![PathBuf::from("src/index.ts")],
                        modules: vec![PlannedModule {
                            module_name: "frame".into(),
                            matter_paths: vec![PathBuf::from("src/frame.ts")],
                            antimatter_paths: vec![PathBuf::from(
                                "tests/frame.adversarial.test.ts",
                            )],
                            depends_on: vec![],
                        }],
                    }),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/index.ts"),
                            content: "export const VERSION = \"0.1.0\";\nexport interface FramePacket {\n  readonly id: number;\n  readonly payload: string;\n}\nexport * from \"./frame.ts\";\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/frame.ts"),
                            content: "import type { FramePacket } from \"./index.ts\";\nexport function formatBoundedFrame(_pkt: FramePacket, _maxLen: number): string {\n  throw new Error(\"TODO\");\n}\n".into(),
                        },
                    ],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 310,
                }),
                ModelRole::MatterCoder => {
                    let call_idx = self.matter_ps_calls.fetch_add(1, Ordering::SeqCst);
                    if call_idx == 0 {
                        // Orbit 1: omit `import type` on `FramePacket` -> Collimator must flag `TS_IMPORT_TYPE_REQUIRED`!
                        Ok(RfImpulseResponse {
                            summary: "Orbit 1 TS draft missing import type".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/frame.ts"),
                                content: "import { FramePacket } from \"./index.ts\";\nimport { framePrefix } from \"mini-tag\";\nexport function formatBoundedFrame(pkt: FramePacket, _maxLen: number): string {\n  return `${framePrefix()}#${pkt.id}:${pkt.payload}`;\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 220,
                        })
                    } else {
                        if ctx
                            .active_diagnostics
                            .iter()
                            .any(|d| d.code.as_deref() == Some("TS_IMPORT_TYPE_REQUIRED"))
                        {
                            self.saw_import_type_diag.store(true, Ordering::SeqCst);
                        }
                        // Orbit 2: fix `import type`, still omit `maxLen` truncation to trigger SPS collision heal!
                        Ok(RfImpulseResponse {
                            summary: "Fix import type for Node 22 ESM".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/frame.ts"),
                                content: "import type { FramePacket } from \"./index.ts\";\nimport { framePrefix } from \"mini-tag\";\nexport function formatBoundedFrame(pkt: FramePacket, _maxLen: number): string {\n  return `${framePrefix()}#${pkt.id}:${pkt.payload}`;\n}\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 210,
                        })
                    }
                }
                ModelRole::AntimatterFalsifier => {
                    let landlock_assert = if self.expect_landlock {
                        "  assert.throws(() => fs.readdirSync(path.resolve(process.cwd(), \"..\")), /EACCES|EPERM/);\n"
                    } else {
                        "  assert.equal(typeof path.resolve(process.cwd(), \"..\"), \"string\");\n"
                    };
                    let test_src = format!(
                        "import test from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport fs from \"node:fs\";\nimport path from \"node:path\";\nimport {{ VERSION, formatBoundedFrame }} from \"../src/index.ts\";\nimport type {{ FramePacket }} from \"../src/index.ts\";\n\ntest(\"landlock d3 physical blindness blocks parent worktrees dir\", () => {{\n{landlock_assert}  assert.equal(VERSION, \"0.1.0\");\n}});\n\ntest(\"truncates payload to maxLen with external node_modules prefix\", () => {{\n  const pkt: FramePacket = {{ id: 7, payload: \"abcdef\" }};\n  assert.equal(formatBoundedFrame(pkt, 3), \"FRM#7:abc\");\n  assert.equal(formatBoundedFrame(pkt, 0), \"FRM#7:\");\n}});\n"
                    );
                    Ok(RfImpulseResponse {
                        summary: "Adversarial Node 22 tests + Landlock EACCES probe".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/frame.adversarial.test.ts"),
                            content: test_src,
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 260,
                    })
                }
                ModelRole::Healer => {
                    self.healer_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(RfImpulseResponse {
                        summary: "Clamp payload length to maxLen".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("src/frame.ts"),
                            content: "import type { FramePacket } from \"./index.ts\";\nimport { framePrefix } from \"mini-tag\";\nexport function formatBoundedFrame(pkt: FramePacket, maxLen: number): string {\n  const cap = Math.max(0, maxLen);\n  return `${framePrefix()}#${pkt.id}:${pkt.payload.slice(0, cap)}`;\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 190,
                    })
                }
                other => panic!("unexpected role in TS E2E test: {other:?}"),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            Ok(hadron_core::CoherenceVerdict {
                coherence_score: 0.96,
                rationale: "TypeScript contract and tests verified".into(),
                tokens_used: 80,
            })
        }
    }

    let llm = Arc::new(TsRoleAwareLlm {
        matter_ps_calls: std::sync::atomic::AtomicU32::new(0),
        healer_calls: std::sync::atomic::AtomicU32::new(0),
        saw_import_type_diag: std::sync::atomic::AtomicBool::new(false),
        expect_landlock,
    });
    let memory = Arc::new(InMemoryMockAdapter::new());
    let bus = Arc::new(BroadcastEventBus::default());
    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);

    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Add bounded frame formatter in TypeScript preserving VERSION".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(
        report.extracted,
        "TypeScript Node 22 accelerator run must extract at LHC: {report:?}"
    );
    assert!(
        llm.saw_import_type_diag
            .load(std::sync::atomic::Ordering::SeqCst),
        "Collimator must catch TS_IMPORT_TYPE_REQUIRED on PS Orbit 1"
    );
    assert_eq!(
        llm.matter_ps_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        2
    );
    assert_eq!(
        llm.healer_calls.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(repo_dir.join("src/frame.ts").is_file());
    assert!(repo_dir.join("tests/frame.adversarial.test.ts").is_file());
    let diff_text = report.extracted_diff.as_deref().unwrap_or("");
    assert!(
        !diff_text.contains("diff --git a/node_modules"),
        "extracted git diff must never stage symlinked node_modules: {diff_text}"
    );
}

#[tokio::test]
async fn real_python314_and_ruff_accelerator_enforces_landlock_d3_eacces_heals_ruff_f821_and_extracts_lhc()
 {
    let py_ok = std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    let ruff_ok = std::process::Command::new("ruff")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !py_ok || !ruff_ok {
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("py_window_guard");
    std::fs::create_dir_all(repo_dir.join("src/py_window_guard")).unwrap();
    std::fs::create_dir_all(repo_dir.join(".venv")).unwrap();
    std::fs::write(repo_dir.join(".venv/pyvenv.cfg"), "home = /usr/bin\n").unwrap();

    std::fs::write(
        repo_dir.join("pyproject.toml"),
        r#"[project]
name = "py-window-guard"
version = "0.1.0"
description = "Bounded window capacity guard"
requires-python = ">=3.11"
"#,
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("src/py_window_guard/__init__.py"),
        "\"\"\"Window guard package.\"\"\"\n\nVERSION = \"0.1.0\"\n",
    )
    .unwrap();

    for args in [
        &["init"][..],
        &["add", "pyproject.toml", "src/py_window_guard/__init__.py"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-m",
            "init brownfield python repo",
        ][..],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success());
    }

    let cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_py_data"),
        ..Default::default()
    };
    let sandbox = Arc::new(
        LocalSandboxAdapter::new(
            cfg.data_dir.clone(),
            cfg.sandbox.clone(),
            cfg.vsm.forbid_unsafe,
        )
        .with_ts_any_policy(cfg.vsm.forbid_ts_any),
    );
    let expect_landlock = matches!(
        hadron_core::SandboxPort::landlock_status(sandbox.as_ref()),
        hadron_core::LandlockStatus::Enforced { .. }
    );

    struct PyRoleAwareLlm {
        matter_ps_calls: std::sync::atomic::AtomicU32,
        healer_calls: std::sync::atomic::AtomicU32,
        saw_f821_diag: std::sync::atomic::AtomicBool,
        expect_landlock: bool,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for PyRoleAwareLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.96).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, LanguageKind, ModelRole, PlannedModule, RfImpulseResponse,
            };
            use std::path::PathBuf;
            use std::sync::atomic::Ordering;

            assert_eq!(ctx.language, LanguageKind::Python);

            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze WindowSpec Python contract".into(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Bounded Python window clamper".into(),
                        contract_paths: vec![PathBuf::from("src/py_window_guard/__init__.py")],
                        modules: vec![PlannedModule {
                            module_name: "guard".into(),
                            matter_paths: vec![PathBuf::from("src/py_window_guard/guard.py")],
                            antimatter_paths: vec![PathBuf::from(
                                "tests/test_guard_adversarial.py",
                            )],
                            depends_on: vec![],
                        }],
                    }),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/py_window_guard/__init__.py"),
                            content: "\"\"\"Window guard package.\"\"\"\nfrom dataclasses import dataclass\nfrom .guard import clamp_window\n\nVERSION = \"0.1.0\"\n\n@dataclass(frozen=True)\nclass WindowSpec:\n    capacity: int\n\n__all__ = [\"VERSION\", \"WindowSpec\", \"clamp_window\"]\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/py_window_guard/guard.py"),
                            content: "from __future__ import annotations\nfrom typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from . import WindowSpec\n\ndef clamp_window(_spec: WindowSpec, _value: int) -> int:\n    raise NotImplementedError(\"TODO\")\n".into(),
                        },
                    ],
                    delete_files: vec![],
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 300,
                }),
                ModelRole::MatterCoder => {
                    let call_idx = self.matter_ps_calls.fetch_add(1, Ordering::SeqCst);
                    if call_idx == 0 {
                        // Orbit 1: reference undefined `missing_cap` -> `ruff` must report `F821` Error (`K = 0.0`)!
                        Ok(RfImpulseResponse {
                            summary: "Orbit 1 Python draft with undefined variable".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/py_window_guard/guard.py"),
                                content: "from __future__ import annotations\nfrom typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from . import WindowSpec\n\ndef clamp_window(spec: WindowSpec, value: int) -> int:\n    return min(value, missing_cap + spec.capacity)\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 190,
                        })
                    } else {
                        if ctx
                            .active_diagnostics
                            .iter()
                            .any(|d| d.code.as_deref() == Some("F821"))
                        {
                            self.saw_f821_diag.store(true, Ordering::SeqCst);
                        }
                        // Orbit 2: fix `F821`, omit lower-bound `0` clamp to trigger SPS collision heal!
                        Ok(RfImpulseResponse {
                            summary: "Fix undefined variable, clamp upper bound only".into(),
                            bunch_plan: None,
                            files: vec![FileMutation {
                                path: PathBuf::from("src/py_window_guard/guard.py"),
                                content: "from __future__ import annotations\nfrom typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from . import WindowSpec\n\ndef clamp_window(spec: WindowSpec, value: int) -> int:\n    return min(value, spec.capacity)\n".into(),
                            }],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 185,
                        })
                    }
                }
                ModelRole::AntimatterFalsifier => {
                    let landlock_check = if self.expect_landlock {
                        "        with self.assertRaises(PermissionError):\n            os.listdir(os.path.abspath(\"..\"))\n"
                    } else {
                        "        self.assertTrue(isinstance(os.path.abspath(\"..\"), str))\n"
                    };
                    let test_src = format!(
                        "import os\nimport unittest\nfrom py_window_guard import VERSION, WindowSpec, clamp_window\n\n\nclass GuardAdversarialTests(unittest.TestCase):\n    def test_landlock_d3_physical_blindness(self) -> None:\n{landlock_check}        self.assertEqual(VERSION, \"0.1.0\")\n\n    def test_clamps_both_upper_and_negative_bounds(self) -> None:\n        spec = WindowSpec(capacity=10)\n        self.assertEqual(clamp_window(spec, 6), 6)\n        self.assertEqual(clamp_window(spec, 25), 10)\n        self.assertEqual(clamp_window(spec, -5), 0)\n"
                    );
                    Ok(RfImpulseResponse {
                        summary: "Adversarial Python unittest suite + Landlock EACCES probe".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/test_guard_adversarial.py"),
                            content: test_src,
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 240,
                    })
                }
                ModelRole::Healer => {
                    if ctx.polarity == hadron_core::Polarity::Antimatter {
                        return Ok(RfImpulseResponse {
                            summary: "Antimatter unittest suite already contract compliant".into(),
                            bunch_plan: None,
                            files: vec![],
                            delete_files: vec![],
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: true,
                            tokens_used: 90,
                        });
                    }
                    self.healer_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(RfImpulseResponse {
                        summary: "Clamp negative inputs to 0 and upper bound to spec.capacity".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("src/py_window_guard/guard.py"),
                            content: "from __future__ import annotations\nfrom typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from . import WindowSpec\n\ndef clamp_window(spec: WindowSpec, value: int) -> int:\n    return max(0, min(value, spec.capacity))\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 180,
                    })
                }
                other => panic!("unexpected role in Python E2E test: {other:?}"),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            Ok(hadron_core::CoherenceVerdict {
                coherence_score: 0.97,
                rationale: "Python contract and unittest collisions verified".into(),
                tokens_used: 75,
            })
        }
    }

    let llm = Arc::new(PyRoleAwareLlm {
        matter_ps_calls: std::sync::atomic::AtomicU32::new(0),
        healer_calls: std::sync::atomic::AtomicU32::new(0),
        saw_f821_diag: std::sync::atomic::AtomicBool::new(false),
        expect_landlock,
    });
    let memory = Arc::new(InMemoryMockAdapter::new());
    let bus = Arc::new(BroadcastEventBus::default());
    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);

    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task: "Add clamp_window in py-window-guard preserving VERSION".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(
        report.extracted,
        "Python 3.14 + ruff accelerator run must extract at LHC: {report:?}"
    );
    assert!(
        llm.saw_f821_diag.load(std::sync::atomic::Ordering::SeqCst),
        "Python Collimator must catch ruff F821 undefined name on PS Orbit 1"
    );
    assert_eq!(
        llm.matter_ps_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        2
    );
    assert_eq!(
        llm.healer_calls.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(repo_dir.join("src/py_window_guard/guard.py").is_file());
    assert!(repo_dir.join("tests/test_guard_adversarial.py").is_file());
    let diff_text = report.extracted_diff.as_deref().unwrap_or("");
    assert!(
        !diff_text.contains("diff --git a/.venv"),
        "extracted git diff must never stage symlinked .venv: {diff_text}"
    );
}

#[tokio::test]
async fn real_polyglot_rust_wf0_into_typescript_wf1_auto_wavefront_cascades_delta_skeletons_and_extracts_super_lhc()
 {
    // Verify Node 22.18+ is available for the TypeScript WF1 bunch.
    let Ok(node_out) = std::process::Command::new("node").arg("--version").output() else {
        return;
    };
    let ver = String::from_utf8_lossy(&node_out.stdout);
    let mut parts = ver.trim().trim_start_matches('v').split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    if (major, minor) < (22, 18) {
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("polyglot_monorepo");
    std::fs::create_dir_all(repo_dir.join("crates/telemetry-core/src")).unwrap();
    std::fs::create_dir_all(repo_dir.join("packages/telemetry-sdk/src")).unwrap();

    std::fs::write(
        repo_dir.join("Cargo.toml"),
        r#"[workspace]
resolver = "2"
members = ["crates/telemetry-core"]
"#,
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("crates/telemetry-core/Cargo.toml"),
        r#"[package]
name = "telemetry-core"
version = "0.1.0"
edition = "2024"
description = "Rust backend telemetry pulse wire encoder"
"#,
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("crates/telemetry-core/src/lib.rs"),
        "//! Rust telemetry pulse wire contract.\n\npub fn schema_version() -> u32 {\n    1\n}\n",
    )
    .unwrap();

    std::fs::write(
        repo_dir.join("packages/telemetry-sdk/package.json"),
        r#"{
  "name": "telemetry-sdk",
  "version": "0.1.0",
  "type": "module",
  "description": "TypeScript frontend SDK for telemetry pulse frames"
}
"#,
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("packages/telemetry-sdk/src/index.ts"),
        "// TypeScript telemetry SDK.\nexport const SDK_SCHEMA_VERSION = 1;\n",
    )
    .unwrap();

    for args in [
        &["init"][..],
        &["add", "."][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-m",
            "init mixed rust + typescript monorepo",
        ][..],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success());
    }

    let cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_polyglot_data"),
        ..Default::default()
    };
    let sandbox = Arc::new(
        LocalSandboxAdapter::new(
            cfg.data_dir.clone(),
            cfg.sandbox.clone(),
            cfg.vsm.forbid_unsafe,
        )
        .with_ts_any_policy(cfg.vsm.forbid_ts_any),
    );

    struct MixedWavefrontLlm {
        ts_saw_rust_upstream_skeleton: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl hadron_core::LlmPort for MixedWavefrontLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<hadron_core::ModelDescriptor>> {
            ScriptedMockLlmClient::new(vec![], 0.96).list_models().await
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &hadron_core::RfPromptContext,
        ) -> hadron_core::Result<hadron_core::RfImpulseResponse> {
            use hadron_core::{
                BunchPlan, FileMutation, LanguageKind, ModelRole, PlannedModule, RfImpulseResponse,
            };
            use std::path::PathBuf;
            use std::sync::atomic::Ordering;

            let pkg = ctx.target_package.as_deref().unwrap_or("");
            match (pkg, ctx.language, ctx.role) {
                ("telemetry-core", LanguageKind::Rust, ModelRole::SpecArchitect) => {
                    Ok(RfImpulseResponse {
                        summary: "Freeze Rust PulseFrame wire struct".into(),
                        bunch_plan: Some(BunchPlan {
                            goal_summary: "Rust PulseFrame encoder".into(),
                            contract_paths: vec![PathBuf::from("crates/telemetry-core/src/lib.rs")],
                            modules: vec![PlannedModule {
                                module_name: "pulse".into(),
                                matter_paths: vec![PathBuf::from(
                                    "crates/telemetry-core/src/pulse.rs",
                                )],
                                antimatter_paths: vec![PathBuf::from(
                                    "crates/telemetry-core/tests/pulse_adversarial.rs",
                                )],
                                depends_on: vec![],
                            }],
                        }),
                        files: vec![
                            FileMutation {
                                path: PathBuf::from("crates/telemetry-core/src/lib.rs"),
                                content: "//! Rust telemetry pulse wire contract.\n\npub mod pulse;\n\n#[derive(Debug, Clone, PartialEq, Eq)]\npub struct PulseFrame {\n    pub seq: u32,\n    pub millivolts: i32,\n}\n\npub fn schema_version() -> u32 {\n    1\n}\n".into(),
                            },
                            FileMutation {
                                path: PathBuf::from("crates/telemetry-core/src/pulse.rs"),
                                content: "use crate::PulseFrame;\n\npub fn encode_pulse_wire(_frame: &PulseFrame) -> String {\n    todo!()\n}\n".into(),
                            },
                        ],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 310,
                    })
                }
                ("telemetry-core", LanguageKind::Rust, ModelRole::MatterCoder) => {
                    Ok(RfImpulseResponse {
                        summary: "Implement Rust encode_pulse_wire".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/telemetry-core/src/pulse.rs"),
                            content: "use crate::PulseFrame;\n\npub fn encode_pulse_wire(frame: &PulseFrame) -> String {\n    format!(\"PULSE:{}:{}\", frame.seq, frame.millivolts)\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 180,
                    })
                }
                ("telemetry-core", LanguageKind::Rust, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "Rust PulseFrame wire tests".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from(
                                "crates/telemetry-core/tests/pulse_adversarial.rs",
                            ),
                            content: "use telemetry_core::{PulseFrame, pulse::encode_pulse_wire, schema_version};\n\n#[test]\nfn encodes_pulse_wire_and_preserves_version() {\n    assert_eq!(schema_version(), 1);\n    let f = PulseFrame { seq: 9, millivolts: -42 };\n    assert_eq!(encode_pulse_wire(&f), \"PULSE:9:-42\");\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 200,
                    })
                }
                ("telemetry-sdk", LanguageKind::TypeScript, ModelRole::SpecArchitect) => {
                    if ctx
                        .upstream_delta_skeletons
                        .as_deref()
                        .is_some_and(|s| s.contains("PulseFrame") && s.contains("encode_pulse_wire"))
                    {
                        self.ts_saw_rust_upstream_skeleton
                            .store(true, Ordering::SeqCst);
                    }
                    Ok(RfImpulseResponse {
                        summary: "Freeze TypeScript PulseFrame decoder matching Rust WF0".into(),
                        bunch_plan: Some(BunchPlan {
                            goal_summary: "TypeScript PulseFrame wire parser".into(),
                            contract_paths: vec![PathBuf::from(
                                "packages/telemetry-sdk/src/index.ts",
                            )],
                            modules: vec![PlannedModule {
                                module_name: "pulse".into(),
                                matter_paths: vec![PathBuf::from(
                                    "packages/telemetry-sdk/src/pulse.ts",
                                )],
                                antimatter_paths: vec![PathBuf::from(
                                    "packages/telemetry-sdk/tests/pulse.adversarial.test.ts",
                                )],
                                depends_on: vec![],
                            }],
                        }),
                        files: vec![
                            FileMutation {
                                path: PathBuf::from("packages/telemetry-sdk/src/index.ts"),
                                content: "// TypeScript telemetry SDK.\nexport const SDK_SCHEMA_VERSION = 1;\nexport interface PulseFrame {\n  readonly seq: number;\n  readonly millivolts: number;\n}\nexport * from \"./pulse.ts\";\n".into(),
                            },
                            FileMutation {
                                path: PathBuf::from("packages/telemetry-sdk/src/pulse.ts"),
                                content: "import type { PulseFrame } from \"./index.ts\";\nexport function decodePulseWire(_raw: string): PulseFrame | null {\n  throw new Error(\"TODO\");\n}\n".into(),
                            },
                        ],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 290,
                    })
                }
                ("telemetry-sdk", LanguageKind::TypeScript, ModelRole::MatterCoder) => {
                    Ok(RfImpulseResponse {
                        summary: "Implement TypeScript decodePulseWire".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from("packages/telemetry-sdk/src/pulse.ts"),
                            content: "import type { PulseFrame } from \"./index.ts\";\nexport function decodePulseWire(raw: string): PulseFrame | null {\n  const parts = raw.split(\":\");\n  if (parts.length !== 3 || parts[0] !== \"PULSE\") {\n    return null;\n  }\n  const seq = Number(parts[1]);\n  const millivolts = Number(parts[2]);\n  if (!Number.isInteger(seq) || seq < 0 || !Number.isInteger(millivolts)) {\n    return null;\n  }\n  return { seq, millivolts };\n}\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 210,
                    })
                }
                ("telemetry-sdk", LanguageKind::TypeScript, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "TypeScript Node 22 tests for PulseFrame wire format".into(),
                        bunch_plan: None,
                        files: vec![FileMutation {
                            path: PathBuf::from(
                                "packages/telemetry-sdk/tests/pulse.adversarial.test.ts",
                            ),
                            content: "import test from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { SDK_SCHEMA_VERSION, decodePulseWire } from \"../src/index.ts\";\n\ntest(\"decodes Rust PULSE wire frame and rejects malformed frames\", () => {\n  assert.equal(SDK_SCHEMA_VERSION, 1);\n  assert.deepEqual(decodePulseWire(\"PULSE:9:-42\"), { seq: 9, millivolts: -42 });\n  assert.equal(decodePulseWire(\"BAD:9:1\"), null);\n});\n".into(),
                        }],
                        delete_files: vec![],
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 220,
                    })
                }
                other => panic!("unexpected polyglot wavefront dispatch: {other:?}"),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &hadron_core::CoherenceRequest,
        ) -> hadron_core::Result<hadron_core::CoherenceVerdict> {
            Ok(hadron_core::CoherenceVerdict {
                coherence_score: 0.98,
                rationale: "Rust WF0 and TypeScript WF1 PulseFrame wire contract aligned".into(),
                tokens_used: 90,
            })
        }
    }

    let llm = Arc::new(MixedWavefrontLlm {
        ts_saw_rust_upstream_skeleton: std::sync::atomic::AtomicBool::new(false),
    });
    let memory = Arc::new(InMemoryMockAdapter::new());
    let bus = Arc::new(BroadcastEventBus::default());
    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);

    let run_id = uuid::Uuid::new_v4();
    let report = coord
        .inject_and_run(RunRequest {
            run_id: Some(run_id),
            task: "Add PulseFrame wire encoder and decoder across telemetry-core and telemetry-sdk"
                .into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: true,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(
        report.extracted,
        "Mixed Rust WF0 -> TypeScript WF1 Super-Bunch must extract at Super-LHC: {report:?}"
    );
    assert!(
        llm.ts_saw_rust_upstream_skeleton
            .load(std::sync::atomic::Ordering::SeqCst),
        "TypeScript WF1 SpecArchitect must receive Rust WF0 `PulseFrame` upstream_delta_skeletons across TT10!"
    );
    assert!(
        repo_dir
            .join("crates/telemetry-core/src/pulse.rs")
            .is_file()
    );
    assert!(
        repo_dir
            .join("packages/telemetry-sdk/src/pulse.ts")
            .is_file()
    );

    let events_path = repo_dir
        .join(".hadron/runs")
        .join(run_id.to_string())
        .join("events.jsonl");
    let envs = hadron_core::flight::read_flight_events_since(&events_path, 0).unwrap();
    let dossier = hadron_core::RunDossier::from_envelopes(&envs);
    assert_eq!(
        dossier.wavefront_planner_source.as_deref(),
        Some("rfq_bm25")
    );
    let wf_pairs: Vec<(usize, String)> = dossier
        .wavefronts
        .iter()
        .map(|w| (w.wavefront_idx, w.package_name.clone()))
        .collect();
    assert_eq!(
        wf_pairs,
        vec![
            (0, "telemetry-core".to_string()),
            (1, "telemetry-sdk".to_string()),
        ],
        "backend_first polyglot_order must schedule Rust telemetry-core in WF0 and TS telemetry-sdk in WF1"
    );
    let passed_sum: u32 = dossier.wavefronts.iter().map(|w| w.tests_passed).sum();
    assert!(
        passed_sum >= 2,
        "Wavefront collision suites must pass across both Cargo and Node 22 packages, got {passed_sum}"
    );
}

#[tokio::test]
async fn go_toolchain_driver_enforces_same_dir_d3_landlock_s3_star_and_extracts_at_lhc() {
    use hadron_core::{
        BunchPlan, CoherenceRequest, CoherenceVerdict, FileMutation, LlmPort, ModelDescriptor,
        ModelRole, PlannedModule, ProviderKind, RfImpulseResponse, RfPromptContext,
    };
    use std::path::{Path, PathBuf};

    let go_ok = std::process::Command::new("go")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !go_ok {
        eprintln!("skipping Go E2E test because `go` binary is not on PATH");
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("go_frameguard");
    std::fs::create_dir_all(&repo_dir).unwrap();
    std::fs::write(
        repo_dir.join("go.mod"),
        "module example.com/frameguard/v2\n\ngo 1.22\n",
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("contract.go"),
        r#"package frameguard

// MaxEpoch bounds 16-bit wire epochs.
const MaxEpoch uint16 = 0xffff

type FrameHeader struct {
	Epoch uint16
	Seq   uint64
}

func ClampEpoch(e int) uint16 {
	if e < 0 {
		return 0
	}
	if e > int(MaxEpoch) {
		return MaxEpoch
	}
	return uint16(e)
}
"#,
    )
    .unwrap();
    std::fs::write(
        repo_dir.join("baseline_test.go"),
        r#"package frameguard_test

import (
	"testing"

	"example.com/frameguard/v2"
)

func TestBaselineClampEpoch(t *testing.T) {
	if got := frameguard.ClampEpoch(42); got != 42 {
		t.Fatalf("got %d, want 42", got)
	}
}
"#,
    )
    .unwrap();
    for args in [
        &["init"][..],
        &["add", "."][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-m",
            "init brownfield go module",
        ][..],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success());
    }

    struct GoE2eLlm {
        matter_calls: std::sync::atomic::AtomicUsize,
        healer_calls: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl LlmPort for GoE2eLlm {
        async fn list_models(&self) -> hadron_core::Result<Vec<ModelDescriptor>> {
            Ok(vec![ModelDescriptor {
                id: "mock-go".into(),
                display_name: None,
                provider: ProviderKind::OpenAiCompat,
                owned_by: Some("hadron-mock".into()),
            }])
        }

        async fn execute_rf_impulse(
            &self,
            ctx: &RfPromptContext,
        ) -> hadron_core::Result<RfImpulseResponse> {
            assert_eq!(ctx.language, hadron_core::LanguageKind::Go);
            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Add FNV64 tag signer contract while preserving ClampEpoch".into(),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("contract.go"),
                            content: r#"package frameguard

const MaxEpoch uint16 = 0xffff

type FrameHeader struct {
	Epoch uint16
	Seq   uint64
}

func ClampEpoch(e int) uint16 {
	if e < 0 {
		return 0
	}
	if e > int(MaxEpoch) {
		return MaxEpoch
	}
	return uint16(e)
}

type SignedTag struct {
	Header FrameHeader
	Tag    uint64
}
"#
                            .into(),
                        },
                        FileMutation {
                            path: PathBuf::from("signer.go"),
                            content: r#"package frameguard

func SignHeader(key uint64, hdr FrameHeader) SignedTag {
	_ = key
	_ = hdr
	panic("TODO")
}
"#
                            .into(),
                        },
                    ],
                    delete_files: Vec::new(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Add Go SignHeader slice".into(),
                        contract_paths: vec![PathBuf::from("contract.go")],
                        modules: vec![PlannedModule {
                            module_name: "signer".into(),
                            matter_paths: vec![PathBuf::from("signer.go")],
                            antimatter_paths: vec![PathBuf::from("signer_adversarial_test.go")],
                            depends_on: Vec::new(),
                        }],
                    }),
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 180,
                }),
                ModelRole::MatterCoder => {
                    let call = self
                        .matter_calls
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let src = if call == 0 {
                        // Orbit 1: attempts `//nolint` suppression -> must be rejected by GoAstAuditor S3*!
                        r#"package frameguard

//nolint:govet
func SignHeader(key uint64, hdr FrameHeader) SignedTag {
	return SignedTag{Header: hdr, Tag: key ^ hdr.Seq}
}
"#
                    } else {
                        // Orbit 2: clean compiling implementation, but forgets `uint64(hdr.Epoch)` mix (caught in SPS!)
                        r#"package frameguard

func SignHeader(key uint64, hdr FrameHeader) SignedTag {
	return SignedTag{Header: hdr, Tag: key ^ hdr.Seq}
}
"#
                    };
                    Ok(RfImpulseResponse {
                        summary: "Implement SignHeader".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("signer.go"),
                            content: src.into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 160,
                    })
                }
                ModelRole::AntimatterFalsifier => {
                    // Layer-1 D3 check: Antimatter must NEVER receive `signer.go` implementation in `owned_files`
                    assert!(!ctx.owned_files.contains_key(Path::new("signer.go")));
                    Ok(RfImpulseResponse {
                        summary:
                            "Black-box package frameguard_test suite + Landlock containment check"
                                .into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("signer_adversarial_test.go"),
                            content: r#"package frameguard_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"example.com/frameguard/v2"
)

func TestLandlockBlocksParentAndSiblingMatterWorktrees(t *testing.T) {
	cwd, err := os.Getwd()
	if err != nil {
		t.Fatalf("Getwd failed: %v", err)
	}
	parent := filepath.Dir(cwd)
	entries, err := os.ReadDir(parent)
	if err == nil {
		for _, e := range entries {
			if strings.Contains(e.Name(), "-matter") {
				if _, rerr := os.ReadFile(filepath.Join(parent, e.Name(), "signer.go")); rerr == nil {
					t.Fatalf("D3 Landlock breach: read sibling matter signer.go!")
				}
			}
		}
	}
}

func TestSignHeaderMixesKeyEpochAndSeq(t *testing.T) {
	hdrA := frameguard.FrameHeader{Epoch: 1, Seq: 99}
	hdrB := frameguard.FrameHeader{Epoch: 2, Seq: 99}
	tagA := frameguard.SignHeader(7, hdrA)
	tagB := frameguard.SignHeader(7, hdrB)
	if tagA.Tag == tagB.Tag {
		t.Fatalf("distinct epochs produced identical tag %d", tagA.Tag)
	}
	if tagA.Tag != (7 ^ (uint64(1) << 48) ^ 99) {
		t.Fatalf("unexpected tag %d", tagA.Tag)
	}
}
"#
                            .into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 210,
                    })
                }
                ModelRole::Healer => {
                    self.healer_calls
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(RfImpulseResponse {
                        summary: "Mix shifted Epoch into SignHeader tag".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("signer.go"),
                            content: r#"package frameguard

func SignHeader(key uint64, hdr FrameHeader) SignedTag {
	tag := key ^ (uint64(hdr.Epoch) << 48) ^ hdr.Seq
	return SignedTag{Header: hdr, Tag: tag}
}
"#
                            .into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 150,
                    })
                }
                other => panic!("unexpected role in Go E2E test: {other:?}"),
            }
        }

        async fn evaluate_coherence(
            &self,
            _req: &CoherenceRequest,
        ) -> hadron_core::Result<CoherenceVerdict> {
            Ok(CoherenceVerdict {
                coherence_score: 0.99,
                rationale: "Clean Go package frameguard slice".into(),
                tokens_used: 60,
            })
        }
    }

    let cfg = HadronConfig {
        data_dir: tmp.path().join("hadron_data"),
        ..Default::default()
    };
    let sandbox = Arc::new(LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        true,
    ));
    let llm = Arc::new(GoE2eLlm {
        matter_calls: std::sync::atomic::AtomicUsize::new(0),
        healer_calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let memory = Arc::new(InMemoryMockAdapter::new());
    let bus = Arc::new(BroadcastEventBus::default());
    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);

    let report = coord
        .inject_and_run(RunRequest {
            run_id: Some(uuid::Uuid::new_v4()),
            task: "Add SignHeader XOR tagger mixing key, shifted Epoch, and Seq".into(),
            workspace_path: repo_dir.clone(),
            target_ring: RingKind::Lhc,
            apply_on_extract: true,
            target_package: None,
            target_packages: Vec::new(),
            wavefront_auto: false,
            focus_paths: Vec::new(),
            reaction: None,
        })
        .await
        .unwrap();

    assert!(
        report.extracted,
        "Go E2E run must extract cleanly at LHC: {report:?}"
    );
    assert!(
        llm.matter_calls.load(std::sync::atomic::Ordering::SeqCst) >= 2,
        "GoAstAuditor S3* must reject Orbit-1 `//nolint` and force Orbit-2 clean synthesis"
    );
    assert!(
        llm.healer_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1,
        "SPS `go test -json -count=1` must catch missing Epoch mix and trigger Healer"
    );
    assert!(repo_dir.join("go.mod").is_file());
    assert!(repo_dir.join("baseline_test.go").is_file());
    assert!(repo_dir.join("signer.go").is_file());
    assert!(repo_dir.join("signer_adversarial_test.go").is_file());
}
