use crate::config::{HadronConfig, ModelRole};
use crate::error::{HadronError, Result};
use crate::flight::FlightRecorderSink;
use crate::immune::{
    compute_failure_fingerprint, recall_immune_remedies, record_healing_remodeling,
};
use crate::model::{
    Bunch, BunchPlan, CollimatorReport, DetectorReport, DumpReason, EnergyVector, HadronEvent,
    Octant, OrbitSnapshot, Particle, ParticleStatus, PlannedModule, Polarity, RingKind,
    RunStateSnapshot,
};
use crate::morphogen::{OrbitMorphogenImpulse, tick_morphogens};
use crate::ports::{
    BunchWorktrees, CerebroMemoryType, CoherenceRequest, EventSink, LlmPort, MemoryPort,
    MemoryScope, RecallQuery, RememberRequest, RfPromptContext, SandboxPort,
};
use crate::vsm::{
    AlgedonicChannel, AlgedonicKind, AlgedonicSeverity, AlgedonicSignal, CycleCheckOutcome,
    System3PidController, record_ast_hash_and_check_cycle, schedule_bunch_particles,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRequest {
    #[serde(default)]
    pub run_id: Option<Uuid>,
    pub task: String,
    pub workspace_path: PathBuf,
    pub target_ring: RingKind,
    pub apply_on_extract: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub run_id: Uuid,
    pub extracted: bool,
    pub final_ring: RingKind,
    pub final_energy: EnergyVector,
    pub final_composite: f32,
    pub total_orbits: u32,
    pub total_tokens_used: u64,
    pub extracted_diff: Option<String>,
    pub snapshot: RunStateSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterventionAction {
    Abort,
    AmendContract,
    ForceExtract,
    TriggerS4Pivot,
}

/// Core cybernetic accelerator engine shared identically across CLI, MCP, and ACP surfaces.
pub struct OrganismCoordinator {
    config: HadronConfig,
    memory: Arc<dyn MemoryPort>,
    sandbox: Arc<dyn SandboxPort>,
    llm: Arc<dyn LlmPort>,
    events: Arc<dyn EventSink>,
    active_flight: Mutex<Option<Arc<dyn EventSink>>>,
    algedonic: AlgedonicChannel,
}

impl OrganismCoordinator {
    pub fn new(
        config: HadronConfig,
        memory: Arc<dyn MemoryPort>,
        sandbox: Arc<dyn SandboxPort>,
        llm: Arc<dyn LlmPort>,
        events: Arc<dyn EventSink>,
    ) -> Self {
        Self {
            config,
            memory,
            sandbox,
            llm,
            events,
            active_flight: Mutex::new(None),
            algedonic: AlgedonicChannel::new(),
        }
    }

    fn emit(&self, event: HadronEvent) {
        let sink = self
            .active_flight
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| self.events.clone());
        sink.emit(event);
    }

    pub fn config(&self) -> &HadronConfig {
        &self.config
    }

    pub fn algedonic(&self) -> &AlgedonicChannel {
        &self.algedonic
    }

    pub fn events(&self) -> &Arc<dyn EventSink> {
        &self.events
    }

    pub fn intervene(&self, run_id: Uuid, action: InterventionAction, note: Option<String>) {
        if action == InterventionAction::Abort {
            let msg = note.unwrap_or_else(|| "System 5 manual abort".to_string());
            self.algedonic.trigger(AlgedonicSignal {
                run_id,
                source_particle: None,
                severity: AlgedonicSeverity::Critical,
                kind: AlgedonicKind::ManualAbort { note: msg.clone() },
            });
            self.emit(HadronEvent::AlgedonicAlert {
                run_id,
                severity: "critical".to_string(),
                message: msg,
            });
        }
    }

    /// Executes the full four-ring cybernetic acceleration loop (`Linac -> Ps -> Sps -> Lhc`).
    pub async fn inject_and_run(&self, req: RunRequest) -> Result<RunReport> {
        let run_id = req.run_id.unwrap_or_else(Uuid::new_v4);
        let bunch_id = Uuid::new_v4();

        if let Ok(rec) = FlightRecorderSink::open(
            run_id,
            &req.workspace_path,
            &self.config.data_dir,
            self.events.clone(),
        ) && let Ok(mut guard) = self.active_flight.lock()
        {
            *guard = Some(Arc::new(rec));
        }

        // Persist an initial `"circulating"` snapshot immediately so `hadron_poll` / `hadron_status`
        // observe the run before the first Linac RF impulse finishes.
        let initial_snap = RunStateSnapshot {
            run_id,
            task: req.task.clone(),
            workspace_path: req.workspace_path.clone(),
            target_ring: req.target_ring,
            status: "circulating".to_string(),
            bunches: Vec::new(),
            particles: Vec::new(),
            pid_output: 0.0,
            active_permits: self.config.vsm.max_concurrent_permits,
            current_diff_cap: self.config.vsm.initial_diff_line_cap,
            total_tokens_used: 0,
            extracted_branch: None,
            algedonic_alerts: Vec::new(),
            updated_at: Utc::now(),
        };
        let _ = save_run_snapshot(&self.config.data_dir, &initial_snap);

        self.emit(HadronEvent::RunStarted {
            run_id,
            task: req.task.clone(),
            target_ring: req.target_ring,
            workspace_path: Some(req.workspace_path.clone()),
        });

        let boot_res = tokio::select! {
            biased;
            _ = self.algedonic.cancelled() => Err(HadronError::AlgedonicHalt(
                "Execution halted by VSM System 5 Algedonic cancellation".to_string(),
            )),
            res = async {
                if self
                    .memory
                    .bootstrap_session(&req.task, "hadron:coordinator")
                    .await
                    .is_ok()
                {
                    self.emit(HadronEvent::CerebroActivity {
                        run_id,
                        op: "bootstrap".to_string(),
                        scope_label: "hadron:coordinator".to_string(),
                        count: 1,
                        has_champion: false,
                        detail: "Cognitive bootstrap primed".to_string(),
                    });
                }
                self.sandbox
                    .prepare_bunch_worktrees(&req.workspace_path, run_id, bunch_id)
                    .await
            } => res,
        };

        let worktrees = match boot_res {
            Ok(wt) => wt,
            Err(err) => {
                self.finalize_aborted_or_failed_run(&req, run_id, &err)
                    .await;
                return Err(err);
            }
        };

        let run_res = tokio::select! {
            biased;
            _ = self.algedonic.cancelled() => Err(HadronError::AlgedonicHalt(
                "Execution halted by VSM System 5 Algedonic cancellation".to_string(),
            )),
            res = self.run_rings_inner(req.clone(), run_id, bunch_id, worktrees.clone()) => res,
        };

        match run_res {
            Ok(rep) => Ok(rep),
            Err(err) => {
                let _ = self
                    .sandbox
                    .cleanup_bunch_worktrees(&req.workspace_path, &worktrees)
                    .await;
                self.finalize_aborted_or_failed_run(&req, run_id, &err)
                    .await;
                Err(err)
            }
        }
    }

    async fn finalize_aborted_or_failed_run(
        &self,
        req: &RunRequest,
        run_id: Uuid,
        err: &HadronError,
    ) {
        let is_abort = matches!(err, HadronError::AlgedonicHalt(_));
        let status_label = if is_abort { "aborted" } else { "failed" };

        let mut snap =
            load_run_snapshot(&self.config.data_dir, run_id).unwrap_or_else(|_| RunStateSnapshot {
                run_id,
                task: req.task.clone(),
                workspace_path: req.workspace_path.clone(),
                target_ring: req.target_ring,
                status: status_label.to_string(),
                bunches: Vec::new(),
                particles: Vec::new(),
                pid_output: 0.0,
                active_permits: self.config.vsm.max_concurrent_permits,
                current_diff_cap: self.config.vsm.initial_diff_line_cap,
                total_tokens_used: 0,
                extracted_branch: None,
                algedonic_alerts: Vec::new(),
                updated_at: Utc::now(),
            });

        let total_orbits: u32 = snap.particles.iter().map(|p| p.orbit_count).sum();
        let total_tokens = snap.total_tokens_used;
        snap.status = status_label.to_string();
        let err_msg = err.to_string();
        if !snap.algedonic_alerts.iter().any(|a| a == &err_msg) {
            snap.algedonic_alerts.push(err_msg.clone());
        }
        snap.updated_at = Utc::now();
        let _ = save_run_snapshot(&self.config.data_dir, &snap);

        if is_abort {
            let trace_ok = self
                .memory
                .remember(RememberRequest {
                    content: format!(
                        "Run {run_id} halted via VSM System 5 P6 manual beam dump: {err_msg} (task: '{}')",
                        req.task
                    ),
                    memory_type: CerebroMemoryType::Episodic,
                    salience: Some(0.85),
                    tags: vec!["hadron:abort".to_string(), "hadron:p6_dump".to_string()],
                    scope: MemoryScope::Shared {
                        role_agent_id: "hadron:s5".to_string(),
                    },
                    link_to_ids: Vec::new(),
                })
                .await
                .is_ok();
            if trace_ok {
                self.emit(HadronEvent::CerebroActivity {
                    run_id,
                    op: "remember_abort".to_string(),
                    scope_label: "shared (hadron:s5)".to_string(),
                    count: 1,
                    has_champion: false,
                    detail: "Recorded Episodic P6 manual beam dump trace".to_string(),
                });
            }
        }

        self.emit(HadronEvent::RunCompleted {
            run_id,
            extracted: false,
            branch_or_patch: None,
            total_orbits,
            total_tokens,
        });
        if let Ok(mut guard) = self.active_flight.lock() {
            *guard = None;
        }
    }

    async fn run_rings_inner(
        &self,
        req: RunRequest,
        run_id: Uuid,
        bunch_id: Uuid,
        worktrees: BunchWorktrees,
    ) -> Result<RunReport> {
        let mut pid = System3PidController::new(self.config.vsm.clone());
        let mut total_orbits = 0u32;
        let mut total_tokens = 0u64;
        let mut algedonic_alerts: Vec<String> = Vec::new();
        let mut downshift_requested = false;

        // -------------------------------------------------------------------
        // RING 1: LINAC (Intent -> Neutral Compiling ContractParticle + DAG)
        // -------------------------------------------------------------------
        let mut contract_particle = Particle::new(
            bunch_id,
            run_id,
            Polarity::Neutral,
            "contract::root",
            vec![PathBuf::from("src/lib.rs")],
            RingKind::Linac,
        );
        self.emit(HadronEvent::ParticleSpawned {
            run_id,
            bunch_id,
            particle_id: contract_particle.id,
            module_name: contract_particle.module_name.clone(),
            polarity: Polarity::Neutral,
            ring: RingKind::Linac,
            owned_paths: contract_particle.owned_paths.clone(),
        });

        let readonly_manifest =
            std::fs::read_to_string(worktrees.matter_dir.join("Cargo.toml")).ok();
        let mut contract_files: BTreeMap<PathBuf, String> =
            read_existing_files(&worktrees.matter_dir, &[PathBuf::from("src/lib.rs")]);
        if let Some(manifest) = &readonly_manifest {
            contract_files.insert(PathBuf::from("Cargo.toml"), manifest.clone());
        }
        let mut bunch_plan = default_bunch_plan(&req.task);
        let mut linac_cleared = false;

        for _ in 0..self.config.rings.linac.max_orbits {
            self.check_cancelled()?;
            total_orbits += 1;
            contract_particle.orbit_count += 1;
            let energy_before = contract_particle.energy;

            let (_, _, diff_cap) = pid.current_state();
            let model_id = self
                .config
                .llm
                .resolve_model(ModelRole::SpecArchitect, false)
                .to_string();

            self.emit(HadronEvent::OctantEntered {
                run_id,
                particle_id: contract_particle.id,
                module_name: contract_particle.module_name.clone(),
                polarity: Polarity::Neutral,
                ring: RingKind::Linac,
                octant: Octant::RfCavity,
                orbit: contract_particle.orbit_count,
                detail: format!("role=SpecArchitect model={model_id} diff_cap={diff_cap}"),
            });

            let ctx = RfPromptContext {
                role: ModelRole::SpecArchitect,
                model_id,
                temperature: self.config.llm.default_temperature,
                diff_line_cap: diff_cap,
                task_goal: req.task.clone(),
                module_name: contract_particle.module_name.clone(),
                ring: RingKind::Linac,
                polarity: Polarity::Neutral,
                contract_files: contract_files.clone(),
                owned_files: contract_files.clone(),
                active_diagnostics: contract_particle.active_diagnostics.clone(),
                recalled_memories: Vec::new(),
                morphogens: contract_particle.morphogens,
                request_mitosis: false,
                cytokinesis_stem: None,
                allowed_owned_paths: Vec::new(),
                mass_ceiling_loc: self.config.morphogens.mass_ceiling_loc,
            };

            let rf = match self.llm.execute_rf_impulse(&ctx).await {
                Ok(v) => v,
                Err(e) if is_recoverable_rf_error(&e) => {
                    contract_particle.active_diagnostics = vec![rf_envelope_diagnostic(&e)];
                    let _ = pid.observe_orbit_wave(contract_particle.orbit_count, true, 1, 0.0);
                    continue;
                }
                Err(e) => return Err(e),
            };
            total_tokens += u64::from(rf.tokens_used);

            if let Some(plan) = rf.bunch_plan {
                bunch_plan = plan;
            }
            if !rf.files.is_empty() {
                let rs_only: Vec<_> = rf
                    .files
                    .into_iter()
                    .filter(|f| f.path != Path::new("Cargo.toml"))
                    .collect();
                self.sandbox
                    .seed_contract_files(&worktrees, &rs_only)
                    .await?;
                contract_files.clear();
                if let Some(manifest) = &readonly_manifest {
                    contract_files.insert(PathBuf::from("Cargo.toml"), manifest.clone());
                }
                let mut owned_rs = Vec::new();
                for f in &rs_only {
                    contract_files.insert(f.path.clone(), f.content.clone());
                    owned_rs.push(f.path.clone());
                }
                if !owned_rs.is_empty() {
                    contract_particle.owned_paths = owned_rs;
                }
            }

            self.emit(HadronEvent::OctantEntered {
                run_id,
                particle_id: contract_particle.id,
                module_name: contract_particle.module_name.clone(),
                polarity: Polarity::Neutral,
                ring: RingKind::Linac,
                octant: Octant::Collimator,
                orbit: contract_particle.orbit_count,
                detail: "cargo check + clippy + S3* AST audit".to_string(),
            });
            let col = self
                .sandbox
                .run_collimator(
                    &worktrees.matter_dir,
                    &worktrees.shared_target_dir,
                    &contract_particle.owned_paths,
                    Polarity::Neutral,
                    0,
                )
                .await?;
            self.emit_collimator_event(
                run_id,
                contract_particle.id,
                &contract_particle.module_name,
                Polarity::Neutral,
                RingKind::Linac,
                &col,
            );

            // In Linac, `todo!()` stubs in trait/struct methods are explicitly expected (`kinetic = 1.0` on clean compile).
            let kinetic = if col.compiled && col.ast_audit.betrayals.is_empty() {
                1.0
            } else {
                0.0
            };
            let focus = if col.compiled {
                (1.0 - 0.10 * (col.warning_count as f32)).clamp(0.2, 1.0)
            } else {
                0.0
            };
            let coherence = if col.compiled { 0.85 } else { 0.0 };

            contract_particle.energy = EnergyVector {
                kinetic,
                focus,
                luminosity: 0.0,
                coherence,
            };
            contract_particle.active_diagnostics = col.diagnostics;
            contract_particle.last_pub_api_hash = col.ast_audit.pub_api_hash;

            let dir = pid.observe_orbit_wave(contract_particle.orbit_count, !col.compiled, 1, 0.0);
            downshift_requested = dir.request_tier_downshift;

            let comp = contract_particle.energy.composite(RingKind::Linac);
            contract_particle.history.push(OrbitSnapshot {
                orbit: contract_particle.orbit_count,
                ring: RingKind::Linac,
                energy_before,
                energy_after: contract_particle.energy,
                ast_hash: col.ast_audit.canonical_ast_hash,
                pub_api_hash: col.ast_audit.pub_api_hash,
                compiler_errors: col.error_count,
                failed_tests: 0,
                tokens_used: rf.tokens_used,
                summary: rf.summary,
                timestamp: Utc::now(),
            });

            self.emit(HadronEvent::OrbitCompleted {
                run_id,
                bunch_id,
                particle_id: contract_particle.id,
                module_name: contract_particle.module_name.clone(),
                polarity: Polarity::Neutral,
                ring: RingKind::Linac,
                orbit: contract_particle.orbit_count,
                energy: contract_particle.energy,
                composite: comp,
                morphogens: contract_particle.morphogens,
            });

            if col.compiled && comp >= self.config.rings.linac.min_composite {
                linac_cleared = true;
                break;
            }
        }

        let mut bunch = Bunch {
            id: bunch_id,
            run_id,
            goal_summary: bunch_plan.goal_summary.clone(),
            current_ring: RingKind::Linac,
            contract_particle_id: contract_particle.id,
            contract_paths: contract_files.keys().cloned().collect(),
            contract_frozen_orbits: 1,
            matter_particles: Vec::new(),
            antimatter_particles: Vec::new(),
            dependency_edges: Vec::new(),
            worktree_root: worktrees.collider_dir.clone(),
        };

        if !linac_cleared {
            contract_particle.status = ParticleStatus::Apoptosed {
                ring: RingKind::Linac,
                reason: DumpReason::MaxOrbitsExceeded {
                    max_orbits: self.config.rings.linac.max_orbits,
                },
            };
            return self
                .finalize_run(
                    &req,
                    run_id,
                    &worktrees,
                    bunch,
                    vec![contract_particle],
                    &pid,
                    total_orbits,
                    total_tokens,
                    false,
                    algedonic_alerts,
                )
                .await;
        }

        // Freeze Neutral Contract into Shared CerebroCortex memory visible to both beams!
        let contract_summary = contract_files
            .iter()
            .map(|(p, c)| format!("// {}\n{}", p.display(), c))
            .collect::<Vec<_>>()
            .join("\n\n");
        let frozen_contract_mem_id = self
            .memory
            .remember(RememberRequest {
                content: format!("Frozen Linac Contract:\n{contract_summary}"),
                memory_type: CerebroMemoryType::Semantic,
                salience: Some(0.85),
                tags: vec!["hadron:contract".to_string(), format!("bunch:{bunch_id}")],
                scope: MemoryScope::Shared {
                    role_agent_id: "hadron:spec".to_string(),
                },
                link_to_ids: Vec::new(),
            })
            .await?;
        self.emit(HadronEvent::CerebroActivity {
            run_id,
            op: "remember".to_string(),
            scope_label: "shared (hadron:spec)".to_string(),
            count: contract_files.len(),
            has_champion: false,
            detail: format!(
                "Froze Neutral contract ({}) -> {}",
                contract_files.len(),
                frozen_contract_mem_id
            ),
        });

        if req.target_ring == RingKind::Linac {
            contract_particle.status = ParticleStatus::Extracted;
            return self
                .finalize_run(
                    &req,
                    run_id,
                    &worktrees,
                    bunch,
                    vec![contract_particle],
                    &pid,
                    total_orbits,
                    total_tokens,
                    true,
                    algedonic_alerts,
                )
                .await;
        }

        // -------------------------------------------------------------------
        // RING 2: PS (Counter-Rotating Matter & Antimatter Single-Module Orbits)
        // -------------------------------------------------------------------
        self.emit(HadronEvent::RingTransition {
            run_id,
            bunch_id,
            from: RingKind::Linac,
            to: RingKind::Ps,
        });
        bunch.current_ring = RingKind::Ps;

        let mut beam_particles: Vec<Particle> = Vec::new();
        let mut module_to_matter_id: HashMap<String, Uuid> = HashMap::new();

        for pm in &bunch_plan.modules {
            let mp = Particle::new(
                bunch_id,
                run_id,
                Polarity::Matter,
                pm.module_name.clone(),
                pm.matter_paths.clone(),
                RingKind::Ps,
            );
            self.emit(HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: mp.id,
                module_name: mp.module_name.clone(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: mp.owned_paths.clone(),
            });
            module_to_matter_id.insert(pm.module_name.clone(), mp.id);
            bunch.matter_particles.push(mp.id);
            beam_particles.push(mp);

            if !pm.antimatter_paths.is_empty() {
                let ap = Particle::new(
                    bunch_id,
                    run_id,
                    Polarity::Antimatter,
                    pm.module_name.clone(),
                    pm.antimatter_paths.clone(),
                    RingKind::Ps,
                );
                self.emit(HadronEvent::ParticleSpawned {
                    run_id,
                    bunch_id,
                    particle_id: ap.id,
                    module_name: ap.module_name.clone(),
                    polarity: Polarity::Antimatter,
                    ring: RingKind::Ps,
                    owned_paths: ap.owned_paths.clone(),
                });
                bunch.antimatter_particles.push(ap.id);
                beam_particles.push(ap);
            }
        }

        for pm in &bunch_plan.modules {
            if let Some(&down_id) = module_to_matter_id.get(&pm.module_name) {
                for dep_name in &pm.depends_on {
                    if let Some(&up_id) = module_to_matter_id.get(dep_name) {
                        bunch.dependency_edges.push((up_id, down_id));
                    }
                }
            }
        }

        let mut ps_cleared = false;
        let mut mitosis_flags: HashMap<Uuid, bool> = HashMap::new();
        let mitosis_threshold = self.config.morphogens.mitosis_mass_threshold;

        for ps_wave in 1..=self.config.rings.ps.max_orbits {
            self.check_cancelled()?;
            let sched = schedule_bunch_particles(
                &mut beam_particles,
                RingKind::Ps,
                self.config.rings.ps.max_bunch_spread + 0.10,
            );
            self.emit(HadronEvent::PhaseLockUpdated {
                run_id,
                ring: RingKind::Ps,
                ready_particles: sched.ordered_ready.clone(),
                phase_locked_particles: sched.phase_locked.clone(),
                energy_spread: sched.spread,
            });
            if sched.ordered_ready.is_empty() {
                break;
            }

            let bunch_active_count = sched
                .ordered_ready
                .iter()
                .filter(|&&pid_cand| {
                    beam_particles
                        .iter()
                        .find(|p| p.id == pid_cand)
                        .is_some_and(|p| {
                            !is_particle_ps_ready(
                                p,
                                self.config.rings.ps.min_focus,
                                mitosis_threshold,
                            )
                        })
                })
                .count()
                .max(1);
            pid.begin_wave();

            let mut impulses: HashMap<Uuid, OrbitMorphogenImpulse> = HashMap::new();

            for pid_to_run in sched.ordered_ready {
                let Some(p_idx) = beam_particles.iter().position(|p| p.id == pid_to_run) else {
                    continue;
                };
                if is_particle_ps_ready(
                    &beam_particles[p_idx],
                    self.config.rings.ps.min_focus,
                    mitosis_threshold,
                ) {
                    continue;
                }

                total_orbits += 1;
                let imp = self
                    .run_single_ps_orbit(
                        &req.task,
                        &worktrees,
                        &contract_files,
                        &frozen_contract_mem_id,
                        &mut beam_particles[p_idx],
                        &mut pid,
                        bunch_active_count,
                        &mut downshift_requested,
                        mitosis_flags.get(&pid_to_run).copied().unwrap_or(false),
                        &mut total_tokens,
                        &mut algedonic_alerts,
                    )
                    .await?;
                impulses.insert(pid_to_run, imp);
            }

            let (u_out, active_permits, diff_line_cap) = pid.current_state();
            self.emit(HadronEvent::S3HomeostatWave {
                run_id,
                ring: RingKind::Ps,
                wave: ps_wave,
                u_output: u_out,
                ema_failure: pid.ema_failure(),
                active_permits,
                diff_line_cap,
                consecutive_green_waves: pid.consecutive_green_waves(),
            });

            let morph_rep = tick_morphogens(
                &mut beam_particles,
                &bunch.dependency_edges,
                &impulses,
                &self.config.morphogens,
            );
            mitosis_flags.clear();
            for m_id in morph_rep.mitosis_candidates {
                mitosis_flags.insert(m_id, true);
                if let Some(p) = beam_particles.iter_mut().find(|p| p.id == m_id) {
                    let unlocked_stem = p.try_unlock_cytokinesis(mitosis_threshold);
                    self.emit(HadronEvent::ParticleFission {
                        run_id,
                        parent_id: m_id,
                        children: Vec::new(),
                        mass: p.morphogens.mass,
                        unlocked_subtree: unlocked_stem.as_ref().map(|s| format!("src/{s}/*.rs")),
                        max_file_loc: p.max_single_file_loc,
                    });
                }
            }

            self.persist_snapshot(
                run_id,
                &req,
                "circulating_ps",
                &bunch,
                &contract_particle,
                &beam_particles,
                &pid,
                total_tokens,
                None,
                &algedonic_alerts,
            )?;

            if beam_particles
                .iter()
                .any(|p| matches!(p.status, ParticleStatus::Apoptosed { .. }))
            {
                break;
            }

            let all_ready = beam_particles.iter().all(|p| {
                is_particle_ps_ready(p, self.config.rings.ps.min_focus, mitosis_threshold)
            });
            if all_ready {
                ps_cleared = true;
                break;
            }
        }

        if !ps_cleared {
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            return self
                .finalize_run(
                    &req,
                    run_id,
                    &worktrees,
                    bunch,
                    all_p,
                    &pid,
                    total_orbits,
                    total_tokens,
                    false,
                    algedonic_alerts,
                )
                .await;
        }

        if req.target_ring == RingKind::Ps {
            for p in &mut beam_particles {
                p.status = ParticleStatus::Extracted;
            }
            let all_matter_paths = collect_polarity_paths(&beam_particles, Polarity::Matter);
            let all_anti_paths = collect_polarity_paths(&beam_particles, Polarity::Antimatter);
            self.sandbox
                .sync_collider_worktree(&worktrees, &all_matter_paths, &all_anti_paths)
                .await?;
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            return self
                .finalize_run(
                    &req,
                    run_id,
                    &worktrees,
                    bunch,
                    all_p,
                    &pid,
                    total_orbits,
                    total_tokens,
                    true,
                    algedonic_alerts,
                )
                .await;
        }

        // -------------------------------------------------------------------
        // RING 3: SPS (Matter x Antimatter Collision Chamber & Immune Healing)
        // -------------------------------------------------------------------
        self.emit(HadronEvent::RingTransition {
            run_id,
            bunch_id,
            from: RingKind::Ps,
            to: RingKind::Sps,
        });
        bunch.current_ring = RingKind::Sps;
        for p in &mut beam_particles {
            p.status = ParticleStatus::Circulating {
                ring: RingKind::Sps,
                octant: Octant::Detector,
            };
        }

        let mut sps_cleared = false;
        let mut pending_heal_audit: Option<(String, Option<String>, String)> = None;

        for _ in 0..self.config.rings.sps.max_orbits {
            self.check_cancelled()?;
            let all_matter_paths = collect_polarity_paths(&beam_particles, Polarity::Matter);
            let all_anti_paths = collect_polarity_paths(&beam_particles, Polarity::Antimatter);

            self.sandbox
                .sync_collider_worktree(&worktrees, &all_matter_paths, &all_anti_paths)
                .await?;

            let mut all_paths = all_matter_paths.clone();
            all_paths.extend(all_anti_paths.clone());

            let col = self
                .sandbox
                .run_collimator(
                    &worktrees.collider_dir,
                    &worktrees.shared_target_dir,
                    &all_paths,
                    Polarity::Matter,
                    0,
                )
                .await?;
            self.emit_collimator_event(
                run_id,
                contract_particle.id,
                "collider::sps",
                Polarity::Neutral,
                RingKind::Sps,
                &col,
            );

            let det = if col.compiled && col.ast_audit.betrayals.is_empty() {
                let d = self
                    .sandbox
                    .run_detector(
                        &worktrees.collider_dir,
                        &worktrees.shared_target_dir,
                        RingKind::Sps,
                    )
                    .await?;
                self.emit_detector_event(run_id, RingKind::Sps, &d);
                d
            } else {
                Default::default()
            };

            let luminosity = if !col.compiled || !col.ast_audit.betrayals.is_empty() {
                0.0
            } else if det.total_tests == 0 {
                if det.passed { 1.0 } else { 0.0 }
            } else {
                (det.passed_tests as f32 / det.total_tests as f32).clamp(0.0, 1.0)
            };

            let kinetic = col.ast_audit.kinetic_score(col.compiled);
            let focus = if col.compiled {
                (1.0 - 0.10 * (col.warning_count as f32)).clamp(0.2, 1.0)
            } else {
                0.0
            };

            for p in &mut beam_particles {
                p.energy.kinetic = kinetic;
                p.energy.focus = focus;
                p.energy.luminosity = luminosity;
                p.energy.coherence = 0.85;
            }

            let collision_passed = col.compiled
                && col.ast_audit.betrayals.is_empty()
                && det.passed
                && luminosity >= self.config.rings.sps.min_luminosity;

            // Stage 4 Immune Remodeling if a Healer repair ran on the immediately preceding orbit!
            if let Some((fp, applied_skill, summary)) = pending_heal_audit.take() {
                let _ = record_healing_remodeling(
                    self.memory.as_ref(),
                    applied_skill.as_deref(),
                    &fp,
                    &summary,
                    collision_passed,
                )
                .await;
                self.emit(HadronEvent::CerebroActivity {
                    run_id,
                    op: if collision_passed {
                        "store_skill".to_string()
                    } else {
                        "immune_loss".to_string()
                    },
                    scope_label: "shared (hadron:healer)".to_string(),
                    count: 1,
                    has_champion: collision_passed,
                    detail: format!(
                        "{} for `{fp}`: {summary}",
                        if collision_passed {
                            "Minted Procedural repair skill"
                        } else {
                            "Recorded Affective dead-end"
                        }
                    ),
                });
            }

            let _ = pid.observe_orbit(!collision_passed, 0.2);

            if collision_passed {
                bunch.contract_frozen_orbits += 1;
                let min_comp = beam_particles
                    .iter()
                    .map(|p| p.energy.composite(RingKind::Sps))
                    .fold(1.0f32, f32::min);
                if min_comp >= self.config.rings.sps.min_composite
                    && bunch.contract_frozen_orbits
                        >= self.config.rings.sps.min_frozen_contract_orbits
                {
                    sps_cleared = true;
                    break;
                }
                // One more quiet verification revolution freezes contract_frozen_orbits >= 2 with zero LLM tokens!
                continue;
            }

            // Collision failed -> Route Adaptive Immune Healer to Antimatter if ONLY `tests/*` failed to compile,
            // otherwise route Healer to Matter implementations!
            let mut combined_diags = col.diagnostics.clone();
            combined_diags.extend(det.diagnostics.clone());
            let fingerprint = compute_failure_fingerprint(&combined_diags)
                .unwrap_or_else(|| "sps:collision_mismatch".to_string());

            let heal_antimatter_only = !col.compiled
                && !col.diagnostics.is_empty()
                && col
                    .diagnostics
                    .iter()
                    .filter(|d| d.level == crate::model::DiagnosticLevel::Error)
                    .all(|d| d.file.starts_with("tests"));
            let target_polarity = if heal_antimatter_only {
                Polarity::Antimatter
            } else {
                Polarity::Matter
            };

            // Attribute SPS collision failures to specific module(s) whenever every diagnostic
            // points to `src/<module>*` or `tests/<module>*`, avoiding wasted Healer calls on
            // unrelated green modules and preventing bystander no-ops from clobbering `pending_heal_audit`.
            let implicated_modules: Vec<String> =
                if target_polarity == Polarity::Matter && !combined_diags.is_empty() {
                    let matter_names: Vec<String> = beam_particles
                        .iter()
                        .filter(|bp| bp.polarity == Polarity::Matter)
                        .map(|bp| bp.module_name.clone())
                        .collect();
                    let mut matched = Vec::new();
                    let mut all_attributed = true;
                    for d in &combined_diags {
                        let file_str = d.file.to_string_lossy();
                        let found = matter_names.iter().find(|m| {
                            file_str.starts_with(&format!("src/{m}.rs"))
                                || file_str.starts_with(&format!("src/{m}/"))
                                || file_str.starts_with(&format!("tests/{m}_"))
                                || file_str == format!("tests/{m}.rs")
                        });
                        if let Some(m_name) = found {
                            if !matched.contains(m_name) {
                                matched.push(m_name.clone());
                            }
                        } else {
                            all_attributed = false;
                            break;
                        }
                    }
                    if all_attributed { matched } else { Vec::new() }
                } else {
                    Vec::new()
                };

            for p in beam_particles.iter_mut().filter(|p| {
                p.polarity == target_polarity
                    && (implicated_modules.is_empty()
                        || implicated_modules.contains(&p.module_name))
            }) {
                if p.healer_attempts >= self.config.vsm.max_healer_attempts {
                    p.status = ParticleStatus::Apoptosed {
                        ring: RingKind::Sps,
                        reason: DumpReason::ZeroVelocityStagnation {
                            stagnant_orbits: p.healer_attempts,
                        },
                    };
                    self.record_apoptosis_memory(p, "Exhausted SPS Healer budget")
                        .await;
                    continue;
                }

                let energy_before_heal = p.energy;
                p.healer_attempts += 1;
                p.orbit_count += 1;
                total_orbits += 1;
                let mut diags_for_healer = combined_diags.clone();
                for prev in &p.active_diagnostics {
                    if prev.code.as_deref() == Some("RF_ENVELOPE_ERR") {
                        diags_for_healer.insert(0, prev.clone());
                    }
                }
                p.active_diagnostics = diags_for_healer;
                p.status = ParticleStatus::Quarantined {
                    ring: RingKind::Sps,
                    failure_fingerprint: fingerprint.clone(),
                };
                self.emit(HadronEvent::ParticleQuarantined {
                    run_id,
                    particle_id: p.id,
                    fingerprint: fingerprint.clone(),
                });

                let remedies =
                    recall_immune_remedies(self.memory.as_ref(), &p.module_name, &fingerprint)
                        .await
                        .unwrap_or_default();
                if !remedies.is_empty() {
                    let has_champ = remedies.iter().any(|r| r.is_skill_champion);
                    self.emit(HadronEvent::CerebroActivity {
                        run_id,
                        op: "recall".to_string(),
                        scope_label: format!("immune ({})", p.module_name),
                        count: remedies.len(),
                        has_champion: has_champ,
                        detail: format!(
                            "Recalled {} immune remedy traces for `{fingerprint}`",
                            remedies.len()
                        ),
                    });
                }

                let target_wt = if p.polarity == Polarity::Antimatter {
                    &worktrees.antimatter_dir
                } else {
                    &worktrees.matter_dir
                };
                let (_, _, diff_cap) = pid.current_state();
                let owned_files = read_existing_files(target_wt, &p.owned_paths);
                let model_id = self
                    .config
                    .llm
                    .resolve_model(ModelRole::Healer, false)
                    .to_string();

                self.emit(HadronEvent::OctantEntered {
                    run_id,
                    particle_id: p.id,
                    module_name: p.module_name.clone(),
                    polarity: p.polarity,
                    ring: RingKind::Sps,
                    octant: Octant::RfCavity,
                    orbit: p.orbit_count,
                    detail: format!("role=Healer model={model_id} fp={fingerprint}"),
                });

                let ctx = RfPromptContext {
                    role: ModelRole::Healer,
                    model_id,
                    temperature: (self.config.llm.default_temperature - 0.1).max(0.0),
                    diff_line_cap: diff_cap,
                    task_goal: req.task.clone(),
                    module_name: p.module_name.clone(),
                    ring: RingKind::Sps,
                    polarity: p.polarity,
                    contract_files: contract_files.clone(),
                    owned_files,
                    active_diagnostics: p.active_diagnostics.clone(),
                    recalled_memories: remedies,
                    morphogens: p.morphogens,
                    request_mitosis: false,
                    cytokinesis_stem: p
                        .cytokinesis_unlocked
                        .then(|| p.primary_cytokinesis_stem())
                        .flatten(),
                    allowed_owned_paths: p.owned_paths.clone(),
                    mass_ceiling_loc: self.config.morphogens.mass_ceiling_loc,
                };

                let rf = match self.llm.execute_rf_impulse(&ctx).await {
                    Ok(v) => v,
                    Err(e) if is_recoverable_rf_error(&e) => {
                        p.active_diagnostics = vec![rf_envelope_diagnostic(&e)];
                        let _ = pid.observe_orbit(true, 0.2);
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                total_tokens += u64::from(rf.tokens_used);
                self.sandbox
                    .apply_owned_mutations(target_wt, &p.owned_paths, &rf.files, &rf.delete_files)
                    .await?;

                p.history.push(OrbitSnapshot {
                    orbit: p.orbit_count,
                    ring: RingKind::Sps,
                    energy_before: energy_before_heal,
                    energy_after: p.energy,
                    ast_hash: p.recent_ast_hashes.back().copied().unwrap_or(0),
                    pub_api_hash: p.last_pub_api_hash,
                    compiler_errors: col.error_count,
                    failed_tests: det.failed_tests,
                    tokens_used: rf.tokens_used,
                    summary: rf.summary.clone(),
                    timestamp: Utc::now(),
                });

                if !rf.files.is_empty() || !rf.delete_files.is_empty() {
                    pending_heal_audit = Some((
                        fingerprint.clone(),
                        rf.applied_skill_id.clone(),
                        rf.summary.clone(),
                    ));
                }
                p.status = ParticleStatus::Circulating {
                    ring: RingKind::Sps,
                    octant: Octant::Collimator,
                };
            }

            if beam_particles
                .iter()
                .any(|p| matches!(p.status, ParticleStatus::Apoptosed { .. }))
            {
                break;
            }
        }

        if !sps_cleared {
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            return self
                .finalize_run(
                    &req,
                    run_id,
                    &worktrees,
                    bunch,
                    all_p,
                    &pid,
                    total_orbits,
                    total_tokens,
                    false,
                    algedonic_alerts,
                )
                .await;
        }

        if req.target_ring == RingKind::Sps {
            for p in &mut beam_particles {
                p.status = ParticleStatus::Extracted;
            }
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            return self
                .finalize_run(
                    &req,
                    run_id,
                    &worktrees,
                    bunch,
                    all_p,
                    &pid,
                    total_orbits,
                    total_tokens,
                    true,
                    algedonic_alerts,
                )
                .await;
        }

        // -------------------------------------------------------------------
        // RING 4: LHC (Full-Workspace Stress Collision & Gated Coherence Critic)
        // -------------------------------------------------------------------
        self.emit(HadronEvent::RingTransition {
            run_id,
            bunch_id,
            from: RingKind::Sps,
            to: RingKind::Lhc,
        });
        bunch.current_ring = RingKind::Lhc;

        let all_matter_paths = collect_polarity_paths(&beam_particles, Polarity::Matter);
        let all_anti_paths = collect_polarity_paths(&beam_particles, Polarity::Antimatter);
        let mut all_paths = all_matter_paths.clone();
        all_paths.extend(all_anti_paths.clone());

        self.sandbox
            .sync_collider_worktree(&worktrees, &all_matter_paths, &all_anti_paths)
            .await?;

        let col = self
            .sandbox
            .run_collimator(
                &worktrees.collider_dir,
                &worktrees.shared_target_dir,
                &all_paths,
                Polarity::Matter,
                0,
            )
            .await?;
        self.emit_collimator_event(
            run_id,
            contract_particle.id,
            "collider::lhc",
            Polarity::Neutral,
            RingKind::Lhc,
            &col,
        );

        let det = if col.compiled && col.ast_audit.betrayals.is_empty() {
            let d = self
                .sandbox
                .run_detector(
                    &worktrees.collider_dir,
                    &worktrees.shared_target_dir,
                    RingKind::Lhc,
                )
                .await?;
            self.emit_detector_event(run_id, RingKind::Lhc, &d);
            d
        } else {
            Default::default()
        };

        let kinetic = col.ast_audit.kinetic_score(col.compiled);
        let focus = if col.compiled {
            (1.0 - 0.10 * (col.warning_count as f32)).clamp(0.2, 1.0)
        } else {
            0.0
        };
        let luminosity = if !col.compiled || !col.ast_audit.betrayals.is_empty() {
            0.0
        } else if det.total_tests == 0 {
            if det.passed { 1.0 } else { 0.0 }
        } else {
            (det.passed_tests as f32 / det.total_tests as f32).clamp(0.0, 1.0)
        };

        // Hard Deterministic Gate: CoherenceCritic ONLY executes when deterministic physics pass!
        let coherence = if kinetic >= 1.0
            && luminosity >= self.config.rings.sps.min_luminosity
            && col.ast_audit.betrayals.is_empty()
        {
            let critic_model = self
                .config
                .llm
                .resolve_model(ModelRole::CoherenceCritic, false)
                .to_string();
            let verdict = self
                .llm
                .evaluate_coherence(&CoherenceRequest {
                    model_id: critic_model,
                    task_goal: req.task.clone(),
                    contract_files: contract_files.clone(),
                    final_diff_summary: format!(
                        "Compiled cleanly, {} collision tests passed, 0 S3* betrayals",
                        det.passed_tests
                    ),
                })
                .await?;
            total_tokens += u64::from(verdict.tokens_used);
            verdict.coherence_score
        } else {
            0.0
        };

        let final_e = EnergyVector {
            kinetic,
            focus,
            luminosity,
            coherence,
        };
        let lhc_comp = final_e.composite(RingKind::Lhc);
        let lhc_extracted = coherence >= self.config.rings.lhc.min_coherence
            && lhc_comp >= self.config.rings.lhc.min_composite;

        for p in &mut beam_particles {
            p.energy = final_e;
            p.status = if lhc_extracted {
                ParticleStatus::Extracted
            } else {
                ParticleStatus::Apoptosed {
                    ring: RingKind::Lhc,
                    reason: DumpReason::MaxOrbitsExceeded {
                        max_orbits: self.config.rings.lhc.max_orbits,
                    },
                }
            };
        }
        contract_particle.energy = final_e;
        if lhc_extracted {
            contract_particle.status = ParticleStatus::Extracted;
        }

        let mut all_p = vec![contract_particle];
        all_p.extend(beam_particles);

        self.finalize_run(
            &req,
            run_id,
            &worktrees,
            bunch,
            all_p,
            &pid,
            total_orbits,
            total_tokens,
            lhc_extracted,
            algedonic_alerts,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_single_ps_orbit(
        &self,
        task_goal: &str,
        worktrees: &BunchWorktrees,
        contract_files: &BTreeMap<PathBuf, String>,
        frozen_contract_mem_id: &str,
        particle: &mut Particle,
        pid: &mut System3PidController,
        bunch_active_count: usize,
        downshift_requested: &mut bool,
        request_mitosis: bool,
        total_tokens: &mut u64,
        algedonic_alerts: &mut Vec<String>,
    ) -> Result<OrbitMorphogenImpulse> {
        let energy_before = particle.energy;
        particle.orbit_count += 1;

        let wt_dir = match particle.polarity {
            Polarity::Matter | Polarity::Neutral => &worktrees.matter_dir,
            Polarity::Antimatter => &worktrees.antimatter_dir,
        };

        let beam_scope = MemoryScope::BeamIsolated {
            bunch_id: particle.bunch_id,
            polarity: particle.polarity,
        };

        // 1. Pre-orbit beam-scoped Cerebro recall (SQLite isolated!)
        let recalled = self
            .memory
            .recall(RecallQuery {
                query: format!("{} {}", particle.module_name, task_goal),
                scope: beam_scope.clone(),
                shared_only: false,
                memory_types: None,
                tags_filter: Vec::new(),
                limit: 3,
            })
            .await
            .unwrap_or_default();
        if !recalled.is_empty() {
            let has_champ = recalled.iter().any(|r| r.is_skill_champion);
            self.emit(HadronEvent::CerebroActivity {
                run_id: particle.run_id,
                op: "recall".to_string(),
                scope_label: format!("{}:{}", particle.polarity.as_str(), particle.module_name),
                count: recalled.len(),
                has_champion: has_champ,
                detail: format!(
                    "Beam-isolated recall surfaced {} memories{}",
                    recalled.len(),
                    if has_champ { " [SKILL_CHAMPION]" } else { "" }
                ),
            });
        }

        let is_quarantined = matches!(particle.status, ParticleStatus::Quarantined { .. });
        let role = if is_quarantined || particle.morphogens.inflammation >= 0.70 {
            ModelRole::Healer
        } else if particle.polarity == Polarity::Matter {
            ModelRole::MatterCoder
        } else {
            ModelRole::AntimatterFalsifier
        };

        let (_, _, diff_cap) = pid.current_state();
        // Stage-1 Cytokinesis diff_cap exemption: moving 300+ lines into `src/<stem>/*.rs` requires
        // >= `2 * max_single_file_loc` lines for up to 2 mitosis revolutions.
        let cytokinesis_active = particle.cytokinesis_unlocked
            && particle.morphogens.mass >= self.config.morphogens.mitosis_mass_threshold
            && particle.energy.kinetic >= 1.0
            && particle.cytokinesis_orbits_used < 2;
        let (effective_diff_cap, effective_mitosis, cytokinesis_stem) = if cytokinesis_active {
            particle.cytokinesis_orbits_used += 1;
            let expanded = diff_cap.max(particle.max_single_file_loc.saturating_mul(2).max(600));
            (expanded, true, particle.primary_cytokinesis_stem())
        } else {
            (
                diff_cap,
                request_mitosis,
                particle
                    .cytokinesis_unlocked
                    .then(|| particle.primary_cytokinesis_stem())
                    .flatten(),
            )
        };

        let model_id = self
            .config
            .llm
            .resolve_model(role, *downshift_requested)
            .to_string();
        let temp = if is_quarantined {
            (self.config.llm.default_temperature - 0.15).max(0.0)
        } else {
            self.config.llm.default_temperature
        };

        let owned_files = read_existing_files(wt_dir, &particle.owned_paths);

        // 2. Octant::RfCavity
        self.emit(HadronEvent::OctantEntered {
            run_id: particle.run_id,
            particle_id: particle.id,
            module_name: particle.module_name.clone(),
            polarity: particle.polarity,
            ring: RingKind::Ps,
            octant: Octant::RfCavity,
            orbit: particle.orbit_count,
            detail: format!("role={role:?} model={model_id} diff_cap={effective_diff_cap}"),
        });
        let ctx = RfPromptContext {
            role,
            model_id,
            temperature: temp,
            diff_line_cap: effective_diff_cap,
            task_goal: task_goal.to_string(),
            module_name: particle.module_name.clone(),
            ring: RingKind::Ps,
            polarity: particle.polarity,
            contract_files: contract_files.clone(),
            owned_files,
            active_diagnostics: particle.active_diagnostics.clone(),
            recalled_memories: recalled,
            morphogens: particle.morphogens,
            request_mitosis: effective_mitosis,
            cytokinesis_stem,
            allowed_owned_paths: particle.owned_paths.clone(),
            mass_ceiling_loc: self.config.morphogens.mass_ceiling_loc,
        };

        let rf = match self.llm.execute_rf_impulse(&ctx).await {
            Ok(v) => v,
            Err(e) if is_recoverable_rf_error(&e) => {
                particle.energy.kinetic = 0.0;
                particle.active_diagnostics = vec![rf_envelope_diagnostic(&e)];
                let dir = pid.observe_orbit_wave(
                    particle.orbit_count,
                    true,
                    bunch_active_count,
                    particle.morphogens.atp_pressure,
                );
                *downshift_requested = dir.request_tier_downshift;
                self.emit(HadronEvent::OrbitCompleted {
                    run_id: particle.run_id,
                    bunch_id: particle.bunch_id,
                    particle_id: particle.id,
                    module_name: particle.module_name.clone(),
                    polarity: particle.polarity,
                    ring: RingKind::Ps,
                    orbit: particle.orbit_count,
                    energy: particle.energy,
                    composite: 0.0,
                    morphogens: particle.morphogens,
                });
                return Ok(OrbitMorphogenImpulse {
                    had_trauma: true,
                    ..Default::default()
                });
            }
            Err(e) => return Err(e),
        };
        *total_tokens += u64::from(rf.tokens_used);

        self.sandbox
            .apply_owned_mutations(wt_dir, &particle.owned_paths, &rf.files, &rf.delete_files)
            .await?;

        // 3. Octant::Collimator (Zero-Token Rust Gate + S3* AST Audit)
        self.emit(HadronEvent::OctantEntered {
            run_id: particle.run_id,
            particle_id: particle.id,
            module_name: particle.module_name.clone(),
            polarity: particle.polarity,
            ring: RingKind::Ps,
            octant: Octant::Collimator,
            orbit: particle.orbit_count,
            detail: "cargo check + clippy + S3* AST audit".to_string(),
        });
        let col = self
            .sandbox
            .run_collimator(
                wt_dir,
                &worktrees.shared_target_dir,
                &particle.owned_paths,
                particle.polarity,
                particle.baseline_assertions,
            )
            .await?;
        self.emit_collimator_event(
            particle.run_id,
            particle.id,
            &particle.module_name,
            particle.polarity,
            RingKind::Ps,
            &col,
        );

        let has_betrayal = !col.ast_audit.betrayals.is_empty();
        if particle.polarity == Polarity::Antimatter && !has_betrayal {
            particle.baseline_assertions = particle
                .baseline_assertions
                .max(col.ast_audit.assertion_count);
        }

        let kinetic = if has_betrayal {
            0.0
        } else if particle.polarity == Polarity::Antimatter {
            // Antimatter test suites do not carry production functions; clean `--tests` compile + >= 1 assertion -> 1.0.
            if col.compiled && col.ast_audit.assertion_count >= 1 {
                1.0
            } else if col.compiled {
                0.5
            } else {
                0.0
            }
        } else {
            col.ast_audit.kinetic_score(col.compiled)
        };

        let mut focus = if col.compiled {
            (1.0 - 0.10 * (col.warning_count as f32)).clamp(0.2, 1.0)
        } else {
            0.0
        };
        if has_betrayal {
            focus = (focus - 0.50).max(0.0);
            let msg = format!(
                "S3* AST betrayal detected on `{}`: {:?}",
                particle.module_name, col.ast_audit.betrayals
            );
            algedonic_alerts.push(msg.clone());
            self.emit(HadronEvent::AlgedonicAlert {
                run_id: particle.run_id,
                severity: "pain".to_string(),
                message: msg,
            });
        }

        particle.energy = EnergyVector {
            kinetic,
            focus,
            luminosity: if kinetic >= 1.0 { 0.80 } else { 0.0 },
            coherence: if kinetic >= 1.0 { 0.80 } else { 0.0 },
        };
        particle.active_diagnostics = col.diagnostics;

        let pub_api_changed = particle.last_pub_api_hash != 0
            && col.ast_audit.pub_api_hash != 0
            && particle.last_pub_api_hash != col.ast_audit.pub_api_hash;
        particle.last_pub_api_hash = col.ast_audit.pub_api_hash;

        // 4. Quadrupole & P6 Beam Dump Check (S2 Cycle Detection)
        let cycle = record_ast_hash_and_check_cycle(
            particle,
            col.ast_audit.canonical_ast_hash,
            self.config.vsm.ast_hash_window,
        );

        let comp_before = energy_before.composite(RingKind::Ps);
        let comp_after = particle.energy.composite(RingKind::Ps);
        let delta_e = comp_after - comp_before;

        particle.history.push(OrbitSnapshot {
            orbit: particle.orbit_count,
            ring: RingKind::Ps,
            energy_before,
            energy_after: particle.energy,
            ast_hash: col.ast_audit.canonical_ast_hash,
            pub_api_hash: col.ast_audit.pub_api_hash,
            compiler_errors: col.error_count,
            failed_tests: 0,
            tokens_used: rf.tokens_used,
            summary: rf.summary.clone(),
            timestamp: Utc::now(),
        });

        // Write beam-isolated Sensory/Episodic trace to Cerebro
        let _ = self
            .memory
            .remember(RememberRequest {
                content: format!(
                    "Orbit {} ({}) on `{}`: {} -> E_comp={:.2}",
                    particle.orbit_count,
                    particle.polarity.as_str(),
                    particle.module_name,
                    rf.summary,
                    comp_after
                ),
                memory_type: CerebroMemoryType::Episodic,
                salience: Some(0.25),
                tags: vec!["hadron:orbit".to_string(), "ring:ps".to_string()],
                scope: beam_scope,
                link_to_ids: vec![frozen_contract_mem_id.to_string()],
            })
            .await;

        let orbit_failed = !col.compiled || has_betrayal;
        let s2_oscillation = matches!(cycle, CycleCheckOutcome::OscillationDetected { .. });
        // Do NOT classify Clippy-only polish passes (`kinetic == 1.0 && focus < min_focus`) as hard failures!
        let is_hard_failure = kinetic == 0.0 || has_betrayal || s2_oscillation;
        let dir = pid.observe_orbit_wave(
            particle.orbit_count,
            is_hard_failure,
            bunch_active_count,
            particle.morphogens.atp_pressure,
        );
        *downshift_requested = dir.request_tier_downshift;

        if let CycleCheckOutcome::OscillationDetected { repeated_hash } = cycle
            && (orbit_failed || kinetic < 1.0)
        {
            if is_quarantined {
                particle.status = ParticleStatus::Apoptosed {
                    ring: RingKind::Ps,
                    reason: DumpReason::LimitCycleOscillation { repeated_hash },
                };
                self.record_apoptosis_memory(particle, "S2 limit-cycle oscillation")
                    .await;
            } else {
                particle.status = ParticleStatus::Quarantined {
                    ring: RingKind::Ps,
                    failure_fingerprint: format!("s2_cycle:{repeated_hash:x}"),
                };
            }
        } else if has_betrayal && is_quarantined {
            particle.status = ParticleStatus::Apoptosed {
                ring: RingKind::Ps,
                reason: DumpReason::BetrayalAuditFailed {
                    violation: "Repeated S3* AST betrayal".to_string(),
                },
            };
            self.record_apoptosis_memory(particle, "Repeated S3* AST betrayal")
                .await;
        } else {
            particle.status = ParticleStatus::Circulating {
                ring: RingKind::Ps,
                octant: Octant::RfCavity,
            };
        }

        self.emit(HadronEvent::OrbitCompleted {
            run_id: particle.run_id,
            bunch_id: particle.bunch_id,
            particle_id: particle.id,
            module_name: particle.module_name.clone(),
            polarity: particle.polarity,
            ring: RingKind::Ps,
            orbit: particle.orbit_count,
            energy: particle.energy,
            composite: comp_after,
            morphogens: particle.morphogens,
        });

        Ok(OrbitMorphogenImpulse {
            pub_api_changed,
            had_trauma: orbit_failed,
            healed: is_quarantined && !orbit_failed && delta_e > 0.0,
            loc: col.ast_audit.loc,
            file_locs: col.ast_audit.file_locs,
            branch_nodes: col.ast_audit.branch_nodes,
            orbit_tokens: rf.tokens_used,
            delta_energy: delta_e,
        })
    }

    async fn record_apoptosis_memory(&self, particle: &Particle, note: &str) {
        self.emit(HadronEvent::ParticleApoptosed {
            run_id: particle.run_id,
            particle_id: particle.id,
            ring: RingKind::Ps,
            reason: match &particle.status {
                ParticleStatus::Apoptosed { reason, .. } => reason.clone(),
                _ => DumpReason::ZeroVelocityStagnation { stagnant_orbits: 0 },
            },
        });
        let _ = self
            .memory
            .remember(RememberRequest {
                content: format!(
                    "P6 Beam Dump on module `{}` ({}): {}",
                    particle.module_name,
                    particle.polarity.as_str(),
                    note
                ),
                memory_type: CerebroMemoryType::Affective,
                salience: Some(0.95),
                tags: vec!["hadron:p6_dump".to_string(), "hadron:immune".to_string()],
                scope: MemoryScope::Shared {
                    role_agent_id: "hadron:immune".to_string(),
                },
                link_to_ids: Vec::new(),
            })
            .await;
    }

    fn check_cancelled(&self) -> Result<()> {
        if self.algedonic.is_cancelled() {
            return Err(HadronError::AlgedonicHalt(
                "Execution halted by VSM System 5 Algedonic cancellation".to_string(),
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_snapshot(
        &self,
        run_id: Uuid,
        req: &RunRequest,
        status: &str,
        bunch: &Bunch,
        contract: &Particle,
        beams: &[Particle],
        pid: &System3PidController,
        total_tokens: u64,
        extracted_branch: Option<String>,
        algedonic_alerts: &[String],
    ) -> Result<RunStateSnapshot> {
        let mut particles = Vec::with_capacity(1 + beams.len());
        particles.push(contract.clone());
        particles.extend_from_slice(beams);

        let (pid_output, active_permits, current_diff_cap) = pid.current_state();
        let snap = RunStateSnapshot {
            run_id,
            task: req.task.clone(),
            workspace_path: req.workspace_path.clone(),
            target_ring: req.target_ring,
            status: status.to_string(),
            bunches: vec![bunch.clone()],
            particles,
            pid_output,
            active_permits,
            current_diff_cap,
            total_tokens_used: total_tokens,
            extracted_branch,
            algedonic_alerts: algedonic_alerts.to_vec(),
            updated_at: Utc::now(),
        };

        save_run_snapshot(&self.config.data_dir, &snap)?;
        Ok(snap)
    }

    #[allow(clippy::too_many_arguments)]
    async fn finalize_run(
        &self,
        req: &RunRequest,
        run_id: Uuid,
        worktrees: &BunchWorktrees,
        bunch: Bunch,
        particles: Vec<Particle>,
        pid: &System3PidController,
        total_orbits: u32,
        total_tokens: u64,
        extracted: bool,
        algedonic_alerts: Vec<String>,
    ) -> Result<RunReport> {
        let extracted_diff = if extracted {
            Some(
                self.sandbox
                    .extract_verified_diff(
                        &req.workspace_path,
                        &worktrees.collider_dir,
                        run_id,
                        req.apply_on_extract,
                    )
                    .await?,
            )
        } else {
            None
        };

        let branch_label = extracted.then(|| format!("hadron/{run_id}"));
        let (pid_output, active_permits, current_diff_cap) = pid.current_state();
        let final_ring = bunch.current_ring;
        let final_energy = particles.last().map(|p| p.energy).unwrap_or_default();
        let final_composite = final_energy.composite(final_ring);

        let snapshot = RunStateSnapshot {
            run_id,
            task: req.task.clone(),
            workspace_path: req.workspace_path.clone(),
            target_ring: req.target_ring,
            status: if extracted {
                "extracted".to_string()
            } else {
                "apoptosed".to_string()
            },
            bunches: vec![bunch],
            particles,
            pid_output,
            active_permits,
            current_diff_cap,
            total_tokens_used: total_tokens,
            extracted_branch: branch_label.clone(),
            algedonic_alerts,
            updated_at: Utc::now(),
        };
        save_run_snapshot(&self.config.data_dir, &snapshot)?;

        let _ = self
            .sandbox
            .cleanup_bunch_worktrees(&req.workspace_path, worktrees)
            .await;

        self.emit(HadronEvent::RunCompleted {
            run_id,
            extracted,
            branch_or_patch: branch_label,
            total_orbits,
            total_tokens,
        });
        if let Ok(mut guard) = self.active_flight.lock() {
            *guard = None;
        }

        Ok(RunReport {
            run_id,
            extracted,
            final_ring,
            final_energy,
            final_composite,
            total_orbits,
            total_tokens_used: total_tokens,
            extracted_diff,
            snapshot,
        })
    }

    fn emit_collimator_event(
        &self,
        run_id: Uuid,
        particle_id: Uuid,
        module_name: &str,
        polarity: Polarity,
        ring: RingKind,
        col: &CollimatorReport,
    ) {
        let max_file_loc = col
            .ast_audit
            .file_locs
            .iter()
            .copied()
            .max()
            .unwrap_or(col.ast_audit.loc);
        let top_diagnostic = col
            .diagnostics
            .first()
            .map(|d| format!("{}:{} {}", d.file.display(), d.line, d.message));
        self.emit(HadronEvent::CollimatorCompleted {
            run_id,
            particle_id,
            module_name: module_name.to_string(),
            polarity,
            ring,
            compiled: col.compiled,
            error_count: col.error_count,
            warning_count: col.warning_count,
            total_fn_count: col.ast_audit.total_fn_count,
            stub_fn_count: col.ast_audit.stub_fn_count,
            assertion_count: col.ast_audit.assertion_count,
            loc: col.ast_audit.loc,
            max_file_loc,
            betrayals: col.ast_audit.betrayals.len(),
            top_diagnostic,
        });
    }

    fn emit_detector_event(&self, run_id: Uuid, ring: RingKind, det: &DetectorReport) {
        let top_failure = det.diagnostics.first().map(|d| {
            let first_span_line = d
                .rendered_span
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            if first_span_line.is_empty() {
                d.message.clone()
            } else {
                format!("{} — {}", d.message, first_span_line.trim())
            }
        });
        self.emit(HadronEvent::DetectorCompleted {
            run_id,
            ring,
            passed: det.passed,
            passed_tests: det.passed_tests,
            total_tests: det.total_tests,
            failed_tests: det.failed_tests,
            timed_out: det.timed_out,
            top_failure,
        });
    }
}

fn is_particle_ps_ready(p: &Particle, min_focus: f32, mitosis_threshold: f32) -> bool {
    let awaiting_cytokinesis = p.cytokinesis_unlocked
        && p.morphogens.mass >= mitosis_threshold
        && p.cytokinesis_orbits_used < 1;
    p.energy.kinetic >= 1.0 && p.energy.focus >= min_focus && !awaiting_cytokinesis
}

fn is_recoverable_rf_error(err: &HadronError) -> bool {
    match err {
        HadronError::OwnershipViolation { .. } | HadronError::UnsafePath(_) => true,
        HadronError::Llm(msg) => msg.starts_with("malformed RF Cavity JSON"),
        _ => false,
    }
}

fn rf_envelope_diagnostic(err: &HadronError) -> crate::model::StructuredDiagnostic {
    crate::model::StructuredDiagnostic {
        code: Some("RF_ENVELOPE_ERR".to_string()),
        level: crate::model::DiagnosticLevel::Error,
        file: PathBuf::from("<rf_cavity>"),
        line: 0,
        message: format!(
            "{err}. Emit compact valid JSON (<250 lines per file) touching ONLY your listed owned_files."
        ),
        rendered_span: String::new(),
    }
}

fn collect_polarity_paths(particles: &[Particle], polarity: Polarity) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in particles.iter().filter(|p| p.polarity == polarity) {
        for path in &p.owned_paths {
            if !out.contains(path) {
                out.push(path.clone());
            }
        }
    }
    out
}

fn read_existing_files(root: &Path, rel_paths: &[PathBuf]) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    for rel in rel_paths {
        let full = root.join(rel);
        if rel.extension().is_none() {
            if full.is_dir()
                && let Ok(entries) = std::fs::read_dir(&full)
            {
                let mut children: Vec<PathBuf> = entries
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension().and_then(|ext| ext.to_str()) == Some("rs")
                            && p.file_stem().and_then(|s| s.to_str()) != Some("mod")
                    })
                    .collect();
                children.sort();
                for child_full in children {
                    if let Some(fname) = child_full.file_name() {
                        let child_rel = rel.join(fname);
                        let content = std::fs::read_to_string(&child_full).unwrap_or_default();
                        out.insert(child_rel, content);
                    }
                }
            }
        } else {
            let content = std::fs::read_to_string(&full).unwrap_or_default();
            out.insert(rel.clone(), content);
        }
    }
    out
}

fn default_bunch_plan(task: &str) -> BunchPlan {
    BunchPlan {
        goal_summary: task.to_string(),
        contract_paths: vec![PathBuf::from("src/lib.rs")],
        modules: vec![PlannedModule {
            module_name: "core".to_string(),
            matter_paths: vec![PathBuf::from("src/lib.rs")],
            antimatter_paths: vec![PathBuf::from("tests/adversarial.rs")],
            depends_on: Vec::new(),
        }],
    }
}

// ---------------------------------------------------------------------------
// Run State Persistence Helpers (`$HADRON_DATA_DIR/runs/<run_id>/state.json`)
// ---------------------------------------------------------------------------

pub fn save_run_snapshot(data_dir: &Path, snapshot: &RunStateSnapshot) -> Result<()> {
    let run_dir = data_dir.join("runs").join(snapshot.run_id.to_string());
    std::fs::create_dir_all(&run_dir)?;
    let path = run_dir.join("state.json");
    let json = serde_json::to_string_pretty(snapshot)
        .map_err(|e| HadronError::Config(format!("failed serializing RunStateSnapshot: {e}")))?;
    std::fs::write(path, json)?;
    Ok(())
}

pub fn load_run_snapshot(data_dir: &Path, run_id: Uuid) -> Result<RunStateSnapshot> {
    let path = data_dir
        .join("runs")
        .join(run_id.to_string())
        .join("state.json");
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| HadronError::Config(format!("run snapshot '{}' not found: {e}", run_id)))?;
    serde_json::from_str(&raw)
        .map_err(|e| HadronError::Config(format!("corrupt RunStateSnapshot: {e}")))
}

pub fn list_run_snapshots(data_dir: &Path) -> Result<Vec<RunStateSnapshot>> {
    let runs_dir = data_dir.join("runs");
    if !runs_dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(runs_dir)? {
        let entry = entry?;
        let state_file = entry.path().join("state.json");
        if state_file.is_file()
            && let Ok(raw) = std::fs::read_to_string(&state_file)
            && let Ok(snap) = serde_json::from_str::<RunStateSnapshot>(&raw)
        {
            out.push(snap);
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AstAuditReport, CollimatorReport, DetectorReport, DiagnosticLevel, FileMutation,
        StructuredDiagnostic,
    };
    use crate::ports::{
        BroadcastEventBus, CoherenceVerdict, DreamReport, LandlockStatus, ModelDescriptor,
        RecallQuery, RecalledMemory, RfImpulseResponse, StoreSkillRequest,
    };
    use async_trait::async_trait;
    use std::sync::Mutex;

    /// In-memory deterministic SandboxPort mock simulating:
    /// - Linac compile pass
    /// - PS Matter buggy implementation ("BUGGY_V1") + Antimatter adversarial suite compiling cleanly
    /// - SPS Orbit 1 collision failure ("BUGGY_V1" caught by Antimatter!)
    /// - SPS Orbit 2 Healer fix ("HEALED_V2") passing collision!
    /// - LHC full stress collision passing!
    struct SimSandbox;

    #[async_trait]
    impl SandboxPort for SimSandbox {
        fn landlock_status(&self) -> LandlockStatus {
            LandlockStatus::Enforced { abi_version: 4 }
        }

        async fn prepare_bunch_worktrees(
            &self,
            source_repo: &Path,
            _run_id: Uuid,
            bunch_id: Uuid,
        ) -> Result<BunchWorktrees> {
            let matter_dir = source_repo.join("matter");
            let antimatter_dir = source_repo.join("antimatter");
            let collider_dir = source_repo.join("collider");
            let shared_target_dir = source_repo.join("target_cache");
            for d in [
                &matter_dir,
                &antimatter_dir,
                &collider_dir,
                &shared_target_dir,
            ] {
                std::fs::create_dir_all(d)?;
            }
            Ok(BunchWorktrees {
                bunch_id,
                matter_dir,
                antimatter_dir,
                collider_dir,
                shared_target_dir,
            })
        }

        async fn apply_owned_mutations(
            &self,
            worktree_dir: &Path,
            _owned_paths: &[PathBuf],
            mutations: &[FileMutation],
            deletions: &[PathBuf],
        ) -> Result<()> {
            for d in deletions {
                let target = worktree_dir.join(d);
                if target.is_file() {
                    std::fs::remove_file(target)?;
                }
            }
            for m in mutations {
                let dst = worktree_dir.join(&m.path);
                if let Some(p) = dst.parent() {
                    std::fs::create_dir_all(p)?;
                }
                std::fs::write(dst, &m.content)?;
            }
            Ok(())
        }

        async fn seed_contract_files(
            &self,
            worktrees: &BunchWorktrees,
            contract_files: &[FileMutation],
        ) -> Result<()> {
            for dir in [
                &worktrees.matter_dir,
                &worktrees.antimatter_dir,
                &worktrees.collider_dir,
            ] {
                self.apply_owned_mutations(dir, &[], contract_files, &[])
                    .await?;
            }
            Ok(())
        }

        async fn sync_collider_worktree(
            &self,
            worktrees: &BunchWorktrees,
            matter_paths: &[PathBuf],
            antimatter_paths: &[PathBuf],
        ) -> Result<()> {
            for p in matter_paths {
                let src = worktrees.matter_dir.join(p);
                let dst = worktrees.collider_dir.join(p);
                if src.is_file() {
                    if let Some(parent) = dst.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::copy(src, dst)?;
                }
            }
            for p in antimatter_paths {
                let src = worktrees.antimatter_dir.join(p);
                let dst = worktrees.collider_dir.join(p);
                if src.is_file() {
                    if let Some(parent) = dst.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::copy(src, dst)?;
                }
            }
            Ok(())
        }

        async fn run_collimator(
            &self,
            worktree_dir: &Path,
            _shared_target_dir: &Path,
            audited_paths: &[PathBuf],
            polarity: Polarity,
            _baseline_assertions: usize,
        ) -> Result<CollimatorReport> {
            let content = audited_paths
                .first()
                .and_then(|p| std::fs::read_to_string(worktree_dir.join(p)).ok())
                .unwrap_or_default();
            let is_stub = content.contains("todo!()");
            Ok(CollimatorReport {
                compiled: true,
                error_count: 0,
                warning_count: 0,
                diagnostics: Vec::new(),
                ast_audit: AstAuditReport {
                    total_fn_count: 1,
                    stub_fn_count: usize::from(is_stub && polarity != Polarity::Neutral),
                    assertion_count: if polarity == Polarity::Antimatter {
                        3
                    } else {
                        0
                    },
                    loc: 25,
                    file_locs: vec![25],
                    branch_nodes: 2,
                    canonical_ast_hash: content.len() as u64 + 100,
                    pub_api_hash: 42,
                    betrayals: Vec::new(),
                },
            })
        }

        async fn run_detector(
            &self,
            worktree_dir: &Path,
            _shared_target_dir: &Path,
            _ring: RingKind,
        ) -> Result<DetectorReport> {
            let impl_src =
                std::fs::read_to_string(worktree_dir.join("src/impl_mod.rs")).unwrap_or_default();
            if impl_src.contains("BUGGY_V1") {
                Ok(DetectorReport {
                    passed: false,
                    total_tests: 3,
                    passed_tests: 2,
                    failed_tests: 1,
                    timed_out: false,
                    diagnostics: vec![StructuredDiagnostic {
                        code: Some("TEST_FAIL".to_string()),
                        level: DiagnosticLevel::TestFailure,
                        file: PathBuf::from("tests/adversarial.rs"),
                        line: 14,
                        message: "assertion failed: off-by-one overflow in add_clamped".to_string(),
                        rendered_span: "left: 6, right: 5".to_string(),
                    }],
                })
            } else {
                Ok(DetectorReport {
                    passed: true,
                    total_tests: 3,
                    passed_tests: 3,
                    failed_tests: 0,
                    timed_out: false,
                    diagnostics: Vec::new(),
                })
            }
        }

        fn audit_paths(
            &self,
            _worktree_dir: &Path,
            _paths: &[PathBuf],
            _polarity: Polarity,
            _baseline_assertions: usize,
        ) -> Result<AstAuditReport> {
            Ok(AstAuditReport::default())
        }

        async fn extract_verified_diff(
            &self,
            _source_repo: &Path,
            _collider_dir: &Path,
            run_id: Uuid,
            _apply_to_source: bool,
        ) -> Result<String> {
            Ok(format!(
                "diff --git a/src/impl_mod.rs b/src/impl_mod.rs\n+// verified {run_id}"
            ))
        }

        async fn cleanup_bunch_worktrees(
            &self,
            _source_repo: &Path,
            _worktrees: &BunchWorktrees,
        ) -> Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct SimMemory {
        skills_stored: Mutex<Vec<String>>,
        memories: Mutex<Vec<(String, CerebroMemoryType, String)>>,
    }

    #[async_trait]
    impl MemoryPort for SimMemory {
        async fn bootstrap_session(&self, _q: &str, _a: &str) -> Result<String> {
            Ok("bootstrapped".into())
        }
        async fn remember(&self, req: RememberRequest) -> Result<String> {
            let (agent, vis) = req.scope.wire_agent_and_visibility();
            self.memories.lock().unwrap().push((
                format!("{agent}:{vis}"),
                req.memory_type,
                req.content,
            ));
            Ok(format!("mem_{}", Uuid::new_v4().simple()))
        }
        async fn recall(&self, _q: RecallQuery) -> Result<Vec<RecalledMemory>> {
            Ok(Vec::new())
        }
        async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
            self.skills_stored.lock().unwrap().push(req.content);
            Ok("proc_healed_1".into())
        }
        async fn record_skill_outcome(&self, _id: &str, _won: bool) -> Result<()> {
            Ok(())
        }
        async fn ingest_reference_file(&self, _p: &Path, _t: Vec<String>) -> Result<usize> {
            Ok(1)
        }
        async fn trigger_dream(&self, _a: Option<&str>) -> Result<DreamReport> {
            Ok(DreamReport::default())
        }
    }

    struct SimLlm;

    #[async_trait]
    impl LlmPort for SimLlm {
        async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
            Ok(Vec::new())
        }

        async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
            match ctx.role {
                ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                    summary: "Freeze saturating adder contract".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("src/lib.rs"),
                        content: "pub mod impl_mod; pub trait Adder { fn add(&self, a: u32, b: u32) -> u32 { todo!() } }".into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "Saturating adder".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "impl_mod".into(),
                            matter_paths: vec![PathBuf::from("src/impl_mod.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/adversarial.rs")],
                            depends_on: Vec::new(),
                        }],
                    }),
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    tokens_used: 300,
                }),
                ModelRole::MatterCoder => Ok(RfImpulseResponse {
                    summary: "Initial buggy implementation".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("src/impl_mod.rs"),
                        content: "pub fn add(a: u32, b: u32) -> u32 { a + b + 1 } // BUGGY_V1".into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    tokens_used: 250,
                }),
                ModelRole::AntimatterFalsifier => {
                    // Verify Antimatter never sees Matter's owned files!
                    assert!(
                        !ctx.owned_files.contains_key(Path::new("src/impl_mod.rs")),
                        "Antimatter must never receive Matter implementation files!"
                    );
                    Ok(RfImpulseResponse {
                        summary: "Adversarial overflow & identity tests".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/adversarial.rs"),
                            content: "#[test] fn check() { assert_eq!(2 + 3, 5); }".into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        tokens_used: 240,
                    })
                }
                ModelRole::Healer => Ok(RfImpulseResponse {
                    summary: "Replace unchecked addition with saturating_add".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("src/impl_mod.rs"),
                        content: "pub fn add(a: u32, b: u32) -> u32 { a.saturating_add(b) } // HEALED_V2".into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    tokens_used: 220,
                }),
                _ => unreachable!(),
            }
        }

        async fn evaluate_coherence(&self, _req: &CoherenceRequest) -> Result<CoherenceVerdict> {
            Ok(CoherenceVerdict {
                coherence_score: 0.96,
                rationale: "Matches user saturating adder specification".into(),
                tokens_used: 110,
            })
        }
    }

    #[tokio::test]
    async fn full_accelerator_simulation_catches_sps_collision_bug_heals_and_extracts_lhc() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = HadronConfig {
            data_dir: tmp.path().join("hadron_data"),
            ..Default::default()
        };

        let memory = Arc::new(SimMemory::default());
        let sandbox = Arc::new(SimSandbox);
        let llm = Arc::new(SimLlm);
        let bus = Arc::new(BroadcastEventBus::default());
        let mut rx = bus.subscribe();

        let coord = OrganismCoordinator::new(cfg.clone(), memory.clone(), sandbox, llm, bus);

        let report = coord
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Build saturating adder".into(),
                workspace_path: tmp.path().join("workspace"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
            })
            .await
            .unwrap();

        assert!(report.extracted, "expected LHC extraction to succeed");
        assert_eq!(report.final_ring, RingKind::Lhc);
        assert!(report.final_composite >= 0.90);
        assert!(
            report
                .extracted_diff
                .as_deref()
                .unwrap()
                .contains("verified")
        );

        // Verify ring transitions occurred in exact order: Linac->Ps, Ps->Sps, Sps->Lhc
        let mut transitions = Vec::new();
        let mut quarantined_seen = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                HadronEvent::RingTransition { from, to, .. } => transitions.push((from, to)),
                HadronEvent::ParticleQuarantined { .. } => quarantined_seen = true,
                _ => {}
            }
        }
        assert_eq!(
            transitions,
            vec![
                (RingKind::Linac, RingKind::Ps),
                (RingKind::Ps, RingKind::Sps),
                (RingKind::Sps, RingKind::Lhc),
            ]
        );
        assert!(
            quarantined_seen,
            "Orbit-1 buggy Matter implementation must be caught by Antimatter in SPS Detector and quarantined!"
        );

        // Verify Adaptive Immune stage 4 minted a winning Procedural repair skill into Cerebro!
        let skills = memory.skills_stored.lock().unwrap();
        assert_eq!(skills.len(), 1);
        assert!(skills[0].contains("saturating_add"));

        // Verify persisted RunStateSnapshot can be reloaded from disk!
        let loaded = load_run_snapshot(&cfg.data_dir, report.run_id).unwrap();
        assert_eq!(loaded.status, "extracted");
        assert_eq!(list_run_snapshots(&cfg.data_dir).unwrap().len(), 1);
    }

    struct HangingLlm {
        entered_rf: tokio::sync::Notify,
    }

    #[async_trait]
    impl LlmPort for HangingLlm {
        async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
            Ok(Vec::new())
        }
        async fn execute_rf_impulse(&self, _ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
            self.entered_rf.notify_waiters();
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            unreachable!("HangingLlm should be preempted by CancellationToken!")
        }
        async fn evaluate_coherence(&self, _req: &CoherenceRequest) -> Result<CoherenceVerdict> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn preemptive_abort_cancels_inflight_rf_records_episodic_trace_and_flushes_flight() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("workspace");
        std::fs::create_dir_all(&ws).unwrap();
        let cfg = HadronConfig {
            data_dir: tmp.path().join("hadron_data"),
            ..Default::default()
        };

        let memory = Arc::new(SimMemory::default());
        let sandbox = Arc::new(SimSandbox);
        let llm = Arc::new(HangingLlm {
            entered_rf: tokio::sync::Notify::new(),
        });
        let bus = Arc::new(BroadcastEventBus::default());
        let coord = Arc::new(OrganismCoordinator::new(
            cfg.clone(),
            memory.clone(),
            sandbox,
            llm.clone(),
            bus,
        ));

        let preallocated_id = Uuid::new_v4();
        let entered = llm.entered_rf.notified();
        let coord_bg = coord.clone();
        let ws_bg = ws.clone();
        let join = tokio::spawn(async move {
            coord_bg
                .inject_and_run(RunRequest {
                    run_id: Some(preallocated_id),
                    task: "Hang inside Linac RF cavity".into(),
                    workspace_path: ws_bg,
                    target_ring: RingKind::Lhc,
                    apply_on_extract: false,
                })
                .await
        });

        // Wait until the coordinator is actively blocked inside `execute_rf_impulse`
        entered.await;

        let t0 = std::time::Instant::now();
        coord.intervene(
            preallocated_id,
            InterventionAction::Abort,
            Some("ApexOS supervisor deadline".into()),
        );
        let res = join.await.unwrap();
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(1),
            "abort must preempt 60s RF call immediately, took {:?}",
            t0.elapsed()
        );
        assert!(matches!(res, Err(HadronError::AlgedonicHalt(_))));

        // Persisted snapshot reflects "aborted"
        let snap = load_run_snapshot(&cfg.data_dir, preallocated_id).unwrap();
        assert_eq!(snap.status, "aborted");

        // Cerebro recorded the Episodic abort trace under `hadron:s5:shared`
        let mems = memory.memories.lock().unwrap();
        assert!(
            mems.iter().any(|(scope, kind, body)| {
                scope == "hadron:s5:shared"
                    && *kind == CerebroMemoryType::Episodic
                    && body.contains("P6 manual beam dump")
            }),
            "expected shared Episodic abort memory, got: {mems:?}"
        );

        // Flight recorder flushed `RunCompleted { extracted: false }`
        let ev_path = ws
            .join(".hadron/runs")
            .join(preallocated_id.to_string())
            .join("events.jsonl");
        let mut reader = crate::flight::FlightTailReader::new(ev_path);
        let envs = reader.poll_next_batch().unwrap();
        let mut hud = crate::hud::HudState::new();
        for e in &envs {
            hud.apply_envelope(e);
        }
        assert_eq!(hud.run_id, Some(preallocated_id));
        assert_eq!(hud.phase, crate::hud::HudRunPhase::BeamDumped);
    }
}
