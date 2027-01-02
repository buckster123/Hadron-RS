use crate::config::{HadronConfig, ModelRole};
use crate::distill::{
    DistillRecord, ImpulseCapture, PromptSnapshot, RewardInput, compute_rlvr_reward,
};
use crate::distill_vault::{
    BundleMaterializeRequest, TrajectoryVault, normalize_diag_tags_for_harvest,
};
use crate::error::{HadronError, Result};
use crate::flight::FlightRecorderSink;
use crate::immune::{
    compute_failure_fingerprint, compute_polyglot_failure_niche,
    recall_immune_remedies_for_language, record_polyglot_healing_remodeling,
};
use crate::model::{
    Bunch, BunchPlan, CollimatorReport, DetectorReport, DumpReason, EnergyVector, FileMutation,
    HadronEvent, HeadFileBaseline, LanguageKind, MorphogenState, Octant, OrbitSnapshot, Particle,
    ParticleStatus, PlannedModule, Polarity, RepoSkeleton, RingKind, RunStateSnapshot,
    StructuredDiagnostic, SubContract, sanitize_clean_relative_path,
    validate_particle_mutation_path,
};
use crate::morphogen::{OrbitMorphogenImpulse, compute_mass, tick_morphogens};
use crate::ports::{
    BunchWorktrees, CerebroMemoryType, CoherenceRequest, CreateSchemaRequest,
    CrossCrateAmendmentPetition, CrossCrateSystem4Request, CrossCrateSystem4Verdict, EventSink,
    HADRON_CORTEX_AGENT_ID, HADRON_DREAM_AGENT_ID, LlmPort, MemoryPort, MemoryScope, RecallQuery,
    RememberOutcome, RememberRequest, RfImpulseResponse, RfPromptContext, SandboxPackageScope,
    SandboxPort, SchemaQuery, SuperBunchPlannerRequest, System4Request,
};
use crate::topology::{
    ElementTier, ResolvedReactionPlan, ResolvedTierBinding, reachable_reaction_pools,
    resolve_and_validate_multi_pool_reaction_plan,
};
use crate::vsm::{
    AlgedonicChannel, AlgedonicKind, AlgedonicSeverity, AlgedonicSignal, AmendmentPetition,
    ContractAmendmentKind, CycleCheckOutcome, System3PidController, System4GateTracker,
    System4Verdict, record_ast_hash_and_check_cycle, sanitize_amendment_petition,
    schedule_bunch_particles, source_references_any_symbol,
};
use crate::wavefront::{SuperBunchPlan, WorkspaceDag, plan_kahn_wavefronts};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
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
    #[serde(default)]
    pub target_package: Option<String>,
    #[serde(default)]
    pub target_packages: Vec<String>,
    #[serde(default)]
    pub wavefront_auto: bool,
    #[serde(default)]
    pub focus_paths: Vec<PathBuf>,
    #[serde(default)]
    pub reaction: Option<String>,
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

        let active_reaction_label =
            crate::topology::resolve_base_topology(&self.config.topology, req.reaction.as_deref())
                .map(|t| t.name)
                .unwrap_or_else(|_| {
                    req.reaction
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(self.config.topology.default_reaction.as_str())
                        .to_string()
                });

        // Persist an initial `"circulating"` snapshot immediately so `hadron_poll` / `hadron_status`
        // observe the run before the first Linac RF impulse finishes.
        let initial_snap = RunStateSnapshot {
            run_id,
            task: req.task.clone(),
            workspace_path: req.workspace_path.clone(),
            target_ring: req.target_ring,
            reaction: Some(active_reaction_label.clone()),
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
            reaction: Some(active_reaction_label),
        });

        let requested_packages =
            normalize_requested_packages(req.target_package.as_deref(), &req.target_packages);
        let pre_boot_res = tokio::select! {
            biased;
            _ = self.algedonic.cancelled() => Err(HadronError::AlgedonicHalt(
                "Execution halted by VSM System 5 Algedonic cancellation".to_string(),
            )),
            res = async {
                let reachable_pools = reachable_reaction_pools(
                    &self.config.llm,
                    &self.config.topology,
                    req.reaction.as_deref(),
                )?;
                let mut discovered_by_pool = BTreeMap::new();
                if self.config.topology.verify_ignition_models {
                    let probe_futs = reachable_pools.iter().map(|pool_opt| {
                        let pool_key = pool_opt.clone();
                        async move {
                            let label = pool_key.as_deref().unwrap_or("default");
                            match tokio::time::timeout(
                                std::time::Duration::from_secs(5),
                                self.llm.list_pool_models(pool_key.as_deref()),
                            )
                            .await
                            {
                                Ok(Ok(models)) => Ok((pool_key, models)),
                                Ok(Err(e)) => Err(e),
                                Err(_) => Err(HadronError::Llm(format!(
                                    "pre-flight /models ignition probe timed out after 5s on pool '{label}'"
                                ))),
                            }
                        }
                    });
                    for res in futures::future::join_all(probe_futs).await {
                        let (k, models) = res?;
                        discovered_by_pool.insert(k, models);
                    }
                }
                let reaction_plan = resolve_and_validate_multi_pool_reaction_plan(
                    &self.config.llm,
                    &self.config.topology,
                    req.reaction.as_deref(),
                    &discovered_by_pool,
                )?;
                // Multi-bunch Cross-Crate Wavefront Planning (`D19`, `D19.1`, & `D23` Polyglot):
                if requested_packages.len() >= 2 || req.wavefront_auto {
                    let mut dag = self.sandbox.index_workspace_dag(&req.workspace_path).await?;
                    if !dag.packages.is_empty() {
                        crate::wavefront::apply_polyglot_config_edges(
                            &mut dag,
                            &self.config.workspace.polyglot,
                        )?;
                        let max_wf_crates = self.config.vsm.max_wavefront_crates.max(1);
                        let mut sub_task_briefs = BTreeMap::new();
                        let mut planner_tokens = 0u64;
                        let mut package_scores = BTreeMap::new();
                        let planner_source: Option<String>;

                        let selected_raw = if !requested_packages.is_empty() {
                            if requested_packages.len() > max_wf_crates {
                                return Err(HadronError::Config(format!(
                                    "requested {} target packages, exceeding vsm.max_wavefront_crates = {max_wf_crates}",
                                    requested_packages.len()
                                )));
                            }
                            planner_source = Some("explicit".to_string());
                            requested_packages.clone()
                        } else if dag.packages.len() > 1 {
                            let auto_sel = crate::wavefront::select_wavefront_packages_bm25(
                                &dag,
                                &req.task,
                                &req.focus_paths,
                                max_wf_crates,
                            );
                            package_scores = auto_sel.package_scores;

                            if !auto_sel.requires_llm_fallback
                                && !auto_sel.selected_packages.is_empty()
                            {
                                planner_source = Some("rfq_bm25".to_string());
                                auto_sel.selected_packages
                            } else {
                                // `max_score == 0.0` abstract prompt fallback (`D19.1`):
                                let ws_root = if dag.workspace_root.as_os_str().is_empty() {
                                    &req.workspace_path
                                } else {
                                    &dag.workspace_root
                                };
                                let mut package_entry_skeletons = BTreeMap::new();
                                for pkg in &dag.packages {
                                    if let Some(cached) = &pkg.entry_signature_stub {
                                        package_entry_skeletons
                                            .insert(pkg.name.clone(), cached.clone());
                                    } else if let Ok(skel) = self
                                        .sandbox
                                        .index_workspace(ws_root, &req.task, Some(&pkg.name), &[])
                                        .await
                                        && let Some(entry_base) =
                                            skel.head_files.get(&skel.entry_rel_path)
                                    {
                                        package_entry_skeletons.insert(
                                            pkg.name.clone(),
                                            entry_base.signature_stub.clone(),
                                        );
                                    }
                                }
                                let linac_binding = reaction_plan.select_role_binding(
                                    ModelRole::SpecArchitect,
                                    false,
                                    false,
                                    false,
                                );
                                let linac_tier = linac_binding.tier;
                                let model_id = linac_binding.model_id.clone();
                                let plan_resp = self
                                    .llm
                                    .plan_super_bunch(&SuperBunchPlannerRequest {
                                        model_id: model_id.clone(),
                                        pool_name: linac_binding.pool_name.clone(),
                                        max_output_tokens_override: linac_binding.max_output_tokens,
                                        reasoning_effort: linac_binding.reasoning_effort.clone(),
                                        task_goal: req.task.clone(),
                                        max_crates: max_wf_crates,
                                        packages: dag.packages.clone(),
                                        package_entry_skeletons,
                                    })
                                    .await?;
                                planner_tokens += u64::from(plan_resp.tokens_used);
                                self.emit(HadronEvent::RfImpulseCompleted {
                                    run_id,
                                    ring: RingKind::Linac,
                                    role: ModelRole::SpecArchitect,
                                    particle_id: None,
                                    module_name: "planner::super_bunch".to_string(),
                                    polarity: Polarity::Neutral,
                                    model_id,
                                    element_tier: linac_tier,
                                    coulomb_ignited: false,
                                    pool_name: linac_binding.pool_name,
                                    locality: Some(linac_binding.locality),
                                    active_num_loops: linac_binding.active_num_loops,
                                    active_reasoning_effort: linac_binding.reasoning_effort,
                                    reasoning_chars: 0,
                                    tokens_used: plan_resp.tokens_used,
                                });
                                sub_task_briefs = plan_resp.sub_task_briefs;
                                planner_source = Some("llm_fallback".to_string());
                                plan_resp.selected_packages
                            }
                        } else {
                            planner_source = Some("rfq_bm25".to_string());
                            vec![dag.packages[0].name.clone()]
                        };

                        if requested_packages.is_empty() && req.wavefront_auto {
                            crate::wavefront::apply_polyglot_auto_backend_first(
                                &mut dag,
                                &selected_raw,
                                &self.config.workspace.polyglot,
                            );
                        }
                        let mut super_plan =
                            plan_kahn_wavefronts(&dag, &selected_raw, sub_task_briefs)?;
                        super_plan.package_scores = package_scores;
                        super_plan.planner_source = planner_source;
                        if super_plan.total_packages() >= 2 {
                            return Ok(BootOutcome::MultiBunch(Box::new(MultiBunchBoot {
                                dag,
                                super_plan,
                                reaction_plan,
                                planner_tokens,
                            })));
                        }
                        if let Some(only_pkg) = super_plan
                            .wavefronts
                            .first()
                            .and_then(|wf| wf.packages.first())
                        {
                            let mut single_req = req.clone();
                            single_req.target_package = Some(only_pkg.name.clone());
                            if let Some(brief) = super_plan.sub_task_briefs.get(&only_pkg.name)
                                && !brief.trim().is_empty()
                            {
                                single_req.task =
                                    format!("{}\n\nPackage Sub-Task Brief: {}", req.task, brief);
                            }
                            return self
                                .boot_single_bunch(&single_req, run_id, bunch_id, reaction_plan, planner_tokens)
                                .await;
                        }
                    }
                }

                let mut single_req = req.clone();
                if single_req.target_package.is_none() && requested_packages.len() == 1 {
                    single_req.target_package = Some(requested_packages[0].clone());
                }
                self.boot_single_bunch(&single_req, run_id, bunch_id, reaction_plan, 0)
                    .await
            } => res,
        };

        let boot = match pre_boot_res {
            Ok(b) => b,
            Err(err) => {
                self.finalize_aborted_or_failed_run(&req, run_id, &err)
                    .await;
                return Err(err);
            }
        };

        match boot {
            BootOutcome::MultiBunch(mb) => {
                let MultiBunchBoot {
                    dag,
                    super_plan,
                    reaction_plan,
                    planner_tokens,
                } = *mb;
                let mut req_resolved = req.clone();
                if !dag.workspace_root.as_os_str().is_empty() {
                    req_resolved.workspace_path = dag.workspace_root.clone();
                }
                req_resolved.reaction = Some(reaction_plan.topology.name.clone());
                let super_res = tokio::select! {
                    biased;
                    _ = self.algedonic.cancelled() => Err(HadronError::AlgedonicHalt(
                        "Execution halted by VSM System 5 Algedonic cancellation".to_string(),
                    )),
                    res = self.run_super_bunch_wavefronts(
                        req_resolved.clone(),
                        run_id,
                        dag,
                        super_plan,
                        reaction_plan,
                        planner_tokens,
                    ) => res,
                };
                match super_res {
                    Ok(rep) => Ok(rep),
                    Err(err) => {
                        self.finalize_aborted_or_failed_run(&req_resolved, run_id, &err)
                            .await;
                        Err(err)
                    }
                }
            }
            BootOutcome::SingleBunch(sb) => {
                let SingleBunchBoot {
                    single_req,
                    worktrees,
                    skeleton,
                    pkg_scope,
                    effective_ws_root,
                    reaction_plan,
                    initial_tokens,
                } = *sb;
                let mut req_resolved = single_req;
                req_resolved.workspace_path = effective_ws_root.clone();
                req_resolved.reaction = Some(reaction_plan.topology.name.clone());

                let run_res = tokio::select! {
                    biased;
                    _ = self.algedonic.cancelled() => Err(HadronError::AlgedonicHalt(
                        "Execution halted by VSM System 5 Algedonic cancellation".to_string(),
                    )),
                    res = self.run_rings_inner(
                        req_resolved.clone(),
                        run_id,
                        bunch_id,
                        worktrees.clone(),
                        skeleton,
                        pkg_scope,
                        reaction_plan,
                        initial_tokens,
                        None,
                    ) => res,
                };

                match run_res {
                    Ok(BunchExecutionOutcome::FinishedRun(rep)) => Ok(rep),
                    Ok(_) => unreachable!("single-bunch mode always returns FinishedRun"),
                    Err(err) => {
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_ws_root, &worktrees)
                            .await;
                        self.finalize_aborted_or_failed_run(&req_resolved, run_id, &err)
                            .await;
                        Err(err)
                    }
                }
            }
        }
    }

    async fn boot_single_bunch(
        &self,
        req: &RunRequest,
        run_id: Uuid,
        bunch_id: Uuid,
        reaction_plan: ResolvedReactionPlan,
        initial_tokens: u64,
    ) -> Result<BootOutcome> {
        let skeleton = self
            .sandbox
            .index_workspace(
                &req.workspace_path,
                &req.task,
                req.target_package.as_deref(),
                &req.focus_paths,
            )
            .await?;
        let effective_root = if skeleton.workspace_root.as_os_str().is_empty() {
            req.workspace_path.clone()
        } else {
            skeleton.workspace_root.clone()
        };
        if skeleton.is_brownfield || skeleton.is_multi_crate_workspace {
            self.emit(HadronEvent::CerebroActivity {
                run_id,
                op: "rfq_index".to_string(),
                scope_label: format!(
                    "rfq:{}",
                    if skeleton.target_package.is_empty() {
                        "root"
                    } else {
                        &skeleton.target_package
                    }
                ),
                count: skeleton.head_files.len(),
                has_champion: false,
                detail: format!(
                    "RFQ indexed `{}` (brownfield={}, head_files={}, focus={})",
                    if skeleton.target_package.is_empty() {
                        "root"
                    } else {
                        &skeleton.target_package
                    },
                    skeleton.is_brownfield,
                    skeleton.head_files.len(),
                    skeleton.focus_files.len()
                ),
            });
        }
        let wt = self
            .sandbox
            .prepare_bunch_worktrees(&effective_root, run_id, bunch_id)
            .await?;
        let pkg_scope = SandboxPackageScope::from_skeleton(&skeleton);
        if skeleton.is_brownfield
            && let Err(e) = self
                .sandbox
                .verify_baseline_package(&wt.matter_dir, &wt.shared_target_dir, &pkg_scope)
                .await
        {
            let _ = self
                .sandbox
                .cleanup_bunch_worktrees(&effective_root, &wt)
                .await;
            return Err(e);
        }
        Ok(BootOutcome::SingleBunch(Box::new(SingleBunchBoot {
            single_req: req.clone(),
            worktrees: wt,
            skeleton,
            pkg_scope,
            effective_ws_root: effective_root,
            reaction_plan,
            initial_tokens,
        })))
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
                reaction: req.reaction.clone(),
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
                .remember_with_outcome(RememberRequest {
                    content: format!(
                        "CRITICAL ANOMALY: Run {run_id} halted via VSM System 5 P6 manual beam dump: {err_msg} (task: '{}')!",
                        req.task
                    ),
                    memory_type: CerebroMemoryType::Episodic,
                    salience: None,
                    tags: vec!["hadron:abort".to_string(), "hadron:p6_dump".to_string()],
                    scope: MemoryScope::shared_cortex(),
                    link_to_ids: Vec::new(),
                })
                .await
                .is_ok();
            if trace_ok {
                self.emit(HadronEvent::CerebroActivity {
                    run_id,
                    op: "remember_abort".to_string(),
                    scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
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
            final_energy: None,
            final_particles: Vec::new(),
        });
        if let Ok(mut guard) = self.active_flight.lock() {
            *guard = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_rings_inner(
        &self,
        req: RunRequest,
        run_id: Uuid,
        bunch_id: Uuid,
        worktrees: BunchWorktrees,
        skeleton: RepoSkeleton,
        pkg_scope: SandboxPackageScope,
        reaction_plan: ResolvedReactionPlan,
        initial_tokens: u64,
        wf_ctx: Option<WavefrontBunchContext>,
    ) -> Result<BunchExecutionOutcome> {
        let mut pid = System3PidController::new(self.config.vsm.clone());
        let mut total_orbits = 0u32;
        let mut total_tokens = initial_tokens;
        let mut algedonic_alerts: Vec<String> = Vec::new();
        let mut downshift_requested = false;
        let upstream_delta_skeletons = wf_ctx
            .as_ref()
            .and_then(|w| w.upstream_delta_skeletons.clone());
        let initial_s4_ruling = wf_ctx.as_ref().and_then(|w| w.initial_s4_ruling.clone());
        let mut cortex = self
            .open_bunch_cortex_session(
                run_id,
                bunch_id,
                &req.task,
                &skeleton,
                &reaction_plan.topology.name,
            )
            .await;

        let src_root = skeleton.src_root();
        let tests_root = skeleton.tests_root();
        let src_root_str = skeleton.managed_src_token();
        let tests_root_str = skeleton.managed_tests_token();
        let entry_rel = if skeleton.entry_rel_path.as_os_str().is_empty() {
            default_entry_path_for_lang(skeleton.language, &src_root)
        } else {
            skeleton.entry_rel_path.clone()
        };
        let manifest_rel = if skeleton.manifest_rel_path.as_os_str().is_empty() {
            default_manifest_path_for_lang(skeleton.language, &skeleton.crate_rel_dir)
        } else {
            skeleton.manifest_rel_path.clone()
        };

        // -------------------------------------------------------------------
        // RING 1: LINAC (Intent -> Neutral Compiling ContractParticle + DAG)
        // -------------------------------------------------------------------
        let mut contract_particle = Particle::new(
            bunch_id,
            run_id,
            Polarity::Neutral,
            "contract::root",
            vec![entry_rel.clone()],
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
            initial_energy: None,
            initial_morphogens: None,
            initial_loc: None,
        });

        let readonly_manifest = std::fs::read_to_string(worktrees.matter_dir.join(&manifest_rel))
            .ok()
            .or_else(|| {
                std::fs::read_to_string(worktrees.matter_dir.join(default_manifest_path_for_lang(
                    skeleton.language,
                    Path::new(""),
                )))
                .ok()
            });
        let mut contract_files: BTreeMap<PathBuf, String> =
            read_existing_files(&worktrees.matter_dir, std::slice::from_ref(&entry_rel));
        if let Some(manifest) = &readonly_manifest {
            contract_files.insert(manifest_rel.clone(), manifest.clone());
        }
        if skeleton.language == crate::model::LanguageKind::TypeScript {
            let tsconfig_rel = if skeleton.crate_rel_dir.as_os_str().is_empty() {
                PathBuf::from("tsconfig.json")
            } else {
                skeleton.crate_rel_dir.join("tsconfig.json")
            };
            if let Ok(tsconfig) = std::fs::read_to_string(worktrees.matter_dir.join(&tsconfig_rel))
            {
                contract_files.insert(tsconfig_rel, tsconfig);
            }
        }
        let hydrated_focus_files = if skeleton.is_brownfield && !skeleton.focus_files.is_empty() {
            read_existing_files(&worktrees.matter_dir, &skeleton.focus_files)
        } else {
            BTreeMap::new()
        };
        let linac_base_src =
            snapshot_managed_tree_bytes(&worktrees.matter_dir, &[src_root_str.as_str()]);

        let mut bunch_plan =
            default_bunch_plan_scoped(&req.task, &entry_rel, &tests_root, skeleton.language);
        let mut linac_cleared = false;

        for _ in 0..self.config.rings.linac.max_orbits {
            self.check_cancelled()?;
            total_orbits += 1;
            contract_particle.orbit_count += 1;
            let energy_before = contract_particle.energy;

            let (_, _, diff_cap) = pid.current_state();
            let linac_diff_cap = if skeleton.is_brownfield {
                diff_cap.max(350)
            } else {
                diff_cap
            };
            let linac_binding =
                reaction_plan.select_role_binding(ModelRole::SpecArchitect, false, false, false);
            let linac_tier = linac_binding.tier;
            let model_id = linac_binding.model_id.clone();
            contract_particle.current_element_tier = Some(linac_tier);

            self.emit(HadronEvent::OctantEntered {
                run_id,
                particle_id: contract_particle.id,
                module_name: contract_particle.module_name.clone(),
                polarity: Polarity::Neutral,
                ring: RingKind::Linac,
                octant: Octant::RfCavity,
                orbit: contract_particle.orbit_count,
                detail: format!(
                    "role=SpecArchitect tier={} model={model_id} diff_cap={linac_diff_cap}",
                    linac_tier.symbol()
                ),
            });

            let ctx = RfPromptContext {
                role: ModelRole::SpecArchitect,
                model_id: model_id.clone(),
                temperature: linac_binding
                    .temperature
                    .unwrap_or(self.config.llm.default_temperature),
                diff_line_cap: linac_diff_cap,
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
                target_package: pkg_scope.target_package.clone(),
                crate_rel_dir: skeleton.crate_rel_dir.clone(),
                language: skeleton.language,
                target_kind: skeleton.target_kind.clone(),
                repo_skeleton_summary: skeleton
                    .is_brownfield
                    .then(|| skeleton.rendered_summary.clone()),
                upstream_delta_skeletons: upstream_delta_skeletons.clone(),
                focus_files: hydrated_focus_files.clone(),
                s4_binding_ruling: initial_s4_ruling.clone(),
                pool_name: linac_binding.pool_name.clone(),
                max_output_tokens_override: linac_binding.max_output_tokens,
                reasoning_effort: linac_binding.reasoning_effort.clone(),
                l5_it_context: cortex.l5_it_context.clone(),
                l5_pt_directives: None,
                extra_body: linac_binding.extra_body.clone(),
                active_num_loops: linac_binding.active_num_loops,
                envelope_format: crate::distill::EnvelopeFormat::HadronRfJson,
                max_think_chars: linac_binding.effective_max_think_chars(),
                gotcha_reflex: None,
            };

            let captured = match self.llm.execute_rf_impulse_captured(&ctx).await {
                Ok(v) => v,
                Err(e) if is_recoverable_rf_error(&e) => {
                    contract_particle.active_diagnostics = vec![rf_envelope_diagnostic(&e)];
                    let _ = pid.observe_orbit_wave(contract_particle.orbit_count, true, 1, 0.0);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let rf = captured.response;
            total_tokens += u64::from(rf.tokens_used);
            self.emit(HadronEvent::RfImpulseCompleted {
                run_id,
                ring: RingKind::Linac,
                role: ModelRole::SpecArchitect,
                particle_id: Some(contract_particle.id),
                module_name: contract_particle.module_name.clone(),
                polarity: Polarity::Neutral,
                model_id,
                element_tier: linac_tier,
                coulomb_ignited: false,
                pool_name: linac_binding.pool_name,
                locality: Some(linac_binding.locality),
                active_num_loops: linac_binding.active_num_loops,
                active_reasoning_effort: linac_binding.reasoning_effort,
                reasoning_chars: captured.reasoning_chars,
                tokens_used: rf.tokens_used,
            });

            let (norm_plan_opt, rs_only) = match normalize_and_validate_linac_delta(
                &skeleton,
                &entry_rel,
                &manifest_rel,
                rf.bunch_plan,
                rf.files,
            ) {
                Ok(pair) => pair,
                Err(e) => {
                    contract_particle.active_diagnostics = vec![rf_envelope_diagnostic(&e)];
                    let _ = pid.observe_orbit_wave(contract_particle.orbit_count, true, 1, 0.0);
                    continue;
                }
            };

            if let Some(plan) = norm_plan_opt {
                bunch_plan = plan;
            }
            if !rs_only.is_empty() {
                // Reset `<src_root>` to clean `HEAD` baseline before seeding this Linac orbit's
                // `DeltaContract` so files from a rejected prior Linac orbit never linger!
                if contract_particle.orbit_count > 1 {
                    restore_managed_root_from_snapshot(
                        &worktrees.matter_dir,
                        Path::new(&src_root_str),
                        &linac_base_src,
                    );
                    restore_managed_root_from_snapshot(
                        &worktrees.antimatter_dir,
                        Path::new(&src_root_str),
                        &linac_base_src,
                    );
                }
                self.sandbox
                    .seed_contract_files(&worktrees, &rs_only)
                    .await?;
                contract_files.clear();
                if let Some(manifest) = &readonly_manifest {
                    contract_files.insert(manifest_rel.clone(), manifest.clone());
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
                .run_collimator_scoped(
                    &worktrees.matter_dir,
                    &worktrees.shared_target_dir,
                    &contract_particle.owned_paths,
                    Polarity::Neutral,
                    0,
                    &pkg_scope,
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
            contract_epoch: 1,
            s4_amendments_used: 0,
            matter_particles: Vec::new(),
            antimatter_particles: Vec::new(),
            dependency_edges: Vec::new(),
            sub_contracts: Vec::new(),
            last_green_snapshot: BTreeMap::new(),
            lkg_generation: 0,
            worktree_root: worktrees.collider_dir.clone(),
        };

        if !linac_cleared {
            contract_particle.status = ParticleStatus::Apoptosed {
                ring: RingKind::Linac,
                reason: DumpReason::MaxOrbitsExceeded {
                    max_orbits: self.config.rings.linac.max_orbits,
                },
            };
            self.close_bunch_cortex_session(&cortex, false).await;
            if wf_ctx.is_some() {
                return Ok(BunchExecutionOutcome::FailedStagedSps {
                    bunch,
                    particles: vec![contract_particle],
                    total_orbits,
                    total_tokens,
                    algedonic_alerts,
                });
            }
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
                .await
                .map(BunchExecutionOutcome::FinishedRun);
        }

        // Record Linac decomposition plan + Freeze Neutral Contract into Shared `"hadron:cortex"` spine (`D24`)!
        let planned_mod_names: Vec<&str> = bunch_plan
            .modules
            .iter()
            .map(|m| m.module_name.as_str())
            .collect();
        let _ = self
            .record_cortex_episode_step(
                "Linac bunch plan decomposed",
                format!(
                    "[{}] Linac Bunch Plan (`{}`): decomposed {} module(s) [{}] ({})",
                    cortex.lang_tag,
                    cortex.pkg_label,
                    bunch_plan.modules.len(),
                    planned_mod_names.join(", "),
                    bunch_plan.goal_summary
                ),
                CerebroMemoryType::Episodic,
                vec!["ring:linac".to_string(), "hadron:plan".to_string()],
                Some(("temporal", 0.70)),
                &mut cortex,
            )
            .await;

        let contract_summary = contract_files
            .iter()
            .map(|(p, c)| format!("// {}\n{}", p.display(), c))
            .collect::<Vec<_>>()
            .join("\n\n");
        let contract_outcome = self
            .record_cortex_episode_step(
                "Linac Neutral contract frozen",
                format!(
                    "[{}] Frozen Linac Contract (`{}`):\n{contract_summary}",
                    cortex.lang_tag, cortex.pkg_label
                ),
                CerebroMemoryType::Semantic,
                vec!["hadron:contract".to_string(), "ring:linac".to_string()],
                Some(("causal", 0.80)),
                &mut cortex,
            )
            .await;
        let frozen_contract_mem_id = contract_outcome
            .map(|o| o.id)
            .unwrap_or_else(|| format!("contract_{bunch_id}"));
        cortex.contract_mem_id = Some(frozen_contract_mem_id.clone());
        self.emit(HadronEvent::CerebroActivity {
            run_id,
            op: "remember".to_string(),
            scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
            count: contract_files.len(),
            has_champion: false,
            detail: format!(
                "Froze Neutral contract ({}) -> {}",
                contract_files.len(),
                frozen_contract_mem_id
            ),
        });

        if req.target_ring == RingKind::Linac {
            self.close_bunch_cortex_session(&cortex, true).await;
            contract_particle.status = ParticleStatus::Extracted;
            if let Some(wf) = &wf_ctx {
                let delta_files =
                    snapshot_managed_tree_bytes(&worktrees.collider_dir, &[src_root_str.as_str()]);
                let touched_paths = contract_particle.owned_paths.clone();
                return Ok(BunchExecutionOutcome::StagedSps(Box::new(
                    StagedBunchArtifact {
                        package_name: wf.package_name.clone(),
                        wavefront_idx: wf.wavefront_idx,
                        bunch,
                        particles: vec![contract_particle],
                        skeleton,
                        pkg_scope,
                        contract_files,
                        delta_files,
                        touched_paths,
                        total_orbits,
                        total_tokens,
                        algedonic_alerts,
                    },
                )));
            }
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
                .await
                .map(BunchExecutionOutcome::FinishedRun);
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
            let mut mp = Particle::new(
                bunch_id,
                run_id,
                Polarity::Matter,
                pm.module_name.clone(),
                pm.matter_paths.clone(),
                RingKind::Ps,
            );
            mp.pending_s4_ruling = initial_s4_ruling.clone();
            self.emit(HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: mp.id,
                module_name: mp.module_name.clone(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: mp.owned_paths.clone(),
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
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
                    initial_energy: None,
                    initial_morphogens: None,
                    initial_loc: None,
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

        // Seed Last-Known-Good (`LKG`) compiling snapshots from the frozen Linac worktrees (`D14` / `D16`)!
        bunch.last_green_snapshot =
            snapshot_managed_tree_bytes(&worktrees.matter_dir, &[src_root_str.as_str()]);
        bunch.lkg_generation = 1;
        let mut last_green_antimatter = snapshot_managed_tree_bytes(
            &worktrees.antimatter_dir,
            &[src_root_str.as_str(), tests_root_str.as_str()],
        );

        // Opt-in `D25` RLVR Trajectory Vault (`None` when `[distill] enabled = false` and `--harvest` omitted)
        let harvest_vault =
            TrajectoryVault::open_if_enabled(&self.config, run_id, &req.workspace_path)?;
        let initial_linac_files: BTreeMap<PathBuf, String> = if harvest_vault.is_some() {
            let mut init = contract_files.clone();
            for mp in beam_particles
                .iter()
                .filter(|p| p.polarity == Polarity::Matter)
            {
                for (k, v) in read_existing_files(&worktrees.matter_dir, &mp.owned_paths) {
                    init.insert(k, v);
                }
            }
            init
        } else {
            BTreeMap::new()
        };
        let mut orbit1_matter_prompts: BTreeMap<Uuid, PromptSnapshot> = BTreeMap::new();

        let mut ps_cleared = false;
        let mut mitosis_flags: HashMap<Uuid, bool> = HashMap::new();
        let mitosis_threshold = self.config.morphogens.mitosis_mass_threshold;
        let mut s4_gates = System4GateTracker::new();
        let mut ps_ready_recorded: HashSet<Uuid> = HashSet::new();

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

            let ready_to_run: Vec<Uuid> = sched
                .ordered_ready
                .iter()
                .copied()
                .filter(|&pid_cand| {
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
                .collect();
            let bunch_active_count = ready_to_run.len().max(1);
            pid.begin_wave();

            let (_, permit_limit, wave_diff_cap) = pid.current_state();
            let mut prepared_inputs: Vec<PsOrbitInput> = Vec::with_capacity(ready_to_run.len());

            for pid_to_run in &ready_to_run {
                let Some(p_idx) = beam_particles.iter().position(|p| p.id == *pid_to_run) else {
                    continue;
                };
                let p = &mut beam_particles[p_idx];
                let energy_before = p.energy;
                p.orbit_count += 1;
                total_orbits += 1;

                let is_quarantined = matches!(p.status, ParticleStatus::Quarantined { .. });
                let request_mitosis = mitosis_flags.get(pid_to_run).copied().unwrap_or(false);
                let cytokinesis_active = p.cytokinesis_unlocked
                    && p.morphogens.mass >= mitosis_threshold
                    && p.energy.kinetic >= 1.0
                    && p.cytokinesis_orbits_used < 2;
                let (effective_diff_cap, effective_mitosis, cytokinesis_stem) =
                    if cytokinesis_active {
                        p.cytokinesis_orbits_used += 1;
                        let expanded =
                            wave_diff_cap.max(p.max_single_file_loc.saturating_mul(2).max(600));
                        (expanded, true, p.primary_cytokinesis_stem())
                    } else {
                        (
                            wave_diff_cap,
                            request_mitosis,
                            p.cytokinesis_unlocked
                                .then(|| p.primary_cytokinesis_stem())
                                .flatten(),
                        )
                    };

                let (lkg_ref, fallback_wt) = if p.polarity == Polarity::Antimatter {
                    (&last_green_antimatter, worktrees.antimatter_dir.as_path())
                } else {
                    (&bunch.last_green_snapshot, worktrees.matter_dir.as_path())
                };
                let prompt_owned_files = hydrate_owned_files_for_prompt(lkg_ref, fallback_wt, p);
                let effective_contracts =
                    build_effective_contract_files(p, &contract_files, &bunch.sub_contracts);
                let s4_binding_ruling = p.pending_s4_ruling.take();
                let (role, selected_binding, coulomb_ignited, coulomb_event) =
                    evaluate_ps_particle_tier_selection(
                        p,
                        &reaction_plan,
                        downshift_requested,
                        self.config.rings.ps.min_focus,
                    );
                if let Some((from_tier, trigger)) = coulomb_event {
                    self.emit(HadronEvent::CoulombBarrierIgnited {
                        run_id,
                        bunch_id,
                        particle_id: p.id,
                        module_name: p.module_name.clone(),
                        polarity: p.polarity,
                        ring: RingKind::Ps,
                        orbit: p.orbit_count,
                        from_tier,
                        to_tier: selected_binding.tier,
                        model_id: selected_binding.model_id.clone(),
                        trigger,
                    });
                }

                let coulomb_upshift_available =
                    reaction_plan.topology.coulomb_healer > selected_binding.tier;
                prepared_inputs.push(PsOrbitInput {
                    particle: p.clone(),
                    energy_before,
                    is_quarantined,
                    effective_diff_cap,
                    effective_mitosis,
                    cytokinesis_stem,
                    prompt_owned_files,
                    effective_contracts,
                    role,
                    binding: selected_binding,
                    coulomb_ignited,
                    coulomb_upshift_available,
                    s4_binding_ruling,
                    repo_skeleton_summary: skeleton
                        .is_brownfield
                        .then(|| skeleton.rendered_summary.clone()),
                    upstream_delta_skeletons: upstream_delta_skeletons.clone(),
                    l5_pt_directives: cortex.l5_pt_directives.clone(),
                    boot_injected_ids: cortex.boot_injected_ids.clone(),
                });
            }

            // Execute up to `permit_limit` (`1..=max_concurrent_permits`) PS orbits CONCURRENTLY
            // over isolated per-orbit Last-Known-Good (`LKG`) scratch overlays (`D14`), sharing a
            // global permit pool across concurrent sibling bunches in `Wavefront k` (`D19`)!
            let sem = Arc::new(tokio::sync::Semaphore::new(permit_limit.max(1)));
            let global_sem_opt = wf_ctx.as_ref().map(|w| w.shared_permits.clone());
            let lkg_matter_snap = &bunch.last_green_snapshot;
            let lkg_anti_snap = &last_green_antimatter;
            let task_goal_ref = req.task.as_str();
            let wt_ref = &worktrees;
            let pkg_scope_ref = &pkg_scope;
            let src_root_ref = src_root_str.as_str();
            let tests_root_ref = tests_root_str.as_str();

            let wave_outcomes = futures::future::join_all(prepared_inputs.into_iter().map(|inp| {
                let sem = sem.clone();
                let global_sem = global_sem_opt.clone();
                async move {
                    let _permit = sem.acquire_owned().await.expect("semaphore open");
                    let _global_permit = match global_sem {
                        Some(gs) => Some(gs.acquire_owned().await.expect("shared semaphore open")),
                        None => None,
                    };
                    let pid_key = inp.particle.id;
                    let res = self
                        .execute_ps_orbit_isolated(
                            task_goal_ref,
                            wt_ref,
                            lkg_matter_snap,
                            lkg_anti_snap,
                            pkg_scope_ref,
                            src_root_ref,
                            tests_root_ref,
                            inp,
                        )
                        .await;
                    (pid_key, res)
                }
            }))
            .await;

            let mut impulses: HashMap<Uuid, OrbitMorphogenImpulse> = HashMap::new();
            let mut ps_gate_b_petitions: Vec<(Uuid, AmendmentPetition)> = Vec::new();
            for (pid_done, res) in wave_outcomes {
                let mut outcome = res?;
                if let Some(vault) = &harvest_vault {
                    let harvest_rec = match &mut outcome {
                        PsOrbitOutcome::RecoverableRfError { harvest_record, .. } => {
                            harvest_record.take().map(|b| *b)
                        }
                        PsOrbitOutcome::Completed(done) => done.harvest_record.take(),
                    };
                    if let Some(mut rec) = harvest_rec {
                        rec.bunch_id = bunch_id;
                        rec.task_id = vault.task_id_override().map(str::to_string);
                        orbit1_matter_prompts
                            .entry(pid_done)
                            .or_insert_with(|| rec.prompt.clone());
                        let _ = vault.append_record(&rec);
                    }
                }
                let Some(p_idx) = beam_particles.iter().position(|p| p.id == pid_done) else {
                    continue;
                };
                let target_lkg = if beam_particles[p_idx].polarity == Polarity::Antimatter {
                    &mut last_green_antimatter
                } else {
                    &mut bunch.last_green_snapshot
                };
                let is_matter = beam_particles[p_idx].polarity == Polarity::Matter;
                let (imp, committed_lkg, raw_petition) = self
                    .commit_ps_orbit_outcome(
                        &worktrees,
                        &frozen_contract_mem_id,
                        &mut beam_particles[p_idx],
                        target_lkg,
                        outcome,
                        &mut pid,
                        bunch_active_count,
                        &mut downshift_requested,
                        &mut total_tokens,
                        &mut algedonic_alerts,
                    )
                    .await;
                if is_matter {
                    if committed_lkg {
                        bunch.lkg_generation += 1;
                    }
                    if let Some(petition) = s4_gates.observe_ps_matter_orbit(
                        beam_particles[p_idx].id,
                        &beam_particles[p_idx].module_name,
                        beam_particles[p_idx].energy.kinetic,
                        &beam_particles[p_idx].active_diagnostics,
                        raw_petition.as_deref(),
                    ) {
                        ps_gate_b_petitions.push((pid_done, petition));
                    }
                }
                let has_ps_betrayal = beam_particles[p_idx]
                    .active_diagnostics
                    .iter()
                    .any(|d| d.level == crate::model::DiagnosticLevel::BetrayalViolation);
                if imp.had_trauma
                    && (has_ps_betrayal
                        || beam_particles[p_idx].s2_oscillating
                        || beam_particles[p_idx].coulomb_attempts_on_fingerprint > 0)
                {
                    let niche = compute_polyglot_failure_niche(
                        skeleton.language,
                        &beam_particles[p_idx].active_diagnostics,
                        "ps:compile_err",
                    );
                    let _ = self
                        .record_cortex_episode_step(
                            "PS particle anomaly",
                            format!(
                                "CRITICAL ANOMALY [{}] [{}]: PS {} module `{}` trauma at orbit {} (betrayal={has_ps_betrayal}, s2_osc={}, coulomb_attempts={})!",
                                cortex.lang_tag,
                                niche.diag_tag,
                                beam_particles[p_idx].polarity.as_str(),
                                beam_particles[p_idx].module_name,
                                beam_particles[p_idx].orbit_count,
                                beam_particles[p_idx].s2_oscillating,
                                beam_particles[p_idx].coulomb_attempts_on_fingerprint
                            ),
                            CerebroMemoryType::Affective,
                            vec![
                                "ring:ps".to_string(),
                                "hadron:anomaly".to_string(),
                                niche.diag_tag,
                            ],
                            Some(("causal", 0.75)),
                            &mut cortex,
                        )
                        .await;
                } else if is_particle_ps_ready(
                    &beam_particles[p_idx],
                    self.config.rings.ps.min_focus,
                    mitosis_threshold,
                ) && ps_ready_recorded.insert(pid_done)
                {
                    let _ = self
                        .record_cortex_episode_step(
                            "PS module collimated",
                            format!(
                                "[{}] PS {} collimation ready (`{}`): module `{}` green at orbit {} (E_comp={:.2}, assertions={})",
                                cortex.lang_tag,
                                beam_particles[p_idx].polarity.as_str(),
                                cortex.pkg_label,
                                beam_particles[p_idx].module_name,
                                beam_particles[p_idx].orbit_count,
                                beam_particles[p_idx].energy.composite(RingKind::Ps),
                                beam_particles[p_idx].baseline_assertions
                            ),
                            CerebroMemoryType::Episodic,
                            vec!["ring:ps".to_string(), "hadron:milestone".to_string()],
                            Some(("temporal", 0.70)),
                            &mut cortex,
                        )
                        .await;
                }
                impulses.insert(pid_done, imp);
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

            // VSM System 4 Gate B (`D17` + `D18`): 3 consecutive `PS` `K == 0.0` orbits on the same
            // contract-boundary `rustc` error code with a structured `AmendmentPetition` (gated on
            // `>= 1` Coulomb-tier attempt when `coulomb_healer > ps_matter`).
            for (petitioner_id, matter_petition) in ps_gate_b_petitions {
                if bunch.s4_amendments_used >= self.config.vsm.max_s4_amendments {
                    break;
                }
                if reaction_plan.topology.coulomb_healer > reaction_plan.topology.ps_matter {
                    let tried_coulomb = beam_particles
                        .iter()
                        .find(|p| p.id == petitioner_id)
                        .is_some_and(|p| p.coulomb_attempts_on_fingerprint >= 1);
                    if !tried_coulomb {
                        continue;
                    }
                }
                let det_diag = beam_particles
                    .iter()
                    .find(|p| p.id == petitioner_id)
                    .map(|p| format_diagnostics_for_s4(&p.active_diagnostics))
                    .unwrap_or_default();
                if let Some(wf) = &wf_ctx
                    && wf.allow_cross_crate_backtrack
                    && let Some(cross_pet) = try_parse_cross_crate_petition(
                        &wf.package_name,
                        &wf.upstream_packages,
                        &matter_petition,
                    )
                {
                    return Ok(BunchExecutionOutcome::NeedsCrossCrateBacktrack {
                        petition: cross_pet,
                        deterministic_diagnostic: det_diag,
                        downstream_contract_files: contract_files,
                        total_orbits,
                        total_tokens,
                        algedonic_alerts,
                    });
                }
                let _ = self
                    .execute_system4_arbitration(
                        run_id,
                        RingKind::Ps,
                        &req.task,
                        &reaction_plan,
                        &skeleton,
                        &pkg_scope,
                        &entry_rel,
                        &manifest_rel,
                        &src_root_str,
                        &worktrees,
                        &mut bunch,
                        &mut contract_particle,
                        &mut contract_files,
                        &mut last_green_antimatter,
                        &mut beam_particles,
                        &[petitioner_id],
                        &det_diag,
                        Some(matter_petition),
                        None,
                        &mut cortex,
                        &mut total_tokens,
                        &mut algedonic_alerts,
                    )
                    .await?;
            }
            mitosis_flags.clear();
            for m_id in morph_rep.mitosis_candidates {
                mitosis_flags.insert(m_id, true);
                if let Some(p) = beam_particles
                    .iter_mut()
                    .find(|p| p.id == m_id && !p.is_fissioned())
                    && p.parent_id.is_none()
                    && !p.cytokinesis_unlocked
                {
                    let unlocked_stem = p.try_unlock_cytokinesis(mitosis_threshold);
                    self.emit(HadronEvent::ParticleFission {
                        run_id,
                        parent_id: m_id,
                        children: Vec::new(),
                        mass: p.morphogens.mass,
                        unlocked_subtree: unlocked_stem.as_ref().map(|s| match skeleton.language {
                            crate::model::LanguageKind::Rust => {
                                format!("{}/{s}/*.rs", src_root.display())
                            }
                            crate::model::LanguageKind::TypeScript => {
                                format!("{}/{s}/*.ts", src_root.display())
                            }
                            crate::model::LanguageKind::Python => {
                                format!("{}/_{s}/*.py", src_root.display())
                            }
                            crate::model::LanguageKind::Go => {
                                format!("{}/{s}_*.go", src_root.display())
                            }
                            crate::model::LanguageKind::C => {
                                format!("{}/{s}/*.c", src_root.display())
                            }
                        }),
                        max_file_loc: p.max_single_file_loc,
                    });
                }
            }

            // Stage-2 Inter-Particle Fission (`D14`): promote compiling Stage-1 subtrees with
            // `>= 3` child files and `aggregate_loc >= 2 * mass_ceiling_loc` (or re-crossed
            // `mass >= 0.85`) into independent concurrent `PS` child particles with a frozen `SubContract`!
            self.try_execute_stage2_fissions(
                run_id,
                bunch_id,
                &worktrees,
                &mut bunch,
                &mut beam_particles,
                &mut mitosis_flags,
                &impulses,
            )
            .await?;

            if wf_ctx.is_none() {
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
            }

            if beam_particles
                .iter()
                .filter(|p| !p.is_fissioned())
                .any(|p| matches!(p.status, ParticleStatus::Apoptosed { .. }))
            {
                break;
            }

            let all_ready = beam_particles
                .iter()
                .filter(|p| !p.is_fissioned())
                .all(|p| {
                    is_particle_ps_ready(p, self.config.rings.ps.min_focus, mitosis_threshold)
                });
            if all_ready {
                ps_cleared = true;
                break;
            }
        }

        if !ps_cleared {
            self.close_bunch_cortex_session(&cortex, false).await;
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            if wf_ctx.is_some() {
                return Ok(BunchExecutionOutcome::FailedStagedSps {
                    bunch,
                    particles: all_p,
                    total_orbits,
                    total_tokens,
                    algedonic_alerts,
                });
            }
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
                .await
                .map(BunchExecutionOutcome::FinishedRun);
        }

        if req.target_ring == RingKind::Ps {
            self.close_bunch_cortex_session(&cortex, true).await;
            for p in &mut beam_particles {
                if !p.is_fissioned() {
                    p.status = ParticleStatus::Extracted;
                }
            }
            let all_matter_paths =
                collect_matter_collider_paths(&beam_particles, &bunch.sub_contracts);
            let all_anti_paths = collect_polarity_paths(&beam_particles, Polarity::Antimatter);
            self.sandbox
                .sync_collider_worktree(&worktrees, &all_matter_paths, &all_anti_paths)
                .await?;
            let mut touched_paths = contract_particle.owned_paths.clone();
            for p in all_matter_paths.iter().chain(all_anti_paths.iter()) {
                if !touched_paths.contains(p) {
                    touched_paths.push(p.clone());
                }
            }
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            if req.target_ring == RingKind::Ps
                && let Some(vault) = &harvest_vault
            {
                mark_extracted_particles_in_vault(vault, run_id, &worktrees.collider_dir, &all_p);
            }
            if let Some(wf) = &wf_ctx {
                let delta_files = snapshot_managed_tree_bytes(
                    &worktrees.collider_dir,
                    &[src_root_str.as_str(), tests_root_str.as_str()],
                );
                return Ok(BunchExecutionOutcome::StagedSps(Box::new(
                    StagedBunchArtifact {
                        package_name: wf.package_name.clone(),
                        wavefront_idx: wf.wavefront_idx,
                        bunch,
                        particles: all_p,
                        skeleton,
                        pkg_scope,
                        contract_files,
                        delta_files,
                        touched_paths,
                        total_orbits,
                        total_tokens,
                        algedonic_alerts,
                    },
                )));
            }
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
                .await
                .map(BunchExecutionOutcome::FinishedRun);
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
            if !p.is_fissioned() {
                p.status = ParticleStatus::Circulating {
                    ring: RingKind::Sps,
                    octant: Octant::Detector,
                };
            }
        }

        let mut sps_cleared = false;
        let mut pending_heal_audit: Option<PendingHealAudit> = None;
        let mut pending_sps_harvest: Vec<PendingSpsHarvest> = Vec::new();
        let mut harvest_bundle_ids: BTreeMap<Uuid, String> = BTreeMap::new();
        let mut first_pass_sps_backpatched = false;
        if let Some(vault) = &harvest_vault
            && vault.export_bundles()
        {
            let all_anti_paths_init = collect_polarity_paths(&beam_particles, Polarity::Antimatter);
            let total_anti_assertions: usize = beam_particles
                .iter()
                .filter(|p| p.polarity == Polarity::Antimatter && !p.is_fissioned())
                .map(|p| p.baseline_assertions)
                .sum();
            let contract_path_list: Vec<PathBuf> = contract_files.keys().cloned().collect();
            for mp in beam_particles
                .iter()
                .filter(|p| p.polarity == Polarity::Matter && !p.is_fissioned())
            {
                if let Some(student_prompt) = orbit1_matter_prompts.get(&mp.id).cloned()
                    && let Ok(bid) = vault.materialize_rollout_bundle(&BundleMaterializeRequest {
                        run_id,
                        bunch_id,
                        particle_id: mp.id,
                        task_id: vault.task_id_override().map(str::to_string),
                        task_goal: &req.task,
                        package_name: pkg_scope.target_package.clone(),
                        crate_rel_dir: &pkg_scope.crate_rel_dir,
                        module_name: &mp.module_name,
                        language: pkg_scope.language,
                        target_kind: &pkg_scope.target_kind,
                        owned_paths: &mp.owned_paths,
                        contract_paths: &contract_path_list,
                        antimatter_paths: &all_anti_paths_init,
                        student_prompt,
                        baseline_assertions: total_anti_assertions.max(1),
                        head_files: &pkg_scope.head_files,
                        antimatter_worktree_dir: &worktrees.antimatter_dir,
                        initial_contract_and_stub_files: &initial_linac_files,
                    })
                {
                    harvest_bundle_ids.insert(mp.id, bid);
                }
            }
        }
        let mut escalate_antimatter_roots: Vec<String> = Vec::new();
        let mut last_matter_petition: Option<AmendmentPetition> = None;
        let mut sps_heal_waves_used: u32 = 0;
        let mut prev_matter_failed_baseline: Option<Vec<String>> = None;
        let mut last_wave_was_matter = false;
        let mut last_matter_wave_had_coulomb = false;
        let mut last_matter_wave_roots: Vec<String> = Vec::new();
        let mut consecutive_stalled_matter_waves: u32 = 0;

        for _ in 0..self.config.rings.sps.max_orbits {
            self.check_cancelled()?;
            let all_matter_paths =
                collect_matter_collider_paths(&beam_particles, &bunch.sub_contracts);
            let all_anti_paths = collect_polarity_paths(&beam_particles, Polarity::Antimatter);

            self.sandbox
                .sync_collider_worktree(&worktrees, &all_matter_paths, &all_anti_paths)
                .await?;

            let mut all_paths = all_matter_paths.clone();
            all_paths.extend(all_anti_paths.clone());

            let col = self
                .sandbox
                .run_collimator_scoped(
                    &worktrees.collider_dir,
                    &worktrees.shared_target_dir,
                    &all_paths,
                    Polarity::Matter,
                    0,
                    &pkg_scope,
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
                    .run_detector_scoped(
                        &worktrees.collider_dir,
                        &worktrees.shared_target_dir,
                        RingKind::Sps,
                        &pkg_scope,
                    )
                    .await?;
                self.emit_detector_event(run_id, Some(bunch_id), RingKind::Sps, &d);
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
                if !p.is_fissioned() {
                    p.energy.kinetic = kinetic;
                    p.energy.focus = focus;
                    p.energy.luminosity = luminosity;
                    p.energy.coherence = 0.85;
                }
            }

            let collision_passed = col.compiled
                && col.warning_count == 0
                && col.ast_audit.betrayals.is_empty()
                && det.passed
                && luminosity >= self.config.rings.sps.min_luminosity;

            if !first_pass_sps_backpatched {
                first_pass_sps_backpatched = true;
                if let Some(vault) = &harvest_vault {
                    let matter_pids: std::collections::BTreeSet<Uuid> = beam_particles
                        .iter()
                        .filter(|p| p.polarity == Polarity::Matter && !p.is_fissioned())
                        .map(|p| p.id)
                        .collect();
                    let _ = vault.backpatch_first_pass_sps_detector(
                        run_id,
                        &matter_pids,
                        &det,
                        &harvest_bundle_ids,
                    );
                }
            }

            let mut wave_btsp_observed = false;
            let mut wave_jepa_z_observed: Option<f32> = None;
            // Stage 4 Immune Remodeling & Bidirectional `cerebellum_v1` RPE supervision (`D24`)!
            if let Some(audit) = pending_heal_audit.take() {
                let derived_sources: Vec<String> = audit
                    .anomaly_step_id
                    .iter()
                    .cloned()
                    .chain(cortex.contract_mem_id.iter().cloned())
                    .collect();
                let remodel = record_polyglot_healing_remodeling(
                    self.memory.as_ref(),
                    pkg_scope.language,
                    &audit.recalled_procedure_ids,
                    audit.applied_skill_id.as_deref(),
                    &audit.fingerprint,
                    &audit.diagnostics,
                    &audit.summary,
                    collision_passed,
                    Some(audit.heal_tier),
                    audit.heal_coulomb,
                    derived_sources,
                )
                .await
                .unwrap_or_default();

                if let Some(skill_id) = &remodel.minted_skill_id {
                    if let Some(prev_id) = audit
                        .anomaly_step_id
                        .as_deref()
                        .or(cortex.last_step_mem_id.as_deref())
                    {
                        let _ = self
                            .memory
                            .associate_memories(
                                prev_id,
                                skill_id,
                                "causal",
                                0.85,
                                HADRON_CORTEX_AGENT_ID,
                            )
                            .await;
                    }
                    if !cortex.episode_id.is_empty() {
                        let _ = self
                            .memory
                            .episode_add_step(
                                &cortex.episode_id,
                                "Minted winning SPS Procedural repair skill",
                                Some(skill_id),
                                HADRON_CORTEX_AGENT_ID,
                            )
                            .await;
                    }
                    cortex.last_step_mem_id = Some(skill_id.clone());
                    cortex.step_mem_ids.push(skill_id.clone());
                } else if let Some(anom) = &remodel.anomaly_outcome {
                    if let Some(prev_id) = cortex.last_step_mem_id.as_deref() {
                        let _ = self
                            .memory
                            .associate_memories(
                                prev_id,
                                &anom.id,
                                "causal",
                                0.80,
                                HADRON_CORTEX_AGENT_ID,
                            )
                            .await;
                    }
                    if !cortex.episode_id.is_empty() {
                        let _ = self
                            .memory
                            .episode_add_step(
                                &cortex.episode_id,
                                "SPS repair failed -> negative RPE & BTSP hazard",
                                Some(&anom.id),
                                HADRON_CORTEX_AGENT_ID,
                            )
                            .await;
                    }
                    cortex.last_step_mem_id = Some(anom.id.clone());
                    cortex.step_mem_ids.push(anom.id.clone());
                }

                if let Some(anom) = &remodel.anomaly_outcome {
                    wave_btsp_observed = anom.btsp_plateau;
                    wave_jepa_z_observed = anom.jepa_surprise_z;
                }
                if !collision_passed
                    || remodel
                        .anomaly_outcome
                        .as_ref()
                        .is_some_and(|a| a.btsp_plateau)
                {
                    let btsp = remodel
                        .anomaly_outcome
                        .as_ref()
                        .is_some_and(|a| a.btsp_plateau);
                    let z = remodel
                        .anomaly_outcome
                        .as_ref()
                        .and_then(|a| a.jepa_surprise_z);
                    self.emit(HadronEvent::CognitiveTelemetry {
                        run_id,
                        l5_it_tokens: 0,
                        l5_pt_tokens: 0,
                        schemas_matched: 0,
                        schemas_minted: 0,
                        apical_active: false,
                        btsp_plateau: btsp,
                        rpe_alert: remodel.graded_won == Some(false),
                        jepa_surprise_z: z,
                        jepa_steps: None,
                        cerebellum_steps: None,
                        maturity_gamma: None,
                        btsp_total: None,
                        rpe_total: None,
                        micro_dream: false,
                        detail: format!(
                            "SPS remodeling [{}] [{}] (rpe_loss={}, btsp={btsp})",
                            remodel.lang_tag,
                            remodel.diag_tag,
                            remodel.graded_won == Some(false)
                        ),
                    });
                }

                self.emit(HadronEvent::CerebroActivity {
                    run_id,
                    op: if collision_passed {
                        "store_skill".to_string()
                    } else {
                        "immune_loss".to_string()
                    },
                    scope_label: format!(
                        "shared ({HADRON_CORTEX_AGENT_ID} · {})",
                        audit.heal_tier.symbol()
                    ),
                    count: 1,
                    has_champion: collision_passed,
                    detail: format!(
                        "{} [{}] [{}] [element:{}{}] for `{}`: {}",
                        if collision_passed {
                            "Minted/reinforced Procedural repair skill"
                        } else {
                            "Recorded negative RPE & Affective hazard"
                        },
                        remodel.lang_tag,
                        remodel.diag_tag,
                        audit.heal_tier.as_str(),
                        if audit.heal_coulomb { " ⚡" } else { "" },
                        audit.fingerprint,
                        audit.summary
                    ),
                });
            }

            if let Some(vault) = &harvest_vault
                && !pending_sps_harvest.is_empty()
            {
                let betrayals_vec: Vec<crate::model::BetrayalKind> = col
                    .ast_audit
                    .betrayals
                    .iter()
                    .map(|b| b.kind.clone())
                    .collect();
                for pend in pending_sps_harvest.drain(..) {
                    let p_audit = self
                        .sandbox
                        .audit_paths(
                            &worktrees.matter_dir,
                            &pend.owned_paths,
                            Polarity::Matter,
                            0,
                        )
                        .unwrap_or_else(|_| col.ast_audit.clone());
                    let p_betrayals: Vec<crate::model::BetrayalKind> =
                        if p_audit.betrayals.is_empty() {
                            betrayals_vec.clone()
                        } else {
                            p_audit.betrayals.iter().map(|b| b.kind.clone()).collect()
                        };
                    let reward = compute_rlvr_reward(&RewardInput {
                        envelope_valid: true,
                        ownership_valid: true,
                        betrayals: p_betrayals.clone(),
                        compiled: col.compiled,
                        error_count: col.error_count,
                        warning_count: col.warning_count,
                        stub_fns: p_audit.stub_fn_count,
                        total_fns: p_audit.total_fn_count.max(1),
                        passed_tests: det.passed_tests,
                        failed_tests: det.failed_tests,
                        orbits_used: pend.orbit.max(1),
                        num_loops: pend.capture.active_num_loops,
                        max_loops: vault.max_loops(),
                        loop_penalty_weight: vault.loop_penalty_weight(),
                    });
                    let rec = DistillRecord {
                        record_id: Uuid::new_v4(),
                        run_id,
                        bunch_id,
                        particle_id: pend.particle_id,
                        bundle_id: harvest_bundle_ids.get(&pend.particle_id).cloned(),
                        task_id: vault.task_id_override().map(str::to_string),
                        task_goal: req.task.clone(),
                        package_name: pkg_scope.target_package.clone(),
                        module_name: pend.module_name,
                        language: pkg_scope.language,
                        ring: RingKind::Sps,
                        orbit: pend.orbit,
                        role: ModelRole::Healer,
                        polarity: Polarity::Matter,
                        element_tier: pend.element_tier,
                        model_id: pend.model_id,
                        pool_name: pend.pool_name,
                        locality: pend.locality,
                        coulomb_ignited: pend.coulomb_ignited,
                        prompt: pend.prompt,
                        think_circuit_broken: pend.capture.think_circuit_broken,
                        gotcha_reflex_id: pend.capture.gotcha_reflex_id.clone(),
                        capture: pend.capture,
                        compiled: col.compiled,
                        error_count: col.error_count,
                        warning_count: col.warning_count,
                        passed_tests: det.passed_tests,
                        failed_tests: det.failed_tests,
                        total_tests: det.total_tests,
                        stub_fns: p_audit.stub_fn_count,
                        total_fns: p_audit.total_fn_count,
                        betrayals: p_betrayals,
                        diag_codes: pend.diag_codes,
                        btsp_plateau: pend.recalled_btsp || wave_btsp_observed,
                        jepa_surprise_z: wave_jepa_z_observed,
                        cerebellum_rpe: pend.recalled_rpe,
                        reward,
                        terminal_extracted: false,
                        final_extracted_files: None,
                        timestamp: Utc::now(),
                    };
                    let _ = vault.append_record(&rec);
                }
            }

            let _ = pid.observe_orbit(!collision_passed, 0.2);

            if collision_passed {
                for p in &mut beam_particles {
                    if !p.is_fissioned() {
                        p.active_failure_fingerprint = None;
                        p.consecutive_fingerprint_failures = 0;
                        p.s2_oscillating = false;
                        p.coulomb_attempts_on_fingerprint = 0;
                    }
                }
                bunch.contract_frozen_orbits += 1;
                let min_comp = beam_particles
                    .iter()
                    .filter(|p| !p.is_fissioned())
                    .map(|p| p.energy.composite(RingKind::Sps))
                    .fold(1.0f32, f32::min);
                if min_comp >= self.config.rings.sps.min_composite
                    && bunch.contract_frozen_orbits
                        >= self.config.rings.sps.min_frozen_contract_orbits
                {
                    let _ = self
                        .record_cortex_episode_step(
                            "SPS collision chamber cleared",
                            format!(
                                "[{}] SPS Collision Chamber cleared (`{}`): {}/{} tests green, 0 warnings, 0 S3* betrayals (frozen_orbits={})",
                                cortex.lang_tag,
                                cortex.pkg_label,
                                det.passed_tests,
                                det.total_tests,
                                bunch.contract_frozen_orbits
                            ),
                            CerebroMemoryType::Episodic,
                            vec!["ring:sps".to_string(), "hadron:collision_green".to_string()],
                            Some(("causal", 0.80)),
                            &mut cortex,
                        )
                        .await;
                    sps_cleared = true;
                    break;
                }
                // One more quiet verification revolution freezes contract_frozen_orbits >= 2 with zero LLM tokens!
                continue;
            }

            // Collision failed -> Evaluate `D14.1` Bilateral `SPS` routing:
            //   (a) Check if a preceding `Stage 1 (Matter)` heal wave stalled (`Condition 3`: 1 Coulomb
            //       Matter wave stalled, or `Condition 4`: 2 consecutive Matter waves stalled).
            //   (b) Wave-1 fast-path for non-assertion `tests/*` runtime arithmetic/indexing panics.
            //   (c) Co-schedule disjoint `Antimatter` `tests/*` Clippy warnings or `tests/*` runtime
            //       panics alongside `Matter` repairs without leaking `Matter` source (`D3`).
            let mut combined_diags = col.diagnostics.clone();
            combined_diags.extend(det.diagnostics.clone());
            let fingerprint = compute_failure_fingerprint(&combined_diags)
                .unwrap_or_else(|| "sps:collision_mismatch".to_string());
            let sps_niche =
                compute_polyglot_failure_niche(pkg_scope.language, &combined_diags, &fingerprint);
            let wave_anomaly_id = self
                .record_cortex_episode_step(
                    "SPS collision anomaly",
                    format!(
                        "CRITICAL ANOMALY [{}] [{}]: SPS Matter x Antimatter collision trap on `{}` (`{}`: compiled={}, errors={}, failed_tests={})!",
                        cortex.lang_tag,
                        sps_niche.diag_tag,
                        cortex.pkg_label,
                        fingerprint,
                        col.compiled,
                        col.error_count,
                        det.failed_tests
                    ),
                    CerebroMemoryType::Affective,
                    vec![
                        "ring:sps".to_string(),
                        "hadron:anomaly".to_string(),
                        sps_niche.diag_tag.clone(),
                    ],
                    Some(("causal", 0.80)),
                    &mut cortex,
                )
                .await
                .map(|o| o.id);

            let cur_matter_failed_sig = extract_matter_failed_test_signature(&det, &tests_root);
            if last_wave_was_matter
                && escalate_antimatter_roots.is_empty()
                && col.compiled
                && col.ast_audit.betrayals.is_empty()
                && !det.passed
            {
                let stalled = prev_matter_failed_baseline
                    .as_ref()
                    .is_some_and(|prev_sig| {
                        !cur_matter_failed_sig.is_empty()
                            && cur_matter_failed_sig.len() >= prev_sig.len()
                            && cur_matter_failed_sig.iter().any(|t| prev_sig.contains(t))
                    });
                if stalled {
                    consecutive_stalled_matter_waves += 1;
                    if last_matter_wave_had_coulomb || consecutive_stalled_matter_waves >= 2 {
                        escalate_antimatter_roots = last_matter_wave_roots.clone();
                        consecutive_stalled_matter_waves = 0;
                    }
                } else {
                    consecutive_stalled_matter_waves = 0;
                }
            }
            last_wave_was_matter = false;

            if sps_heal_waves_used >= self.config.vsm.max_sps_total_waves {
                for p in beam_particles.iter_mut().filter(|p| !p.is_fissioned()) {
                    p.status = ParticleStatus::Apoptosed {
                        ring: RingKind::Sps,
                        reason: DumpReason::ZeroVelocityStagnation {
                            stagnant_orbits: sps_heal_waves_used,
                        },
                    };
                    self.record_apoptosis_memory(p, "Exhausted total SPS bilateral wave ceiling")
                        .await;
                }
                break;
            }

            let escalated_anti_roots = std::mem::take(&mut escalate_antimatter_roots);
            let warnings_only_polish = col.compiled
                && col.ast_audit.betrayals.is_empty()
                && det.passed
                && col.warning_count > 0;
            let warnings_in_tests_only = warnings_only_polish
                && !col.diagnostics.is_empty()
                && col
                    .diagnostics
                    .iter()
                    .all(|d| is_tests_diagnostic_path(&d.file, &tests_root));
            let test_failures: Vec<&StructuredDiagnostic> = det
                .diagnostics
                .iter()
                .filter(|d| d.level == crate::model::DiagnosticLevel::TestFailure)
                .collect();
            let all_test_failures_are_harness_panics = col.compiled
                && col.ast_audit.betrayals.is_empty()
                && !test_failures.is_empty()
                && test_failures
                    .iter()
                    .all(|d| is_non_assertion_test_harness_panic(d, &tests_root));
            let heal_antimatter_only = (!col.compiled
                && !col.diagnostics.is_empty()
                && col
                    .diagnostics
                    .iter()
                    .filter(|d| d.level == crate::model::DiagnosticLevel::Error)
                    .all(|d| is_tests_diagnostic_path(&d.file, &tests_root)))
                || warnings_in_tests_only
                || all_test_failures_are_harness_panics
                || !escalated_anti_roots.is_empty();
            let target_polarity = if heal_antimatter_only {
                Polarity::Antimatter
            } else {
                Polarity::Matter
            };

            let active_anti_snapshot: Vec<(Uuid, String, Vec<PathBuf>)> = beam_particles
                .iter()
                .filter(|bp| bp.polarity == Polarity::Antimatter && !bp.is_fissioned())
                .map(|bp| (bp.id, bp.module_name.clone(), bp.owned_paths.clone()))
                .collect();

            // Attribute SPS collision failures to specific active particle(s) — supporting surgical
            // child-particle targeting (`src/<stem>/<child>.rs` -> `<stem>::<child>`), root-module
            // test attribution (`tests/<stem>_*.rs` -> `<stem>::*`), Wave-1 `tests/*` runtime-fault
            // fast-path, and D3-blind Antimatter test audit escalation (`escalated_anti_roots`).
            let implicated_ids: Vec<Uuid> = if target_polarity == Polarity::Antimatter
                && !escalated_anti_roots.is_empty()
            {
                active_anti_snapshot
                    .iter()
                    .filter(|(_, mod_name, _)| {
                        let root = mod_name.split("::").next().unwrap_or(mod_name);
                        escalated_anti_roots.iter().any(|r| r == root)
                    })
                    .map(|(id, _, _)| *id)
                    .collect()
            } else if target_polarity == Polarity::Antimatter {
                attribute_antimatter_diagnostics(
                    &active_anti_snapshot,
                    &combined_diags,
                    &tests_root,
                )
            } else if target_polarity == Polarity::Matter && !combined_diags.is_empty() {
                let active_matter: Vec<&Particle> = beam_particles
                    .iter()
                    .filter(|bp| bp.polarity == Polarity::Matter && !bp.is_fissioned())
                    .collect();
                let mut matched_ids = Vec::new();
                let mut all_attributed = true;
                for d in &combined_diags {
                    if d.level == crate::model::DiagnosticLevel::Warning
                        && is_tests_diagnostic_path(&d.file, &tests_root)
                    {
                        // Disjoint `tests/*` Clippy warnings are co-healed by Antimatter below!
                        continue;
                    }
                    if is_non_assertion_test_harness_panic(d, &tests_root) {
                        // Disjoint `tests/*` runtime arithmetic/bounds panics are co-healed by Antimatter below!
                        continue;
                    }
                    let direct_owners: Vec<Uuid> = active_matter
                        .iter()
                        .filter(|bp| {
                            validate_particle_mutation_path(&d.file, &bp.owned_paths).is_ok()
                        })
                        .map(|bp| bp.id)
                        .collect();
                    if !direct_owners.is_empty() {
                        for oid in direct_owners {
                            if !matched_ids.contains(&oid) {
                                matched_ids.push(oid);
                            }
                        }
                        continue;
                    }

                    let file_str = d.file.to_string_lossy();
                    let src_disp = src_root.display();
                    let tests_disp = tests_root.display();
                    let root_owners: Vec<Uuid> = active_matter
                        .iter()
                        .filter(|bp| {
                            let root = bp.module_name.split("::").next().unwrap_or(&bp.module_name);
                            file_str.starts_with(&format!("{src_disp}/{root}."))
                                || file_str.starts_with(&format!("{src_disp}/{root}/"))
                                || file_str.starts_with(&format!("{src_disp}/_{root}/"))
                                || file_str.starts_with(&format!("{tests_disp}/{root}_"))
                                || file_str.starts_with(&format!("{tests_disp}/{root}."))
                                || file_str.starts_with(&format!("{tests_disp}/test_{root}"))
                                || file_str.starts_with(&format!("src/{root}."))
                                || file_str.starts_with(&format!("src/{root}/"))
                                || file_str.starts_with(&format!("src/_{root}/"))
                                || file_str.starts_with(&format!("tests/{root}_"))
                                || file_str.starts_with(&format!("tests/{root}."))
                                || file_str.starts_with(&format!("tests/test_{root}"))
                        })
                        .map(|bp| bp.id)
                        .collect();
                    if !root_owners.is_empty() {
                        for oid in root_owners {
                            if !matched_ids.contains(&oid) {
                                matched_ids.push(oid);
                            }
                        }
                    } else {
                        all_attributed = false;
                        break;
                    }
                }
                if all_attributed {
                    matched_ids
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            // Disjoint `Antimatter` co-healing (`D14.1`): when `target_polarity == Matter`, also
            // schedule any `Antimatter` particle owning `tests/*` Clippy warnings or non-assertion
            // `tests/*` runtime arithmetic/bounds panics in the same wave!
            let coheal_anti_diags: Vec<StructuredDiagnostic> =
                if target_polarity == Polarity::Matter {
                    combined_diags
                        .iter()
                        .filter(|d| {
                            (d.level == crate::model::DiagnosticLevel::Warning
                                && is_tests_diagnostic_path(&d.file, &tests_root))
                                || is_non_assertion_test_harness_panic(d, &tests_root)
                        })
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
            let coheal_anti_ids: Vec<Uuid> = if !coheal_anti_diags.is_empty() {
                attribute_antimatter_diagnostics(
                    &active_anti_snapshot,
                    &coheal_anti_diags,
                    &tests_root,
                )
            } else {
                Vec::new()
            };
            let coheal_is_warning_only = !coheal_anti_diags.is_empty()
                && coheal_anti_diags
                    .iter()
                    .all(|d| d.level == crate::model::DiagnosticLevel::Warning);

            if target_polarity == Polarity::Matter && !det.passed {
                prev_matter_failed_baseline = Some(cur_matter_failed_sig.clone());
            }

            let mut any_noncompliant_matter_ast_mutated = false;
            let mut any_antimatter_mutated = false;
            let mut current_antimatter_petition: Option<AmendmentPetition> = None;
            let mut compliant_or_noop_matter_roots: Vec<String> = Vec::new();
            let mut antimatter_retry_roots: Vec<String> = Vec::new();
            let mut wave_matter_roots: Vec<String> = Vec::new();
            let mut wave_matter_had_coulomb = false;
            let mut wave_executed_any_impulse = false;

            for p in beam_particles.iter_mut().filter(|p| {
                !p.is_fissioned()
                    && ((p.polarity == target_polarity
                        && (implicated_ids.is_empty() || implicated_ids.contains(&p.id)))
                        || (p.polarity == Polarity::Antimatter && coheal_anti_ids.contains(&p.id)))
            }) {
                let is_cohealed_antimatter =
                    target_polarity == Polarity::Matter && p.polarity == Polarity::Antimatter;
                let counts_toward_beam_budget =
                    !(warnings_only_polish || (is_cohealed_antimatter && coheal_is_warning_only));
                let max_beam_attempts = if p.polarity == Polarity::Antimatter {
                    self.config.vsm.max_sps_antimatter_attempts
                } else {
                    self.config.vsm.effective_max_sps_matter_attempts()
                };
                if counts_toward_beam_budget && p.healer_attempts >= max_beam_attempts {
                    if is_cohealed_antimatter {
                        continue;
                    }
                    // If Matter hits its beam cap before Antimatter has audited the failing tests,
                    // escalate to Antimatter rather than prematurely dumping the bunch (`D14.1`)!
                    if p.polarity == Polarity::Matter {
                        let root = p
                            .module_name
                            .split("::")
                            .next()
                            .unwrap_or(&p.module_name)
                            .to_string();
                        if !compliant_or_noop_matter_roots.contains(&root) {
                            compliant_or_noop_matter_roots.push(root);
                        }
                        continue;
                    }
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

                wave_executed_any_impulse = true;
                let energy_before_heal = p.energy;
                p.orbit_count += 1;
                total_orbits += 1;
                let mut diags_for_healer: Vec<StructuredDiagnostic> = if is_cohealed_antimatter {
                    coheal_anti_diags
                        .iter()
                        .filter(|d| {
                            validate_particle_mutation_path(&d.file, &p.owned_paths).is_ok()
                                || diagnostic_matches_module_root(
                                    &d.file,
                                    &p.module_name,
                                    &tests_root,
                                )
                        })
                        .cloned()
                        .collect()
                } else if p.polarity == Polarity::Matter {
                    combined_diags
                        .iter()
                        .filter(|d| {
                            !(d.level == crate::model::DiagnosticLevel::Warning
                                && is_tests_diagnostic_path(&d.file, &tests_root))
                                && !is_non_assertion_test_harness_panic(d, &tests_root)
                        })
                        .cloned()
                        .collect()
                } else {
                    combined_diags.clone()
                };
                if diags_for_healer.is_empty() {
                    diags_for_healer = combined_diags.clone();
                }
                for prev in &p.active_diagnostics {
                    if matches!(
                        prev.code.as_deref(),
                        Some("RF_ENVELOPE_ERR") | Some("S3_STAR_BETRAYAL")
                    ) {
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

                let remedies = recall_immune_remedies_for_language(
                    self.memory.as_ref(),
                    pkg_scope.language,
                    &p.module_name,
                    &fingerprint,
                    &p.active_diagnostics,
                )
                .await
                .unwrap_or_default();
                let recalled_procedure_ids: Vec<String> = remedies
                    .iter()
                    .filter(|r| r.memory_type == CerebroMemoryType::Procedural)
                    .map(|r| r.id.clone())
                    .collect();
                if !remedies.is_empty() {
                    let has_champ = remedies.iter().any(|r| r.is_skill_champion);
                    self.emit(HadronEvent::CerebroActivity {
                        run_id,
                        op: "recall".to_string(),
                        scope_label: format!("immune ({})", p.module_name),
                        count: remedies.len(),
                        has_champion: has_champ,
                        detail: format!(
                            "Recalled {} immune PT/BTSP traces for `{fingerprint}`",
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
                let pre_ast_hash = self
                    .sandbox
                    .audit_paths(target_wt, &p.owned_paths, p.polarity, 0)
                    .map(|a| a.canonical_ast_hash)
                    .unwrap_or(0);

                // Orbit-scoped SPS Coulomb tunneling & ground-state relaxation (`D18` + `D14.1` floor):
                if p.active_failure_fingerprint.as_deref() == Some(fingerprint.as_str()) {
                    p.consecutive_fingerprint_failures += 1;
                } else {
                    p.active_failure_fingerprint = Some(fingerprint.clone());
                    p.consecutive_fingerprint_failures = 1;
                    p.coulomb_attempts_on_fingerprint = 0;
                }
                let ground_healer_binding = reaction_plan.select_role_binding(
                    ModelRole::Healer,
                    p.polarity == Polarity::Antimatter,
                    false,
                    false,
                );
                let candidate_excited_binding = reaction_plan.select_role_binding(
                    ModelRole::Healer,
                    p.polarity == Polarity::Antimatter,
                    true,
                    false,
                );
                let spin_len = ground_healer_binding.spin_schedule_len();
                let effective_sps_coulomb =
                    reaction_plan.effective_coulomb_threshold(&ground_healer_binding);
                let mut sps_spin_idx = if spin_len > 0 {
                    (p.consecutive_fingerprint_failures as usize).min(spin_len - 1)
                } else {
                    0
                };
                let sps_coulomb_trigger = if candidate_excited_binding.tier
                    > ground_healer_binding.tier
                {
                    if p.s2_oscillating {
                        if spin_len > 1 && (p.consecutive_fingerprint_failures as usize) < spin_len
                        {
                            sps_spin_idx = spin_len - 1;
                            p.consecutive_fingerprint_failures = (spin_len - 1) as u32;
                            None
                        } else {
                            Some("S2 limit-cycle AST-hash oscillation".to_string())
                        }
                    } else if p.consecutive_fingerprint_failures >= effective_sps_coulomb {
                        Some(format!(
                            "{} consecutive SPS failures on `{fingerprint}`",
                            p.consecutive_fingerprint_failures
                        ))
                    } else {
                        None
                    }
                } else if p.s2_oscillating && spin_len > 1 {
                    sps_spin_idx = spin_len - 1;
                    None
                } else {
                    None
                };
                let sps_coulomb_ignited = sps_coulomb_trigger.is_some();
                let healer_binding = if sps_coulomb_ignited {
                    candidate_excited_binding.with_spin_index(0)
                } else {
                    ground_healer_binding.with_spin_index(sps_spin_idx)
                };
                let healer_tier = healer_binding.tier;
                let model_id = healer_binding.model_id.clone();
                p.current_element_tier = Some(healer_tier);
                if p.polarity == Polarity::Matter && sps_coulomb_ignited {
                    wave_matter_had_coulomb = true;
                }
                if let Some(trigger) = sps_coulomb_trigger {
                    p.coulomb_attempts_on_fingerprint += 1;
                    self.emit(HadronEvent::CoulombBarrierIgnited {
                        run_id,
                        bunch_id,
                        particle_id: p.id,
                        module_name: p.module_name.clone(),
                        polarity: p.polarity,
                        ring: RingKind::Sps,
                        orbit: p.orbit_count,
                        from_tier: ground_healer_binding.tier,
                        to_tier: healer_tier,
                        model_id: model_id.clone(),
                        trigger,
                    });
                }

                self.emit(HadronEvent::OctantEntered {
                    run_id,
                    particle_id: p.id,
                    module_name: p.module_name.clone(),
                    polarity: p.polarity,
                    ring: RingKind::Sps,
                    octant: Octant::RfCavity,
                    orbit: p.orbit_count,
                    detail: format!(
                        "role=Healer tier={}{} model={model_id} fp={fingerprint}",
                        healer_tier.symbol(),
                        if sps_coulomb_ignited { "⚡" } else { "" }
                    ),
                });

                let healer_contracts =
                    build_effective_contract_files(p, &contract_files, &bunch.sub_contracts);
                let base_temp = healer_binding
                    .temperature
                    .unwrap_or(self.config.llm.default_temperature);
                let sps_gotcha_reflex = if p.polarity == Polarity::Matter
                    && crate::topology::reasoning_effort_is_active(
                        healer_binding.reasoning_effort.as_deref(),
                    ) {
                    let mut excluded = cortex.boot_injected_ids.clone();
                    for r in &remedies {
                        excluded.insert(r.id.clone());
                    }
                    Some(crate::ports::GotchaReflexProbe {
                        memory: self.memory.clone(),
                        language: pkg_scope.language,
                        module_name: p.module_name.clone(),
                        active_diagnostics: p.active_diagnostics.clone(),
                        excluded_ids: excluded,
                        min_score: 0.45,
                    })
                } else {
                    None
                };
                let ctx = RfPromptContext {
                    role: ModelRole::Healer,
                    model_id: model_id.clone(),
                    temperature: (base_temp - 0.1).max(0.0),
                    diff_line_cap: diff_cap,
                    task_goal: req.task.clone(),
                    module_name: p.module_name.clone(),
                    ring: RingKind::Sps,
                    polarity: p.polarity,
                    contract_files: healer_contracts,
                    owned_files: owned_files.clone(),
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
                    target_package: pkg_scope.target_package.clone(),
                    crate_rel_dir: pkg_scope.crate_rel_dir.clone(),
                    language: pkg_scope.language,
                    target_kind: pkg_scope.target_kind.clone(),
                    repo_skeleton_summary: skeleton
                        .is_brownfield
                        .then(|| skeleton.rendered_summary.clone()),
                    upstream_delta_skeletons: upstream_delta_skeletons.clone(),
                    focus_files: BTreeMap::new(),
                    s4_binding_ruling: p.pending_s4_ruling.take(),
                    pool_name: healer_binding.pool_name.clone(),
                    max_output_tokens_override: healer_binding.max_output_tokens,
                    reasoning_effort: healer_binding.reasoning_effort.clone(),
                    l5_it_context: None,
                    l5_pt_directives: cortex.l5_pt_directives.clone(),
                    extra_body: healer_binding.extra_body.clone(),
                    active_num_loops: healer_binding.active_num_loops,
                    envelope_format: healer_binding.envelope_format,
                    max_think_chars: healer_binding.effective_max_think_chars(),
                    gotcha_reflex: sps_gotcha_reflex,
                };

                let captured = match self.llm.execute_rf_impulse_captured(&ctx).await {
                    Ok(v) => v,
                    Err(e)
                        if classify_recoverable_rf_error(
                            &e,
                            healer_binding.locality,
                            candidate_excited_binding.tier > ground_healer_binding.tier,
                            sps_coulomb_ignited,
                        )
                        .is_some() =>
                    {
                        let force_coulomb = classify_recoverable_rf_error(
                            &e,
                            healer_binding.locality,
                            candidate_excited_binding.tier > ground_healer_binding.tier,
                            sps_coulomb_ignited,
                        )
                        .unwrap_or(false);
                        if force_coulomb {
                            self.emit(HadronEvent::AlgedonicAlert {
                                run_id,
                                severity: "warn".to_string(),
                                message: format!(
                                    "local SPS student `{model_id}` failed/stalled; arming Coulomb escalation: {e}"
                                ),
                            });
                        }
                        if p.polarity == Polarity::Matter
                            && let Some(vault) = &harvest_vault
                        {
                            let is_own = matches!(
                                e,
                                HadronError::OwnershipViolation { .. } | HadronError::UnsafePath(_)
                            );
                            let bad_rec = build_failed_envelope_distill_record(
                                vault,
                                run_id,
                                bunch_id,
                                p.id,
                                harvest_bundle_ids.get(&p.id).cloned(),
                                p.orbit_count,
                                RingKind::Sps,
                                ModelRole::Healer,
                                healer_tier,
                                &model_id,
                                healer_binding.pool_name.clone(),
                                healer_binding.locality,
                                sps_coulomb_ignited,
                                &ctx,
                                !is_own,
                                is_own,
                                &e.to_string(),
                            );
                            let _ = vault.append_record(&bad_rec);
                        }
                        p.healer_attempts += 1;
                        p.consecutive_fingerprint_failures = if force_coulomb {
                            p.consecutive_fingerprint_failures
                                .saturating_add(1)
                                .max(effective_sps_coulomb)
                        } else {
                            p.consecutive_fingerprint_failures.saturating_add(1)
                        };
                        p.active_diagnostics = vec![rf_envelope_diagnostic(&e)];
                        let _ = pid.observe_orbit(true, 0.2);
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                if let Some(ref proc_id) = captured.gotcha_reflex_id {
                    self.emit(HadronEvent::CerebroActivity {
                        run_id,
                        op: "gotcha_reflex".to_string(),
                        scope_label: format!("matter:{}", p.module_name),
                        count: 1,
                        has_champion: true,
                        detail: format!(
                            "Early-<think> Order-A reflex injected shared procedure `{proc_id}`"
                        ),
                    });
                }
                if p.polarity == Polarity::Matter && harvest_vault.is_some() {
                    let prompt_snap = PromptSnapshot::new(
                        captured.prompt_system.clone(),
                        captured.prompt_user.clone(),
                        ctx.contract_files.clone(),
                        ctx.owned_files.clone(),
                    );
                    let cap = ImpulseCapture {
                        raw_completion: captured.raw_completion.clone(),
                        thinking: captured.thinking.clone(),
                        reasoning_chars: captured.reasoning_chars,
                        summary: captured.response.summary.clone(),
                        files: captured.response.files.clone(),
                        delete_files: captured.response.delete_files.clone(),
                        contract_compliant: captured.response.contract_compliant,
                        envelope_used: captured.envelope_used,
                        tokens_used: captured.response.tokens_used,
                        active_num_loops: ctx.active_num_loops,
                        active_reasoning_effort: ctx.reasoning_effort.clone(),
                        think_circuit_broken: captured.think_circuit_broken,
                        gotcha_reflex_id: captured.gotcha_reflex_id.clone(),
                    };
                    let recalled_btsp = ctx.recalled_memories.iter().any(|m| m.btsp_plateau);
                    let recalled_rpe = ctx.recalled_memories.iter().find_map(|m| m.last_rpe);
                    pending_sps_harvest.push(PendingSpsHarvest {
                        particle_id: p.id,
                        module_name: p.module_name.clone(),
                        owned_paths: p.owned_paths.clone(),
                        orbit: p.orbit_count,
                        element_tier: healer_tier,
                        model_id: model_id.clone(),
                        pool_name: healer_binding.pool_name.clone(),
                        locality: healer_binding.locality,
                        coulomb_ignited: sps_coulomb_ignited,
                        prompt: prompt_snap,
                        capture: cap,
                        diag_codes: normalize_diag_tags_for_harvest(
                            pkg_scope.language,
                            &ctx.active_diagnostics,
                        ),
                        recalled_btsp,
                        recalled_rpe,
                    });
                }
                let rf = captured.response;
                total_tokens += u64::from(rf.tokens_used);
                self.emit(HadronEvent::RfImpulseCompleted {
                    run_id,
                    ring: RingKind::Sps,
                    role: ModelRole::Healer,
                    particle_id: Some(p.id),
                    module_name: p.module_name.clone(),
                    polarity: p.polarity,
                    model_id,
                    element_tier: healer_tier,
                    coulomb_ignited: sps_coulomb_ignited,
                    pool_name: healer_binding.pool_name,
                    locality: Some(healer_binding.locality),
                    active_num_loops: healer_binding.active_num_loops,
                    active_reasoning_effort: healer_binding.reasoning_effort,
                    reasoning_chars: captured.reasoning_chars,
                    tokens_used: rf.tokens_used,
                });
                self.sandbox
                    .apply_owned_mutations(target_wt, &p.owned_paths, &rf.files, &rf.delete_files)
                    .await?;

                // S3* anti-hollowing guard on Antimatter SPS repairs: refuse any test edit that
                // drops assertion density below `baseline_assertions` or introduces `#[ignore]`!
                if p.polarity == Polarity::Antimatter
                    && (!rf.files.is_empty() || !rf.delete_files.is_empty())
                    && let Ok(audit) = self.sandbox.audit_paths(
                        target_wt,
                        &p.owned_paths,
                        Polarity::Antimatter,
                        p.baseline_assertions,
                    )
                    && !audit.betrayals.is_empty()
                {
                    let rollback: Vec<FileMutation> = owned_files
                        .iter()
                        .map(|(path, content)| FileMutation {
                            path: path.clone(),
                            content: content.clone(),
                        })
                        .collect();
                    let _ = self
                        .sandbox
                        .apply_owned_mutations(target_wt, &p.owned_paths, &rollback, &[])
                        .await;
                    if let Some(proc_id) = rf
                        .applied_skill_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| recalled_procedure_ids.first().map(String::as_str))
                    {
                        let _ = self.memory.record_skill_outcome(proc_id, false).await;
                    }
                    let _ = self
                        .record_cortex_episode_step(
                            "S3* blocked Antimatter SPS test hollowing",
                            format!(
                                "CRITICAL ANOMALY [{}] [diag:betrayal:s3-star-betrayal]: S3* blocked Antimatter SPS test-hollowing edit on `{}`!",
                                cortex.lang_tag, p.module_name
                            ),
                            CerebroMemoryType::Affective,
                            vec![
                                "ring:sps".to_string(),
                                "hadron:anomaly".to_string(),
                                "diag:betrayal:s3-star-betrayal".to_string(),
                            ],
                            Some(("causal", 0.85)),
                            &mut cortex,
                        )
                        .await;
                    p.healer_attempts += 1;
                    if !is_cohealed_antimatter && p.healer_attempts < max_beam_attempts {
                        let root = p
                            .module_name
                            .split("::")
                            .next()
                            .unwrap_or(&p.module_name)
                            .to_string();
                        if !antimatter_retry_roots.contains(&root) {
                            antimatter_retry_roots.push(root);
                        }
                    }
                    let msg = format!(
                        "S3* rejected Antimatter SPS test-hollowing edit on `{}`: {:?}",
                        p.module_name, audit.betrayals
                    );
                    algedonic_alerts.push(msg.clone());
                    self.emit(HadronEvent::AlgedonicAlert {
                        run_id,
                        severity: "pain".to_string(),
                        message: msg.clone(),
                    });
                    p.active_diagnostics = vec![StructuredDiagnostic {
                        code: Some("S3_STAR_BETRAYAL".to_string()),
                        level: crate::model::DiagnosticLevel::BetrayalViolation,
                        file: p
                            .owned_paths
                            .first()
                            .cloned()
                            .unwrap_or_else(|| PathBuf::from("tests")),
                        line: 1,
                        message: msg,
                        rendered_span: String::new(),
                    }];
                    continue;
                }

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

                let did_mutate = !rf.files.is_empty() || !rf.delete_files.is_empty();
                let post_ast_hash = if did_mutate {
                    self.sandbox
                        .audit_paths(target_wt, &p.owned_paths, p.polarity, 0)
                        .map(|a| a.canonical_ast_hash)
                        .unwrap_or(0)
                } else {
                    pre_ast_hash
                };
                let ast_changed =
                    did_mutate && (pre_ast_hash == 0 || post_ast_hash != pre_ast_hash);

                if let Some(raw_pet) = rf
                    .contract_amendment_requested
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let clean_pet = sanitize_amendment_petition(raw_pet, &p.module_name, None);
                    if p.polarity == Polarity::Matter {
                        last_matter_petition = Some(clean_pet);
                    } else {
                        current_antimatter_petition = Some(clean_pet);
                    }
                }
                let root = p
                    .module_name
                    .split("::")
                    .next()
                    .unwrap_or(&p.module_name)
                    .to_string();
                if p.polarity == Polarity::Matter && !wave_matter_roots.contains(&root) {
                    wave_matter_roots.push(root.clone());
                }

                if did_mutate {
                    if counts_toward_beam_budget {
                        p.healer_attempts += 1;
                    }
                    if p.polarity == Polarity::Matter {
                        sync_particle_files_into_lkg(
                            &worktrees.matter_dir,
                            &p.owned_paths,
                            &mut bunch.last_green_snapshot,
                        );
                        bunch.lkg_generation += 1;
                        if !ast_changed || rf.contract_compliant {
                            if !compliant_or_noop_matter_roots.contains(&root) {
                                compliant_or_noop_matter_roots.push(root);
                            }
                        } else {
                            any_noncompliant_matter_ast_mutated = true;
                        }
                    } else if p.polarity == Polarity::Antimatter {
                        if ast_changed && !rf.contract_compliant && !is_cohealed_antimatter {
                            any_antimatter_mutated = true;
                        }
                        sync_particle_files_into_lkg(
                            &worktrees.antimatter_dir,
                            &p.owned_paths,
                            &mut last_green_antimatter,
                        );
                    }
                    pending_heal_audit = Some(PendingHealAudit {
                        fingerprint: fingerprint.clone(),
                        recalled_procedure_ids,
                        applied_skill_id: rf.applied_skill_id.clone(),
                        diagnostics: p.active_diagnostics.clone(),
                        summary: rf.summary.clone(),
                        heal_tier: healer_tier,
                        heal_coulomb: sps_coulomb_ignited,
                        anomaly_step_id: wave_anomaly_id.clone(),
                    });
                } else if p.polarity == Polarity::Matter {
                    if last_matter_petition.is_none() && !rf.summary.trim().is_empty() {
                        last_matter_petition = Some(sanitize_amendment_petition(
                            &rf.summary,
                            &p.module_name,
                            None,
                        ));
                    }
                    if !compliant_or_noop_matter_roots.contains(&root) {
                        compliant_or_noop_matter_roots.push(root);
                    }
                } else {
                    if current_antimatter_petition.is_none() && !rf.summary.trim().is_empty() {
                        current_antimatter_petition = Some(sanitize_amendment_petition(
                            &rf.summary,
                            &p.module_name,
                            None,
                        ));
                    }
                    if counts_toward_beam_budget {
                        p.healer_attempts += 1;
                    }
                }
                p.status = ParticleStatus::Circulating {
                    ring: RingKind::Sps,
                    octant: Octant::Collimator,
                };
            }

            if wave_executed_any_impulse && !warnings_only_polish {
                sps_heal_waves_used += 1;
            }

            // `D14.1` Stage 1 -> Stage 2 Escalation (`Conditions 1 & 2`):
            // If all implicated Matter particles left canonical AST unchanged (`files: []` or
            // comment/whitespace-only) OR asserted `contract_compliant: true` (or hit Matter's
            // beam cap), escalate the next SPS revolution to D3-blind Antimatter test verification!
            if target_polarity == Polarity::Matter {
                if !any_noncompliant_matter_ast_mutated
                    && !compliant_or_noop_matter_roots.is_empty()
                {
                    escalate_antimatter_roots = compliant_or_noop_matter_roots;
                    consecutive_stalled_matter_waves = 0;
                } else if wave_executed_any_impulse {
                    last_wave_was_matter = true;
                    last_matter_wave_had_coulomb = wave_matter_had_coulomb;
                    last_matter_wave_roots = wave_matter_roots;
                }
            } else if target_polarity == Polarity::Antimatter && !escalated_anti_roots.is_empty() {
                if !antimatter_retry_roots.is_empty() {
                    // Preserve Antimatter escalation turn when an S3* anti-hollowing rollback
                    // rejected Turn 1 and remaining `max_sps_antimatter_attempts` budget exists!
                    escalate_antimatter_roots = antimatter_retry_roots;
                } else {
                    // VSM System 4 Gate A (`D17`): evaluated strictly after a full bilateral
                    // `Matter -> D3-blind Antimatter` cycle on `fingerprint`!
                    let gate_a_fired = s4_gates.observe_sps_bilateral_cycle(
                        &fingerprint,
                        any_antimatter_mutated,
                        current_antimatter_petition.is_some(),
                    );
                    if gate_a_fired && bunch.s4_amendments_used < self.config.vsm.max_s4_amendments
                    {
                        let mut bilateral_implicated = implicated_ids.clone();
                        for bp in &beam_particles {
                            if bp.polarity == Polarity::Matter
                                && !bp.is_fissioned()
                                && escalated_anti_roots.iter().any(|r| {
                                    bp.module_name.split("::").next().unwrap_or(&bp.module_name)
                                        == r
                                })
                                && !bilateral_implicated.contains(&bp.id)
                            {
                                bilateral_implicated.push(bp.id);
                            }
                        }
                        // `D18` Coulomb-before-System-4 guard: when `coulomb_healer > base_healer`,
                        // require at least 1 completed Coulomb-tier repair attempt on `fingerprint`
                        // before invoking `System 4`, promoting implicated `Matter` across the Coulomb
                        // barrier on the next revolution if not yet attempted!
                        let tried_coulomb = !reaction_plan.topology.has_coulomb_upshift()
                            || beam_particles.iter().any(|bp| {
                                (bilateral_implicated.is_empty()
                                    || bilateral_implicated.contains(&bp.id))
                                    && bp.coulomb_attempts_on_fingerprint >= 1
                            });
                        if !tried_coulomb {
                            let matter_ground = reaction_plan.select_role_binding(
                                ModelRole::Healer,
                                false,
                                false,
                                false,
                            );
                            let promote_threshold =
                                reaction_plan.effective_coulomb_threshold(&matter_ground);
                            for bp in &mut beam_particles {
                                if bp.polarity == Polarity::Matter
                                    && !bp.is_fissioned()
                                    && (bilateral_implicated.is_empty()
                                        || bilateral_implicated.contains(&bp.id))
                                {
                                    bp.active_failure_fingerprint = Some(fingerprint.clone());
                                    bp.consecutive_fingerprint_failures = promote_threshold;
                                }
                            }
                        } else {
                            let det_diag = format_diagnostics_for_s4(&combined_diags);
                            if let Some(wf) = &wf_ctx
                                && wf.allow_cross_crate_backtrack
                                && let Some(cross_pet) = last_matter_petition
                                    .as_ref()
                                    .and_then(|mp| {
                                        try_parse_cross_crate_petition(
                                            &wf.package_name,
                                            &wf.upstream_packages,
                                            mp,
                                        )
                                    })
                                    .or_else(|| {
                                        current_antimatter_petition.as_ref().and_then(|ap| {
                                            try_parse_cross_crate_petition(
                                                &wf.package_name,
                                                &wf.upstream_packages,
                                                ap,
                                            )
                                        })
                                    })
                            {
                                return Ok(BunchExecutionOutcome::NeedsCrossCrateBacktrack {
                                    petition: cross_pet,
                                    deterministic_diagnostic: det_diag,
                                    downstream_contract_files: contract_files,
                                    total_orbits,
                                    total_tokens,
                                    algedonic_alerts,
                                });
                            }
                            let outcome = self
                                .execute_system4_arbitration(
                                    run_id,
                                    RingKind::Sps,
                                    &req.task,
                                    &reaction_plan,
                                    &skeleton,
                                    &pkg_scope,
                                    &entry_rel,
                                    &manifest_rel,
                                    &src_root_str,
                                    &worktrees,
                                    &mut bunch,
                                    &mut contract_particle,
                                    &mut contract_files,
                                    &mut last_green_antimatter,
                                    &mut beam_particles,
                                    &bilateral_implicated,
                                    &det_diag,
                                    last_matter_petition.take(),
                                    current_antimatter_petition.take(),
                                    &mut cortex,
                                    &mut total_tokens,
                                    &mut algedonic_alerts,
                                )
                                .await?;
                            match outcome {
                                S4ExecutionOutcome::Rejected { target_beam } => {
                                    for bp in &mut beam_particles {
                                        if bp.polarity == target_beam
                                            && (bilateral_implicated.is_empty()
                                                || bilateral_implicated.contains(&bp.id))
                                        {
                                            bp.healer_attempts =
                                                bp.healer_attempts.saturating_sub(1);
                                        }
                                    }
                                    if target_beam == Polarity::Antimatter {
                                        escalate_antimatter_roots = escalated_anti_roots;
                                    }
                                }
                                S4ExecutionOutcome::ClarifiedDocOnly => {
                                    pending_heal_audit = None;
                                    s4_gates.clear_sps_history();
                                    for bp in &mut beam_particles {
                                        if bilateral_implicated.is_empty()
                                            || bilateral_implicated.contains(&bp.id)
                                        {
                                            bp.healer_attempts =
                                                bp.healer_attempts.saturating_sub(1);
                                        }
                                    }
                                }
                                S4ExecutionOutcome::AmendedSignatures { affected_ids } => {
                                    pending_heal_audit = None;
                                    s4_gates.clear_sps_history();
                                    if !affected_ids.is_empty() {
                                        self.reconcile_affected_particles_in_ps(
                                            run_id,
                                            bunch_id,
                                            &req.task,
                                            &reaction_plan,
                                            &skeleton,
                                            &worktrees,
                                            &pkg_scope,
                                            &src_root_str,
                                            &tests_root_str,
                                            &frozen_contract_mem_id,
                                            &contract_files,
                                            &mut bunch,
                                            &mut last_green_antimatter,
                                            &mut beam_particles,
                                            &affected_ids,
                                            &mut pid,
                                            &mut downshift_requested,
                                            &mut total_orbits,
                                            &mut total_tokens,
                                            &mut algedonic_alerts,
                                            upstream_delta_skeletons.as_ref(),
                                            cortex.l5_pt_directives.as_ref(),
                                            wf_ctx.as_ref().map(|w| w.shared_permits.clone()),
                                        )
                                        .await?;
                                    }
                                }
                                S4ExecutionOutcome::InvalidRejectedBySandbox => {}
                            }
                        }
                    }
                }
            }

            if beam_particles
                .iter()
                .filter(|p| !p.is_fissioned())
                .any(|p| matches!(p.status, ParticleStatus::Apoptosed { .. }))
            {
                break;
            }
        }

        if !sps_cleared {
            self.close_bunch_cortex_session(&cortex, false).await;
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            if wf_ctx.is_some() {
                return Ok(BunchExecutionOutcome::FailedStagedSps {
                    bunch,
                    particles: all_p,
                    total_orbits,
                    total_tokens,
                    algedonic_alerts,
                });
            }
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
                .await
                .map(BunchExecutionOutcome::FinishedRun);
        }

        if let Some(wf) = &wf_ctx {
            self.close_bunch_cortex_session(&cortex, true).await;
            let all_matter_paths =
                collect_matter_collider_paths(&beam_particles, &bunch.sub_contracts);
            let all_anti_paths = collect_polarity_paths(&beam_particles, Polarity::Antimatter);
            self.sandbox
                .sync_collider_worktree(&worktrees, &all_matter_paths, &all_anti_paths)
                .await?;
            let mut touched_paths = contract_particle.owned_paths.clone();
            for p in all_matter_paths.iter().chain(all_anti_paths.iter()) {
                if !touched_paths.contains(p) {
                    touched_paths.push(p.clone());
                }
            }
            if req.target_ring == RingKind::Sps {
                for p in &mut beam_particles {
                    if !p.is_fissioned() {
                        p.status = ParticleStatus::Extracted;
                    }
                }
                contract_particle.status = ParticleStatus::Extracted;
            }
            let delta_files = snapshot_managed_tree_bytes(
                &worktrees.collider_dir,
                &[src_root_str.as_str(), tests_root_str.as_str()],
            );
            let mut all_p = vec![contract_particle];
            all_p.extend(beam_particles);
            return Ok(BunchExecutionOutcome::StagedSps(Box::new(
                StagedBunchArtifact {
                    package_name: wf.package_name.clone(),
                    wavefront_idx: wf.wavefront_idx,
                    bunch,
                    particles: all_p,
                    skeleton,
                    pkg_scope,
                    contract_files,
                    delta_files,
                    touched_paths,
                    total_orbits,
                    total_tokens,
                    algedonic_alerts,
                },
            )));
        }

        if req.target_ring == RingKind::Sps {
            self.close_bunch_cortex_session(&cortex, true).await;
            for p in &mut beam_particles {
                if !p.is_fissioned() {
                    p.status = ParticleStatus::Extracted;
                }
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
                .await
                .map(BunchExecutionOutcome::FinishedRun);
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

        let all_matter_paths = collect_matter_collider_paths(&beam_particles, &bunch.sub_contracts);
        let all_anti_paths = collect_polarity_paths(&beam_particles, Polarity::Antimatter);
        let mut all_paths = all_matter_paths.clone();
        all_paths.extend(all_anti_paths.clone());

        self.sandbox
            .sync_collider_worktree(&worktrees, &all_matter_paths, &all_anti_paths)
            .await?;

        let mut col = self
            .sandbox
            .run_collimator_scoped(
                &worktrees.collider_dir,
                &worktrees.shared_target_dir,
                &all_paths,
                Polarity::Matter,
                0,
                &pkg_scope,
            )
            .await?;
        if col.compiled && col.ast_audit.betrayals.is_empty() && pkg_scope.is_multi_crate_workspace
        {
            let ws_gate = self
                .sandbox
                .verify_workspace_gate(
                    &worktrees.collider_dir,
                    &worktrees.shared_target_dir,
                    &pkg_scope,
                )
                .await?;
            if !ws_gate.compiled {
                col.compiled = false;
                col.error_count += ws_gate.error_count.max(1);
                col.diagnostics.extend(ws_gate.diagnostics);
            }
        }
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
                .run_detector_scoped(
                    &worktrees.collider_dir,
                    &worktrees.shared_target_dir,
                    RingKind::Lhc,
                    &pkg_scope,
                )
                .await?;
            self.emit_detector_event(run_id, Some(bunch_id), RingKind::Lhc, &d);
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
            let critic_binding =
                reaction_plan.select_role_binding(ModelRole::CoherenceCritic, false, false, false);
            let critic_tier = critic_binding.tier;
            let critic_model = critic_binding.model_id.clone();
            let verdict = self
                .llm
                .evaluate_coherence(&CoherenceRequest {
                    model_id: critic_model.clone(),
                    pool_name: critic_binding.pool_name.clone(),
                    max_output_tokens_override: critic_binding.max_output_tokens,
                    reasoning_effort: critic_binding.reasoning_effort.clone(),
                    task_goal: req.task.clone(),
                    contract_files: contract_files.clone(),
                    final_diff_summary: format!(
                        "Compiled cleanly, {} collision tests passed, 0 S3* betrayals",
                        det.passed_tests
                    ),
                    l5_it_context: cortex.l5_it_context.clone(),
                })
                .await?;
            total_tokens += u64::from(verdict.tokens_used);
            self.emit(HadronEvent::RfImpulseCompleted {
                run_id,
                ring: RingKind::Lhc,
                role: ModelRole::CoherenceCritic,
                particle_id: Some(contract_particle.id),
                module_name: "critic::lhc".to_string(),
                polarity: Polarity::Neutral,
                model_id: critic_model,
                element_tier: critic_tier,
                coulomb_ignited: false,
                pool_name: critic_binding.pool_name,
                locality: Some(critic_binding.locality),
                active_num_loops: critic_binding.active_num_loops,
                active_reasoning_effort: critic_binding.reasoning_effort,
                reasoning_chars: 0,
                tokens_used: verdict.tokens_used,
            });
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

        let _ = self
            .record_cortex_episode_step(
                "LHC verification gate evaluated",
                format!(
                    "[{}] LHC Verification Gate (`{}`): K={:.2}, F={:.2}, L={:.2} ({}/{} tests green, 0 S3* betrayals)",
                    cortex.lang_tag,
                    cortex.pkg_label,
                    kinetic,
                    focus,
                    luminosity,
                    det.passed_tests,
                    det.total_tests
                ),
                CerebroMemoryType::Episodic,
                vec!["ring:lhc".to_string(), "hadron:gate".to_string()],
                Some(("temporal", 0.75)),
                &mut cortex,
            )
            .await;
        let _ = self
            .record_cortex_episode_step(
                "LHC coherence verdict recorded",
                format!(
                    "[{}] LHC Coherence Verdict (`{}`): C={:.2}, E_comp={:.2} (extracted={lhc_extracted})",
                    cortex.lang_tag, cortex.pkg_label, coherence, lhc_comp
                ),
                CerebroMemoryType::Episodic,
                vec!["ring:lhc".to_string(), "hadron:coherence".to_string()],
                Some(("causal", 0.80)),
                &mut cortex,
            )
            .await;
        if lhc_extracted {
            self.distill_bunch_schema(&mut cortex, &bunch, &req.task)
                .await;
        }
        self.close_bunch_cortex_session(&cortex, lhc_extracted)
            .await;

        for p in &mut beam_particles {
            if p.is_fissioned() {
                continue;
            }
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
        if lhc_extracted && let Some(vault) = &harvest_vault {
            mark_extracted_particles_in_vault(vault, run_id, &worktrees.collider_dir, &all_p);
        }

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
        .map(BunchExecutionOutcome::FinishedRun)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_ps_orbit_isolated(
        &self,
        task_goal: &str,
        worktrees: &BunchWorktrees,
        lkg_matter: &BTreeMap<PathBuf, Vec<u8>>,
        lkg_antimatter: &BTreeMap<PathBuf, Vec<u8>>,
        pkg_scope: &SandboxPackageScope,
        src_root_str: &str,
        tests_root_str: &str,
        inp: PsOrbitInput,
    ) -> Result<PsOrbitOutcome> {
        let particle = &inp.particle;
        let beam_scope = MemoryScope::BeamIsolated {
            bunch_id: particle.bunch_id,
            polarity: particle.polarity,
        };

        // 1. Pre-orbit beam-scoped Cerebro recall (SQLite isolated!) + shared language-firewalled
        //    `PT` repair / `[BTSP ★]` flashbulb lookup when active diagnostics exist (`D24`)
        let mut recalled = self
            .memory
            .recall(RecallQuery {
                query: format!("{} {}", particle.module_name, task_goal),
                scope: beam_scope,
                shared_only: false,
                memory_types: None,
                tags_filter: Vec::new(),
                limit: 3,
            })
            .await
            .unwrap_or_default();
        if !particle.active_diagnostics.is_empty() {
            let fp = compute_failure_fingerprint(&particle.active_diagnostics)
                .unwrap_or_else(|| "ps:compile_err".to_string());
            if let Ok(remedies) = recall_immune_remedies_for_language(
                self.memory.as_ref(),
                pkg_scope.language,
                &particle.module_name,
                &fp,
                &particle.active_diagnostics,
            )
            .await
            {
                for r in remedies {
                    if !recalled.iter().any(|existing| existing.id == r.id) {
                        recalled.insert(0, r);
                    }
                }
            }
        }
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

        let role = inp.role;
        let binding = inp.binding;
        let element_tier = binding.tier;
        let model_id = binding.model_id.clone();
        let coulomb_ignited = inp.coulomb_ignited;
        let base_temp = binding
            .temperature
            .unwrap_or(self.config.llm.default_temperature);
        let temp = if inp.is_quarantined {
            (base_temp - 0.15).max(0.0)
        } else {
            base_temp
        };

        // 2. Octant::RfCavity
        self.emit(HadronEvent::OctantEntered {
            run_id: particle.run_id,
            particle_id: particle.id,
            module_name: particle.module_name.clone(),
            polarity: particle.polarity,
            ring: RingKind::Ps,
            octant: Octant::RfCavity,
            orbit: particle.orbit_count,
            detail: format!(
                "role={role:?} tier={}{} model={model_id} diff_cap={}",
                element_tier.symbol(),
                if coulomb_ignited { "⚡" } else { "" },
                inp.effective_diff_cap
            ),
        });
        let ps_gotcha_reflex = if particle.polarity == Polarity::Matter
            && crate::topology::reasoning_effort_is_active(binding.reasoning_effort.as_deref())
        {
            let mut excluded = inp.boot_injected_ids;
            for r in &recalled {
                excluded.insert(r.id.clone());
            }
            Some(crate::ports::GotchaReflexProbe {
                memory: self.memory.clone(),
                language: pkg_scope.language,
                module_name: particle.module_name.clone(),
                active_diagnostics: particle.active_diagnostics.clone(),
                excluded_ids: excluded,
                min_score: 0.45,
            })
        } else {
            None
        };
        let ctx = RfPromptContext {
            role,
            model_id: model_id.clone(),
            temperature: temp,
            diff_line_cap: inp.effective_diff_cap,
            task_goal: task_goal.to_string(),
            module_name: particle.module_name.clone(),
            ring: RingKind::Ps,
            polarity: particle.polarity,
            contract_files: inp.effective_contracts,
            owned_files: inp.prompt_owned_files,
            active_diagnostics: particle.active_diagnostics.clone(),
            recalled_memories: recalled,
            morphogens: particle.morphogens,
            request_mitosis: inp.effective_mitosis,
            cytokinesis_stem: inp.cytokinesis_stem,
            allowed_owned_paths: particle.owned_paths.clone(),
            mass_ceiling_loc: self.config.morphogens.mass_ceiling_loc,
            target_package: pkg_scope.target_package.clone(),
            crate_rel_dir: pkg_scope.crate_rel_dir.clone(),
            language: pkg_scope.language,
            target_kind: pkg_scope.target_kind.clone(),
            repo_skeleton_summary: inp.repo_skeleton_summary,
            upstream_delta_skeletons: inp.upstream_delta_skeletons,
            focus_files: BTreeMap::new(),
            s4_binding_ruling: inp.s4_binding_ruling,
            pool_name: binding.pool_name.clone(),
            max_output_tokens_override: binding.max_output_tokens,
            reasoning_effort: binding.reasoning_effort.clone(),
            l5_it_context: None,
            l5_pt_directives: inp.l5_pt_directives,
            extra_body: binding.extra_body.clone(),
            active_num_loops: binding.active_num_loops,
            envelope_format: binding.envelope_format,
            max_think_chars: binding.effective_max_think_chars(),
            gotcha_reflex: ps_gotcha_reflex,
        };

        let captured = match self.llm.execute_rf_impulse_captured(&ctx).await {
            Ok(v) => v,
            Err(e)
                if classify_recoverable_rf_error(
                    &e,
                    binding.locality,
                    inp.coulomb_upshift_available,
                    coulomb_ignited,
                )
                .is_some() =>
            {
                let force_coulomb_next = classify_recoverable_rf_error(
                    &e,
                    binding.locality,
                    inp.coulomb_upshift_available,
                    coulomb_ignited,
                )
                .unwrap_or(false);
                if force_coulomb_next {
                    self.emit(HadronEvent::AlgedonicAlert {
                        run_id: particle.run_id,
                        severity: "warn".to_string(),
                        message: format!(
                            "local PS student `{model_id}` failed/stalled; recording failed orbit and arming Coulomb escalation: {e}"
                        ),
                    });
                }
                let harvest_record =
                    if self.config.distill.enabled && particle.polarity == Polarity::Matter {
                        let is_own = matches!(
                            e,
                            HadronError::OwnershipViolation { .. } | HadronError::UnsafePath(_)
                        );
                        Some(Box::new(build_ps_failed_envelope_record(
                            &self.config,
                            particle,
                            role,
                            element_tier,
                            &model_id,
                            binding.pool_name.clone(),
                            binding.locality,
                            coulomb_ignited,
                            &ctx,
                            !is_own,
                            is_own,
                            &e.to_string(),
                        )))
                    } else {
                        None
                    };
                return Ok(PsOrbitOutcome::RecoverableRfError {
                    diagnostic: rf_envelope_diagnostic(&e),
                    harvest_record,
                    force_coulomb_next,
                });
            }
            Err(e) => return Err(e),
        };
        if let Some(ref proc_id) = captured.gotcha_reflex_id {
            self.emit(HadronEvent::CerebroActivity {
                run_id: particle.run_id,
                op: "gotcha_reflex".to_string(),
                scope_label: format!("matter:{}", particle.module_name),
                count: 1,
                has_champion: true,
                detail: format!(
                    "Early-<think> Order-A reflex injected shared procedure `{proc_id}`"
                ),
            });
        }
        let harvest_prompt_opt =
            (self.config.distill.enabled && particle.polarity == Polarity::Matter).then(|| {
                (
                    PromptSnapshot::new(
                        captured.prompt_system.clone(),
                        captured.prompt_user.clone(),
                        ctx.contract_files.clone(),
                        ctx.owned_files.clone(),
                    ),
                    ImpulseCapture {
                        raw_completion: captured.raw_completion.clone(),
                        thinking: captured.thinking.clone(),
                        reasoning_chars: captured.reasoning_chars,
                        summary: captured.response.summary.clone(),
                        files: captured.response.files.clone(),
                        delete_files: captured.response.delete_files.clone(),
                        contract_compliant: captured.response.contract_compliant,
                        envelope_used: captured.envelope_used,
                        tokens_used: captured.response.tokens_used,
                        active_num_loops: ctx.active_num_loops,
                        active_reasoning_effort: ctx.reasoning_effort.clone(),
                        think_circuit_broken: captured.think_circuit_broken,
                        gotcha_reflex_id: captured.gotcha_reflex_id.clone(),
                    },
                    normalize_diag_tags_for_harvest(pkg_scope.language, &ctx.active_diagnostics),
                    ctx.recalled_memories.iter().any(|m| m.btsp_plateau),
                    ctx.recalled_memories.iter().find_map(|m| m.last_rpe),
                )
            });
        let rf = captured.response;
        let ps_pool_name = binding.pool_name.clone();
        let ps_locality = binding.locality;
        let ps_model_id = model_id.clone();
        self.emit(HadronEvent::RfImpulseCompleted {
            run_id: particle.run_id,
            ring: RingKind::Ps,
            role,
            particle_id: Some(particle.id),
            module_name: particle.module_name.clone(),
            polarity: particle.polarity,
            model_id,
            element_tier,
            coulomb_ignited,
            pool_name: binding.pool_name,
            locality: Some(binding.locality),
            active_num_loops: binding.active_num_loops,
            active_reasoning_effort: binding.reasoning_effort,
            reasoning_chars: captured.reasoning_chars,
            tokens_used: rf.tokens_used,
        });

        // 3. Hydrate isolated per-orbit Last-Known-Good (`LKG`) scratch overlay (`D14`)!
        let wt_parent = worktrees
            .matter_dir
            .parent()
            .unwrap_or(&worktrees.matter_dir);
        let overlay_dir = wt_parent.join(format!(
            "ps-overlay-{}-orb{}",
            particle.id, particle.orbit_count
        ));
        let anti_roots = [src_root_str, tests_root_str];
        let matter_roots = [src_root_str];
        let (base_wt, managed_roots, lkg_ref) = if particle.polarity == Polarity::Antimatter {
            (&worktrees.antimatter_dir, &anti_roots[..], lkg_antimatter)
        } else {
            (&worktrees.matter_dir, &matter_roots[..], lkg_matter)
        };

        self.sandbox
            .prepare_lkg_overlay(base_wt, &overlay_dir, managed_roots, lkg_ref)
            .await?;

        if !particle.pending_draft.is_empty() || !particle.pending_deletions.is_empty() {
            let draft_mutations: Vec<FileMutation> = particle
                .pending_draft
                .iter()
                .map(|(p, c)| FileMutation {
                    path: p.clone(),
                    content: c.clone(),
                })
                .collect();
            let _ = self
                .sandbox
                .apply_owned_mutations(
                    &overlay_dir,
                    &particle.owned_paths,
                    &draft_mutations,
                    &particle.pending_deletions,
                )
                .await;
        }

        if let Err(e) = self
            .sandbox
            .apply_owned_mutations(
                &overlay_dir,
                &particle.owned_paths,
                &rf.files,
                &rf.delete_files,
            )
            .await
        {
            let _ = std::fs::remove_dir_all(&overlay_dir);
            if is_recoverable_rf_error(&e) {
                let harvest_record =
                    harvest_prompt_opt.map(|(prompt, capture, diag_codes, btsp, rpe)| {
                        let reward = compute_rlvr_reward(&RewardInput {
                            envelope_valid: true,
                            ownership_valid: false,
                            ..Default::default()
                        });
                        Box::new(DistillRecord {
                            record_id: Uuid::new_v4(),
                            run_id: particle.run_id,
                            bunch_id: particle.bunch_id,
                            particle_id: particle.id,
                            bundle_id: None,
                            task_id: self.config.distill.task_id_override.clone(),
                            task_goal: task_goal.to_string(),
                            package_name: pkg_scope.target_package.clone(),
                            module_name: particle.module_name.clone(),
                            language: pkg_scope.language,
                            ring: RingKind::Ps,
                            orbit: particle.orbit_count,
                            role,
                            polarity: Polarity::Matter,
                            element_tier,
                            model_id: ps_model_id.clone(),
                            pool_name: ps_pool_name.clone(),
                            locality: ps_locality,
                            coulomb_ignited,
                            prompt,
                            think_circuit_broken: capture.think_circuit_broken,
                            gotcha_reflex_id: capture.gotcha_reflex_id.clone(),
                            capture,
                            compiled: false,
                            error_count: 1,
                            warning_count: 0,
                            passed_tests: 0,
                            failed_tests: 0,
                            total_tests: 0,
                            stub_fns: 0,
                            total_fns: 0,
                            betrayals: Vec::new(),
                            diag_codes,
                            btsp_plateau: btsp,
                            jepa_surprise_z: None,
                            cerebellum_rpe: rpe,
                            reward,
                            terminal_extracted: false,
                            final_extracted_files: None,
                            timestamp: Utc::now(),
                        })
                    });
                return Ok(PsOrbitOutcome::RecoverableRfError {
                    diagnostic: rf_envelope_diagnostic(&e),
                    harvest_record,
                    force_coulomb_next: false,
                });
            }
            return Err(e);
        }

        // 4. Octant::Collimator inside isolated LKG overlay
        self.emit(HadronEvent::OctantEntered {
            run_id: particle.run_id,
            particle_id: particle.id,
            module_name: particle.module_name.clone(),
            polarity: particle.polarity,
            ring: RingKind::Ps,
            octant: Octant::Collimator,
            orbit: particle.orbit_count,
            detail: "LKG overlay cargo check + clippy + S3* AST audit".to_string(),
        });
        let col_res = self
            .sandbox
            .run_collimator_scoped(
                &overlay_dir,
                &worktrees.shared_target_dir,
                &particle.owned_paths,
                particle.polarity,
                particle.baseline_assertions,
                pkg_scope,
            )
            .await;
        let candidate_owned_files = read_existing_files(&overlay_dir, &particle.owned_paths);
        let _ = std::fs::remove_dir_all(&overlay_dir);

        let col = col_res?;
        self.emit_collimator_event(
            particle.run_id,
            particle.id,
            &particle.module_name,
            particle.polarity,
            RingKind::Ps,
            &col,
        );

        let harvest_record = harvest_prompt_opt.map(|(prompt, capture, diag_codes, btsp, rpe)| {
            let betrayals: Vec<crate::model::BetrayalKind> = col
                .ast_audit
                .betrayals
                .iter()
                .map(|b| b.kind.clone())
                .collect();
            let reward = compute_rlvr_reward(&RewardInput {
                envelope_valid: true,
                ownership_valid: true,
                betrayals: betrayals.clone(),
                compiled: col.compiled,
                error_count: col.error_count,
                warning_count: col.warning_count,
                stub_fns: col.ast_audit.stub_fn_count,
                total_fns: col.ast_audit.total_fn_count.max(1),
                passed_tests: 0,
                failed_tests: 0,
                orbits_used: particle.orbit_count.max(1),
                num_loops: capture.active_num_loops,
                max_loops: self.config.distill.max_loops,
                loop_penalty_weight: self.config.distill.loop_penalty_weight,
            });
            DistillRecord {
                record_id: Uuid::new_v4(),
                run_id: particle.run_id,
                bunch_id: particle.bunch_id,
                particle_id: particle.id,
                bundle_id: None,
                task_id: self.config.distill.task_id_override.clone(),
                task_goal: task_goal.to_string(),
                package_name: pkg_scope.target_package.clone(),
                module_name: particle.module_name.clone(),
                language: pkg_scope.language,
                ring: RingKind::Ps,
                orbit: particle.orbit_count,
                role,
                polarity: Polarity::Matter,
                element_tier,
                model_id: ps_model_id,
                pool_name: ps_pool_name,
                locality: ps_locality,
                coulomb_ignited,
                prompt,
                think_circuit_broken: capture.think_circuit_broken,
                gotcha_reflex_id: capture.gotcha_reflex_id.clone(),
                capture,
                compiled: col.compiled,
                error_count: col.error_count,
                warning_count: col.warning_count,
                passed_tests: 0,
                failed_tests: 0,
                total_tests: 0,
                stub_fns: col.ast_audit.stub_fn_count,
                total_fns: col.ast_audit.total_fn_count,
                betrayals,
                diag_codes,
                btsp_plateau: btsp,
                jepa_surprise_z: None,
                cerebellum_rpe: rpe,
                reward,
                terminal_extracted: false,
                final_extracted_files: None,
                timestamp: Utc::now(),
            }
        });

        Ok(PsOrbitOutcome::Completed(Box::new(PsOrbitCompleted {
            energy_before: inp.energy_before,
            is_quarantined: inp.is_quarantined,
            rf,
            col,
            candidate_owned_files,
            harvest_record,
        })))
    }

    #[allow(clippy::too_many_arguments)]
    async fn commit_ps_orbit_outcome(
        &self,
        worktrees: &BunchWorktrees,
        frozen_contract_mem_id: &str,
        particle: &mut Particle,
        lkg_map: &mut BTreeMap<PathBuf, Vec<u8>>,
        outcome: PsOrbitOutcome,
        pid: &mut System3PidController,
        bunch_active_count: usize,
        downshift_requested: &mut bool,
        total_tokens: &mut u64,
        algedonic_alerts: &mut Vec<String>,
    ) -> (OrbitMorphogenImpulse, bool, Option<String>) {
        let (energy_before, is_quarantined, rf, col, candidate_owned_files) = match outcome {
            PsOrbitOutcome::RecoverableRfError {
                diagnostic,
                force_coulomb_next,
                ..
            } => {
                particle.energy.kinetic = 0.0;
                particle.active_diagnostics = vec![diagnostic];
                particle.consecutive_compile_failures =
                    particle.consecutive_compile_failures.saturating_add(1);
                if force_coulomb_next {
                    particle.active_failure_fingerprint = Some("rf:local_pool_stall".to_string());
                    particle.consecutive_fingerprint_failures = particle
                        .consecutive_fingerprint_failures
                        .saturating_add(1)
                        .max(32);
                } else {
                    let fp = "rf:envelope_err".to_string();
                    if particle.active_failure_fingerprint.as_deref() == Some(fp.as_str()) {
                        particle.consecutive_fingerprint_failures += 1;
                    } else {
                        particle.active_failure_fingerprint = Some(fp);
                        particle.consecutive_fingerprint_failures = 1;
                        particle.coulomb_attempts_on_fingerprint = 0;
                    }
                }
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
                return (
                    OrbitMorphogenImpulse {
                        had_trauma: true,
                        ..Default::default()
                    },
                    false,
                    None,
                );
            }
            PsOrbitOutcome::Completed(done) => (
                done.energy_before,
                done.is_quarantined,
                done.rf,
                done.col,
                done.candidate_owned_files,
            ),
        };

        *total_tokens += u64::from(rf.tokens_used);

        let has_betrayal = !col.ast_audit.betrayals.is_empty();
        if particle.polarity == Polarity::Antimatter && !has_betrayal {
            particle.baseline_assertions = particle
                .baseline_assertions
                .max(col.ast_audit.assertion_count);
        }

        let kinetic = if has_betrayal {
            0.0
        } else if particle.polarity == Polarity::Antimatter {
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

        // Transactional Last-Known-Good (`LKG`) commit gate (`D14`):
        // Promote into `lkg_map` + persistent beam worktree STRICTLY when `K == 1.00`; otherwise
        // isolate candidate files inside `particle.pending_draft` so broken drafts never poison siblings!
        let target_wt = if particle.polarity == Polarity::Antimatter {
            &worktrees.antimatter_dir
        } else {
            &worktrees.matter_dir
        };
        let committed_lkg = if kinetic >= 1.0 && !has_betrayal {
            let stale_keys: Vec<PathBuf> = lkg_map
                .keys()
                .filter(|k| {
                    validate_particle_mutation_path(k, &particle.owned_paths).is_ok()
                        && !candidate_owned_files.contains_key(*k)
                })
                .cloned()
                .collect();
            for old_rel in stale_keys {
                lkg_map.remove(&old_rel);
                let disk_old = target_wt.join(&old_rel);
                if disk_old.is_file() {
                    let _ = std::fs::remove_file(disk_old);
                }
            }
            for (rel, content) in &candidate_owned_files {
                if content.is_empty() && !target_wt.join(rel).exists() && rf.files.is_empty() {
                    continue;
                }
                lkg_map.insert(rel.clone(), content.as_bytes().to_vec());
                let dst = target_wt.join(rel);
                if let Some(parent) = dst.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(dst, content);
            }
            particle.pending_draft.clear();
            particle.pending_deletions.clear();
            true
        } else {
            let deleted: Vec<PathBuf> = lkg_map
                .keys()
                .filter(|k| {
                    validate_particle_mutation_path(k, &particle.owned_paths).is_ok()
                        && !candidate_owned_files.contains_key(*k)
                })
                .cloned()
                .collect();
            particle.pending_draft = candidate_owned_files;
            particle.pending_deletions = deleted;
            false
        };

        if let Some(applied_id) = rf
            .applied_skill_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = self
                .memory
                .record_skill_outcome(applied_id, committed_lkg)
                .await;
        }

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

        let beam_scope = MemoryScope::BeamIsolated {
            bunch_id: particle.bunch_id,
            polarity: particle.polarity,
        };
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
        let is_hard_failure = kinetic == 0.0 || has_betrayal || s2_oscillation;

        // Orbit-scoped PS Coulomb tracker & immediate ground-state relaxation (`D18` & `D25`):
        if kinetic >= 1.0 && !has_betrayal {
            particle.active_failure_fingerprint = None;
            particle.consecutive_fingerprint_failures = 0;
            particle.consecutive_compile_failures = 0;
            particle.s2_oscillating = false;
            particle.coulomb_attempts_on_fingerprint = 0;
        } else {
            particle.consecutive_compile_failures =
                particle.consecutive_compile_failures.saturating_add(1);
            let fp = compute_failure_fingerprint(&particle.active_diagnostics)
                .unwrap_or_else(|| "ps:compile_err".to_string());
            if particle.active_failure_fingerprint.as_deref() == Some(fp.as_str()) {
                particle.consecutive_fingerprint_failures += 1;
            } else {
                particle.active_failure_fingerprint = Some(fp);
                particle.consecutive_fingerprint_failures = 1;
                particle.coulomb_attempts_on_fingerprint = 0;
            }
            particle.s2_oscillating = s2_oscillation;
        }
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

        // Update `max_single_file_loc` and `MorphogenState::mass` immediately before emitting
        // `OrbitCompleted` so `HudState` / `hadron_poll` observe Stage-1 mass quenching right away!
        if !col.ast_audit.file_locs.is_empty() {
            particle.max_single_file_loc =
                col.ast_audit.file_locs.iter().copied().max().unwrap_or(0);
            if particle.polarity == Polarity::Matter {
                particle.morphogens.mass = compute_mass(
                    &col.ast_audit.file_locs,
                    self.config.morphogens.mass_ceiling_loc,
                );
            }
        } else if col.ast_audit.loc > 0 {
            particle.max_single_file_loc = col.ast_audit.loc;
            if particle.polarity == Polarity::Matter {
                particle.morphogens.mass = compute_mass(
                    &[col.ast_audit.loc],
                    self.config.morphogens.mass_ceiling_loc,
                );
            }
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

        (
            OrbitMorphogenImpulse {
                pub_api_changed,
                had_trauma: orbit_failed,
                healed: is_quarantined && !orbit_failed && delta_e > 0.0,
                loc: col.ast_audit.loc,
                file_locs: col.ast_audit.file_locs,
                branch_nodes: col.ast_audit.branch_nodes,
                orbit_tokens: rf.tokens_used,
                delta_energy: delta_e,
            },
            committed_lkg,
            rf.contract_amendment_requested,
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn try_execute_stage2_fissions(
        &self,
        run_id: Uuid,
        bunch_id: Uuid,
        worktrees: &BunchWorktrees,
        bunch: &mut Bunch,
        beam_particles: &mut Vec<Particle>,
        mitosis_flags: &mut HashMap<Uuid, bool>,
        impulses: &HashMap<Uuid, OrbitMorphogenImpulse>,
    ) -> Result<()> {
        let min_focus = self.config.rings.ps.min_focus;
        let mitosis_threshold = self.config.morphogens.mitosis_mass_threshold;
        let ceiling_loc = self.config.morphogens.mass_ceiling_loc;

        let candidate_ids: Vec<Uuid> = beam_particles
            .iter()
            .filter(|p| {
                p.polarity == Polarity::Matter
                    && !p.is_fissioned()
                    && p.parent_id.is_none()
                    && p.cytokinesis_unlocked
                    && p.energy.kinetic >= 1.0
                    && p.energy.focus >= min_focus
            })
            .map(|p| p.id)
            .collect();

        for parent_id in candidate_ids {
            let Some(p_idx) = beam_particles.iter().position(|p| p.id == parent_id) else {
                continue;
            };
            let Some((anchor_path, subtree_dir, stem)) =
                beam_particles[p_idx].primary_cytokinesis_target()
            else {
                continue;
            };

            let child_scope = vec![subtree_dir];
            let mut child_sources: BTreeMap<PathBuf, String> = BTreeMap::new();
            for (k, bytes) in &bunch.last_green_snapshot {
                if validate_particle_mutation_path(k, &child_scope).is_ok() {
                    child_sources.insert(k.clone(), String::from_utf8_lossy(bytes).into_owned());
                }
            }

            // Entry gate 1: `owned_child_files.len() >= 3`
            if child_sources.len() < 3 {
                continue;
            }

            // Entry gate 2: `aggregate_subtree_loc >= 1.25 * mass_ceiling_loc` (aligned with
            // Stage-1's `3 * 0.60 * mass_ceiling_loc` per-child compaction target) OR re-crossed `mass >= 0.85`
            let aggregate_loc = if let Some(imp) = impulses.get(&parent_id)
                && imp.loc > 0
            {
                imp.loc
            } else {
                self.sandbox
                    .audit_paths(
                        &worktrees.matter_dir,
                        &beam_particles[p_idx].owned_paths,
                        Polarity::Matter,
                        0,
                    )
                    .map(|a| a.loc)
                    .unwrap_or(0)
            };
            let parent_mass = beam_particles[p_idx].morphogens.mass;
            let stage2_loc_floor = (ceiling_loc.saturating_mul(5)) / 4;
            if aggregate_loc < stage2_loc_floor && parent_mass < mitosis_threshold {
                continue;
            }

            let anchor_source = bunch
                .last_green_snapshot
                .get(&anchor_path)
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .or_else(|| std::fs::read_to_string(worktrees.matter_dir.join(&anchor_path)).ok())
                .unwrap_or_default();
            let child_signatures = self
                .sandbox
                .extract_subcontract_signatures(&child_sources)?;

            let sub_contract = SubContract {
                parent_particle_id: parent_id,
                stem: stem.clone(),
                anchor_path: anchor_path.clone(),
                anchor_source: anchor_source.clone(),
                child_signatures: child_signatures.clone(),
            };
            bunch.sub_contracts.push(sub_contract);

            let _ = self
                .memory
                .remember(RememberRequest {
                    content: format!(
                        "Frozen Stage-2 SubContract for `src/{stem}.rs` across {} child particles",
                        child_sources.len()
                    ),
                    memory_type: CerebroMemoryType::Semantic,
                    salience: Some(0.85),
                    tags: vec![
                        "hadron:subcontract".to_string(),
                        format!("bunch:{bunch_id}"),
                    ],
                    scope: MemoryScope::BeamIsolated {
                        bunch_id,
                        polarity: Polarity::Matter,
                    },
                    link_to_ids: Vec::new(),
                })
                .await;
            self.emit(HadronEvent::CerebroActivity {
                run_id,
                op: "freeze_subcontract".to_string(),
                scope_label: format!("matter:{stem}"),
                count: child_sources.len(),
                has_champion: false,
                detail: format!(
                    "Froze `src/{stem}.rs` + {} child SubContract signature stubs",
                    child_sources.len()
                ),
            });

            let parent_energy = beam_particles[p_idx].energy;
            let parent_morphogens = beam_particles[p_idx].morphogens;
            let parent_max_loc = beam_particles[p_idx].max_single_file_loc;

            let mut child_ids = Vec::with_capacity(child_sources.len());
            let mut spawned_children = Vec::with_capacity(child_sources.len());

            for child_path in child_sources.keys() {
                let child_stem = child_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("child");
                let mut child = Particle::new(
                    bunch_id,
                    run_id,
                    Polarity::Matter,
                    format!("{stem}::{child_stem}"),
                    vec![child_path.clone()],
                    RingKind::Ps,
                );
                child.parent_id = Some(parent_id);

                let child_audit = self
                    .sandbox
                    .audit_paths(
                        &worktrees.matter_dir,
                        std::slice::from_ref(child_path),
                        Polarity::Matter,
                        0,
                    )
                    .unwrap_or_default();
                let child_loc = child_audit.loc;
                let child_mass = compute_mass(&[child_loc], ceiling_loc);
                child.max_single_file_loc = child_loc;
                child.morphogens = MorphogenState {
                    churn: parent_morphogens.churn,
                    inflammation: 0.0,
                    mass: child_mass,
                    atp_pressure: parent_morphogens.atp_pressure,
                };
                child.energy = parent_energy;
                child.last_pub_api_hash = child_audit.pub_api_hash;
                if child_audit.canonical_ast_hash != 0 {
                    child
                        .recent_ast_hashes
                        .push_back(child_audit.canonical_ast_hash);
                }
                if child_mass >= mitosis_threshold {
                    mitosis_flags.insert(child.id, true);
                }

                self.emit(HadronEvent::ParticleSpawned {
                    run_id,
                    bunch_id,
                    particle_id: child.id,
                    module_name: child.module_name.clone(),
                    polarity: Polarity::Matter,
                    ring: RingKind::Ps,
                    owned_paths: child.owned_paths.clone(),
                    initial_energy: Some(child.energy),
                    initial_morphogens: Some(child.morphogens),
                    initial_loc: Some((child_loc, child_loc)),
                });
                child_ids.push(child.id);
                spawned_children.push(child);
            }

            beam_particles[p_idx].status = ParticleStatus::Fissioned {
                children: child_ids.clone(),
            };
            mitosis_flags.remove(&parent_id);

            bunch.matter_particles.retain(|&id| id != parent_id);
            bunch.matter_particles.extend(child_ids.iter().copied());

            let mut updated_edges = Vec::new();
            for &(u, v) in &bunch.dependency_edges {
                if u == parent_id && v == parent_id {
                    continue;
                } else if u == parent_id {
                    for &cid in &child_ids {
                        updated_edges.push((cid, v));
                    }
                } else if v == parent_id {
                    for &cid in &child_ids {
                        updated_edges.push((u, cid));
                    }
                } else {
                    updated_edges.push((u, v));
                }
            }
            bunch.dependency_edges = updated_edges;
            beam_particles.extend(spawned_children);

            self.emit(HadronEvent::ParticleFission {
                run_id,
                parent_id,
                children: child_ids.clone(),
                mass: parent_mass,
                unlocked_subtree: Some(format!(
                    "Stage-2 SubContract src/{stem}.rs ({} children)",
                    child_ids.len()
                )),
                max_file_loc: parent_max_loc,
            });
        }

        Ok(())
    }

    async fn record_apoptosis_memory(&self, particle: &Particle, note: &str) {
        let ring = match &particle.status {
            ParticleStatus::Apoptosed { ring, .. } => *ring,
            ParticleStatus::Quarantined { ring, .. } => *ring,
            ParticleStatus::Circulating { ring, .. } => *ring,
            _ => RingKind::Ps,
        };
        self.emit(HadronEvent::ParticleApoptosed {
            run_id: particle.run_id,
            particle_id: particle.id,
            ring,
            reason: match &particle.status {
                ParticleStatus::Apoptosed { reason, .. } => reason.clone(),
                _ => DumpReason::ZeroVelocityStagnation { stagnant_orbits: 0 },
            },
        });
        let _ = self
            .memory
            .remember_with_outcome(RememberRequest {
                content: format!(
                    "CRITICAL ANOMALY: P6 Beam Dump on module `{}` ({}): {}!",
                    particle.module_name,
                    particle.polarity.as_str(),
                    note
                ),
                memory_type: CerebroMemoryType::Affective,
                salience: None,
                tags: vec!["hadron:p6_dump".to_string(), "hadron:immune".to_string()],
                scope: MemoryScope::shared_cortex(),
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
            reaction: req.reaction.clone(),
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
        let final_energy = particles
            .iter()
            .rev()
            .find(|p| !p.is_fissioned())
            .map(|p| p.energy)
            .unwrap_or_default();
        let final_composite = final_energy.composite(final_ring);

        let final_particles: Vec<crate::model::HudParticleFinal> = particles
            .iter()
            .filter(|p| !p.is_fissioned())
            .map(|p| {
                let ring_for_comp = if p.polarity == Polarity::Neutral {
                    RingKind::Linac
                } else {
                    final_ring
                };
                crate::model::HudParticleFinal {
                    particle_id: p.id,
                    energy: p.energy,
                    composite: p.energy.composite(ring_for_comp),
                    morphogens: p.morphogens,
                    max_file_loc: p.max_single_file_loc,
                    loc: p.max_single_file_loc,
                }
            })
            .collect();

        let snapshot = RunStateSnapshot {
            run_id,
            task: req.task.clone(),
            workspace_path: req.workspace_path.clone(),
            target_ring: req.target_ring,
            reaction: req.reaction.clone(),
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

        if extracted && self.config.cerebro.auto_micro_dream {
            self.run_post_extraction_micro_dream(run_id).await;
        }
        self.emit_cortex_stats_telemetry(run_id, extracted && self.config.cerebro.auto_micro_dream)
            .await;

        self.emit(HadronEvent::RunCompleted {
            run_id,
            extracted,
            branch_or_patch: branch_label,
            total_orbits,
            total_tokens,
            final_energy: Some(final_energy),
            final_particles,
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

    fn emit_detector_event(
        &self,
        run_id: Uuid,
        bunch_id: Option<Uuid>,
        ring: RingKind,
        det: &DetectorReport,
    ) {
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
            bunch_id,
            ring,
            passed: det.passed,
            passed_tests: det.passed_tests,
            total_tests: det.total_tests,
            failed_tests: det.failed_tests,
            timed_out: det.timed_out,
            top_failure,
        });
    }

    /// Executes VSM `System 4` (`D17`) contract arbitration behind the strict `D3` anti-laundering
    /// firewall (never passing `Matter` implementation source or `Antimatter` full test files).
    #[allow(clippy::too_many_arguments)]
    async fn execute_system4_arbitration(
        &self,
        run_id: Uuid,
        current_ring: RingKind,
        task_goal: &str,
        reaction_plan: &ResolvedReactionPlan,
        skeleton: &RepoSkeleton,
        pkg_scope: &SandboxPackageScope,
        entry_rel: &Path,
        manifest_rel: &Path,
        src_root_str: &str,
        worktrees: &BunchWorktrees,
        bunch: &mut Bunch,
        contract_particle: &mut Particle,
        contract_files: &mut BTreeMap<PathBuf, String>,
        last_green_antimatter: &mut BTreeMap<PathBuf, Vec<u8>>,
        beam_particles: &mut [Particle],
        implicated_ids: &[Uuid],
        deterministic_diagnostic: &str,
        matter_petition: Option<AmendmentPetition>,
        antimatter_petition: Option<AmendmentPetition>,
        cortex: &mut BunchCortexSession,
        total_tokens: &mut u64,
        algedonic_alerts: &mut Vec<String>,
    ) -> Result<S4ExecutionOutcome> {
        bunch.s4_amendments_used += 1;

        let recalled = self
            .memory
            .recall(RecallQuery {
                query: format!(
                    "[{}] system4 contract {} {}",
                    cortex.lang_tag, task_goal, deterministic_diagnostic
                ),
                scope: MemoryScope::shared_cortex(),
                shared_only: true,
                memory_types: Some(vec![
                    CerebroMemoryType::Semantic,
                    CerebroMemoryType::Affective,
                    CerebroMemoryType::Schematic,
                ]),
                tags_filter: Vec::new(),
                limit: 4,
            })
            .await
            .unwrap_or_default();

        let s4_binding =
            reaction_plan.select_role_binding(ModelRole::System4Architect, false, false, false);
        let s4_tier = s4_binding.tier;
        let model_id = s4_binding.model_id.clone();
        self.emit(HadronEvent::OctantEntered {
            run_id,
            particle_id: contract_particle.id,
            module_name: "contract::s4".to_string(),
            polarity: Polarity::Neutral,
            ring: current_ring,
            octant: Octant::RfCavity,
            orbit: bunch.contract_epoch,
            detail: format!(
                "role=System4Architect tier={} model={model_id} epoch={} used={}/{}",
                s4_tier.symbol(),
                bunch.contract_epoch,
                bunch.s4_amendments_used,
                self.config.vsm.max_s4_amendments
            ),
        });

        let s4_req = System4Request {
            model_id: model_id.clone(),
            pool_name: s4_binding.pool_name.clone(),
            max_output_tokens_override: s4_binding.max_output_tokens,
            reasoning_effort: s4_binding.reasoning_effort.clone(),
            task_goal: task_goal.to_string(),
            contract_epoch: bunch.contract_epoch,
            contract_files: contract_files.clone(),
            repo_skeleton_summary: skeleton
                .is_brownfield
                .then(|| skeleton.rendered_summary.clone()),
            deterministic_diagnostic: deterministic_diagnostic.to_string(),
            matter_petition,
            antimatter_petition,
            recalled_memories: recalled,
            target_package: pkg_scope.target_package.clone(),
            crate_rel_dir: skeleton.crate_rel_dir.clone(),
            l5_it_context: cortex.l5_it_context.clone(),
        };

        let s4_resp = self.llm.arbitrate_system4(&s4_req).await?;
        *total_tokens += u64::from(s4_resp.tokens_used);
        self.emit(HadronEvent::RfImpulseCompleted {
            run_id,
            ring: current_ring,
            role: ModelRole::System4Architect,
            particle_id: Some(contract_particle.id),
            module_name: "contract::s4".to_string(),
            polarity: Polarity::Neutral,
            model_id,
            element_tier: s4_tier,
            coulomb_ignited: false,
            pool_name: s4_binding.pool_name,
            locality: Some(s4_binding.locality),
            active_num_loops: s4_binding.active_num_loops,
            active_reasoning_effort: s4_binding.reasoning_effort,
            reasoning_chars: 0,
            tokens_used: s4_resp.tokens_used,
        });

        match s4_resp.verdict {
            System4Verdict::RejectPetition {
                target_beam,
                binding_ruling,
            } => {
                let _ = self
                    .record_cortex_episode_step(
                        "System 4 binding ruling",
                        format!(
                            "[{}] System 4 Ruling (epoch {}, target={}): {}",
                            cortex.lang_tag,
                            bunch.contract_epoch,
                            target_beam.as_str(),
                            binding_ruling
                        ),
                        CerebroMemoryType::Semantic,
                        vec![
                            "hadron:contract".to_string(),
                            "hadron:s4_ruling".to_string(),
                        ],
                        Some(("causal", 0.85)),
                        cortex,
                    )
                    .await;
                self.emit(HadronEvent::CerebroActivity {
                    run_id,
                    op: "s4_ruling".to_string(),
                    scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
                    count: 1,
                    has_champion: false,
                    detail: format!(
                        "Rejected petition -> binding ruling for `{}`",
                        target_beam.as_str()
                    ),
                });
                self.emit(HadronEvent::ContractAmended {
                    run_id,
                    bunch_id: bunch.id,
                    epoch: bunch.contract_epoch,
                    kind: ContractAmendmentKind::Rejected.as_str().to_string(),
                    mutated_symbols: Vec::new(),
                    summary: binding_ruling.clone(),
                });

                for p in beam_particles.iter_mut() {
                    if !p.is_fissioned()
                        && p.polarity == target_beam
                        && (implicated_ids.is_empty() || implicated_ids.contains(&p.id))
                    {
                        p.pending_s4_ruling = Some(binding_ruling.clone());
                    }
                }
                Ok(S4ExecutionOutcome::Rejected { target_beam })
            }
            System4Verdict::ClarifySemantics {
                updated_contract_files,
                rationale,
            } => {
                let Some(validated_rs) = self
                    .validate_and_verify_s4_contract_files(
                        run_id,
                        current_ring,
                        skeleton,
                        pkg_scope,
                        entry_rel,
                        manifest_rel,
                        src_root_str,
                        worktrees,
                        bunch.id,
                        bunch.contract_epoch + 1,
                        contract_particle,
                        contract_files,
                        last_green_antimatter,
                        updated_contract_files,
                        algedonic_alerts,
                    )
                    .await?
                else {
                    return Ok(S4ExecutionOutcome::InvalidRejectedBySandbox);
                };

                bunch.contract_epoch += 1;
                bunch.contract_frozen_orbits = 0;

                for f in &validated_rs {
                    contract_files.insert(f.path.clone(), f.content.clone());
                    if !bunch.contract_paths.contains(&f.path) {
                        bunch.contract_paths.push(f.path.clone());
                    }
                    last_green_antimatter.insert(f.path.clone(), f.content.as_bytes().to_vec());
                    write_rel_file(&worktrees.antimatter_dir, &f.path, &f.content)?;
                    if !is_matter_beam_owned(&f.path, beam_particles) {
                        bunch
                            .last_green_snapshot
                            .insert(f.path.clone(), f.content.as_bytes().to_vec());
                        write_rel_file(&worktrees.matter_dir, &f.path, &f.content)?;
                        write_rel_file(&worktrees.collider_dir, &f.path, &f.content)?;
                    }
                }
                bunch.lkg_generation += 1;

                let _ = self
                    .record_cortex_episode_step(
                        "System 4 semantic clarification",
                        format!(
                            "[{}] System 4 Semantic Clarification (epoch {}): {}",
                            cortex.lang_tag, bunch.contract_epoch, rationale
                        ),
                        CerebroMemoryType::Semantic,
                        vec![
                            "hadron:contract".to_string(),
                            "hadron:s4_clarify".to_string(),
                        ],
                        Some(("causal", 0.85)),
                        cortex,
                    )
                    .await;
                self.emit(HadronEvent::ContractAmended {
                    run_id,
                    bunch_id: bunch.id,
                    epoch: bunch.contract_epoch,
                    kind: ContractAmendmentKind::DocOnly.as_str().to_string(),
                    mutated_symbols: Vec::new(),
                    summary: rationale.clone(),
                });

                let ruling = format!(
                    "Contract clarified at epoch {} (doc/semantic clarification only): {}",
                    bunch.contract_epoch, rationale
                );
                for p in beam_particles.iter_mut() {
                    if !p.is_fissioned()
                        && (implicated_ids.is_empty() || implicated_ids.contains(&p.id))
                    {
                        p.pending_s4_ruling = Some(ruling.clone());
                    }
                }
                Ok(S4ExecutionOutcome::ClarifiedDocOnly)
            }
            System4Verdict::AmendSignatures {
                updated_contract_files,
                mutated_symbols,
                rationale,
            } => {
                let Some(validated_rs) = self
                    .validate_and_verify_s4_contract_files(
                        run_id,
                        current_ring,
                        skeleton,
                        pkg_scope,
                        entry_rel,
                        manifest_rel,
                        src_root_str,
                        worktrees,
                        bunch.id,
                        bunch.contract_epoch + 1,
                        contract_particle,
                        contract_files,
                        last_green_antimatter,
                        updated_contract_files,
                        algedonic_alerts,
                    )
                    .await?
                else {
                    return Ok(S4ExecutionOutcome::InvalidRejectedBySandbox);
                };

                bunch.contract_epoch += 1;
                bunch.contract_frozen_orbits = 0;

                // Identify ONLY particles whose owned files reference `mutated_symbols` (or whose
                // owned contract stub was amended), keeping unaffected green modules phase-locked!
                let updated_paths: Vec<PathBuf> =
                    validated_rs.iter().map(|f| f.path.clone()).collect();
                let mut affected_ids: Vec<Uuid> = Vec::new();
                for p in beam_particles.iter().filter(|p| !p.is_fissioned()) {
                    let (lkg_ref, wt_ref) = if p.polarity == Polarity::Antimatter {
                        (&*last_green_antimatter, worktrees.antimatter_dir.as_path())
                    } else {
                        (&bunch.last_green_snapshot, worktrees.matter_dir.as_path())
                    };
                    let files = hydrate_owned_files_for_prompt(lkg_ref, wt_ref, p);
                    let touches_symbol = files
                        .values()
                        .any(|src| source_references_any_symbol(src, &mutated_symbols))
                        || mutated_symbols.iter().any(|sym| {
                            let short = sym.rsplit("::").next().unwrap_or(sym.as_str()).trim();
                            short == p.module_name
                                || short == p.module_name.split("::").next().unwrap_or("")
                        })
                        || updated_paths
                            .iter()
                            .any(|up| validate_particle_mutation_path(up, &p.owned_paths).is_ok());
                    if touches_symbol {
                        affected_ids.push(p.id);
                    }
                }
                if affected_ids.is_empty() {
                    affected_ids.extend(implicated_ids.iter().copied());
                }

                // Preserve existing `Matter` PS implementations in `pending_draft` BEFORE writing
                // any epoch-N `todo!()` contract stubs into `bunch.last_green_snapshot` / `matter_dir`!
                let ruling = format!(
                    "Contract amended to epoch {} (`amend_signatures`, mutated_symbols={:?}): {}. Adapt your implementation/tests strictly to the updated Neutral Contract.",
                    bunch.contract_epoch, mutated_symbols, rationale
                );
                for p in beam_particles.iter_mut() {
                    if !p.is_fissioned() && affected_ids.contains(&p.id) {
                        if p.polarity == Polarity::Matter && p.pending_draft.is_empty() {
                            let existing = hydrate_owned_files_for_prompt(
                                &bunch.last_green_snapshot,
                                &worktrees.matter_dir,
                                p,
                            );
                            p.pending_draft = existing;
                        }
                        p.morphogens.churn = 1.0;
                        p.energy.kinetic = 0.0;
                        p.healer_attempts = 0;
                        p.pending_s4_ruling = Some(ruling.clone());
                        p.status = ParticleStatus::Circulating {
                            ring: RingKind::Ps,
                            octant: Octant::RfCavity,
                        };
                    }
                }

                // Invalidate dependent Stage-2 `SubContract` signature freezes (`D14` + `D17`)
                // while retaining `anchor_path` registration for collider sync!
                for sc in &mut bunch.sub_contracts {
                    let hits_sc = source_references_any_symbol(&sc.anchor_source, &mutated_symbols)
                        || sc
                            .child_signatures
                            .values()
                            .any(|sig| source_references_any_symbol(sig, &mutated_symbols));
                    if hits_sc {
                        sc.child_signatures.clear();
                    }
                }

                for f in &validated_rs {
                    contract_files.insert(f.path.clone(), f.content.clone());
                    if !bunch.contract_paths.contains(&f.path) {
                        bunch.contract_paths.push(f.path.clone());
                    }
                    last_green_antimatter.insert(f.path.clone(), f.content.as_bytes().to_vec());
                    write_rel_file(&worktrees.antimatter_dir, &f.path, &f.content)?;
                    let owned_by_unaffected_matter = beam_particles.iter().any(|p| {
                        !p.is_fissioned()
                            && p.polarity == Polarity::Matter
                            && !affected_ids.contains(&p.id)
                            && validate_particle_mutation_path(&f.path, &p.owned_paths).is_ok()
                    });
                    if !owned_by_unaffected_matter {
                        bunch
                            .last_green_snapshot
                            .insert(f.path.clone(), f.content.as_bytes().to_vec());
                        write_rel_file(&worktrees.matter_dir, &f.path, &f.content)?;
                        write_rel_file(&worktrees.collider_dir, &f.path, &f.content)?;
                    }
                }
                bunch.lkg_generation += 1;

                let _ = self
                    .record_cortex_episode_step(
                        "System 4 contract signature amendment",
                        format!(
                            "CRITICAL ANOMALY [{}]: System 4 Contract Amendment (epoch {}, symbols={:?}): {}!",
                            cortex.lang_tag, bunch.contract_epoch, mutated_symbols, rationale
                        ),
                        CerebroMemoryType::Semantic,
                        vec![
                            "hadron:contract".to_string(),
                            "hadron:s4_amend".to_string(),
                        ],
                        Some(("causal", 0.85)),
                        cortex,
                    )
                    .await;
                self.emit(HadronEvent::CerebroActivity {
                    run_id,
                    op: "s4_amend".to_string(),
                    scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
                    count: validated_rs.len(),
                    has_champion: false,
                    detail: format!(
                        "Amended Neutral contract -> epoch {} (affected_particles={})",
                        bunch.contract_epoch,
                        affected_ids.len()
                    ),
                });
                self.emit(HadronEvent::ContractAmended {
                    run_id,
                    bunch_id: bunch.id,
                    epoch: bunch.contract_epoch,
                    kind: ContractAmendmentKind::AmendSignatures.as_str().to_string(),
                    mutated_symbols,
                    summary: rationale,
                });

                Ok(S4ExecutionOutcome::AmendedSignatures { affected_ids })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn validate_and_verify_s4_contract_files(
        &self,
        run_id: Uuid,
        current_ring: RingKind,
        skeleton: &RepoSkeleton,
        pkg_scope: &SandboxPackageScope,
        entry_rel: &Path,
        manifest_rel: &Path,
        src_root_str: &str,
        worktrees: &BunchWorktrees,
        bunch_id: Uuid,
        candidate_epoch: u32,
        contract_particle: &Particle,
        current_contracts: &BTreeMap<PathBuf, String>,
        last_green_antimatter: &BTreeMap<PathBuf, Vec<u8>>,
        updated_contract_files: Vec<FileMutation>,
        algedonic_alerts: &mut Vec<String>,
    ) -> Result<Option<Vec<FileMutation>>> {
        let (_, rs_only) = match normalize_and_validate_linac_delta(
            skeleton,
            entry_rel,
            manifest_rel,
            None,
            updated_contract_files,
        ) {
            Ok(pair) => pair,
            Err(e) => {
                let msg = format!("System 4 amendment rejected by zone ownership firewall: {e}");
                algedonic_alerts.push(msg.clone());
                self.emit(HadronEvent::AlgedonicAlert {
                    run_id,
                    severity: "pain".to_string(),
                    message: msg,
                });
                return Ok(None);
            }
        };
        if rs_only.is_empty() {
            return Ok(None);
        }

        let wt_parent = worktrees
            .antimatter_dir
            .parent()
            .unwrap_or(&worktrees.antimatter_dir);
        let verify_dir = wt_parent.join(format!("s4-verify-{bunch_id}-ep{candidate_epoch}"));
        let mut src_stub_lkg: BTreeMap<PathBuf, Vec<u8>> = last_green_antimatter
            .iter()
            .filter(|(p, _)| crate::model::path_matches_managed_token(p, src_root_str))
            .map(|(p, b)| (p.clone(), b.clone()))
            .collect();
        for (p, content) in current_contracts {
            if crate::model::path_matches_managed_token(p, src_root_str)
                && !src_stub_lkg.contains_key(p)
            {
                src_stub_lkg.insert(p.clone(), content.as_bytes().to_vec());
            }
        }

        self.sandbox
            .prepare_lkg_overlay(
                &worktrees.antimatter_dir,
                &verify_dir,
                &[src_root_str],
                &src_stub_lkg,
            )
            .await?;
        for f in &rs_only {
            write_rel_file(&verify_dir, &f.path, &f.content)?;
        }

        let mut audited_paths: Vec<PathBuf> = contract_particle.owned_paths.clone();
        for f in &rs_only {
            if !audited_paths.contains(&f.path) {
                audited_paths.push(f.path.clone());
            }
        }

        let col_res = self
            .sandbox
            .run_collimator_scoped(
                &verify_dir,
                &worktrees.shared_target_dir,
                &audited_paths,
                Polarity::Neutral,
                0,
                pkg_scope,
            )
            .await;
        let _ = std::fs::remove_dir_all(&verify_dir);
        let col = col_res?;

        self.emit_collimator_event(
            run_id,
            contract_particle.id,
            "contract::s4",
            Polarity::Neutral,
            current_ring,
            &col,
        );

        if !col.compiled || !col.ast_audit.betrayals.is_empty() {
            let msg = format!(
                "System 4 amendment rejected by Collimator/S3* (compiled={}, errors={}, betrayals={:?})",
                col.compiled, col.error_count, col.ast_audit.betrayals
            );
            algedonic_alerts.push(msg.clone());
            self.emit(HadronEvent::AlgedonicAlert {
                run_id,
                severity: "pain".to_string(),
                message: msg,
            });
            return Ok(None);
        }

        Ok(Some(rs_only))
    }

    /// Selective `PS` reconciliation pass executed when `System4Verdict::AmendSignatures` fires
    /// inside `SPS`: runs ONLY particles in `affected_ids` while keeping unaffected green sibling
    /// modules phase-locked (`0` extra RF calls)!
    #[allow(clippy::too_many_arguments)]
    async fn reconcile_affected_particles_in_ps(
        &self,
        run_id: Uuid,
        bunch_id: Uuid,
        task_goal: &str,
        reaction_plan: &ResolvedReactionPlan,
        skeleton: &RepoSkeleton,
        worktrees: &BunchWorktrees,
        pkg_scope: &SandboxPackageScope,
        src_root_str: &str,
        tests_root_str: &str,
        frozen_contract_mem_id: &str,
        contract_files: &BTreeMap<PathBuf, String>,
        bunch: &mut Bunch,
        last_green_antimatter: &mut BTreeMap<PathBuf, Vec<u8>>,
        beam_particles: &mut [Particle],
        affected_ids: &[Uuid],
        pid: &mut System3PidController,
        downshift_requested: &mut bool,
        total_orbits: &mut u32,
        total_tokens: &mut u64,
        algedonic_alerts: &mut Vec<String>,
        upstream_delta_skeletons: Option<&String>,
        l5_pt_directives: Option<&String>,
        global_shared_permits: Option<Arc<tokio::sync::Semaphore>>,
    ) -> Result<()> {
        self.emit(HadronEvent::RingTransition {
            run_id,
            bunch_id,
            from: RingKind::Sps,
            to: RingKind::Ps,
        });
        bunch.current_ring = RingKind::Ps;

        let max_reconcile_waves = self.config.rings.ps.max_orbits.clamp(2, 4);
        let min_focus = self.config.rings.ps.min_focus;
        let mitosis_threshold = self.config.morphogens.mitosis_mass_threshold;

        for _ in 1..=max_reconcile_waves {
            self.check_cancelled()?;
            let ready_to_run: Vec<Uuid> = beam_particles
                .iter()
                .filter(|p| {
                    !p.is_fissioned()
                        && affected_ids.contains(&p.id)
                        && !matches!(p.status, ParticleStatus::Apoptosed { .. })
                        && !is_particle_ps_ready(p, min_focus, mitosis_threshold)
                })
                .map(|p| p.id)
                .collect();
            if ready_to_run.is_empty() {
                break;
            }

            let bunch_active_count = ready_to_run.len().max(1);
            pid.begin_wave();
            let (_, permit_limit, wave_diff_cap) = pid.current_state();
            let mut prepared_inputs = Vec::with_capacity(ready_to_run.len());

            for pid_to_run in &ready_to_run {
                let Some(p_idx) = beam_particles.iter().position(|p| p.id == *pid_to_run) else {
                    continue;
                };
                let p = &mut beam_particles[p_idx];
                let energy_before = p.energy;
                p.orbit_count += 1;
                *total_orbits += 1;

                let is_quarantined = matches!(p.status, ParticleStatus::Quarantined { .. });
                let (lkg_ref, fallback_wt) = if p.polarity == Polarity::Antimatter {
                    (&*last_green_antimatter, worktrees.antimatter_dir.as_path())
                } else {
                    (&bunch.last_green_snapshot, worktrees.matter_dir.as_path())
                };
                let prompt_owned_files = hydrate_owned_files_for_prompt(lkg_ref, fallback_wt, p);
                let effective_contracts =
                    build_effective_contract_files(p, contract_files, &bunch.sub_contracts);
                let s4_binding_ruling = p.pending_s4_ruling.take();
                let (role, selected_binding, coulomb_ignited, coulomb_event) =
                    evaluate_ps_particle_tier_selection(
                        p,
                        reaction_plan,
                        *downshift_requested,
                        min_focus,
                    );
                if let Some((from_tier, trigger)) = coulomb_event {
                    self.emit(HadronEvent::CoulombBarrierIgnited {
                        run_id,
                        bunch_id,
                        particle_id: p.id,
                        module_name: p.module_name.clone(),
                        polarity: p.polarity,
                        ring: RingKind::Ps,
                        orbit: p.orbit_count,
                        from_tier,
                        to_tier: selected_binding.tier,
                        model_id: selected_binding.model_id.clone(),
                        trigger,
                    });
                }

                let coulomb_upshift_available =
                    reaction_plan.topology.coulomb_healer > selected_binding.tier;
                prepared_inputs.push(PsOrbitInput {
                    particle: p.clone(),
                    energy_before,
                    is_quarantined,
                    effective_diff_cap: wave_diff_cap,
                    effective_mitosis: false,
                    cytokinesis_stem: p
                        .cytokinesis_unlocked
                        .then(|| p.primary_cytokinesis_stem())
                        .flatten(),
                    prompt_owned_files,
                    effective_contracts,
                    role,
                    binding: selected_binding,
                    coulomb_ignited,
                    coulomb_upshift_available,
                    s4_binding_ruling,
                    repo_skeleton_summary: skeleton
                        .is_brownfield
                        .then(|| skeleton.rendered_summary.clone()),
                    upstream_delta_skeletons: upstream_delta_skeletons.cloned(),
                    l5_pt_directives: l5_pt_directives.cloned(),
                    boot_injected_ids: std::collections::BTreeSet::new(),
                });
            }

            let sem = Arc::new(tokio::sync::Semaphore::new(permit_limit.max(1)));
            let lkg_matter_snap = &bunch.last_green_snapshot;
            let lkg_anti_snap = &*last_green_antimatter;
            let wave_outcomes = futures::future::join_all(prepared_inputs.into_iter().map(|inp| {
                let sem = sem.clone();
                let global_sem = global_shared_permits.clone();
                async move {
                    let _permit = sem.acquire_owned().await.expect("semaphore open");
                    let _global_permit = match global_sem {
                        Some(gs) => Some(gs.acquire_owned().await.expect("shared semaphore open")),
                        None => None,
                    };
                    let pid_key = inp.particle.id;
                    let res = self
                        .execute_ps_orbit_isolated(
                            task_goal,
                            worktrees,
                            lkg_matter_snap,
                            lkg_anti_snap,
                            pkg_scope,
                            src_root_str,
                            tests_root_str,
                            inp,
                        )
                        .await;
                    (pid_key, res)
                }
            }))
            .await;

            for (pid_done, res) in wave_outcomes {
                let outcome = res?;
                let Some(p_idx) = beam_particles.iter().position(|p| p.id == pid_done) else {
                    continue;
                };
                let target_lkg = if beam_particles[p_idx].polarity == Polarity::Antimatter {
                    &mut *last_green_antimatter
                } else {
                    &mut bunch.last_green_snapshot
                };
                let is_matter = beam_particles[p_idx].polarity == Polarity::Matter;
                let (_, committed_lkg, _) = self
                    .commit_ps_orbit_outcome(
                        worktrees,
                        frozen_contract_mem_id,
                        &mut beam_particles[p_idx],
                        target_lkg,
                        outcome,
                        pid,
                        bunch_active_count,
                        downshift_requested,
                        total_tokens,
                        algedonic_alerts,
                    )
                    .await;
                if is_matter && committed_lkg {
                    bunch.lkg_generation += 1;
                }
            }
        }

        self.emit(HadronEvent::RingTransition {
            run_id,
            bunch_id,
            from: RingKind::Ps,
            to: RingKind::Sps,
        });
        bunch.current_ring = RingKind::Sps;
        for p in beam_particles.iter_mut() {
            if !p.is_fissioned() && !matches!(p.status, ParticleStatus::Apoptosed { .. }) {
                p.status = ParticleStatus::Circulating {
                    ring: RingKind::Sps,
                    octant: Octant::Detector,
                };
            }
        }
        Ok(())
    }

    /// Executes a `D19` Multi-Bunch Cross-Crate Wavefront Cascade (`Wavefront 0 .. W-1`) over a
    /// shared `SuperBunchOverlay` + `CARGO_TARGET_DIR`, running sibling crates in `Wavefront k`
    /// concurrently via `futures::future::join_all`, supporting `max_wavefront_backtracks = 1`
    /// `S3*`-monotonic additive cross-crate `System 4` backtracking, and converging at one unified
    /// `Super-LHC` gate (`cargo clippy --workspace --all-targets -- -D warnings` + multi-package
    /// `Detector` + cross-crate `CoherenceCritic` + atomic extraction).
    #[allow(clippy::too_many_arguments)]
    async fn run_super_bunch_wavefronts(
        &self,
        req: RunRequest,
        run_id: Uuid,
        dag: WorkspaceDag,
        super_plan: SuperBunchPlan,
        reaction_plan: ResolvedReactionPlan,
        initial_tokens: u64,
    ) -> Result<RunReport> {
        let effective_root = if dag.workspace_root.as_os_str().is_empty() {
            req.workspace_path.clone()
        } else {
            dag.workspace_root.clone()
        };
        let all_crate_dirs: Vec<PathBuf> = dag
            .packages
            .iter()
            .map(|p| p.crate_rel_dir.clone())
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        let total_wavefronts = super_plan.wavefronts.len();

        self.emit(HadronEvent::SuperBunchPlanned {
            run_id,
            wavefronts: super_plan.wavefront_names(),
            edges: super_plan.edges.clone(),
            package_scores: super_plan.package_scores.clone(),
            planner_source: super_plan.planner_source.clone(),
        });

        let master_wt = self
            .sandbox
            .prepare_bunch_worktrees(&effective_root, run_id, Uuid::new_v4())
            .await?;
        let super_shared_target_dir = master_wt.shared_target_dir.clone();
        let shared_permits = Arc::new(tokio::sync::Semaphore::new(
            self.config.vsm.max_concurrent_permits.max(1),
        ));

        let mut super_overlay: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
        let mut completed_stages: BTreeMap<String, StagedBunchArtifact> = BTreeMap::new();
        let mut stage_order: Vec<String> = Vec::new();
        let mut all_head_files: BTreeMap<PathBuf, HeadFileBaseline> = BTreeMap::new();
        let mut wavefront_backtracks_used: u32 = 0;
        let mut agg_orbits: u32 = 0;
        let mut agg_tokens: u64 = initial_tokens;
        let mut agg_alerts: Vec<String> = Vec::new();
        let super_it_context = self.build_super_bunch_it_context(&req.task).await;

        for wf in &super_plan.wavefronts {
            self.check_cancelled()?;
            let level_pkg_names: Vec<String> = wf.packages.iter().map(|p| p.name.clone()).collect();
            self.emit(HadronEvent::WavefrontTransition {
                run_id,
                wavefront_idx: wf.wavefront_idx,
                total_wavefronts,
                packages: level_pkg_names,
            });

            let upstream_packages = stage_order.clone();
            let upstream_delta_skeletons = render_upstream_delta_skeletons(
                self.sandbox.as_ref(),
                &completed_stages,
                &stage_order,
            );

            // 1. Provision isolated per-bunch worktrees sequentially (avoiding concurrent `git worktree add`
            //    locks on `<source_repo>/.git`), hydrate `super_overlay`, and run RFQ indexing.
            let mut prepared_bunches = Vec::with_capacity(wf.packages.len());
            for pkg_meta in &wf.packages {
                let bunch_id = Uuid::new_v4();
                let mut wt = match self
                    .sandbox
                    .prepare_bunch_worktrees(&effective_root, run_id, bunch_id)
                    .await
                {
                    Ok(w) => w,
                    Err(e) => {
                        for (_, prev_wt, _, _, _) in &prepared_bunches {
                            let _ = self
                                .sandbox
                                .cleanup_bunch_worktrees(&effective_root, prev_wt)
                                .await;
                        }
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, &master_wt)
                            .await;
                        return Err(e);
                    }
                };
                wt.shared_target_dir = super_shared_target_dir.clone();
                if let Err(e) = apply_super_overlay_to_bunch_worktrees(&wt, &super_overlay) {
                    let _ = self
                        .sandbox
                        .cleanup_bunch_worktrees(&effective_root, &wt)
                        .await;
                    for (_, prev_wt, _, _, _) in &prepared_bunches {
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, prev_wt)
                            .await;
                    }
                    let _ = self
                        .sandbox
                        .cleanup_bunch_worktrees(&effective_root, &master_wt)
                        .await;
                    return Err(e);
                }

                let mut pkg_req = req.clone();
                pkg_req.workspace_path = effective_root.clone();
                pkg_req.target_package = Some(pkg_meta.name.clone());
                pkg_req.target_packages.clear();
                pkg_req.wavefront_auto = false;
                pkg_req.focus_paths = filter_focus_paths_for_package(
                    &req.focus_paths,
                    &pkg_meta.crate_rel_dir,
                    &all_crate_dirs,
                );
                if let Some(brief) = super_plan.sub_task_briefs.get(&pkg_meta.name)
                    && !brief.trim().is_empty()
                {
                    pkg_req.task = format!(
                        "{}\n\n## Package `{}` Wavefront Sub-Task Brief\n{}",
                        req.task, pkg_meta.name, brief
                    );
                }

                let skel_res = self
                    .sandbox
                    .index_workspace(
                        &wt.matter_dir,
                        &pkg_req.task,
                        Some(&pkg_meta.name),
                        &pkg_req.focus_paths,
                    )
                    .await;
                let mut skeleton = match skel_res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, &wt)
                            .await;
                        for (_, prev_wt, _, _, _) in &prepared_bunches {
                            let _ = self
                                .sandbox
                                .cleanup_bunch_worktrees(&effective_root, prev_wt)
                                .await;
                        }
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, &master_wt)
                            .await;
                        return Err(e);
                    }
                };
                skeleton.workspace_root = effective_root.clone();
                let pkg_scope = SandboxPackageScope::from_skeleton(&skeleton);
                if skeleton.is_brownfield
                    && wf.wavefront_idx == 0
                    && let Err(e) = self
                        .sandbox
                        .verify_baseline_package(&wt.matter_dir, &wt.shared_target_dir, &pkg_scope)
                        .await
                {
                    let _ = self
                        .sandbox
                        .cleanup_bunch_worktrees(&effective_root, &wt)
                        .await;
                    for (_, prev_wt, _, _, _) in &prepared_bunches {
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, prev_wt)
                            .await;
                    }
                    let _ = self
                        .sandbox
                        .cleanup_bunch_worktrees(&effective_root, &master_wt)
                        .await;
                    return Err(e);
                }

                self.emit(HadronEvent::BunchWavefrontAssigned {
                    run_id,
                    bunch_id,
                    package_name: pkg_meta.name.clone(),
                    target_kind: skeleton.target_kind.clone(),
                    wavefront_idx: wf.wavefront_idx,
                    total_wavefronts,
                });
                prepared_bunches.push((pkg_meta.clone(), wt, pkg_req, skeleton, pkg_scope));
            }

            // 2. Execute all sibling bunches in `Wavefront k` CONCURRENTLY (`Linac -> PS -> SPS`),
            //    sharing `shared_permits` + `super_shared_target_dir` (`collimator_lock`)!
            let can_backtrack = wf.wavefront_idx >= 1
                && !upstream_packages.is_empty()
                && wavefront_backtracks_used < self.config.vsm.max_wavefront_backtracks;
            let wave_futs =
                prepared_bunches
                    .iter()
                    .map(|(pkg_meta, wt, pkg_req, skeleton, pkg_scope)| {
                        let wf_ctx = WavefrontBunchContext {
                            package_name: pkg_meta.name.clone(),
                            wavefront_idx: wf.wavefront_idx,
                            upstream_packages: upstream_packages.clone(),
                            upstream_delta_skeletons: upstream_delta_skeletons.clone(),
                            shared_permits: shared_permits.clone(),
                            allow_cross_crate_backtrack: can_backtrack,
                            initial_s4_ruling: None,
                        };
                        self.run_rings_inner(
                            pkg_req.clone(),
                            run_id,
                            wt.bunch_id,
                            wt.clone(),
                            skeleton.clone(),
                            pkg_scope.clone(),
                            reaction_plan.clone(),
                            0,
                            Some(wf_ctx),
                        )
                    });
            let outcomes = futures::future::join_all(wave_futs).await;

            for (_, wt, _, _, _) in &prepared_bunches {
                let _ = self
                    .sandbox
                    .cleanup_bunch_worktrees(&effective_root, wt)
                    .await;
            }

            let mut level_staged: Vec<StagedBunchArtifact> = Vec::new();
            let mut pending_backtracks = Vec::new();

            for ((pkg_meta, _, pkg_req, skeleton, _), res) in
                prepared_bunches.into_iter().zip(outcomes)
            {
                let outcome = match res {
                    Ok(o) => o,
                    Err(e) => {
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, &master_wt)
                            .await;
                        return Err(e);
                    }
                };
                match outcome {
                    BunchExecutionOutcome::StagedSps(stage) => {
                        agg_orbits += stage.total_orbits;
                        agg_tokens += stage.total_tokens;
                        agg_alerts.extend(stage.algedonic_alerts.iter().cloned());
                        for (hp, hb) in &stage.skeleton.head_files {
                            all_head_files
                                .entry(hp.clone())
                                .or_insert_with(|| hb.clone());
                        }
                        level_staged.push(*stage);
                    }
                    BunchExecutionOutcome::NeedsCrossCrateBacktrack {
                        petition,
                        deterministic_diagnostic,
                        downstream_contract_files,
                        total_orbits,
                        total_tokens,
                        algedonic_alerts,
                    } => {
                        agg_orbits += total_orbits;
                        agg_tokens += total_tokens;
                        agg_alerts.extend(algedonic_alerts);
                        for (hp, hb) in &skeleton.head_files {
                            all_head_files
                                .entry(hp.clone())
                                .or_insert_with(|| hb.clone());
                        }
                        pending_backtracks.push((
                            pkg_meta,
                            pkg_req,
                            petition,
                            deterministic_diagnostic,
                            downstream_contract_files,
                        ));
                    }
                    BunchExecutionOutcome::FailedStagedSps {
                        bunch,
                        particles,
                        total_orbits,
                        total_tokens,
                        algedonic_alerts,
                    } => {
                        agg_orbits += total_orbits;
                        agg_tokens += total_tokens;
                        agg_alerts.extend(algedonic_alerts);
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, &master_wt)
                            .await;
                        return self
                            .finalize_failed_super_bunch(
                                &req,
                                run_id,
                                &completed_stages,
                                &stage_order,
                                &level_staged,
                                Some((bunch, particles)),
                                agg_orbits,
                                agg_tokens,
                                agg_alerts,
                            )
                            .await;
                    }
                    BunchExecutionOutcome::FinishedRun(_) => {
                        unreachable!("wavefront mode never emits single-bunch FinishedRun")
                    }
                }
            }

            // 3. Process any `D19` Cross-Crate `System 4` Backtrack petitions (`<= max_wavefront_backtracks`),
            //    keeping healthy sibling bunches in `level_staged` 100% intact!
            for (pkg_meta, pkg_req, petition, det_diag, downstream_contracts) in pending_backtracks
            {
                let ruling_opt = if wavefront_backtracks_used
                    < self.config.vsm.max_wavefront_backtracks
                {
                    self.handle_cross_crate_backtrack(
                        run_id,
                        &effective_root,
                        &super_shared_target_dir,
                        &req.task,
                        &reaction_plan,
                        &petition,
                        &det_diag,
                        &downstream_contracts,
                        super_it_context.as_deref(),
                        &mut completed_stages,
                        &mut super_overlay,
                        &mut wavefront_backtracks_used,
                        &mut agg_orbits,
                        &mut agg_tokens,
                        &mut agg_alerts,
                    )
                    .await?
                } else {
                    Some(
                        "Cross-crate System 4 backtrack budget exhausted; adapt downstream crate strictly to existing upstream public signatures."
                            .to_string(),
                    )
                };

                // Re-run ONLY the petitioning downstream crate against updated `super_overlay`!
                let retry_bunch_id = Uuid::new_v4();
                let mut retry_wt = self
                    .sandbox
                    .prepare_bunch_worktrees(&effective_root, run_id, retry_bunch_id)
                    .await?;
                retry_wt.shared_target_dir = super_shared_target_dir.clone();
                apply_super_overlay_to_bunch_worktrees(&retry_wt, &super_overlay)?;

                let mut retry_skel = self
                    .sandbox
                    .index_workspace(
                        &retry_wt.matter_dir,
                        &pkg_req.task,
                        Some(&pkg_meta.name),
                        &pkg_req.focus_paths,
                    )
                    .await?;
                retry_skel.workspace_root = effective_root.clone();
                let retry_scope = SandboxPackageScope::from_skeleton(&retry_skel);
                self.emit(HadronEvent::BunchWavefrontAssigned {
                    run_id,
                    bunch_id: retry_bunch_id,
                    package_name: pkg_meta.name.clone(),
                    target_kind: retry_skel.target_kind.clone(),
                    wavefront_idx: wf.wavefront_idx,
                    total_wavefronts,
                });

                let refreshed_up_skeletons = render_upstream_delta_skeletons(
                    self.sandbox.as_ref(),
                    &completed_stages,
                    &stage_order,
                );
                let retry_res = self
                    .run_rings_inner(
                        pkg_req,
                        run_id,
                        retry_bunch_id,
                        retry_wt.clone(),
                        retry_skel,
                        retry_scope,
                        reaction_plan.clone(),
                        0,
                        Some(WavefrontBunchContext {
                            package_name: pkg_meta.name.clone(),
                            wavefront_idx: wf.wavefront_idx,
                            upstream_packages: stage_order.clone(),
                            upstream_delta_skeletons: refreshed_up_skeletons,
                            shared_permits: shared_permits.clone(),
                            allow_cross_crate_backtrack: false,
                            initial_s4_ruling: ruling_opt,
                        }),
                    )
                    .await;
                let _ = self
                    .sandbox
                    .cleanup_bunch_worktrees(&effective_root, &retry_wt)
                    .await;

                match retry_res? {
                    BunchExecutionOutcome::StagedSps(stage) => {
                        agg_orbits += stage.total_orbits;
                        agg_tokens += stage.total_tokens;
                        agg_alerts.extend(stage.algedonic_alerts.iter().cloned());
                        level_staged.push(*stage);
                    }
                    BunchExecutionOutcome::FailedStagedSps {
                        bunch,
                        particles,
                        total_orbits,
                        total_tokens,
                        algedonic_alerts,
                    } => {
                        agg_orbits += total_orbits;
                        agg_tokens += total_tokens;
                        agg_alerts.extend(algedonic_alerts);
                        let _ = self
                            .sandbox
                            .cleanup_bunch_worktrees(&effective_root, &master_wt)
                            .await;
                        return self
                            .finalize_failed_super_bunch(
                                &req,
                                run_id,
                                &completed_stages,
                                &stage_order,
                                &level_staged,
                                Some((bunch, particles)),
                                agg_orbits,
                                agg_tokens,
                                agg_alerts,
                            )
                            .await;
                    }
                    _ => unreachable!("retry has allow_cross_crate_backtrack = false"),
                }
            }

            // 4. Promote all `Wavefront k` verified deltas into `super_overlay` & `completed_stages`!
            level_staged.sort_by(|a, b| a.package_name.cmp(&b.package_name));
            for stage in level_staged {
                for (rel, bytes) in &stage.delta_files {
                    super_overlay.insert(rel.clone(), bytes.clone());
                }
                if !stage_order.contains(&stage.package_name) {
                    stage_order.push(stage.package_name.clone());
                }
                completed_stages.insert(stage.package_name.clone(), stage);
            }

            // Intermediate workspace compilation check before launching `Wavefront k + 1`:
            if wf.wavefront_idx + 1 < total_wavefronts && req.target_ring == RingKind::Lhc {
                write_overlay_bytes_to_dir(&master_wt.collider_dir, &super_overlay, true)?;
                let ws_scope = SandboxPackageScope {
                    target_package: None,
                    crate_rel_dir: PathBuf::new(),
                    language: wf
                        .packages
                        .first()
                        .map(|p| p.language)
                        .unwrap_or(crate::model::LanguageKind::Rust),
                    target_kind: crate::wavefront::CrateTargetKind::default(),
                    is_brownfield: !all_head_files.is_empty(),
                    is_multi_crate_workspace: true,
                    head_files: all_head_files.clone(),
                };
                let ws_gate = self
                    .sandbox
                    .verify_workspace_gate(
                        &master_wt.collider_dir,
                        &super_shared_target_dir,
                        &ws_scope,
                    )
                    .await?;
                if !ws_gate.compiled {
                    let msg = format!(
                        "Intermediate workspace gate failed after Wavefront {} (errors={})",
                        wf.wavefront_idx, ws_gate.error_count
                    );
                    agg_alerts.push(msg.clone());
                    self.emit(HadronEvent::AlgedonicAlert {
                        run_id,
                        severity: "pain".to_string(),
                        message: msg,
                    });
                }
            }

            let inter_snap = build_multi_bunch_snapshot(
                &req,
                run_id,
                &format!("circulating_wf_{}", wf.wavefront_idx),
                &completed_stages,
                &stage_order,
                self.config.vsm.max_concurrent_permits,
                self.config.vsm.initial_diff_line_cap,
                agg_tokens,
                None,
                &agg_alerts,
            );
            let _ = save_run_snapshot(&self.config.data_dir, &inter_snap);
        }

        // -------------------------------------------------------------------
        // UNIFIED SUPER-LHC GATE (Cross-Crate Clippy, Multi-Package Detector & Atomic Extraction)
        // -------------------------------------------------------------------
        write_overlay_bytes_to_dir(&master_wt.collider_dir, &super_overlay, true)?;

        let mut all_touched_paths: Vec<PathBuf> = Vec::new();
        let mut combined_contracts: BTreeMap<PathBuf, String> = BTreeMap::new();
        for pkg_name in &stage_order {
            if let Some(stage) = completed_stages.get(pkg_name) {
                for tp in &stage.touched_paths {
                    if !all_touched_paths.contains(tp) {
                        all_touched_paths.push(tp.clone());
                    }
                }
                for (cp, cb) in &stage.contract_files {
                    combined_contracts.insert(cp.clone(), cb.clone());
                }
            }
        }

        let (final_ring, final_e, extracted) = if req.target_ring != RingKind::Lhc {
            let e = completed_stages
                .values()
                .flat_map(|s| s.particles.iter())
                .rfind(|p| !p.is_fissioned())
                .map(|p| p.energy)
                .unwrap_or(EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 1.0,
                    coherence: 0.85,
                });
            (req.target_ring, e, true)
        } else {
            for pkg_name in &stage_order {
                if let Some(stage) = completed_stages.get_mut(pkg_name) {
                    self.emit(HadronEvent::RingTransition {
                        run_id,
                        bunch_id: stage.bunch.id,
                        from: RingKind::Sps,
                        to: RingKind::Lhc,
                    });
                    stage.bunch.current_ring = RingKind::Lhc;
                }
            }

            let rep_particle_id = stage_order
                .first()
                .and_then(|n| completed_stages.get(n))
                .map(|s| s.bunch.contract_particle_id)
                .unwrap_or_else(Uuid::new_v4);

            let col = self
                .sandbox
                .verify_super_lhc_workspace(
                    &master_wt.collider_dir,
                    &super_shared_target_dir,
                    &all_touched_paths,
                    &all_head_files,
                )
                .await?;
            self.emit_collimator_event(
                run_id,
                rep_particle_id,
                "collider::super_lhc",
                Polarity::Neutral,
                RingKind::Lhc,
                &col,
            );

            let det = if col.compiled && col.ast_audit.betrayals.is_empty() {
                let d = self
                    .sandbox
                    .run_multi_package_detector(
                        &master_wt.collider_dir,
                        &super_shared_target_dir,
                        &stage_order,
                        RingKind::Lhc,
                    )
                    .await?;
                self.emit_detector_event(run_id, None, RingKind::Lhc, &d);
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

            let coherence = if kinetic >= 1.0
                && luminosity >= self.config.rings.sps.min_luminosity
                && col.ast_audit.betrayals.is_empty()
            {
                let critic_binding = reaction_plan.select_role_binding(
                    ModelRole::CoherenceCritic,
                    false,
                    false,
                    false,
                );
                let critic_tier = critic_binding.tier;
                let critic_model = critic_binding.model_id.clone();
                let verdict = self
                    .llm
                    .evaluate_coherence(&CoherenceRequest {
                        model_id: critic_model.clone(),
                        pool_name: critic_binding.pool_name.clone(),
                        max_output_tokens_override: critic_binding.max_output_tokens,
                        reasoning_effort: critic_binding.reasoning_effort.clone(),
                        task_goal: req.task.clone(),
                        contract_files: combined_contracts,
                        final_diff_summary: format!(
                            "Super-LHC workspace compiled cleanly across packages {:?}, {} collision tests passed, 0 S3* betrayals",
                            stage_order, det.passed_tests
                        ),
                        l5_it_context: super_it_context.clone(),
                    })
                    .await?;
                agg_tokens += u64::from(verdict.tokens_used);
                self.emit(HadronEvent::RfImpulseCompleted {
                    run_id,
                    ring: RingKind::Lhc,
                    role: ModelRole::CoherenceCritic,
                    particle_id: Some(rep_particle_id),
                    module_name: "critic::super_lhc".to_string(),
                    polarity: Polarity::Neutral,
                    model_id: critic_model,
                    element_tier: critic_tier,
                    coulomb_ignited: false,
                    pool_name: critic_binding.pool_name,
                    locality: Some(critic_binding.locality),
                    active_num_loops: critic_binding.active_num_loops,
                    active_reasoning_effort: critic_binding.reasoning_effort,
                    reasoning_chars: 0,
                    tokens_used: verdict.tokens_used,
                });
                verdict.coherence_score
            } else {
                0.0
            };

            let e = EnergyVector {
                kinetic,
                focus,
                luminosity,
                coherence,
            };
            let comp = e.composite(RingKind::Lhc);
            let ok = coherence >= self.config.rings.lhc.min_coherence
                && comp >= self.config.rings.lhc.min_composite;
            (RingKind::Lhc, e, ok)
        };

        for stage in completed_stages.values_mut() {
            stage.bunch.current_ring = final_ring;
            for p in &mut stage.particles {
                if p.is_fissioned() {
                    continue;
                }
                p.energy = final_e;
                p.status = if extracted {
                    ParticleStatus::Extracted
                } else {
                    ParticleStatus::Apoptosed {
                        ring: final_ring,
                        reason: DumpReason::MaxOrbitsExceeded {
                            max_orbits: self.config.rings.lhc.max_orbits,
                        },
                    }
                };
            }
        }

        let extracted_diff = if extracted {
            if let Ok(Some(vault)) =
                TrajectoryVault::open_if_enabled(&self.config, run_id, &effective_root)
            {
                for stage in completed_stages.values() {
                    mark_extracted_particles_in_vault(
                        &vault,
                        run_id,
                        &master_wt.collider_dir,
                        &stage.particles,
                    );
                }
            }
            Some(
                self.sandbox
                    .extract_verified_diff(
                        &effective_root,
                        &master_wt.collider_dir,
                        run_id,
                        req.apply_on_extract,
                    )
                    .await?,
            )
        } else {
            None
        };
        let _ = self
            .sandbox
            .cleanup_bunch_worktrees(&effective_root, &master_wt)
            .await;

        if extracted {
            let distinct_langs: HashSet<LanguageKind> = completed_stages
                .values()
                .map(|s| s.skeleton.language)
                .collect();
            let super_lang_tag = if distinct_langs.len() >= 2 {
                "lang:polyglot".to_string()
            } else {
                distinct_langs
                    .iter()
                    .next()
                    .map(|l| format!("lang:{}", l.as_str()))
                    .unwrap_or_else(|| "lang:rust".to_string())
            };
            if let Ok(schema_id) = self
                .memory
                .create_schema(CreateSchemaRequest {
                    content: format!(
                        "[{super_lang_tag}] Super-LHC Architectural Schema: Verified multi-bunch wavefront contract across packages {:?} satisfying `{}` with 0 S3* betrayals.",
                        stage_order,
                        truncate_for_cortex(&req.task, 180)
                    ),
                    tags: vec![
                        "hadron:schema".to_string(),
                        "skill".to_string(),
                        super_lang_tag,
                    ],
                    source_ids: Vec::new(),
                    salience: None,
                })
                .await
            {
                self.emit(HadronEvent::CerebroActivity {
                    run_id,
                    op: "create_schema".to_string(),
                    scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
                    count: stage_order.len(),
                    has_champion: true,
                    detail: format!("Distilled Super-LHC schema -> {schema_id}"),
                });
                self.emit(HadronEvent::CognitiveTelemetry {
                    run_id,
                    l5_it_tokens: 0,
                    l5_pt_tokens: 0,
                    schemas_matched: 0,
                    schemas_minted: 1,
                    apical_active: false,
                    btsp_plateau: false,
                    rpe_alert: false,
                    jepa_surprise_z: None,
                    jepa_steps: None,
                    cerebellum_steps: None,
                    maturity_gamma: None,
                    btsp_total: None,
                    rpe_total: None,
                    micro_dream: false,
                    detail: format!("Super-LHC schema {schema_id}"),
                });
            }
            if self.config.cerebro.auto_micro_dream {
                self.run_post_extraction_micro_dream(run_id).await;
            }
        }
        self.emit_cortex_stats_telemetry(run_id, extracted && self.config.cerebro.auto_micro_dream)
            .await;

        let branch_label = extracted.then(|| format!("hadron/{run_id}"));
        let final_composite = final_e.composite(final_ring);
        let snapshot = build_multi_bunch_snapshot(
            &req,
            run_id,
            if extracted { "extracted" } else { "apoptosed" },
            &completed_stages,
            &stage_order,
            self.config.vsm.max_concurrent_permits,
            self.config.vsm.initial_diff_line_cap,
            agg_tokens,
            branch_label.clone(),
            &agg_alerts,
        );
        save_run_snapshot(&self.config.data_dir, &snapshot)?;

        let final_particles: Vec<crate::model::HudParticleFinal> = snapshot
            .particles
            .iter()
            .filter(|p| !p.is_fissioned())
            .map(|p| {
                let ring_for_comp = if p.polarity == Polarity::Neutral {
                    RingKind::Linac
                } else {
                    final_ring
                };
                crate::model::HudParticleFinal {
                    particle_id: p.id,
                    energy: p.energy,
                    composite: p.energy.composite(ring_for_comp),
                    morphogens: p.morphogens,
                    max_file_loc: p.max_single_file_loc,
                    loc: p.max_single_file_loc,
                }
            })
            .collect();

        self.emit(HadronEvent::RunCompleted {
            run_id,
            extracted,
            branch_or_patch: branch_label,
            total_orbits: agg_orbits,
            total_tokens: agg_tokens,
            final_energy: Some(final_e),
            final_particles,
        });
        if let Ok(mut guard) = self.active_flight.lock() {
            *guard = None;
        }

        Ok(RunReport {
            run_id,
            extracted,
            final_ring,
            final_energy: final_e,
            final_composite,
            total_orbits: agg_orbits,
            total_tokens_used: agg_tokens,
            extracted_diff,
            snapshot,
        })
    }

    /// Arbitrates a downstream crate's cross-crate `System 4` upstream amendment petition (`D19`
    /// Section 3), enforcing strict `S3*` additive signature monotonicity (`verify_additive_monotonicity`)
    /// so healthy sibling bunches in `Wavefront k` are never invalidated.
    #[allow(clippy::too_many_arguments)]
    async fn handle_cross_crate_backtrack(
        &self,
        run_id: Uuid,
        effective_root: &Path,
        super_shared_target_dir: &Path,
        task_goal: &str,
        reaction_plan: &ResolvedReactionPlan,
        petition: &CrossCrateAmendmentPetition,
        deterministic_diagnostic: &str,
        downstream_contract_files: &BTreeMap<PathBuf, String>,
        l5_it_context: Option<&str>,
        completed_stages: &mut BTreeMap<String, StagedBunchArtifact>,
        super_overlay: &mut BTreeMap<PathBuf, Vec<u8>>,
        wavefront_backtracks_used: &mut u32,
        agg_orbits: &mut u32,
        agg_tokens: &mut u64,
        agg_alerts: &mut Vec<String>,
    ) -> Result<Option<String>> {
        let Some(up_stage) = completed_stages.get(&petition.upstream_package) else {
            return Ok(Some(format!(
                "Upstream package `{}` is not in an earlier completed wavefront; adapt downstream crate strictly to existing imports.",
                petition.upstream_package
            )));
        };
        let up_crate_rel_dir = up_stage.skeleton.crate_rel_dir.clone();
        let up_contracts_snapshot = up_stage.contract_files.clone();
        let up_contract_pid = up_stage.bunch.contract_particle_id;

        let s4_binding =
            reaction_plan.select_role_binding(ModelRole::System4Architect, false, false, false);
        let s4_tier = s4_binding.tier;
        let s4_model = s4_binding.model_id.clone();
        let s4_resp = self
            .llm
            .arbitrate_cross_crate_system4(&CrossCrateSystem4Request {
                model_id: s4_model.clone(),
                pool_name: s4_binding.pool_name.clone(),
                max_output_tokens_override: s4_binding.max_output_tokens,
                reasoning_effort: s4_binding.reasoning_effort.clone(),
                task_goal: task_goal.to_string(),
                upstream_package: petition.upstream_package.clone(),
                upstream_crate_rel_dir: up_crate_rel_dir,
                upstream_contract_files: up_contracts_snapshot,
                downstream_package: petition.from_package.clone(),
                downstream_contract_files: downstream_contract_files.clone(),
                deterministic_diagnostic: deterministic_diagnostic.to_string(),
                petition: petition.clone(),
                l5_it_context: l5_it_context.map(str::to_string),
            })
            .await?;
        *agg_tokens += u64::from(s4_resp.tokens_used);
        self.emit(HadronEvent::RfImpulseCompleted {
            run_id,
            ring: RingKind::Sps,
            role: ModelRole::System4Architect,
            particle_id: Some(up_contract_pid),
            module_name: format!(
                "s4::cross_crate::{}->{}",
                petition.from_package, petition.upstream_package
            ),
            polarity: Polarity::Neutral,
            model_id: s4_model,
            element_tier: s4_tier,
            coulomb_ignited: false,
            pool_name: s4_binding.pool_name,
            locality: Some(s4_binding.locality),
            active_num_loops: s4_binding.active_num_loops,
            active_reasoning_effort: s4_binding.reasoning_effort,
            reasoning_chars: 0,
            tokens_used: s4_resp.tokens_used,
        });

        *wavefront_backtracks_used += 1;

        match s4_resp.verdict {
            CrossCrateSystem4Verdict::RejectPetition { binding_ruling } => Ok(Some(binding_ruling)),
            CrossCrateSystem4Verdict::AmendUpstreamAdditive {
                updated_upstream_contract_files,
                added_symbols,
                rationale,
            } => {
                let up_stage = completed_stages
                    .get(&petition.upstream_package)
                    .expect("checked above");
                let up_src_root = up_stage.skeleton.src_root();
                let up_entry_rel = if up_stage.skeleton.entry_rel_path.as_os_str().is_empty() {
                    default_entry_path_for_lang(up_stage.skeleton.language, &up_src_root)
                } else {
                    up_stage.skeleton.entry_rel_path.clone()
                };
                let up_manifest_rel = if up_stage.skeleton.manifest_rel_path.as_os_str().is_empty()
                {
                    default_manifest_path_for_lang(
                        up_stage.skeleton.language,
                        &up_stage.skeleton.crate_rel_dir,
                    )
                } else {
                    up_stage.skeleton.manifest_rel_path.clone()
                };

                // Allow cross-crate System 4 to additively amend upstream contract files AND newly
                // extracted slice files in `up_stage.touched_paths` under `up_src_root`.
                let mut validation_skel = up_stage.skeleton.clone();
                for tp in &up_stage.touched_paths {
                    if tp.starts_with(&up_src_root) && !validation_skel.focus_files.contains(tp) {
                        validation_skel.focus_files.push(tp.clone());
                    }
                }
                let (_, validated_rs) = match normalize_and_validate_linac_delta(
                    &validation_skel,
                    &up_entry_rel,
                    &up_manifest_rel,
                    None,
                    updated_upstream_contract_files,
                ) {
                    Ok(pair) => pair,
                    Err(e) => {
                        let msg = format!(
                            "Cross-crate System 4 upstream amendment on `{}` rejected by ownership firewall: {e}",
                            petition.upstream_package
                        );
                        agg_alerts.push(msg.clone());
                        self.emit(HadronEvent::AlgedonicAlert {
                            run_id,
                            severity: "pain".to_string(),
                            message: msg,
                        });
                        return Ok(Some(
                            "Upstream contract remains unchanged; adapt downstream crate strictly to existing upstream API."
                                .to_string(),
                        ));
                    }
                };
                if validated_rs.is_empty() {
                    return Ok(Some(
                        "Upstream contract remains unchanged; adapt downstream crate strictly to existing upstream API."
                            .to_string(),
                    ));
                }

                // `S3*` Monotonicity Check #1: verify every pre-existing `pub` item in `super_overlay`
                // (or `up_stage.contract_files`) survives 100% intact in `validated_rs`!
                for f in &validated_rs {
                    let before_opt = super_overlay
                        .get(&f.path)
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .or_else(|| up_stage.contract_files.get(&f.path).cloned());
                    if let Some(before_src) = before_opt
                        && !before_src.trim().is_empty()
                    {
                        let betrayals = self.sandbox.verify_additive_monotonicity(
                            &before_src,
                            &f.content,
                            &f.path,
                        )?;
                        if !betrayals.is_empty() {
                            let msg = format!(
                                "S3* monotonicity guard rejected breaking cross-crate System 4 amendment on `{}` (`{}`): {:?}",
                                petition.upstream_package,
                                f.path.display(),
                                betrayals
                            );
                            agg_alerts.push(msg.clone());
                            self.emit(HadronEvent::AlgedonicAlert {
                                run_id,
                                severity: "pain".to_string(),
                                message: msg,
                            });
                            return Ok(Some(
                                "S3* monotonicity guard blocked breaking upstream edit; adapt downstream crate strictly to existing upstream public signatures."
                                    .to_string(),
                            ));
                        }
                    }
                }

                // Materialize isolated scratch worktree for bounded (`<= 2` Matter orbits) upstream patch + SPS Detector check:
                let mut up_wt = self
                    .sandbox
                    .prepare_bunch_worktrees(effective_root, run_id, Uuid::new_v4())
                    .await?;
                up_wt.shared_target_dir = super_shared_target_dir.to_path_buf();
                apply_super_overlay_to_bunch_worktrees(&up_wt, super_overlay)?;

                let mut candidate_contracts = up_stage.contract_files.clone();
                let mut touched_paths = up_stage.touched_paths.clone();
                for f in &validated_rs {
                    candidate_contracts.insert(f.path.clone(), f.content.clone());
                    if !touched_paths.contains(&f.path) {
                        touched_paths.push(f.path.clone());
                    }
                    write_rel_file(&up_wt.antimatter_dir, &f.path, &f.content)?;
                    let owned_by_matter = up_stage.particles.iter().any(|p| {
                        p.polarity == Polarity::Matter
                            && !p.is_fissioned()
                            && validate_particle_mutation_path(&f.path, &p.owned_paths).is_ok()
                    });
                    if !owned_by_matter || !f.content.contains("todo!") {
                        write_rel_file(&up_wt.matter_dir, &f.path, &f.content)?;
                        write_rel_file(&up_wt.collider_dir, &f.path, &f.content)?;
                    }
                }

                let up_matter_paths = collect_matter_collider_paths(
                    &up_stage.particles,
                    &up_stage.bunch.sub_contracts,
                );
                let up_anti_paths =
                    collect_polarity_paths(&up_stage.particles, Polarity::Antimatter);
                let mut patch_verified = false;
                let mut last_diags: Vec<StructuredDiagnostic> = Vec::new();
                let ruling_banner = format!(
                    "Cross-crate additive System 4 amendment for downstream `{}` (added_symbols={:?}): {}. Implement any newly added items in your owned files while keeping 100% of existing public signatures intact.",
                    petition.from_package, added_symbols, rationale
                );

                for attempt in 0..=2u32 {
                    if attempt > 0 {
                        let matter_binding = reaction_plan.select_role_binding(
                            ModelRole::MatterCoder,
                            false,
                            attempt >= 2 && reaction_plan.topology.has_coulomb_upshift(),
                            false,
                        );
                        let matter_tier = matter_binding.tier;
                        let matter_model = matter_binding.model_id.clone();
                        for mp in up_stage
                            .particles
                            .iter()
                            .filter(|p| p.polarity == Polarity::Matter && !p.is_fissioned())
                        {
                            *agg_orbits += 1;
                            let owned_files =
                                read_existing_files(&up_wt.matter_dir, &mp.owned_paths);
                            let eff_contracts = build_effective_contract_files(
                                mp,
                                &candidate_contracts,
                                &up_stage.bunch.sub_contracts,
                            );
                            let ctx = RfPromptContext {
                                role: ModelRole::MatterCoder,
                                model_id: matter_model.clone(),
                                temperature: matter_binding
                                    .temperature
                                    .unwrap_or(self.config.llm.default_temperature),
                                diff_line_cap: self.config.vsm.initial_diff_line_cap,
                                task_goal: task_goal.to_string(),
                                module_name: mp.module_name.clone(),
                                ring: RingKind::Ps,
                                polarity: Polarity::Matter,
                                contract_files: eff_contracts,
                                owned_files,
                                active_diagnostics: last_diags.clone(),
                                recalled_memories: Vec::new(),
                                morphogens: mp.morphogens,
                                request_mitosis: false,
                                cytokinesis_stem: None,
                                allowed_owned_paths: mp.owned_paths.clone(),
                                mass_ceiling_loc: self.config.morphogens.mass_ceiling_loc,
                                target_package: up_stage.pkg_scope.target_package.clone(),
                                crate_rel_dir: up_stage.skeleton.crate_rel_dir.clone(),
                                language: up_stage.skeleton.language,
                                target_kind: up_stage.skeleton.target_kind.clone(),
                                repo_skeleton_summary: up_stage
                                    .skeleton
                                    .is_brownfield
                                    .then(|| up_stage.skeleton.rendered_summary.clone()),
                                upstream_delta_skeletons: None,
                                focus_files: BTreeMap::new(),
                                s4_binding_ruling: Some(ruling_banner.clone()),
                                pool_name: matter_binding.pool_name.clone(),
                                max_output_tokens_override: matter_binding.max_output_tokens,
                                reasoning_effort: matter_binding.reasoning_effort.clone(),
                                l5_it_context: None,
                                l5_pt_directives: None,
                                extra_body: matter_binding.extra_body.clone(),
                                active_num_loops: matter_binding.active_num_loops,
                                envelope_format: matter_binding.envelope_format,
                                max_think_chars: matter_binding.effective_max_think_chars(),
                                gotcha_reflex: None,
                            };
                            let captured = self.llm.execute_rf_impulse_captured(&ctx).await?;
                            let rf = captured.response;
                            *agg_tokens += u64::from(rf.tokens_used);
                            self.emit(HadronEvent::RfImpulseCompleted {
                                run_id,
                                ring: RingKind::Ps,
                                role: ModelRole::MatterCoder,
                                particle_id: Some(mp.id),
                                module_name: mp.module_name.clone(),
                                polarity: Polarity::Matter,
                                model_id: matter_model.clone(),
                                element_tier: matter_tier,
                                coulomb_ignited: attempt >= 2
                                    && reaction_plan.topology.has_coulomb_upshift(),
                                pool_name: matter_binding.pool_name.clone(),
                                locality: Some(matter_binding.locality),
                                active_num_loops: matter_binding.active_num_loops,
                                active_reasoning_effort: matter_binding.reasoning_effort.clone(),
                                reasoning_chars: captured.reasoning_chars,
                                tokens_used: rf.tokens_used,
                            });
                            let _ = self
                                .sandbox
                                .apply_owned_mutations(
                                    &up_wt.matter_dir,
                                    &mp.owned_paths,
                                    &rf.files,
                                    &rf.delete_files,
                                )
                                .await;
                        }
                    }

                    // `S3*` Monotonicity Check #2: verify `up_wt.matter_dir` preserved every
                    // pre-backtrack `super_overlay` `pub` item across all upstream `src/` files!
                    let mut mono_ok = true;
                    for (rel, old_bytes) in super_overlay.iter() {
                        if rel.starts_with(&up_src_root)
                            && rel.extension().is_some_and(|e| e == "rs")
                        {
                            let before_src = String::from_utf8_lossy(old_bytes);
                            let after_src = std::fs::read_to_string(up_wt.matter_dir.join(rel))
                                .unwrap_or_default();
                            let betrayals = self.sandbox.verify_additive_monotonicity(
                                &before_src,
                                &after_src,
                                rel,
                            )?;
                            if !betrayals.is_empty() {
                                mono_ok = false;
                                last_diags = betrayals
                                    .into_iter()
                                    .map(|b| StructuredDiagnostic {
                                        code: Some("S3_STAR_MONOTONICITY".to_string()),
                                        level: crate::model::DiagnosticLevel::BetrayalViolation,
                                        file: b.file,
                                        line: b.line,
                                        message: b.detail,
                                        rendered_span: String::new(),
                                    })
                                    .collect();
                                break;
                            }
                        }
                    }
                    if !mono_ok {
                        continue;
                    }

                    for f in &validated_rs {
                        let owned_by_matter = up_stage.particles.iter().any(|p| {
                            p.polarity == Polarity::Matter
                                && !p.is_fissioned()
                                && validate_particle_mutation_path(&f.path, &p.owned_paths).is_ok()
                        });
                        if !owned_by_matter {
                            write_rel_file(&up_wt.collider_dir, &f.path, &f.content)?;
                        }
                    }
                    self.sandbox
                        .sync_collider_worktree(&up_wt, &up_matter_paths, &up_anti_paths)
                        .await?;
                    let col = self
                        .sandbox
                        .run_collimator_scoped(
                            &up_wt.collider_dir,
                            super_shared_target_dir,
                            &touched_paths,
                            Polarity::Matter,
                            0,
                            &up_stage.pkg_scope,
                        )
                        .await?;
                    if col.compiled
                        && col.ast_audit.betrayals.is_empty()
                        && col.ast_audit.stub_fn_count == 0
                    {
                        let det = self
                            .sandbox
                            .run_detector_scoped(
                                &up_wt.collider_dir,
                                super_shared_target_dir,
                                RingKind::Sps,
                                &up_stage.pkg_scope,
                            )
                            .await?;
                        if det.passed {
                            patch_verified = true;
                            break;
                        }
                        last_diags = det.diagnostics;
                    } else {
                        last_diags = col.diagnostics;
                    }
                }

                if !patch_verified {
                    let _ = self
                        .sandbox
                        .cleanup_bunch_worktrees(effective_root, &up_wt)
                        .await;
                    let msg = format!(
                        "Cross-crate additive upstream patch on `{}` did not pass SPS within 2 bounded orbits; keeping previous upstream overlay intact",
                        petition.upstream_package
                    );
                    agg_alerts.push(msg.clone());
                    self.emit(HadronEvent::AlgedonicAlert {
                        run_id,
                        severity: "pain".to_string(),
                        message: msg,
                    });
                    return Ok(Some(
                        "Upstream additive patch failed verification; adapt downstream crate strictly to existing upstream public signatures."
                            .to_string(),
                    ));
                }

                let up_src_str = up_stage.skeleton.managed_src_token();
                let up_tests_str = up_stage.skeleton.managed_tests_token();
                let new_up_delta = snapshot_managed_tree_bytes(
                    &up_wt.collider_dir,
                    &[up_src_str.as_str(), up_tests_str.as_str()],
                );
                let _ = self
                    .sandbox
                    .cleanup_bunch_worktrees(effective_root, &up_wt)
                    .await;

                for (rel, bytes) in &new_up_delta {
                    super_overlay.insert(rel.clone(), bytes.clone());
                }
                if let Some(up_mut) = completed_stages.get_mut(&petition.upstream_package) {
                    up_mut.contract_files = candidate_contracts;
                    up_mut.delta_files = new_up_delta;
                    up_mut.touched_paths = touched_paths;
                    up_mut.bunch.contract_epoch += 1;
                    up_mut.bunch.s4_amendments_used += 1;
                }

                self.emit(HadronEvent::CrossCrateBacktrack {
                    run_id,
                    from_package: petition.from_package.clone(),
                    upstream_package: petition.upstream_package.clone(),
                    added_symbols: added_symbols.clone(),
                    summary: rationale.clone(),
                });

                Ok(Some(format!(
                    "Upstream package `{}` additively amended (`added_symbols={:?}`): {}. Consume the newly exported upstream API.",
                    petition.upstream_package, added_symbols, rationale
                )))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn finalize_failed_super_bunch(
        &self,
        req: &RunRequest,
        run_id: Uuid,
        completed_stages: &BTreeMap<String, StagedBunchArtifact>,
        stage_order: &[String],
        current_level_staged: &[StagedBunchArtifact],
        failed_bunch: Option<(Bunch, Vec<Particle>)>,
        agg_orbits: u32,
        agg_tokens: u64,
        agg_alerts: Vec<String>,
    ) -> Result<RunReport> {
        let mut bunches = Vec::new();
        let mut particles = Vec::new();
        for name in stage_order {
            if let Some(s) = completed_stages.get(name) {
                bunches.push(s.bunch.clone());
                particles.extend(s.particles.iter().cloned());
            }
        }
        for s in current_level_staged {
            bunches.push(s.bunch.clone());
            particles.extend(s.particles.iter().cloned());
        }
        let mut final_ring = RingKind::Ps;
        if let Some((b, ps)) = failed_bunch {
            final_ring = b.current_ring;
            bunches.push(b);
            particles.extend(ps);
        }
        let snapshot = RunStateSnapshot {
            run_id,
            task: req.task.clone(),
            workspace_path: req.workspace_path.clone(),
            target_ring: req.target_ring,
            reaction: req.reaction.clone(),
            status: "apoptosed".to_string(),
            bunches,
            particles,
            pid_output: 0.0,
            active_permits: self.config.vsm.max_concurrent_permits,
            current_diff_cap: self.config.vsm.initial_diff_line_cap,
            total_tokens_used: agg_tokens,
            extracted_branch: None,
            algedonic_alerts: agg_alerts,
            updated_at: Utc::now(),
        };
        save_run_snapshot(&self.config.data_dir, &snapshot)?;

        self.emit(HadronEvent::RunCompleted {
            run_id,
            extracted: false,
            branch_or_patch: None,
            total_orbits: agg_orbits,
            total_tokens: agg_tokens,
            final_energy: None,
            final_particles: Vec::new(),
        });
        if let Ok(mut guard) = self.active_flight.lock() {
            *guard = None;
        }

        Ok(RunReport {
            run_id,
            extracted: false,
            final_ring,
            final_energy: EnergyVector::default(),
            final_composite: 0.0,
            total_orbits: agg_orbits,
            total_tokens_used: agg_tokens,
            extracted_diff: None,
            snapshot,
        })
    }

    async fn open_bunch_cortex_session(
        &self,
        run_id: Uuid,
        bunch_id: Uuid,
        task: &str,
        skeleton: &RepoSkeleton,
        reaction_name: &str,
    ) -> BunchCortexSession {
        let pkg_label = if skeleton.target_package.is_empty() {
            "root".to_string()
        } else {
            skeleton.target_package.clone()
        };
        let lang_tag = format!("lang:{}", skeleton.language.as_str());
        let boot_query = format!("[{lang_tag}] {pkg_label} {task}");
        let boot = self
            .memory
            .bootstrap_l5(&boot_query, HADRON_CORTEX_AGENT_ID)
            .await
            .unwrap_or_default();
        let schemas = self
            .memory
            .find_matching_schemas(SchemaQuery {
                tags: vec![lang_tag.clone(), "lang:polyglot".to_string()],
                concepts: vec![pkg_label.clone()],
                target_language: Some(skeleton.language),
                limit: 3,
            })
            .await
            .unwrap_or_default();

        let mut it_parts: Vec<String> = Vec::new();
        if !boot.it_context_block.trim().is_empty() {
            it_parts.push(boot.it_context_block.trim().to_string());
        }
        if !schemas.is_empty() {
            let mut schema_md = String::from("### Matching Architectural Schemas\n");
            for s in &schemas {
                schema_md.push_str(&format!("- [id=`{}`] {}\n", s.id, s.content));
            }
            it_parts.push(schema_md.trim_end().to_string());
        }
        let l5_it_context = (!it_parts.is_empty()).then(|| it_parts.join("\n\n"));
        let pt_filtered = boot.pt_directives_for_language(skeleton.language);
        let l5_pt_directives = (!pt_filtered.trim().is_empty()).then_some(pt_filtered);

        let stats = self.memory.cortex_stats().await.ok();
        self.emit(HadronEvent::CerebroActivity {
            run_id,
            op: "bootstrap_l5".to_string(),
            scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
            count: boot.it_ids.len() + boot.pt_ids.len() + schemas.len(),
            has_champion: !schemas.is_empty() || boot.apical_active,
            detail: format!(
                "L5 primed [{}] (IT={}t, PT={}t, schemas={}, apical={})",
                lang_tag,
                boot.it_tokens,
                boot.pt_tokens,
                schemas.len(),
                boot.apical_active
            ),
        });
        self.emit(HadronEvent::CognitiveTelemetry {
            run_id,
            l5_it_tokens: boot.it_tokens,
            l5_pt_tokens: boot.pt_tokens,
            schemas_matched: schemas.len(),
            schemas_minted: 0,
            apical_active: boot.apical_active,
            btsp_plateau: false,
            rpe_alert: false,
            jepa_surprise_z: None,
            jepa_steps: stats.as_ref().map(|s| s.associative_steps()),
            cerebellum_steps: stats.as_ref().map(|s| s.cerebellum_steps()),
            maturity_gamma: stats.as_ref().map(|s| s.maturity_gamma),
            btsp_total: stats.as_ref().map(|s| s.btsp_memories),
            rpe_total: stats.as_ref().map(|s| s.rpe_alerts),
            micro_dream: false,
            detail: format!("bootstrap_l5 [{lang_tag}]"),
        });

        let episode_id = self
            .memory
            .episode_start(
                &format!("Hadron bunch {bunch_id} [{lang_tag}] ({pkg_label})"),
                HADRON_CORTEX_AGENT_ID,
            )
            .await
            .unwrap_or_default();

        let mut boot_injected_ids: std::collections::BTreeSet<String> = boot
            .pt_ids
            .iter()
            .chain(boot.it_ids.iter())
            .chain(schemas.iter().map(|s| &s.id))
            .cloned()
            .collect();
        boot_injected_ids.retain(|id| !id.trim().is_empty());

        let mut session = BunchCortexSession {
            bunch_id,
            run_id,
            lang_tag: lang_tag.clone(),
            pkg_label: pkg_label.clone(),
            episode_id,
            l5_it_context,
            l5_pt_directives,
            boot_injected_ids,
            last_step_mem_id: None,
            step_mem_ids: Vec::new(),
            contract_mem_id: None,
        };

        let _ = self
            .record_cortex_episode_step(
                "RFQ bunch anchor initialized",
                format!(
                    "[{lang_tag}] RFQ Bunch Anchor (`{pkg_label}`, reaction=`{reaction_name}`, brownfield={}): {}",
                    skeleton.is_brownfield,
                    truncate_for_cortex(task, 220)
                ),
                CerebroMemoryType::Episodic,
                vec!["ring:linac".to_string(), "hadron:rfq".to_string()],
                None,
                &mut session,
            )
            .await;

        session
    }

    async fn build_super_bunch_it_context(&self, task: &str) -> Option<String> {
        let boot = self
            .memory
            .bootstrap_l5(&format!("[lang:polyglot] {task}"), HADRON_CORTEX_AGENT_ID)
            .await
            .unwrap_or_default();
        let schemas = self
            .memory
            .find_matching_schemas(SchemaQuery {
                tags: vec!["lang:polyglot".to_string(), "hadron:schema".to_string()],
                concepts: Vec::new(),
                target_language: None,
                limit: 3,
            })
            .await
            .unwrap_or_default();
        let mut parts = Vec::new();
        if !boot.it_context_block.trim().is_empty() {
            parts.push(boot.it_context_block.trim().to_string());
        }
        if !schemas.is_empty() {
            let mut s_md = String::from("### Matching Architectural Schemas\n");
            for s in &schemas {
                s_md.push_str(&format!("- [id=`{}`] {}\n", s.id, s.content));
            }
            parts.push(s_md.trim_end().to_string());
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    async fn record_cortex_episode_step(
        &self,
        step_desc: &str,
        content: String,
        memory_type: CerebroMemoryType,
        mut extra_tags: Vec<String>,
        link_type: Option<(&str, f32)>,
        cortex: &mut BunchCortexSession,
    ) -> Option<RememberOutcome> {
        if !extra_tags.contains(&cortex.lang_tag) {
            extra_tags.push(cortex.lang_tag.clone());
        }
        let bunch_tag = format!("bunch:{}", cortex.bunch_id);
        if !extra_tags.contains(&bunch_tag) {
            extra_tags.push(bunch_tag);
        }
        if !extra_tags.iter().any(|t| t == "hadron:episode") {
            extra_tags.push("hadron:episode".to_string());
        }

        let link_to_ids: Vec<String> = cortex.last_step_mem_id.iter().cloned().collect();
        let outcome = self
            .memory
            .remember_with_outcome(RememberRequest {
                content,
                memory_type,
                salience: None,
                tags: extra_tags,
                scope: MemoryScope::shared_cortex(),
                link_to_ids,
            })
            .await
            .ok()?;

        if let (Some(prev_id), Some((ltype, weight))) = (&cortex.last_step_mem_id, link_type)
            && prev_id != &outcome.id
        {
            let _ = self
                .memory
                .associate_memories(prev_id, &outcome.id, ltype, weight, HADRON_CORTEX_AGENT_ID)
                .await;
        }
        if !cortex.episode_id.is_empty() {
            let _ = self
                .memory
                .episode_add_step(
                    &cortex.episode_id,
                    step_desc,
                    Some(&outcome.id),
                    HADRON_CORTEX_AGENT_ID,
                )
                .await;
        }
        if outcome.btsp_plateau || outcome.jepa_surprise_z.is_some() {
            if outcome.btsp_plateau {
                self.emit(HadronEvent::CerebroActivity {
                    run_id: cortex.run_id,
                    op: "btsp_plateau".to_string(),
                    scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
                    count: 1,
                    has_champion: false,
                    detail: format!(
                        "[BTSP ★] One-shot LongTerm plateau (z={:.2}): {step_desc}",
                        outcome.jepa_surprise_z.unwrap_or(0.0)
                    ),
                });
            }
            self.emit(HadronEvent::CognitiveTelemetry {
                run_id: cortex.run_id,
                l5_it_tokens: 0,
                l5_pt_tokens: 0,
                schemas_matched: 0,
                schemas_minted: 0,
                apical_active: false,
                btsp_plateau: outcome.btsp_plateau,
                rpe_alert: false,
                jepa_surprise_z: outcome.jepa_surprise_z,
                jepa_steps: None,
                cerebellum_steps: None,
                maturity_gamma: None,
                btsp_total: None,
                rpe_total: None,
                micro_dream: false,
                detail: step_desc.to_string(),
            });
        }
        cortex.last_step_mem_id = Some(outcome.id.clone());
        cortex.step_mem_ids.push(outcome.id.clone());
        Some(outcome)
    }

    async fn distill_bunch_schema(
        &self,
        cortex: &mut BunchCortexSession,
        bunch: &Bunch,
        task: &str,
    ) {
        let mut sources: Vec<String> = Vec::new();
        if let Some(cid) = &cortex.contract_mem_id {
            sources.push(cid.clone());
        }
        for sid in cortex.step_mem_ids.iter().rev().take(3) {
            if !sources.contains(sid) {
                sources.push(sid.clone());
            }
        }
        if let Ok(schema_id) = self
            .memory
            .create_schema(CreateSchemaRequest {
                content: format!(
                    "[{}] Architectural Schema (`{}`): Verified contract `{}` across {:?} satisfying `{}` with 0 S3* betrayals and 100% collision luminosity.",
                    cortex.lang_tag,
                    cortex.pkg_label,
                    bunch.goal_summary,
                    bunch.contract_paths,
                    truncate_for_cortex(task, 160)
                ),
                tags: vec![
                    "hadron:schema".to_string(),
                    "skill".to_string(),
                    cortex.lang_tag.clone(),
                ],
                source_ids: sources,
                salience: None,
            })
            .await
        {
            if let Some(prev_id) = &cortex.last_step_mem_id {
                let _ = self
                    .memory
                    .associate_memories(
                        prev_id,
                        &schema_id,
                        "derived_from",
                        0.85,
                        HADRON_CORTEX_AGENT_ID,
                    )
                    .await;
            }
            if !cortex.episode_id.is_empty() {
                let _ = self
                    .memory
                    .episode_add_step(
                        &cortex.episode_id,
                        "Distilled LHC Schematic architectural invariant",
                        Some(&schema_id),
                        HADRON_CORTEX_AGENT_ID,
                    )
                    .await;
            }
            cortex.last_step_mem_id = Some(schema_id.clone());
            cortex.step_mem_ids.push(schema_id.clone());
            self.emit(HadronEvent::CerebroActivity {
                run_id: cortex.run_id,
                op: "create_schema".to_string(),
                scope_label: format!("shared ({HADRON_CORTEX_AGENT_ID})"),
                count: 1,
                has_champion: true,
                detail: format!(
                    "Distilled [{}] Schematic invariant -> {schema_id}",
                    cortex.lang_tag
                ),
            });
            self.emit(HadronEvent::CognitiveTelemetry {
                run_id: cortex.run_id,
                l5_it_tokens: 0,
                l5_pt_tokens: 0,
                schemas_matched: 0,
                schemas_minted: 1,
                apical_active: false,
                btsp_plateau: false,
                rpe_alert: false,
                jepa_surprise_z: None,
                jepa_steps: None,
                cerebellum_steps: None,
                maturity_gamma: None,
                btsp_total: None,
                rpe_total: None,
                micro_dream: false,
                detail: format!("create_schema {schema_id}"),
            });
        }
    }

    async fn close_bunch_cortex_session(&self, cortex: &BunchCortexSession, extracted: bool) {
        if !cortex.episode_id.is_empty() {
            let summary = format!(
                "[{}] Bunch `{}` completed (extracted={extracted}, steps={})",
                cortex.lang_tag,
                cortex.pkg_label,
                cortex.step_mem_ids.len()
            );
            let _ = self
                .memory
                .episode_end(&cortex.episode_id, Some(&summary), HADRON_CORTEX_AGENT_ID)
                .await;
        }
    }

    async fn run_post_extraction_micro_dream(&self, run_id: Uuid) {
        if let Ok(dream) = self
            .memory
            .trigger_dream_with_budget(Some(HADRON_DREAM_AGENT_ID), 0)
            .await
        {
            self.emit(HadronEvent::CerebroActivity {
                run_id,
                op: "micro_dream".to_string(),
                scope_label: format!("shared ({HADRON_DREAM_AGENT_ID})"),
                count: dream.consolidated_count,
                has_champion: dream.jepa_steps > 0,
                detail: format!(
                    "$0 micro-dream consolidated={} jepa_steps={} pairs={} cereb_steps={}",
                    dream.consolidated_count,
                    dream.jepa_steps,
                    dream.jepa_pairs_trained,
                    dream.cerebellum_steps
                ),
            });
        }
    }

    async fn emit_cortex_stats_telemetry(&self, run_id: Uuid, micro_dream_ran: bool) {
        if let Ok(stats) = self.memory.cortex_stats().await
            && (micro_dream_ran
                || stats.associative_steps() > 0
                || stats.cerebellum_steps() > 0
                || stats.btsp_memories > 0
                || stats.rpe_alerts > 0)
        {
            self.emit(HadronEvent::CognitiveTelemetry {
                run_id,
                l5_it_tokens: 0,
                l5_pt_tokens: 0,
                schemas_matched: 0,
                schemas_minted: 0,
                apical_active: false,
                btsp_plateau: false,
                rpe_alert: false,
                jepa_surprise_z: None,
                jepa_steps: Some(stats.associative_steps()),
                cerebellum_steps: Some(stats.cerebellum_steps()),
                maturity_gamma: Some(stats.maturity_gamma),
                btsp_total: Some(stats.btsp_memories),
                rpe_total: Some(stats.rpe_alerts),
                micro_dream: micro_dream_ran,
                detail: "final_cortex_stats".to_string(),
            });
        } else if micro_dream_ran {
            self.emit(HadronEvent::CognitiveTelemetry {
                run_id,
                l5_it_tokens: 0,
                l5_pt_tokens: 0,
                schemas_matched: 0,
                schemas_minted: 0,
                apical_active: false,
                btsp_plateau: false,
                rpe_alert: false,
                jepa_surprise_z: None,
                jepa_steps: None,
                cerebellum_steps: None,
                maturity_gamma: None,
                btsp_total: None,
                rpe_total: None,
                micro_dream: true,
                detail: "micro_dream_completed".to_string(),
            });
        }
    }
}

struct SingleBunchBoot {
    single_req: RunRequest,
    worktrees: BunchWorktrees,
    skeleton: RepoSkeleton,
    pkg_scope: SandboxPackageScope,
    effective_ws_root: PathBuf,
    reaction_plan: ResolvedReactionPlan,
    initial_tokens: u64,
}

struct MultiBunchBoot {
    dag: WorkspaceDag,
    super_plan: SuperBunchPlan,
    reaction_plan: ResolvedReactionPlan,
    planner_tokens: u64,
}

enum BootOutcome {
    SingleBunch(Box<SingleBunchBoot>),
    MultiBunch(Box<MultiBunchBoot>),
}

struct WavefrontBunchContext {
    package_name: String,
    wavefront_idx: usize,
    upstream_packages: Vec<String>,
    upstream_delta_skeletons: Option<String>,
    shared_permits: Arc<tokio::sync::Semaphore>,
    allow_cross_crate_backtrack: bool,
    initial_s4_ruling: Option<String>,
}

struct StagedBunchArtifact {
    package_name: String,
    #[allow(dead_code)]
    wavefront_idx: usize,
    bunch: Bunch,
    particles: Vec<Particle>,
    skeleton: RepoSkeleton,
    pkg_scope: SandboxPackageScope,
    contract_files: BTreeMap<PathBuf, String>,
    delta_files: BTreeMap<PathBuf, Vec<u8>>,
    touched_paths: Vec<PathBuf>,
    total_orbits: u32,
    total_tokens: u64,
    algedonic_alerts: Vec<String>,
}

enum BunchExecutionOutcome {
    FinishedRun(RunReport),
    StagedSps(Box<StagedBunchArtifact>),
    FailedStagedSps {
        bunch: Bunch,
        particles: Vec<Particle>,
        total_orbits: u32,
        total_tokens: u64,
        algedonic_alerts: Vec<String>,
    },
    NeedsCrossCrateBacktrack {
        petition: CrossCrateAmendmentPetition,
        deterministic_diagnostic: String,
        downstream_contract_files: BTreeMap<PathBuf, String>,
        total_orbits: u32,
        total_tokens: u64,
        algedonic_alerts: Vec<String>,
    },
}

fn normalize_requested_packages(single: Option<&str>, multiple: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in single
        .into_iter()
        .chain(multiple.iter().map(String::as_str))
    {
        for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !out.iter().any(|existing| existing == part) {
                out.push(part.to_string());
            }
        }
    }
    out
}

fn is_integration_test_rel_path(rel: &Path) -> bool {
    rel.components().any(|c| c.as_os_str() == "tests")
}

fn write_overlay_bytes_to_dir(
    root: &Path,
    overlay: &BTreeMap<PathBuf, Vec<u8>>,
    include_tests: bool,
) -> Result<()> {
    for (rel, bytes) in overlay {
        if !include_tests && is_integration_test_rel_path(rel) {
            continue;
        }
        let dst = root.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(dst, bytes)?;
    }
    Ok(())
}

fn apply_super_overlay_to_bunch_worktrees(
    wt: &BunchWorktrees,
    super_overlay: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<()> {
    if super_overlay.is_empty() {
        return Ok(());
    }
    // Preserve `D3` physical blindness: `matter_dir` and `antimatter_dir` receive only upstream
    // non-`tests/` files (`src/**`), while `collider_dir` receives all promoted files.
    write_overlay_bytes_to_dir(&wt.matter_dir, super_overlay, false)?;
    write_overlay_bytes_to_dir(&wt.antimatter_dir, super_overlay, false)?;
    write_overlay_bytes_to_dir(&wt.collider_dir, super_overlay, true)?;
    Ok(())
}

fn filter_focus_paths_for_package(
    all_focus: &[PathBuf],
    crate_rel_dir: &Path,
    all_crate_dirs: &[PathBuf],
) -> Vec<PathBuf> {
    all_focus
        .iter()
        .filter(|fp| {
            if !crate_rel_dir.as_os_str().is_empty() && fp.starts_with(crate_rel_dir) {
                return true;
            }
            !all_crate_dirs
                .iter()
                .any(|other| !other.as_os_str().is_empty() && fp.starts_with(other))
        })
        .cloned()
        .collect()
}

fn render_upstream_delta_skeletons(
    sandbox: &dyn SandboxPort,
    completed_stages: &BTreeMap<String, StagedBunchArtifact>,
    stage_order: &[String],
) -> Option<String> {
    let mut out = String::new();
    for pkg_name in stage_order {
        let Some(stage) = completed_stages.get(pkg_name) else {
            continue;
        };
        let src_root = stage.skeleton.src_root();
        let inc_root = if stage.skeleton.crate_rel_dir.as_os_str().is_empty() {
            PathBuf::from("include")
        } else {
            stage.skeleton.crate_rel_dir.join("include")
        };
        let mut changed_sources = BTreeMap::new();
        for (rel, bytes) in &stage.delta_files {
            let in_src_or_c_inc = rel.starts_with(&src_root)
                || (stage.skeleton.language == crate::model::LanguageKind::C
                    && rel.starts_with(&inc_root));
            if in_src_or_c_inc
                && crate::model::LanguageKind::from_path(rel).is_some()
                && (!stage.skeleton.head_files.contains_key(rel)
                    || stage.touched_paths.contains(rel)
                    || stage.contract_files.contains_key(rel))
            {
                changed_sources.insert(rel.clone(), String::from_utf8_lossy(bytes).into_owned());
            }
        }
        let stubs = sandbox
            .extract_subcontract_signatures(&changed_sources)
            .unwrap_or(changed_sources);
        if stubs.is_empty() {
            continue;
        }
        let (header, fence) = match stage.skeleton.language {
            crate::model::LanguageKind::Rust => (
                format!(
                    "### Upstream Rust Crate `{}` (`use {}::...;` / JSON wire types)\n",
                    pkg_name,
                    pkg_name.replace('-', "_")
                ),
                "rust",
            ),
            crate::model::LanguageKind::TypeScript => (
                format!("### Upstream TypeScript Package `{pkg_name}`\n"),
                "ts",
            ),
            crate::model::LanguageKind::Python => (
                format!(
                    "### Upstream Python Package `{}` (`import {}` / wire types)\n",
                    pkg_name,
                    pkg_name.replace('-', "_")
                ),
                "python",
            ),
            crate::model::LanguageKind::Go => {
                (format!("### Upstream Go Module `{pkg_name}`\n"), "go")
            }
            crate::model::LanguageKind::C => {
                (format!("### Upstream C Package `{pkg_name}`\n"), "c")
            }
        };
        out.push_str(&header);
        for (rel, stub) in stubs {
            if !stub.trim().is_empty() {
                out.push_str(&format!(
                    "#### `{}`\n```{fence}\n{}\n```\n",
                    rel.display(),
                    stub.trim()
                ));
            }
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

fn try_parse_cross_crate_petition(
    from_package: &str,
    allowed_upstreams: &[String],
    petition: &AmendmentPetition,
) -> Option<CrossCrateAmendmentPetition> {
    let combined = format!("{}: {}", petition.symbol, petition.rationale);
    for candidate in [combined.as_str(), petition.rationale.as_str()] {
        let trimmed = candidate.trim();
        let Some(rest) = trimmed
            .strip_prefix("upstream:")
            .or_else(|| trimmed.strip_prefix("UPSTREAM:"))
        else {
            continue;
        };
        let (raw_pkg, tail) = rest
            .split_once(':')
            .or_else(|| rest.split_once(' '))
            .unwrap_or((rest, ""));
        let wanted_norm = raw_pkg.trim().replace('_', "-").to_ascii_lowercase();
        let Some(canon_up) = allowed_upstreams
            .iter()
            .find(|u| u.replace('_', "-").to_ascii_lowercase() == wanted_norm)
        else {
            continue;
        };
        let tail_trimmed = tail.trim();
        let (sym, rat) = if let Some((s, r)) = tail_trimmed.split_once(':')
            && !s.trim().is_empty()
            && s.trim().len() <= 64
        {
            (s.trim().to_string(), r.trim().to_string())
        } else {
            (petition.symbol.clone(), tail_trimmed.to_string())
        };
        return Some(CrossCrateAmendmentPetition {
            from_package: from_package.to_string(),
            upstream_package: canon_up.clone(),
            symbol_or_capability: sym,
            compiler_code: petition.compiler_code.clone(),
            rationale: if rat.is_empty() {
                petition.rationale.clone()
            } else {
                rat
            },
        });
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn build_multi_bunch_snapshot(
    req: &RunRequest,
    run_id: Uuid,
    status: &str,
    completed_stages: &BTreeMap<String, StagedBunchArtifact>,
    stage_order: &[String],
    active_permits: usize,
    current_diff_cap: usize,
    total_tokens_used: u64,
    extracted_branch: Option<String>,
    algedonic_alerts: &[String],
) -> RunStateSnapshot {
    let mut bunches = Vec::with_capacity(stage_order.len());
    let mut particles = Vec::new();
    for pkg_name in stage_order {
        if let Some(s) = completed_stages.get(pkg_name) {
            bunches.push(s.bunch.clone());
            particles.extend(s.particles.iter().cloned());
        }
    }
    RunStateSnapshot {
        run_id,
        task: req.task.clone(),
        workspace_path: req.workspace_path.clone(),
        target_ring: req.target_ring,
        reaction: req.reaction.clone(),
        status: status.to_string(),
        bunches,
        particles,
        pid_output: 0.0,
        active_permits,
        current_diff_cap,
        total_tokens_used,
        extracted_branch,
        algedonic_alerts: algedonic_alerts.to_vec(),
        updated_at: Utc::now(),
    }
}

enum S4ExecutionOutcome {
    Rejected { target_beam: Polarity },
    ClarifiedDocOnly,
    AmendedSignatures { affected_ids: Vec<Uuid> },
    InvalidRejectedBySandbox,
}

fn format_diagnostics_for_s4(diags: &[StructuredDiagnostic]) -> String {
    diags
        .iter()
        .take(4)
        .map(|d| {
            let code = d.code.as_deref().unwrap_or("DIAG");
            if d.rendered_span.trim().is_empty() {
                format!("[{code}] {}:{} {}", d.file.display(), d.line, d.message)
            } else {
                format!(
                    "[{code}] {}:{} {}\n{}",
                    d.file.display(),
                    d.line,
                    d.message,
                    d.rendered_span
                        .lines()
                        .take(8)
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn is_matter_beam_owned(candidate: &Path, beam_particles: &[Particle]) -> bool {
    beam_particles.iter().any(|p| {
        p.polarity == Polarity::Matter
            && !p.is_fissioned()
            && validate_particle_mutation_path(candidate, &p.owned_paths).is_ok()
    })
}

fn write_rel_file(root: &Path, rel: &Path, content: &str) -> Result<()> {
    let dst = root.join(rel);
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(dst, content)?;
    Ok(())
}

struct BunchCortexSession {
    bunch_id: Uuid,
    run_id: Uuid,
    lang_tag: String,
    pkg_label: String,
    episode_id: String,
    l5_it_context: Option<String>,
    l5_pt_directives: Option<String>,
    boot_injected_ids: std::collections::BTreeSet<String>,
    last_step_mem_id: Option<String>,
    step_mem_ids: Vec<String>,
    contract_mem_id: Option<String>,
}

struct PendingHealAudit {
    fingerprint: String,
    recalled_procedure_ids: Vec<String>,
    applied_skill_id: Option<String>,
    diagnostics: Vec<StructuredDiagnostic>,
    summary: String,
    heal_tier: ElementTier,
    heal_coulomb: bool,
    anomaly_step_id: Option<String>,
}

fn truncate_for_cortex(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

struct PsOrbitInput {
    particle: Particle,
    energy_before: EnergyVector,
    is_quarantined: bool,
    effective_diff_cap: usize,
    effective_mitosis: bool,
    cytokinesis_stem: Option<String>,
    prompt_owned_files: BTreeMap<PathBuf, String>,
    effective_contracts: BTreeMap<PathBuf, String>,
    role: ModelRole,
    binding: ResolvedTierBinding,
    coulomb_ignited: bool,
    coulomb_upshift_available: bool,
    s4_binding_ruling: Option<String>,
    repo_skeleton_summary: Option<String>,
    upstream_delta_skeletons: Option<String>,
    l5_pt_directives: Option<String>,
    boot_injected_ids: std::collections::BTreeSet<String>,
}

fn evaluate_ps_particle_tier_selection(
    p: &mut Particle,
    reaction_plan: &ResolvedReactionPlan,
    downshift_requested: bool,
    min_focus: f32,
) -> (
    ModelRole,
    ResolvedTierBinding,
    bool,
    Option<(ElementTier, String)>,
) {
    let is_quarantined = matches!(p.status, ParticleStatus::Quarantined { .. });
    let role = if is_quarantined || p.morphogens.inflammation >= 0.70 {
        ModelRole::Healer
    } else if p.polarity == Polarity::Matter {
        ModelRole::MatterCoder
    } else {
        ModelRole::AntimatterFalsifier
    };
    let ground_tier = if p.polarity == Polarity::Antimatter {
        reaction_plan.topology.ps_antimatter
    } else {
        reaction_plan.topology.ps_matter
    };
    let ground_binding = reaction_plan.binding_for_tier(ground_tier);
    let spin_len = ground_binding.spin_schedule_len();
    let effective_coulomb_threshold = reaction_plan.effective_coulomb_threshold(&ground_binding);
    let is_local_student = ground_binding.locality == crate::config::EndpointLocality::Local;
    let spin_streak = if is_local_student {
        p.consecutive_fingerprint_failures
            .max(p.consecutive_compile_failures)
    } else {
        p.consecutive_fingerprint_failures
    };
    let mut spin_idx = if (p.energy.kinetic >= 1.0 && p.energy.focus >= min_focus) || spin_len == 0
    {
        0
    } else if p.energy.kinetic >= 1.0 {
        (p.orbit_count.saturating_sub(1) as usize).min(spin_len - 1)
    } else {
        (spin_streak as usize).min(spin_len - 1)
    };
    let coulomb_upshift_available = reaction_plan.topology.coulomb_healer > ground_tier;
    let coulomb_trigger = if coulomb_upshift_available
        && p.orbit_count > 1
        && p.energy.kinetic < 1.0
    {
        if p.s2_oscillating {
            if spin_len > 1 && (spin_streak as usize) + 1 < spin_len {
                spin_idx = spin_len - 1;
                p.consecutive_fingerprint_failures = (spin_len - 1) as u32;
                None
            } else {
                Some("S2 limit-cycle AST-hash oscillation".to_string())
            }
        } else if p.consecutive_fingerprint_failures >= effective_coulomb_threshold {
            Some(format!(
                "{} consecutive PS failures on `{}`",
                p.consecutive_fingerprint_failures,
                p.active_failure_fingerprint
                    .as_deref()
                    .unwrap_or("ps:compile_err")
            ))
        } else if is_local_student && p.consecutive_compile_failures > effective_coulomb_threshold {
            Some(format!(
                "{} consecutive non-compiling local PS orbits (cross-fingerprint ceiling)",
                p.consecutive_compile_failures
            ))
        } else {
            None
        }
    } else if p.s2_oscillating && spin_len > 1 && p.energy.kinetic < 1.0 {
        spin_idx = spin_len - 1;
        None
    } else {
        None
    };
    let coulomb_ignited = coulomb_trigger.is_some();
    // `D18`: S3 downshift (`-> Hydrogen`) applies STRICTLY on compiling focus-polish orbits
    // (`K == 1.00 && F < min_focus`), never on broken or uncompiled particles!
    let polish_downshift_eligible = !coulomb_ignited
        && downshift_requested
        && p.energy.kinetic >= 1.0
        && p.energy.focus < min_focus;
    let base_selected = reaction_plan.select_role_binding(
        role,
        p.polarity == Polarity::Antimatter,
        coulomb_ignited,
        polish_downshift_eligible,
    );
    let selected_binding = if coulomb_ignited || polish_downshift_eligible {
        base_selected.with_spin_index(0)
    } else {
        base_selected.with_spin_index(spin_idx)
    };
    p.current_element_tier = Some(selected_binding.tier);
    if coulomb_ignited {
        p.coulomb_attempts_on_fingerprint += 1;
        p.consecutive_compile_failures = 0;
    }
    (
        role,
        selected_binding,
        coulomb_ignited,
        coulomb_trigger.map(|t| (ground_tier, t)),
    )
}

struct PendingSpsHarvest {
    particle_id: Uuid,
    module_name: String,
    owned_paths: Vec<PathBuf>,
    orbit: u32,
    element_tier: ElementTier,
    model_id: String,
    pool_name: Option<String>,
    locality: crate::config::EndpointLocality,
    coulomb_ignited: bool,
    prompt: PromptSnapshot,
    capture: ImpulseCapture,
    diag_codes: Vec<String>,
    recalled_btsp: bool,
    recalled_rpe: Option<f32>,
}

struct PsOrbitCompleted {
    energy_before: EnergyVector,
    is_quarantined: bool,
    rf: RfImpulseResponse,
    col: CollimatorReport,
    candidate_owned_files: BTreeMap<PathBuf, String>,
    harvest_record: Option<DistillRecord>,
}

enum PsOrbitOutcome {
    RecoverableRfError {
        diagnostic: StructuredDiagnostic,
        harvest_record: Option<Box<DistillRecord>>,
        force_coulomb_next: bool,
    },
    Completed(Box<PsOrbitCompleted>),
}

#[allow(clippy::too_many_arguments)]
fn build_ps_failed_envelope_record(
    cfg: &HadronConfig,
    particle: &Particle,
    role: ModelRole,
    element_tier: ElementTier,
    model_id: &str,
    pool_name: Option<String>,
    locality: crate::config::EndpointLocality,
    coulomb_ignited: bool,
    ctx: &RfPromptContext,
    invalid_envelope: bool,
    ownership_violation: bool,
    err_msg: &str,
) -> DistillRecord {
    let reward = compute_rlvr_reward(&RewardInput {
        envelope_valid: !invalid_envelope,
        ownership_valid: !ownership_violation,
        ..Default::default()
    });
    let prompt = PromptSnapshot::new(
        format!(
            "Role={role:?} Polarity=matter Language={}",
            ctx.language.as_str()
        ),
        format!(
            "## Task Goal\n{}\n## Module: `{}`",
            ctx.task_goal, ctx.module_name
        ),
        ctx.contract_files.clone(),
        ctx.owned_files.clone(),
    );
    DistillRecord {
        record_id: Uuid::new_v4(),
        run_id: particle.run_id,
        bunch_id: particle.bunch_id,
        particle_id: particle.id,
        bundle_id: None,
        task_id: cfg.distill.task_id_override.clone(),
        task_goal: ctx.task_goal.clone(),
        package_name: ctx.target_package.clone(),
        module_name: particle.module_name.clone(),
        language: ctx.language,
        ring: RingKind::Ps,
        orbit: particle.orbit_count,
        role,
        polarity: Polarity::Matter,
        element_tier,
        model_id: model_id.to_string(),
        pool_name,
        locality,
        coulomb_ignited,
        prompt,
        think_circuit_broken: false,
        gotcha_reflex_id: None,
        capture: ImpulseCapture {
            raw_completion: err_msg.to_string(),
            summary: err_msg.to_string(),
            envelope_used: ctx.envelope_format,
            active_num_loops: ctx.active_num_loops,
            active_reasoning_effort: ctx.reasoning_effort.clone(),
            ..Default::default()
        },
        compiled: false,
        error_count: 1,
        warning_count: 0,
        passed_tests: 0,
        failed_tests: 0,
        total_tests: 0,
        stub_fns: 0,
        total_fns: 0,
        betrayals: Vec::new(),
        diag_codes: normalize_diag_tags_for_harvest(ctx.language, &ctx.active_diagnostics),
        btsp_plateau: ctx.recalled_memories.iter().any(|m| m.btsp_plateau),
        jepa_surprise_z: None,
        cerebellum_rpe: ctx.recalled_memories.iter().find_map(|m| m.last_rpe),
        reward,
        terminal_extracted: false,
        final_extracted_files: None,
        timestamp: Utc::now(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_failed_envelope_distill_record(
    vault: &TrajectoryVault,
    run_id: Uuid,
    bunch_id: Uuid,
    particle_id: Uuid,
    bundle_id: Option<String>,
    orbit: u32,
    ring: RingKind,
    role: ModelRole,
    element_tier: ElementTier,
    model_id: &str,
    pool_name: Option<String>,
    locality: crate::config::EndpointLocality,
    coulomb_ignited: bool,
    ctx: &RfPromptContext,
    invalid_envelope: bool,
    ownership_violation: bool,
    err_msg: &str,
) -> DistillRecord {
    let reward = compute_rlvr_reward(&RewardInput {
        envelope_valid: !invalid_envelope,
        ownership_valid: !ownership_violation,
        ..Default::default()
    });
    let prompt = PromptSnapshot::new(
        format!(
            "Role={role:?} Polarity=matter Language={}",
            ctx.language.as_str()
        ),
        format!(
            "## Task Goal\n{}\n## Module: `{}`",
            ctx.task_goal, ctx.module_name
        ),
        ctx.contract_files.clone(),
        ctx.owned_files.clone(),
    );
    DistillRecord {
        record_id: Uuid::new_v4(),
        run_id,
        bunch_id,
        particle_id,
        bundle_id,
        task_id: vault.task_id_override().map(str::to_string),
        task_goal: ctx.task_goal.clone(),
        package_name: ctx.target_package.clone(),
        module_name: ctx.module_name.clone(),
        language: ctx.language,
        ring,
        orbit,
        role,
        polarity: Polarity::Matter,
        element_tier,
        model_id: model_id.to_string(),
        pool_name,
        locality,
        coulomb_ignited,
        prompt,
        think_circuit_broken: false,
        gotcha_reflex_id: None,
        capture: ImpulseCapture {
            raw_completion: err_msg.to_string(),
            summary: err_msg.to_string(),
            envelope_used: ctx.envelope_format,
            active_num_loops: ctx.active_num_loops,
            active_reasoning_effort: ctx.reasoning_effort.clone(),
            ..Default::default()
        },
        compiled: false,
        error_count: 1,
        warning_count: 0,
        passed_tests: 0,
        failed_tests: 0,
        total_tests: 0,
        stub_fns: 0,
        total_fns: 0,
        betrayals: Vec::new(),
        diag_codes: normalize_diag_tags_for_harvest(ctx.language, &ctx.active_diagnostics),
        btsp_plateau: ctx.recalled_memories.iter().any(|m| m.btsp_plateau),
        jepa_surprise_z: None,
        cerebellum_rpe: ctx.recalled_memories.iter().find_map(|m| m.last_rpe),
        reward,
        terminal_extracted: false,
        final_extracted_files: None,
        timestamp: Utc::now(),
    }
}

fn mark_extracted_particles_in_vault(
    vault: &TrajectoryVault,
    run_id: Uuid,
    collider_dir: &Path,
    particles: &[Particle],
) {
    let mut final_by_particle: BTreeMap<Uuid, Vec<FileMutation>> = BTreeMap::new();
    for p in particles
        .iter()
        .filter(|p| p.polarity == Polarity::Matter && !p.is_fissioned())
    {
        let files_map = read_existing_files(collider_dir, &p.owned_paths);
        let mutations: Vec<FileMutation> = files_map
            .into_iter()
            .map(|(path, content)| FileMutation { path, content })
            .collect();
        if !mutations.is_empty() {
            final_by_particle.insert(p.id, mutations);
        }
    }
    if final_by_particle.is_empty() {
        return;
    }
    let _ = vault.update_records_for_run(run_id, |rec| {
        if let Some(files) = final_by_particle.get(&rec.particle_id) {
            rec.terminal_extracted = true;
            rec.final_extracted_files = Some(files.clone());
        }
    });
}

fn is_particle_ps_ready(p: &Particle, min_focus: f32, mitosis_threshold: f32) -> bool {
    if p.is_fissioned() {
        return true;
    }
    let awaiting_cytokinesis = p.cytokinesis_unlocked
        && p.morphogens.mass >= mitosis_threshold
        && p.cytokinesis_orbits_used < 1;
    let awaiting_stage2_compaction =
        p.parent_id.is_some() && p.morphogens.mass >= mitosis_threshold && p.orbit_count < 1;
    p.energy.kinetic >= 1.0
        && p.energy.focus >= min_focus
        && !awaiting_cytokinesis
        && !awaiting_stage2_compaction
}

fn is_recoverable_rf_error(err: &HadronError) -> bool {
    match err {
        HadronError::OwnershipViolation { .. } | HadronError::UnsafePath(_) => true,
        HadronError::Llm(msg) => msg.starts_with("malformed RF Cavity"),
        _ => false,
    }
}

/// Classifies whether an RF Cavity failure is recoverable without aborting the run (`D25`).
///
/// Returns `Some(force_coulomb_next)`:
/// - `Some(false)` for malformed envelopes or `owned_paths` violations (counts toward normal spin/Coulomb streak).
/// - `Some(true)` when an `EndpointLocality::Local` student pool hits an SSE idle/ceiling timeout or local
///   transport stall while a higher-Z cloud `coulomb_healer` (`Carbon⚡`) is available and not yet active.
fn classify_recoverable_rf_error(
    err: &HadronError,
    locality: crate::config::EndpointLocality,
    coulomb_upshift_available: bool,
    coulomb_ignited: bool,
) -> Option<bool> {
    if is_recoverable_rf_error(err) {
        return Some(false);
    }
    if matches!(err, HadronError::Llm(_))
        && locality == crate::config::EndpointLocality::Local
        && coulomb_upshift_available
        && !coulomb_ignited
    {
        return Some(true);
    }
    None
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
    for p in particles
        .iter()
        .filter(|p| p.polarity == polarity && !p.is_fissioned())
    {
        for path in &p.owned_paths {
            if !out.contains(path) {
                out.push(path.clone());
            }
        }
    }
    out
}

fn collect_matter_collider_paths(
    particles: &[Particle],
    sub_contracts: &[SubContract],
) -> Vec<PathBuf> {
    let mut out = collect_polarity_paths(particles, Polarity::Matter);
    for sc in sub_contracts {
        if !out.contains(&sc.anchor_path) {
            out.push(sc.anchor_path.clone());
        }
    }
    out
}

fn snapshot_managed_tree_bytes(
    worktree_dir: &Path,
    managed_roots: &[&str],
) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(
        base: &Path,
        cur: &Path,
        go_filter_tests: Option<bool>,
        out: &mut BTreeMap<PathBuf, Vec<u8>>,
    ) {
        let Ok(entries) = std::fs::read_dir(cur) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if matches!(
                name.to_str(),
                Some("target" | ".git" | ".hadron" | "vendor" | "node_modules" | ".venv")
            ) {
                continue;
            }
            let path = entry.path();
            let Ok(ty) = entry.file_type() else {
                continue;
            };
            if ty.is_dir() {
                walk(base, &path, go_filter_tests, out);
            } else if ty.is_file()
                && let Ok(rel) = path.strip_prefix(base)
            {
                if let Some(want_tests) = go_filter_tests
                    && (rel.extension().and_then(|e| e.to_str()) != Some("go")
                        || crate::model::LanguageKind::is_go_test_path(rel) != want_tests)
                {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(&path) {
                    out.insert(rel.to_path_buf(), bytes);
                }
            }
        }
    }

    let mut out = BTreeMap::new();
    for root in managed_roots {
        if let Some(dir_rel) = root.strip_prefix("go_src:") {
            let dir = if dir_rel.is_empty() {
                worktree_dir.to_path_buf()
            } else {
                worktree_dir.join(dir_rel)
            };
            if dir.is_dir() {
                walk(worktree_dir, &dir, Some(false), &mut out);
            }
        } else if let Some(dir_rel) = root.strip_prefix("go_tests:") {
            let dir = if dir_rel.is_empty() {
                worktree_dir.to_path_buf()
            } else {
                worktree_dir.join(dir_rel)
            };
            if dir.is_dir() {
                walk(worktree_dir, &dir, Some(true), &mut out);
            }
        } else if let Some(dir_rel) = root.strip_prefix("c_src:") {
            for sub in ["include", "src"] {
                let dir = if dir_rel.is_empty() {
                    worktree_dir.join(sub)
                } else {
                    worktree_dir.join(dir_rel).join(sub)
                };
                if dir.is_dir() {
                    walk(worktree_dir, &dir, None, &mut out);
                }
            }
        } else {
            let dir = worktree_dir.join(root);
            if dir.is_dir() {
                walk(worktree_dir, &dir, None, &mut out);
            }
        }
    }
    out
}

fn sync_particle_files_into_lkg(
    worktree_dir: &Path,
    owned_paths: &[PathBuf],
    lkg: &mut BTreeMap<PathBuf, Vec<u8>>,
) {
    let fresh = read_existing_files(worktree_dir, owned_paths);
    let stale: Vec<PathBuf> = lkg
        .keys()
        .filter(|k| {
            validate_particle_mutation_path(k, owned_paths).is_ok() && !fresh.contains_key(*k)
        })
        .cloned()
        .collect();
    for s in stale {
        lkg.remove(&s);
    }
    for (rel, content) in fresh {
        lkg.insert(rel, content.into_bytes());
    }
}

fn hydrate_owned_files_for_prompt(
    lkg: &BTreeMap<PathBuf, Vec<u8>>,
    fallback_wt: &Path,
    particle: &Particle,
) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    for (path, bytes) in lkg {
        if validate_particle_mutation_path(path, &particle.owned_paths).is_ok() {
            out.insert(path.clone(), String::from_utf8_lossy(bytes).into_owned());
        }
    }
    for rel in &particle.owned_paths {
        if rel.extension().is_some() && !out.contains_key(rel) {
            let disk = std::fs::read_to_string(fallback_wt.join(rel)).unwrap_or_default();
            out.insert(rel.clone(), disk);
        }
    }
    for del in &particle.pending_deletions {
        out.remove(del);
    }
    for (p, draft) in &particle.pending_draft {
        out.insert(p.clone(), draft.clone());
    }
    out
}

/// Injects Stage-2 `SubContract` frozen facade + sibling signature stubs STRICTLY into `Matter`
/// child particles (`D3` blindness invariant: never exposed to `Polarity::Antimatter`).
fn build_effective_contract_files(
    particle: &Particle,
    base_contracts: &BTreeMap<PathBuf, String>,
    sub_contracts: &[SubContract],
) -> BTreeMap<PathBuf, String> {
    let mut out = base_contracts.clone();
    if particle.polarity != Polarity::Matter {
        return out;
    }
    if let Some(parent_id) = particle.parent_id
        && let Some(sc) = sub_contracts
            .iter()
            .find(|s| s.parent_particle_id == parent_id)
    {
        out.insert(sc.anchor_path.clone(), sc.anchor_source.clone());
        for (child_path, sig_stub) in &sc.child_signatures {
            let label = if particle.owned_paths.contains(child_path) {
                format!(
                    "{} [FROZEN SUBCONTRACT SIGNATURES — PRESERVE PUBLIC/SUPER API]",
                    child_path.display()
                )
            } else {
                format!(
                    "{} [SIBLING SUBCONTRACT SIGNATURES — READ ONLY]",
                    child_path.display()
                )
            };
            out.insert(PathBuf::from(label), sig_stub.clone());
        }
    }
    out
}

fn read_existing_files(root: &Path, rel_paths: &[PathBuf]) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    for rel in rel_paths {
        let full = root.join(rel);
        if rel.extension().is_none() {
            if let Some(prefix) = rel.file_name().and_then(|n| n.to_str())
                && prefix.ends_with('_')
                && prefix.len() > 1
            {
                let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
                let dir = if parent_rel.as_os_str().is_empty() {
                    root.to_path_buf()
                } else {
                    root.join(parent_rel)
                };
                if dir.is_dir()
                    && let Ok(entries) = std::fs::read_dir(&dir)
                {
                    let mut go_children: Vec<PathBuf> = entries
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                        .filter_map(|e| {
                            let cand_rel = if parent_rel.as_os_str().is_empty() {
                                PathBuf::from(e.file_name())
                            } else {
                                parent_rel.join(e.file_name())
                            };
                            crate::model::LanguageKind::Go
                                .is_valid_cytokinesis_child_path(&cand_rel, rel)
                                .then_some(cand_rel)
                        })
                        .collect();
                    go_children.sort();
                    for child_rel in go_children {
                        let content =
                            std::fs::read_to_string(root.join(&child_rel)).unwrap_or_default();
                        out.insert(child_rel, content);
                    }
                    continue;
                }
            }
            if full.is_dir()
                && let Ok(entries) = std::fs::read_dir(&full)
            {
                let mut children: Vec<PathBuf> = entries
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                    .map(|e| e.path())
                    .filter(|p| {
                        crate::model::LanguageKind::from_path(p).is_some()
                            && !matches!(
                                p.file_stem().and_then(|s| s.to_str()),
                                Some("mod" | "index" | "__init__")
                            )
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

fn default_entry_path_for_lang(lang: crate::model::LanguageKind, src_root: &Path) -> PathBuf {
    match lang {
        crate::model::LanguageKind::Rust => src_root.join("lib.rs"),
        crate::model::LanguageKind::TypeScript => src_root.join("index.ts"),
        crate::model::LanguageKind::Python => src_root.join("__init__.py"),
        crate::model::LanguageKind::Go => src_root.join("contract.go"),
        crate::model::LanguageKind::C => match src_root.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.join("include/contract.h"),
            _ => PathBuf::from("include/contract.h"),
        },
    }
}

fn default_manifest_path_for_lang(
    lang: crate::model::LanguageKind,
    crate_rel_dir: &Path,
) -> PathBuf {
    let fname = match lang {
        crate::model::LanguageKind::Rust => "Cargo.toml",
        crate::model::LanguageKind::TypeScript => "package.json",
        crate::model::LanguageKind::Python => "pyproject.toml",
        crate::model::LanguageKind::Go => "go.mod",
        crate::model::LanguageKind::C => "Makefile",
    };
    if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from(fname)
    } else {
        crate_rel_dir.join(fname)
    }
}

fn is_readonly_project_manifest(path: &Path, manifest_rel: &Path) -> bool {
    if path == manifest_rel {
        return true;
    }
    matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some(
            "Cargo.toml"
                | "package.json"
                | "tsconfig.json"
                | "pyproject.toml"
                | "go.mod"
                | "go.sum"
                | "go.work"
                | "Makefile"
                | "CMakeLists.txt"
        )
    )
}

fn default_bunch_plan_scoped(
    task: &str,
    entry_rel: &Path,
    tests_root: &Path,
    lang: crate::model::LanguageKind,
) -> BunchPlan {
    let default_test = match lang {
        crate::model::LanguageKind::Rust => "adversarial.rs",
        crate::model::LanguageKind::TypeScript => "adversarial.test.ts",
        crate::model::LanguageKind::Python => "test_adversarial.py",
        crate::model::LanguageKind::Go => "adversarial_test.go",
        crate::model::LanguageKind::C => "adversarial_test.c",
    };
    let default_matter = if lang == crate::model::LanguageKind::C
        && entry_rel.extension().and_then(|e| e.to_str()) == Some("h")
    {
        match tests_root.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.join("src/core.c"),
            _ => PathBuf::from("src/core.c"),
        }
    } else {
        entry_rel.to_path_buf()
    };
    BunchPlan {
        goal_summary: task.to_string(),
        contract_paths: vec![entry_rel.to_path_buf()],
        modules: vec![PlannedModule {
            module_name: "core".to_string(),
            matter_paths: vec![default_matter],
            antimatter_paths: vec![tests_root.join(default_test)],
            depends_on: Vec::new(),
        }],
    }
}

fn restore_managed_root_from_snapshot(
    worktree_dir: &Path,
    managed_root: &Path,
    snapshot: &BTreeMap<PathBuf, Vec<u8>>,
) {
    let root_str = managed_root.to_string_lossy();
    let delete_go_polarity = |dir: &Path, remove_tests: bool| {
        fn walk_del(cur: &Path, remove_tests: bool) {
            let Ok(entries) = std::fs::read_dir(cur) else {
                return;
            };
            for e in entries.flatten() {
                if matches!(
                    e.file_name().to_str(),
                    Some(".git" | ".hadron" | "target" | "vendor" | "node_modules" | ".venv")
                ) {
                    continue;
                }
                let p = e.path();
                let Ok(ft) = e.file_type() else {
                    continue;
                };
                if ft.is_dir() {
                    walk_del(&p, remove_tests);
                } else if ft.is_file()
                    && p.extension().and_then(|x| x.to_str()) == Some("go")
                    && crate::model::LanguageKind::is_go_test_path(&p) == remove_tests
                {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        walk_del(dir, remove_tests);
    };

    if let Some(dir_rel) = root_str.strip_prefix("go_src:") {
        let target = if dir_rel.is_empty() {
            worktree_dir.to_path_buf()
        } else {
            worktree_dir.join(dir_rel)
        };
        delete_go_polarity(&target, false);
    } else if let Some(dir_rel) = root_str.strip_prefix("go_tests:") {
        let target = if dir_rel.is_empty() {
            worktree_dir.to_path_buf()
        } else {
            worktree_dir.join(dir_rel)
        };
        delete_go_polarity(&target, true);
    } else if let Some(dir_rel) = root_str.strip_prefix("c_src:") {
        for sub in ["include", "src"] {
            let target = if dir_rel.is_empty() {
                worktree_dir.join(sub)
            } else {
                worktree_dir.join(dir_rel).join(sub)
            };
            if target.exists() {
                let _ = std::fs::remove_dir_all(&target);
            }
        }
    } else if !managed_root.as_os_str().is_empty() {
        let target = worktree_dir.join(managed_root);
        if target.exists() {
            let _ = std::fs::remove_dir_all(&target);
        }
    }
    for (rel, bytes) in snapshot {
        let dst = worktree_dir.join(rel);
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(dst, bytes);
    }
}

/// Enforces `D16` 3-Zone Brownfield Partitioning (`AmbientReadOnly` / `DeltaContract` / `SliceOwned`)
/// on `Linac` `SpecArchitect` outputs and normalizes crate-relative paths to workspace-relative paths.
fn normalize_and_validate_linac_delta(
    skeleton: &RepoSkeleton,
    entry_rel: &Path,
    manifest_rel: &Path,
    plan_opt: Option<BunchPlan>,
    files: Vec<FileMutation>,
) -> Result<(Option<BunchPlan>, Vec<FileMutation>)> {
    let src_root = skeleton.src_root();
    let tests_root = skeleton.tests_root();

    let mut allowed_delta_existing = vec![entry_rel.to_path_buf()];
    allowed_delta_existing.extend(skeleton.focus_files.iter().cloned());

    let mut rs_only = Vec::new();
    for f in files {
        let norm = sanitize_clean_relative_path(&skeleton.normalize_crate_rel_path(&f.path))?;
        if is_readonly_project_manifest(&norm, manifest_rel) {
            continue;
        }
        let c_inc_root = if skeleton.crate_rel_dir.as_os_str().is_empty() {
            PathBuf::from("include")
        } else {
            skeleton.crate_rel_dir.join("include")
        };
        if skeleton.language == crate::model::LanguageKind::Go {
            let in_pkg = skeleton.crate_rel_dir.as_os_str().is_empty()
                || norm.starts_with(&skeleton.crate_rel_dir);
            if !in_pkg
                || norm.extension().and_then(|e| e.to_str()) != Some("go")
                || crate::model::LanguageKind::is_go_test_path(&norm)
            {
                return Err(HadronError::OwnershipViolation {
                    attempted: norm,
                    owned: vec![entry_rel.to_path_buf()],
                });
            }
        } else if skeleton.language == crate::model::LanguageKind::C {
            if (!norm.starts_with(&src_root) && !norm.starts_with(&c_inc_root))
                || !matches!(norm.extension().and_then(|e| e.to_str()), Some("c" | "h"))
            {
                return Err(HadronError::OwnershipViolation {
                    attempted: norm,
                    owned: vec![c_inc_root, src_root],
                });
            }
        } else if !norm.starts_with(&src_root) {
            return Err(HadronError::OwnershipViolation {
                attempted: norm,
                owned: vec![src_root],
            });
        }
        if skeleton.is_brownfield
            && skeleton.head_files.contains_key(&norm)
            && !allowed_delta_existing.contains(&norm)
        {
            return Err(HadronError::OwnershipViolation {
                attempted: norm,
                owned: allowed_delta_existing,
            });
        }
        rs_only.push(FileMutation {
            path: norm,
            content: f.content,
        });
    }

    let normalized_plan = if let Some(mut plan) = plan_opt {
        plan.contract_paths = plan
            .contract_paths
            .into_iter()
            .map(|p| sanitize_clean_relative_path(&skeleton.normalize_crate_rel_path(&p)))
            .collect::<Result<Vec<_>>>()?;

        for pm in &mut plan.modules {
            let mut norm_matter = Vec::with_capacity(pm.matter_paths.len());
            for mp in &pm.matter_paths {
                let clean = sanitize_clean_relative_path(&skeleton.normalize_crate_rel_path(mp))?;
                if skeleton.language == crate::model::LanguageKind::Go {
                    let in_pkg = skeleton.crate_rel_dir.as_os_str().is_empty()
                        || clean.starts_with(&skeleton.crate_rel_dir);
                    if !in_pkg
                        || clean.extension().and_then(|e| e.to_str()) != Some("go")
                        || crate::model::LanguageKind::is_go_test_path(&clean)
                    {
                        return Err(HadronError::OwnershipViolation {
                            attempted: clean,
                            owned: vec![entry_rel.to_path_buf()],
                        });
                    }
                } else if !clean.starts_with(&src_root) {
                    return Err(HadronError::OwnershipViolation {
                        attempted: clean,
                        owned: vec![src_root.clone()],
                    });
                }
                if skeleton.is_brownfield && skeleton.head_files.contains_key(&clean) {
                    // Pre-existing `entry_rel` (`lib.rs`) and unlisted `AmbientReadOnly` files may
                    // NEVER be assigned to a `PS` `Matter` particle (`SliceOwned` scope)!
                    if clean == entry_rel || !skeleton.focus_files.contains(&clean) {
                        return Err(HadronError::OwnershipViolation {
                            attempted: clean,
                            owned: skeleton.focus_files.clone(),
                        });
                    }
                }
                norm_matter.push(clean);
            }
            pm.matter_paths = norm_matter;

            let mut norm_anti = Vec::with_capacity(pm.antimatter_paths.len());
            for ap in &pm.antimatter_paths {
                let clean = sanitize_clean_relative_path(&skeleton.normalize_crate_rel_path(ap))?;
                if skeleton.language == crate::model::LanguageKind::Go {
                    let in_pkg = skeleton.crate_rel_dir.as_os_str().is_empty()
                        || clean.starts_with(&skeleton.crate_rel_dir);
                    if !in_pkg || !crate::model::LanguageKind::is_go_test_path(&clean) {
                        return Err(HadronError::OwnershipViolation {
                            attempted: clean,
                            owned: vec![
                                tests_root.join(format!("{}_adversarial_test.go", pm.module_name)),
                            ],
                        });
                    }
                } else if !clean.starts_with(&tests_root) {
                    return Err(HadronError::OwnershipViolation {
                        attempted: clean,
                        owned: vec![tests_root.clone()],
                    });
                }
                // `D16`: `Antimatter` particles own ONLY newly created `tests/<slice>_adversarial.rs`
                // files — pre-existing `HEAD` `tests/*.rs` remain strictly `AmbientReadOnly`!
                if skeleton.is_brownfield && skeleton.head_files.contains_key(&clean) {
                    return Err(HadronError::OwnershipViolation {
                        attempted: clean,
                        owned: vec![tests_root.join(format!("{}_adversarial.rs", pm.module_name))],
                    });
                }
                norm_anti.push(clean);
            }
            pm.antimatter_paths = norm_anti;
        }
        Some(plan)
    } else {
        None
    };

    Ok((normalized_plan, rs_only))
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

pub(crate) fn is_tests_diagnostic_path(path: &Path, tests_root: &Path) -> bool {
    if path.extension().and_then(|e| e.to_str()) == Some("go") {
        return crate::model::LanguageKind::is_go_test_path(path);
    }
    (!tests_root.as_os_str().is_empty() && path.starts_with(tests_root))
        || path.starts_with("tests")
        || path.components().any(|c| c.as_os_str() == "tests")
}

/// Detects non-assertion Rust runtime arithmetic/indexing panics originating directly inside a
/// `tests/*.rs` file (`D14.1` Wave-1 `Antimatter` fast-path), while explicitly excluding
/// `assertion`, `Result::unwrap()`, `Option::unwrap()`, and `not yet implemented` panics so
/// production `Matter` defects continue through `Stage 1 (Matter)` first.
pub(crate) fn is_non_assertion_test_harness_panic(
    diag: &StructuredDiagnostic,
    tests_root: &Path,
) -> bool {
    if diag.level != crate::model::DiagnosticLevel::TestFailure
        || diag.line == 0
        || !is_tests_diagnostic_path(&diag.file, tests_root)
    {
        return false;
    }

    let Some(lang) = crate::model::LanguageKind::from_path(&diag.file) else {
        return false;
    };
    let lower = diag.rendered_span.to_ascii_lowercase();

    match lang {
        crate::model::LanguageKind::Rust => {
            if lower.contains("assertion")
                || lower.contains("result::unwrap()")
                || lower.contains("option::unwrap()")
                || lower.contains("not yet implemented")
            {
                return false;
            }

            const HARNESS_FAULT_PATTERNS: &[&str] = &[
                "attempt to add with overflow",
                "attempt to subtract with overflow",
                "attempt to multiply with overflow",
                "attempt to divide by zero",
                "attempt to divide with overflow",
                "attempt to calculate the remainder with a divisor of zero",
                "attempt to calculate the remainder with overflow",
                "attempt to shift left with overflow",
                "attempt to shift right with overflow",
                "attempt to negate with overflow",
                "index out of bounds",
                "range end index",
                "range start index",
                "slice index starts at",
                "is not a char boundary",
            ];
            HARNESS_FAULT_PATTERNS.iter().any(|pat| lower.contains(pat))
        }
        crate::model::LanguageKind::TypeScript => {
            if lower.contains("assertionerror")
                || lower.contains("err_assertion")
                || lower.contains("todo")
                || lower.contains("notimplemented")
                || lower.contains("/src/")
                || lower.contains("(src/")
            {
                return false;
            }
            lower.contains("referenceerror:") || lower.contains("syntaxerror:")
        }
        crate::model::LanguageKind::Python => {
            if lower.contains("assertionerror")
                || lower.contains("notimplementederror")
                || lower.contains("/src/")
                || lower.contains("\"src/")
            {
                return false;
            }
            lower.contains("nameerror:")
                || lower.contains("syntaxerror:")
                || lower.contains("zerodivisionerror:")
                || lower.contains("indexerror:")
        }
        crate::model::LanguageKind::Go => {
            if lower.contains("todo")
                || lower.contains("not implemented")
                || lower.contains("unimplemented")
            {
                return false;
            }
            let is_runtime_panic = lower.contains("panic:")
                && (lower.contains("runtime error:")
                    || lower.contains("index out of range")
                    || lower.contains("slice bounds out of range")
                    || lower.contains("integer divide by zero")
                    || lower.contains("nil pointer dereference"));
            if !is_runtime_panic {
                return false;
            }
            // Only fast-path to Antimatter when the innermost user `.go:` stack frame originates
            // inside `*_test.go` (so panics inside Matter `<stem>.go` stay in Stage 1 Matter!).
            for line in diag.rendered_span.lines() {
                let trimmed = line.trim();
                if let Some((path_part, _)) = trimmed.split_once(".go:") {
                    let fname = path_part.rsplit('/').next().unwrap_or(path_part);
                    if fname == "panic" || path_part.contains("/runtime/") {
                        continue;
                    }
                    return fname.ends_with("_test");
                }
            }
            true
        }
        crate::model::LanguageKind::C => {
            if lower.contains("assertion")
                || lower.contains("todo")
                || lower.contains("/src/")
                || lower.contains("src/")
            {
                return false;
            }
            lower.contains("runtime error:") || lower.contains("addresssanitizer:")
        }
    }
}

/// Extracts a thread-order- and line-number-invariant sorted signature of `Matter`-owned failing
/// test identifiers (`"test \`<name>\` failed"`), excluding non-assertion `tests/*` runtime panics
/// co-healed by `Antimatter` (`D14.1`).
pub(crate) fn extract_matter_failed_test_signature(
    det: &crate::model::DetectorReport,
    tests_root: &Path,
) -> Vec<String> {
    let mut names: Vec<String> = det
        .diagnostics
        .iter()
        .filter(|d| {
            d.level == crate::model::DiagnosticLevel::TestFailure
                && !is_non_assertion_test_harness_panic(d, tests_root)
        })
        .map(|d| d.message.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn diagnostic_matches_module_root(file: &Path, module_name: &str, tests_root: &Path) -> bool {
    let root = module_name.split("::").next().unwrap_or(module_name);
    if crate::model::LanguageKind::is_go_test_path(file)
        && let Some(fname) = file.file_name().and_then(|n| n.to_str())
    {
        return fname.starts_with(&format!("{root}_")) || fname == "adversarial_test.go";
    }
    let file_str = file.to_string_lossy();
    let tests_disp = tests_root.display();
    (!tests_root.as_os_str().is_empty()
        && (file_str.starts_with(&format!("{tests_disp}/{root}_"))
            || file_str.starts_with(&format!("{tests_disp}/{root}."))
            || file_str.starts_with(&format!("{tests_disp}/test_{root}"))))
        || file_str.starts_with(&format!("tests/{root}_"))
        || file_str.starts_with(&format!("tests/{root}."))
        || file_str.starts_with(&format!("tests/test_{root}"))
}

fn attribute_antimatter_diagnostics(
    active_anti: &[(Uuid, String, Vec<PathBuf>)],
    diags: &[StructuredDiagnostic],
    tests_root: &Path,
) -> Vec<Uuid> {
    let mut matched = Vec::new();
    for d in diags {
        if !is_tests_diagnostic_path(&d.file, tests_root) {
            continue;
        }
        for (id, mod_name, owned_paths) in active_anti {
            if (validate_particle_mutation_path(&d.file, owned_paths).is_ok()
                || diagnostic_matches_module_root(&d.file, mod_name, tests_root))
                && !matched.contains(id)
            {
                matched.push(*id);
            }
        }
    }
    matched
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

    #[test]
    fn d14_1_harness_panic_classifier_signature_and_ground_tier_healer_floor() {
        use crate::config::LlmConfig;
        use crate::topology::{ElementTier, TopologyConfig, resolve_and_validate_reaction_plan};

        let tests_root = Path::new("tests");

        // 1. Test-side arithmetic multiply overflow -> Wave-1 Antimatter fast-path!
        let overflow_in_test = StructuredDiagnostic {
            code: Some("TEST_FAIL".into()),
            level: DiagnosticLevel::TestFailure,
            file: PathBuf::from("tests/codec_adversarial.rs"),
            line: 310,
            message: "test `fuzz_stream` failed".into(),
            rendered_span: "thread 'fuzz_stream' panicked at tests/codec_adversarial.rs:310:40:\nattempt to multiply with overflow".into(),
        };
        assert!(is_non_assertion_test_harness_panic(
            &overflow_in_test,
            tests_root
        ));

        // 2. Production `src/*` shift overflow -> MUST route to Matter, NOT Antimatter!
        let overflow_in_src = StructuredDiagnostic {
            file: PathBuf::from("src/replay.rs"),
            line: 48,
            rendered_span: "thread 'window_jump' panicked at src/replay.rs:48:9:\nattempt to shift left with overflow".into(),
            ..overflow_in_test.clone()
        };
        assert!(!is_non_assertion_test_harness_panic(
            &overflow_in_src,
            tests_root
        ));

        // 3. `Result::unwrap()` inside `tests/*` -> MUST route to Matter first!
        let unwrap_in_test = StructuredDiagnostic {
            file: PathBuf::from("tests/codec_adversarial.rs"),
            line: 88,
            rendered_span: "thread 'decodes_valid' panicked at tests/codec_adversarial.rs:88:29:\ncalled `Result::unwrap()` on an `Err` value: BadCrc".into(),
            ..overflow_in_test.clone()
        };
        assert!(!is_non_assertion_test_harness_panic(
            &unwrap_in_test,
            tests_root
        ));

        // 4. Standard `assert_eq!` failure inside `tests/*` -> Stage 1 Matter first!
        let assert_in_test = StructuredDiagnostic {
            file: PathBuf::from("tests/codec_adversarial.rs"),
            line: 117,
            rendered_span: "thread 'sliding' panicked at tests/codec_adversarial.rs:117:5:\nassertion `left == right` failed".into(),
            ..overflow_in_test.clone()
        };
        assert!(!is_non_assertion_test_harness_panic(
            &assert_in_test,
            tests_root
        ));

        // 5. Thread-order & line-drift invariant failed-test signature
        let det_a = DetectorReport {
            passed: false,
            total_tests: 7,
            passed_tests: 5,
            failed_tests: 2,
            timed_out: false,
            diagnostics: vec![assert_in_test.clone(), overflow_in_test.clone()],
        };
        let mut shifted = assert_in_test;
        shifted.line = 125;
        let det_b = DetectorReport {
            diagnostics: vec![overflow_in_test, shifted],
            ..det_a.clone()
        };
        assert_eq!(
            extract_matter_failed_test_signature(&det_a, tests_root),
            vec!["test `fuzz_stream` failed".to_string()]
        );
        assert_eq!(
            extract_matter_failed_test_signature(&det_a, tests_root),
            extract_matter_failed_test_signature(&det_b, tests_root)
        );

        // 6. Ground-Tier Healer Floor (`magnesium`: Carbon Antimatter never down-routes to Helium healer)
        let catalog = vec![
            ModelDescriptor {
                id: "gemini-helium".into(),
                display_name: None,
                provider: crate::config::ProviderKind::Gemini,
                owned_by: None,
            },
            ModelDescriptor {
                id: "gemini-4-carbon".into(),
                display_name: None,
                provider: crate::config::ProviderKind::Gemini,
                owned_by: None,
            },
            ModelDescriptor {
                id: "gemini-4-neon".into(),
                display_name: None,
                provider: crate::config::ProviderKind::Gemini,
                owned_by: None,
            },
        ];
        let llm = LlmConfig {
            provider: crate::config::ProviderKind::Gemini,
            default_model: "gemini-helium".into(),
            ..Default::default()
        };
        let plan = resolve_and_validate_reaction_plan(
            &llm,
            &TopologyConfig::default(),
            Some("magnesium"),
            &catalog,
        )
        .unwrap();
        assert_eq!(
            plan.select_role_tier_and_model(ModelRole::Healer, false, false, false),
            (ElementTier::Helium, "gemini-helium")
        );
        assert_eq!(
            plan.select_role_tier_and_model(ModelRole::Healer, true, false, false),
            (ElementTier::Carbon, "gemini-4-carbon")
        );
    }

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
        skill_tags_stored: Mutex<Vec<Vec<String>>>,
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
            self.skill_tags_stored.lock().unwrap().push(req.tags);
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
                    contract_compliant: false,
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
                    contract_compliant: false,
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
                        contract_compliant: false,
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
                    contract_compliant: false,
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
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: false,
                focus_paths: Vec::new(),
                reaction: None,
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
                    target_package: None,
                    target_packages: Vec::new(),
                    wavefront_auto: false,
                    focus_paths: Vec::new(),
                    reaction: None,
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

        // Cerebro recorded the Episodic abort trace under `hadron:cortex:shared` (`D24`)
        let mems = memory.memories.lock().unwrap();
        assert!(
            mems.iter().any(|(scope, kind, body)| {
                scope == "hadron:cortex:shared"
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

    struct CoulombOxygenSimSandbox;

    #[async_trait]
    impl SandboxPort for CoulombOxygenSimSandbox {
        fn landlock_status(&self) -> LandlockStatus {
            SimSandbox.landlock_status()
        }
        async fn prepare_bunch_worktrees(
            &self,
            source_repo: &Path,
            run_id: Uuid,
            bunch_id: Uuid,
        ) -> Result<BunchWorktrees> {
            SimSandbox
                .prepare_bunch_worktrees(source_repo, run_id, bunch_id)
                .await
        }
        async fn seed_contract_files(
            &self,
            wt: &BunchWorktrees,
            files: &[FileMutation],
        ) -> Result<()> {
            SimSandbox.seed_contract_files(wt, files).await
        }
        async fn apply_owned_mutations(
            &self,
            wt: &Path,
            owned: &[PathBuf],
            muts: &[FileMutation],
            dels: &[PathBuf],
        ) -> Result<()> {
            SimSandbox
                .apply_owned_mutations(wt, owned, muts, dels)
                .await
        }
        async fn sync_collider_worktree(
            &self,
            wt: &BunchWorktrees,
            m: &[PathBuf],
            a: &[PathBuf],
        ) -> Result<()> {
            SimSandbox.sync_collider_worktree(wt, m, a).await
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
            if polarity == Polarity::Matter && content.contains("COMPILE_ERR") {
                return Ok(CollimatorReport {
                    compiled: false,
                    error_count: 1,
                    warning_count: 0,
                    diagnostics: vec![StructuredDiagnostic {
                        code: Some("E0308".to_string()),
                        level: DiagnosticLevel::Error,
                        file: PathBuf::from("src/impl_mod.rs"),
                        line: 1,
                        message: "mismatched types: expected `u32`, found `Option<u32>`"
                            .to_string(),
                        rendered_span: String::new(),
                    }],
                    ast_audit: AstAuditReport::default(),
                });
            }
            let warning_count = if polarity == Polarity::Matter && content.contains("LOW_FOCUS") {
                4
            } else {
                0
            };
            let is_stub = content.contains("todo!()");
            Ok(CollimatorReport {
                compiled: true,
                error_count: 0,
                warning_count,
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
            shared_target_dir: &Path,
            ring: RingKind,
        ) -> Result<DetectorReport> {
            SimSandbox
                .run_detector(worktree_dir, shared_target_dir, ring)
                .await
        }
        fn audit_paths(
            &self,
            wt: &Path,
            paths: &[PathBuf],
            pol: Polarity,
            base: usize,
        ) -> Result<AstAuditReport> {
            SimSandbox.audit_paths(wt, paths, pol, base)
        }
        async fn extract_verified_diff(
            &self,
            src: &Path,
            col: &Path,
            run_id: Uuid,
            apply: bool,
        ) -> Result<String> {
            SimSandbox
                .extract_verified_diff(src, col, run_id, apply)
                .await
        }
        async fn cleanup_bunch_worktrees(&self, src: &Path, wt: &BunchWorktrees) -> Result<()> {
            SimSandbox.cleanup_bunch_worktrees(src, wt).await
        }
    }

    #[derive(Default)]
    struct CoulombOxygenSimLlm {
        ps_matter_calls: std::sync::atomic::AtomicU32,
        sps_healer_calls: std::sync::atomic::AtomicU32,
        observed_calls: Mutex<Vec<(RingKind, ModelRole, String)>>,
    }

    #[async_trait]
    impl LlmPort for CoulombOxygenSimLlm {
        async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
            Ok(vec![
                "gemini-4-hydrogen",
                "gemini-helium",
                "gemini-4-carbon",
                "gemini-4-neon",
                "gemini-4-argon",
            ]
            .into_iter()
            .map(|id| ModelDescriptor {
                id: id.to_string(),
                provider: crate::config::ProviderKind::Gemini,
                owned_by: Some("google".to_string()),
                display_name: None,
            })
            .collect())
        }

        async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
            self.observed_calls
                .lock()
                .unwrap()
                .push((ctx.ring, ctx.role, ctx.model_id.clone()));
            match (ctx.ring, ctx.role) {
                (RingKind::Linac, ModelRole::SpecArchitect) => {
                    assert_eq!(ctx.model_id, "gemini-4-carbon");
                    SimLlm.execute_rf_impulse(ctx).await
                }
                (RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                    assert_eq!(ctx.model_id, "gemini-helium");
                    SimLlm.execute_rf_impulse(ctx).await
                }
                (RingKind::Ps, ModelRole::MatterCoder | ModelRole::Healer) => {
                    let n = self
                        .ps_matter_calls
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let content = match n {
                        // Orbit 1: ground-state Helium fails with E0308 (#1)
                        0 => {
                            assert_eq!(ctx.model_id, "gemini-helium");
                            "pub fn add(a: u32, b: u32) -> u32 { a + b } // COMPILE_ERR_V1"
                        }
                        // Orbit 2: ground-state Helium Healer fails on same E0308 (#2)
                        1 => {
                            assert_eq!(ctx.model_id, "gemini-helium");
                            "pub fn add(a: u32, b: u32) -> u32 { a + b } // COMPILE_ERR_V2"
                        }
                        // Orbit 3: 2 consecutive E0308 failures ignite Coulomb barrier -> Carbon!
                        // Compiles (`K == 1.0`) with warnings (`F < 0.70`) so Orbit 4 tests immediate relaxation!
                        2 => {
                            assert_eq!(
                                ctx.model_id, "gemini-4-carbon",
                                "PS Orbit 3 must tunnel across Coulomb barrier to Carbon"
                            );
                            "pub fn add(a: u32, b: u32) -> u32 { a + b + 1 } // LOW_FOCUS BUGGY_V1"
                        }
                        // Orbit 4: `K == 1.0` cleared error fingerprint -> immediate relaxation to ground-state Helium!
                        _ => {
                            assert_eq!(
                                ctx.model_id, "gemini-helium",
                                "PS Orbit 4 must relax immediately from Carbon back to ground-state Helium once K == 1.0"
                            );
                            "pub fn add(a: u32, b: u32) -> u32 { a + b + 1 } // BUGGY_V1"
                        }
                    };
                    Ok(RfImpulseResponse {
                        summary: format!("PS Matter step {n}"),
                        files: vec![FileMutation {
                            path: PathBuf::from("src/impl_mod.rs"),
                            content: content.to_string(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 200,
                    })
                }
                (RingKind::Sps, ModelRole::Healer) => {
                    let n = self
                        .sps_healer_calls
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let content = match n {
                        // SPS Orbit 1: ground-state Helium fails to fix TEST_FAIL
                        0 => {
                            assert_eq!(ctx.model_id, "gemini-helium");
                            "pub fn add(a: u32, b: u32) -> u32 { a + b + 2 } // BUGGY_V1_STILL"
                        }
                        // SPS Orbit 2: 2nd failure on same TEST_FAIL fingerprint ignites Coulomb -> Carbon heals!
                        _ => {
                            assert_eq!(
                                ctx.model_id, "gemini-4-carbon",
                                "SPS Orbit 2 must ignite Coulomb barrier to Carbon"
                            );
                            "pub fn add(a: u32, b: u32) -> u32 { a.saturating_add(b) } // HEALED_V2"
                        }
                    };
                    Ok(RfImpulseResponse {
                        summary: format!("SPS Healer step {n}"),
                        files: vec![FileMutation {
                            path: PathBuf::from("src/impl_mod.rs"),
                            content: content.to_string(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 260,
                    })
                }
                _ => unreachable!("unexpected role/ring: {:?}/{:?}", ctx.ring, ctx.role),
            }
        }

        async fn evaluate_coherence(&self, req: &CoherenceRequest) -> Result<CoherenceVerdict> {
            assert_eq!(
                req.model_id, "gemini-4-carbon",
                "Oxygen CoherenceCritic must bind to Carbon"
            );
            Ok(CoherenceVerdict {
                coherence_score: 0.97,
                rationale: "Verified Oxygen nucleosynthesis run".into(),
                tokens_used: 120,
            })
        }
    }

    #[tokio::test]
    async fn oxygen_reaction_ignites_coulomb_barrier_relaxes_to_ground_state_and_tags_catalytic_skill()
     {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = HadronConfig {
            data_dir: tmp.path().join("hadron_data"),
            ..Default::default()
        };
        cfg.llm.provider = crate::config::ProviderKind::Gemini;
        cfg.llm.default_model = "gemini-helium".to_string();

        let memory = Arc::new(SimMemory::default());
        let sandbox = Arc::new(CoulombOxygenSimSandbox);
        let llm = Arc::new(CoulombOxygenSimLlm::default());
        let bus = Arc::new(BroadcastEventBus::default());
        let mut rx = bus.subscribe();

        let coord = OrganismCoordinator::new(cfg.clone(), memory.clone(), sandbox, llm, bus);
        let report = coord
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Build saturating adder under Oxygen nucleosynthesis".into(),
                workspace_path: tmp.path().join("workspace"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: false,
                focus_paths: Vec::new(),
                reaction: Some("oxygen".to_string()),
            })
            .await
            .unwrap();

        assert!(report.extracted);
        assert_eq!(report.final_ring, RingKind::Lhc);

        let mut coulomb_events = Vec::new();
        let mut rf_completed = Vec::new();
        let mut started_reaction = None;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                HadronEvent::RunStarted { reaction, .. } => started_reaction = reaction,
                HadronEvent::CoulombBarrierIgnited {
                    ring,
                    from_tier,
                    to_tier,
                    model_id,
                    ..
                } => coulomb_events.push((ring, from_tier, to_tier, model_id)),
                HadronEvent::RfImpulseCompleted {
                    ring,
                    role,
                    element_tier,
                    coulomb_ignited,
                    ..
                } => rf_completed.push((ring, role, element_tier, coulomb_ignited)),
                _ => {}
            }
        }

        assert_eq!(started_reaction.as_deref(), Some("oxygen"));
        assert_eq!(
            coulomb_events,
            vec![
                (
                    RingKind::Ps,
                    ElementTier::Helium,
                    ElementTier::Carbon,
                    "gemini-4-carbon".to_string()
                ),
                (
                    RingKind::Sps,
                    ElementTier::Helium,
                    ElementTier::Carbon,
                    "gemini-4-carbon".to_string()
                ),
            ],
            "expected exact PS + SPS Helium->Carbon Coulomb ignitions"
        );
        assert!(
            rf_completed.iter().any(|&(ring, role, tier, coulomb)| {
                ring == RingKind::Lhc
                    && role == ModelRole::CoherenceCritic
                    && tier == ElementTier::Carbon
                    && !coulomb
            }),
            "expected LHC CoherenceCritic RfImpulseCompleted at Carbon tier"
        );

        let tags = memory.skill_tags_stored.lock().unwrap();
        assert_eq!(tags.len(), 1);
        assert!(
            tags[0].iter().any(|t| t == "element:carbon")
                && tags[0].iter().any(|t| t == "coulomb:true"),
            "minted SPS repair skill must carry catalytic element:carbon & coulomb:true tags, got: {:?}",
            tags[0]
        );
    }

    struct SuperBunchSimSandbox;

    #[async_trait]
    impl SandboxPort for SuperBunchSimSandbox {
        fn landlock_status(&self) -> LandlockStatus {
            LandlockStatus::Enforced { abi_version: 4 }
        }

        async fn index_workspace_dag(&self, workspace_path: &Path) -> Result<WorkspaceDag> {
            use crate::wavefront::{CrateTargetKind, WorkspacePackageMeta};
            Ok(WorkspaceDag {
                workspace_root: workspace_path.to_path_buf(),
                packages: vec![
                    WorkspacePackageMeta {
                        name: "core-lib".into(),
                        manifest_rel_path: PathBuf::from("crates/core-lib/Cargo.toml"),
                        crate_rel_dir: PathBuf::from("crates/core-lib"),
                        entry_rel_path: PathBuf::from("crates/core-lib/src/lib.rs"),
                        target_kind: CrateTargetKind::Lib {
                            bin_names: Vec::new(),
                        },
                        description: Some("Core library".into()),
                        workspace_deps: Vec::new(),
                        ..Default::default()
                    },
                    WorkspacePackageMeta {
                        name: "cli-tool".into(),
                        manifest_rel_path: PathBuf::from("crates/cli-tool/Cargo.toml"),
                        crate_rel_dir: PathBuf::from("crates/cli-tool"),
                        entry_rel_path: PathBuf::from("crates/cli-tool/src/main.rs"),
                        target_kind: CrateTargetKind::BinOnly {
                            bin_names: vec!["cli-tool".into()],
                        },
                        description: Some("CLI frontend".into()),
                        workspace_deps: vec!["core-lib".into()],
                        ..Default::default()
                    },
                    WorkspacePackageMeta {
                        name: "rpc-tool".into(),
                        manifest_rel_path: PathBuf::from("crates/rpc-tool/Cargo.toml"),
                        crate_rel_dir: PathBuf::from("crates/rpc-tool"),
                        entry_rel_path: PathBuf::from("crates/rpc-tool/src/main.rs"),
                        target_kind: CrateTargetKind::BinOnly {
                            bin_names: vec!["rpc-tool".into()],
                        },
                        description: Some("RPC frontend".into()),
                        workspace_deps: vec!["core-lib".into()],
                        ..Default::default()
                    },
                ],
            })
        }

        async fn index_workspace(
            &self,
            workspace_path: &Path,
            _task: &str,
            target_package: Option<&str>,
            focus_paths: &[PathBuf],
        ) -> Result<RepoSkeleton> {
            use crate::wavefront::CrateTargetKind;
            let pkg = target_package.unwrap_or("core-lib");
            let (crate_rel_dir, entry_rel, target_kind) = match pkg {
                "cli-tool" => (
                    PathBuf::from("crates/cli-tool"),
                    PathBuf::from("crates/cli-tool/src/main.rs"),
                    CrateTargetKind::BinOnly {
                        bin_names: vec!["cli-tool".into()],
                    },
                ),
                "rpc-tool" => (
                    PathBuf::from("crates/rpc-tool"),
                    PathBuf::from("crates/rpc-tool/src/main.rs"),
                    CrateTargetKind::BinOnly {
                        bin_names: vec!["rpc-tool".into()],
                    },
                ),
                _ => (
                    PathBuf::from("crates/core-lib"),
                    PathBuf::from("crates/core-lib/src/lib.rs"),
                    CrateTargetKind::Lib {
                        bin_names: Vec::new(),
                    },
                ),
            };
            Ok(RepoSkeleton {
                workspace_root: workspace_path.to_path_buf(),
                target_package: pkg.to_string(),
                manifest_rel_path: crate_rel_dir.join("Cargo.toml"),
                crate_rel_dir,
                language: crate::model::LanguageKind::Rust,
                target_kind,
                is_brownfield: true,
                is_multi_crate_workspace: true,
                entry_rel_path: entry_rel,
                head_files: BTreeMap::new(),
                focus_files: focus_paths.to_vec(),
                rendered_summary: format!("skeleton:{pkg}"),
            })
        }

        async fn prepare_bunch_worktrees(
            &self,
            source_repo: &Path,
            run_id: Uuid,
            bunch_id: Uuid,
        ) -> Result<BunchWorktrees> {
            let root = source_repo
                .join(".sim_wt")
                .join(run_id.to_string())
                .join(bunch_id.to_string());
            let matter_dir = root.join("matter");
            let antimatter_dir = root.join("antimatter");
            let collider_dir = root.join("collider");
            let shared_target_dir = source_repo.join(".sim_target");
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
            wt: &Path,
            owned: &[PathBuf],
            muts: &[FileMutation],
            dels: &[PathBuf],
        ) -> Result<()> {
            SimSandbox
                .apply_owned_mutations(wt, owned, muts, dels)
                .await
        }

        async fn seed_contract_files(
            &self,
            wt: &BunchWorktrees,
            files: &[FileMutation],
        ) -> Result<()> {
            SimSandbox.seed_contract_files(wt, files).await
        }

        async fn sync_collider_worktree(
            &self,
            wt: &BunchWorktrees,
            m: &[PathBuf],
            a: &[PathBuf],
        ) -> Result<()> {
            SimSandbox.sync_collider_worktree(wt, m, a).await
        }

        fn extract_subcontract_signatures(
            &self,
            source_files: &BTreeMap<PathBuf, String>,
        ) -> Result<BTreeMap<PathBuf, String>> {
            Ok(source_files.clone())
        }

        fn verify_additive_monotonicity(
            &self,
            before_src: &str,
            after_src: &str,
            rel_path: &Path,
        ) -> Result<Vec<crate::model::BetrayalFinding>> {
            if before_src.contains("pub fn compute_score(")
                && !after_src.contains("pub fn compute_score(")
            {
                return Ok(vec![crate::model::BetrayalFinding {
                    kind: crate::model::BetrayalKind::AmbientSymbolDeletion,
                    file: rel_path.to_path_buf(),
                    line: 1,
                    detail: "deleted pre-existing `pub fn compute_score`".into(),
                }]);
            }
            Ok(Vec::new())
        }

        async fn run_collimator(
            &self,
            worktree_dir: &Path,
            _shared_target_dir: &Path,
            audited_paths: &[PathBuf],
            polarity: Polarity,
            _baseline_assertions: usize,
        ) -> Result<CollimatorReport> {
            for p in audited_paths {
                let body = std::fs::read_to_string(worktree_dir.join(p)).unwrap_or_default();
                if polarity == Polarity::Matter && body.contains("NEEDS_UPSTREAM_HELPER") {
                    let core_lib =
                        std::fs::read_to_string(worktree_dir.join("crates/core-lib/src/lib.rs"))
                            .unwrap_or_default();
                    if !core_lib.contains("pub fn format_badge(") {
                        return Ok(CollimatorReport {
                            compiled: false,
                            error_count: 1,
                            warning_count: 0,
                            diagnostics: vec![StructuredDiagnostic {
                                code: Some("E0432".into()),
                                level: DiagnosticLevel::Error,
                                file: p.clone(),
                                line: 1,
                                message: "unresolved import `core_lib::format_badge`".into(),
                                rendered_span: String::new(),
                            }],
                            ast_audit: AstAuditReport::default(),
                        });
                    }
                }
            }
            Ok(CollimatorReport {
                compiled: true,
                error_count: 0,
                warning_count: 0,
                diagnostics: Vec::new(),
                ast_audit: AstAuditReport {
                    total_fn_count: 1,
                    stub_fn_count: 0,
                    assertion_count: if polarity == Polarity::Antimatter {
                        3
                    } else {
                        0
                    },
                    loc: 20,
                    file_locs: vec![20],
                    branch_nodes: 1,
                    canonical_ast_hash: 77,
                    pub_api_hash: 88,
                    betrayals: Vec::new(),
                },
            })
        }

        async fn run_detector(
            &self,
            _worktree_dir: &Path,
            _shared_target_dir: &Path,
            _ring: RingKind,
        ) -> Result<DetectorReport> {
            Ok(DetectorReport {
                passed: true,
                total_tests: 4,
                passed_tests: 4,
                failed_tests: 0,
                timed_out: false,
                diagnostics: Vec::new(),
            })
        }

        fn audit_paths(
            &self,
            wt: &Path,
            paths: &[PathBuf],
            pol: Polarity,
            base: usize,
        ) -> Result<AstAuditReport> {
            SimSandbox.audit_paths(wt, paths, pol, base)
        }

        async fn extract_verified_diff(
            &self,
            _source_repo: &Path,
            collider_dir: &Path,
            _run_id: Uuid,
            _apply_to_source: bool,
        ) -> Result<String> {
            let core_ok = collider_dir.join("crates/core-lib/src/score.rs").is_file();
            let cli_ok = collider_dir.join("crates/cli-tool/src/cmd.rs").is_file();
            let rpc_ok = collider_dir.join("crates/rpc-tool/src/rpc.rs").is_file();
            Ok(format!(
                "super_lhc_atomic_diff(core={core_ok}, cli={cli_ok}, rpc={rpc_ok})"
            ))
        }

        async fn cleanup_bunch_worktrees(&self, _src: &Path, wt: &BunchWorktrees) -> Result<()> {
            if let Some(parent) = wt.matter_dir.parent() {
                let _ = std::fs::remove_dir_all(parent);
            }
            Ok(())
        }
    }

    struct SuperBunchSimLlm {
        emit_breaking_s4: bool,
        rpc_linac_calls: std::sync::atomic::AtomicU32,
        saw_upstream_skeleton_in_wf1: std::sync::atomic::AtomicBool,
    }

    #[async_trait]
    impl LlmPort for SuperBunchSimLlm {
        async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
            Ok(Vec::new())
        }

        async fn plan_super_bunch(
            &self,
            _req: &crate::ports::SuperBunchPlannerRequest,
        ) -> Result<crate::ports::SuperBunchPlannerResponse> {
            let mut briefs = BTreeMap::new();
            briefs.insert("core-lib".into(), "Expose `compute_score`".into());
            briefs.insert("cli-tool".into(), "Wire CLI score command".into());
            briefs.insert("rpc-tool".into(), "Wire RPC score handler".into());
            Ok(crate::ports::SuperBunchPlannerResponse {
                selected_packages: vec!["rpc-tool".into(), "core-lib".into(), "cli-tool".into()],
                sub_task_briefs: briefs,
                rationale: "3-crate 2-wavefront topology".into(),
                tokens_used: 90,
            })
        }

        async fn arbitrate_cross_crate_system4(
            &self,
            req: &crate::ports::CrossCrateSystem4Request,
        ) -> Result<crate::ports::CrossCrateSystem4Response> {
            assert_eq!(req.upstream_package, "core-lib");
            assert_eq!(req.downstream_package, "cli-tool");
            let updated_lib = if self.emit_breaking_s4 {
                // Breaking edit: deletes `pub fn compute_score(`! Must be caught by S3* monotonicity!
                "pub mod score;\npub fn format_badge(v: u32) -> String { format!(\"#{v}\") }\n"
            } else {
                // Strictly additive edit: preserves `pub fn compute_score` AND adds `pub fn format_badge`!
                "pub mod score;\npub fn compute_score(x: u32) -> u32 { score::run(x) }\npub fn format_badge(v: u32) -> String { format!(\"#{v}\") }\n"
            };
            Ok(crate::ports::CrossCrateSystem4Response {
                verdict: crate::ports::CrossCrateSystem4Verdict::AmendUpstreamAdditive {
                    updated_upstream_contract_files: vec![FileMutation {
                        path: PathBuf::from("crates/core-lib/src/lib.rs"),
                        content: updated_lib.into(),
                    }],
                    added_symbols: vec!["format_badge".into()],
                    rationale: "Added format_badge helper for cli-tool".into(),
                },
                tokens_used: 140,
            })
        }

        async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
            let pkg = ctx.target_package.as_deref().unwrap_or("core-lib");
            if pkg != "core-lib"
                && ctx
                    .upstream_delta_skeletons
                    .as_deref()
                    .is_some_and(|s| s.contains("compute_score"))
            {
                self.saw_upstream_skeleton_in_wf1
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }
            match (pkg, ctx.ring, ctx.role) {
                ("core-lib", RingKind::Linac, _) => Ok(RfImpulseResponse {
                    summary: "core-lib contract".into(),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content: "pub mod score;\npub fn compute_score(x: u32) -> u32 { score::run(x) }\n"
                                .into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/score.rs"),
                            content: "pub fn run(_x: u32) -> u32 { todo!() }\n".into(),
                        },
                    ],
                    delete_files: Vec::new(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "core-lib".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "score".into(),
                            matter_paths: vec![PathBuf::from("src/score.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/score_adv.rs")],
                            depends_on: Vec::new(),
                        }],
                    }),
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 100,
                }),
                ("core-lib", RingKind::Ps, ModelRole::MatterCoder) => Ok(RfImpulseResponse {
                    summary: "core-lib matter".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/core-lib/src/score.rs"),
                        content: "pub fn run(x: u32) -> u32 { x * 2 }\n".into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 80,
                }),
                ("core-lib", RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "core-lib anti".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/core-lib/tests/score_adv.rs"),
                            content: "#[test] fn t() { assert_eq!(2, 2); }\n".into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 80,
                    })
                }
                ("rpc-tool", RingKind::Linac, _) => {
                    self.rpc_linac_calls
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(RfImpulseResponse {
                        summary: "rpc-tool contract".into(),
                        files: vec![
                            FileMutation {
                                path: PathBuf::from("src/main.rs"),
                                content: "mod rpc;\nfn main() { rpc::serve(); }\n".into(),
                            },
                            FileMutation {
                                path: PathBuf::from("src/rpc.rs"),
                                content: "pub fn serve() {}\n".into(),
                            },
                        ],
                        delete_files: Vec::new(),
                        bunch_plan: Some(BunchPlan {
                            goal_summary: "rpc-tool".into(),
                            contract_paths: vec![PathBuf::from("src/main.rs")],
                            modules: vec![PlannedModule {
                                module_name: "rpc".into(),
                                matter_paths: vec![PathBuf::from("src/rpc.rs")],
                                antimatter_paths: vec![PathBuf::from("tests/rpc_adv.rs")],
                                depends_on: Vec::new(),
                            }],
                        }),
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 90,
                    })
                }
                ("rpc-tool", RingKind::Ps, ModelRole::MatterCoder) => Ok(RfImpulseResponse {
                    summary: "rpc-tool matter".into(),
                    files: vec![FileMutation {
                        path: PathBuf::from("crates/rpc-tool/src/rpc.rs"),
                        content: "pub fn serve() {}\n".into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 70,
                }),
                ("rpc-tool", RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "rpc-tool anti".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/rpc-tool/tests/rpc_adv.rs"),
                            content: "#[test] fn t() { assert!(true); }\n".into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 70,
                    })
                }
                ("cli-tool", RingKind::Linac, _) => Ok(RfImpulseResponse {
                    summary: "cli-tool contract".into(),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/main.rs"),
                            content: "mod cmd;\nfn main() { cmd::exec(); }\n".into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/cmd.rs"),
                            content: "pub fn exec() {}\n".into(),
                        },
                    ],
                    delete_files: Vec::new(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "cli-tool".into(),
                        contract_paths: vec![PathBuf::from("src/main.rs")],
                        modules: vec![PlannedModule {
                            module_name: "cmd".into(),
                            matter_paths: vec![PathBuf::from("src/cmd.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/cmd_adv.rs")],
                            depends_on: Vec::new(),
                        }],
                    }),
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 90,
                }),
                ("cli-tool", RingKind::Ps, ModelRole::MatterCoder | ModelRole::Healer) => {
                    let s4_rejected_breaking = ctx
                        .s4_binding_ruling
                        .as_deref()
                        .is_some_and(|r| r.contains("monotonicity guard blocked"));
                    let body = if s4_rejected_breaking {
                        "pub fn exec() { /* adapted without format_badge */ }\n"
                    } else {
                        "pub fn exec() { /* NEEDS_UPSTREAM_HELPER */ }\n"
                    };
                    Ok(RfImpulseResponse {
                        summary: "cli-tool matter".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/cli-tool/src/cmd.rs"),
                            content: body.into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: Some(
                            "upstream:core-lib: format_badge: Need additive badge formatter in core-lib"
                                .into(),
                        ),
                    contract_compliant: false,
                        tokens_used: 85,
                    })
                }
                ("cli-tool", RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                    Ok(RfImpulseResponse {
                        summary: "cli-tool anti".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("crates/cli-tool/tests/cmd_adv.rs"),
                            content: "#[test] fn t() { assert!(true); }\n".into(),
                        }],
                        delete_files: Vec::new(),
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 70,
                    })
                }
                _ => unreachable!("unexpected super-bunch call: {pkg} {:?} {:?}", ctx.ring, ctx.role),
            }
        }

        async fn evaluate_coherence(&self, _req: &CoherenceRequest) -> Result<CoherenceVerdict> {
            Ok(CoherenceVerdict {
                coherence_score: 0.96,
                rationale: "Super-LHC coherent across all 3 crates".into(),
                tokens_used: 60,
            })
        }
    }

    #[tokio::test]
    async fn super_bunch_wavefront_auto_cascades_enforces_s3_monotonicity_and_executes_additive_cross_crate_backtrack()
     {
        // Case A: Additive cross-crate System 4 backtrack succeeds, preserves sibling `rpc-tool`
        // (`rpc_linac_calls == 1`), emits `CrossCrateBacktrack`, and extracts all 3 crates at Super-LHC!
        let tmp_a = tempfile::tempdir().unwrap();
        let cfg_a = HadronConfig {
            data_dir: tmp_a.path().join("hadron_data"),
            ..Default::default()
        };
        let llm_a = Arc::new(SuperBunchSimLlm {
            emit_breaking_s4: false,
            rpc_linac_calls: std::sync::atomic::AtomicU32::new(0),
            saw_upstream_skeleton_in_wf1: std::sync::atomic::AtomicBool::new(false),
        });
        let bus_a = Arc::new(BroadcastEventBus::default());
        let mut rx_a = bus_a.subscribe();
        let coord_a = OrganismCoordinator::new(
            cfg_a,
            Arc::new(SimMemory::default()),
            Arc::new(SuperBunchSimSandbox),
            llm_a.clone(),
            bus_a,
        );

        let rep_a = coord_a
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Add score computation across core-lib, cli-tool, and rpc-tool".into(),
                workspace_path: tmp_a.path().join("ws_a"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: true,
                focus_paths: Vec::new(),
                reaction: None,
            })
            .await
            .unwrap();

        assert!(rep_a.extracted);
        assert_eq!(rep_a.final_ring, RingKind::Lhc);
        assert_eq!(
            rep_a.extracted_diff.as_deref(),
            Some("super_lhc_atomic_diff(core=true, cli=true, rpc=true)")
        );
        assert_eq!(rep_a.snapshot.bunches.len(), 3);
        assert!(
            llm_a
                .saw_upstream_skeleton_in_wf1
                .load(std::sync::atomic::Ordering::SeqCst),
            "Wavefront 1 crates must receive `upstream_delta_skeletons` from Wavefront 0!"
        );
        assert_eq!(
            llm_a
                .rpc_linac_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            1,
            "Healthy sibling `rpc-tool` in Wavefront 1 must NEVER be re-run when `cli-tool` backtracks to `core-lib`!"
        );

        let mut planned_wfs = Vec::new();
        let mut planned_src = None;
        let mut planned_scores = BTreeMap::new();
        let mut backtracks = Vec::new();
        while let Ok(ev) = rx_a.try_recv() {
            match ev {
                HadronEvent::SuperBunchPlanned {
                    wavefronts,
                    package_scores,
                    planner_source,
                    ..
                } => {
                    planned_wfs = wavefronts;
                    planned_scores = package_scores;
                    planned_src = planner_source;
                }
                HadronEvent::CrossCrateBacktrack {
                    from_package,
                    upstream_package,
                    added_symbols,
                    ..
                } => backtracks.push((from_package, upstream_package, added_symbols)),
                _ => {}
            }
        }
        assert_eq!(planned_src.as_deref(), Some("rfq_bm25"));
        assert!(planned_scores.get("core-lib").copied().unwrap_or(0.0) > 0.0);
        assert!(planned_scores.get("cli-tool").copied().unwrap_or(0.0) > 0.0);
        assert!(planned_scores.get("rpc-tool").copied().unwrap_or(0.0) > 0.0);
        assert_eq!(
            planned_wfs,
            vec![
                vec!["core-lib".to_string()],
                vec!["cli-tool".to_string(), "rpc-tool".to_string()]
            ]
        );
        assert_eq!(
            backtracks,
            vec![(
                "cli-tool".to_string(),
                "core-lib".to_string(),
                vec!["format_badge".to_string()]
            )]
        );

        // Case B: Breaking cross-crate System 4 upstream edit (deleting `pub fn compute_score`) is
        // blocked by S3* `verify_additive_monotonicity` with an `AlgedonicAlert` and zero `CrossCrateBacktrack`!
        let tmp_b = tempfile::tempdir().unwrap();
        let cfg_b = HadronConfig {
            data_dir: tmp_b.path().join("hadron_data"),
            ..Default::default()
        };
        let llm_b = Arc::new(SuperBunchSimLlm {
            emit_breaking_s4: true,
            rpc_linac_calls: std::sync::atomic::AtomicU32::new(0),
            saw_upstream_skeleton_in_wf1: std::sync::atomic::AtomicBool::new(false),
        });
        let bus_b = Arc::new(BroadcastEventBus::default());
        let mut rx_b = bus_b.subscribe();
        let coord_b = OrganismCoordinator::new(
            cfg_b,
            Arc::new(SimMemory::default()),
            Arc::new(SuperBunchSimSandbox),
            llm_b,
            bus_b,
        );

        let rep_b = coord_b
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Add score computation across core-lib, cli-tool, and rpc-tool".into(),
                workspace_path: tmp_b.path().join("ws_b"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: vec!["core-lib".into(), "cli-tool".into(), "rpc-tool".into()],
                wavefront_auto: false,
                focus_paths: Vec::new(),
                reaction: None,
            })
            .await
            .unwrap();
        assert!(rep_b.extracted);
        assert!(
            rep_b
                .snapshot
                .algedonic_alerts
                .iter()
                .any(|a| a.contains("S3* monotonicity guard rejected")),
            "expected S3* monotonicity rejection alert, got: {:?}",
            rep_b.snapshot.algedonic_alerts
        );
        let mut saw_backtrack_b = false;
        while let Ok(ev) = rx_b.try_recv() {
            if matches!(ev, HadronEvent::CrossCrateBacktrack { .. }) {
                saw_backtrack_b = true;
            }
        }
        assert!(
            !saw_backtrack_b,
            "rejected breaking upstream System 4 edit must never emit CrossCrateBacktrack"
        );

        // Case C (`D19.1`): Abstract prompt with zero package/symbol/stem/doc overlap (`max_score == 0.0`)
        // falls back cleanly to `LlmPort::plan_super_bunch` and records `planner_source == "llm_fallback"`.
        let tmp_c = tempfile::tempdir().unwrap();
        let cfg_c = HadronConfig {
            data_dir: tmp_c.path().join("hadron_data"),
            ..Default::default()
        };
        let llm_c = Arc::new(SuperBunchSimLlm {
            emit_breaking_s4: false,
            rpc_linac_calls: std::sync::atomic::AtomicU32::new(0),
            saw_upstream_skeleton_in_wf1: std::sync::atomic::AtomicBool::new(false),
        });
        let bus_c = Arc::new(BroadcastEventBus::default());
        let mut rx_c = bus_c.subscribe();
        let coord_c = OrganismCoordinator::new(
            cfg_c,
            Arc::new(SimMemory::default()),
            Arc::new(SuperBunchSimSandbox),
            llm_c,
            bus_c,
        );
        let rep_c = coord_c
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Synthesize abstract quantum harmony".into(),
                workspace_path: tmp_c.path().join("ws_c"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: true,
                focus_paths: Vec::new(),
                reaction: None,
            })
            .await
            .unwrap();
        assert!(rep_c.extracted);
        let mut fallback_src = None;
        while let Ok(ev) = rx_c.try_recv() {
            if let HadronEvent::SuperBunchPlanned { planner_source, .. } = ev {
                fallback_src = planner_source;
            }
        }
        assert_eq!(fallback_src.as_deref(), Some("llm_fallback"));
    }

    #[tokio::test]
    async fn hybrid_multi_pool_oxygen_coulomb_rescues_local_helium_to_cloud_carbon_and_relaxes() {
        use crate::config::EndpointLocality;
        use async_trait::async_trait;

        #[derive(Default)]
        struct HybridPoolSimLlm {
            ps_matter_calls: std::sync::atomic::AtomicU32,
            sps_healer_calls: std::sync::atomic::AtomicU32,
            probed_pools: Mutex<Vec<Option<String>>>,
        }

        #[async_trait]
        impl LlmPort for HybridPoolSimLlm {
            async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
                self.list_pool_models(None).await
            }

            async fn list_pool_models(
                &self,
                pool_name: Option<&str>,
            ) -> Result<Vec<ModelDescriptor>> {
                self.probed_pools
                    .lock()
                    .unwrap()
                    .push(pool_name.map(str::to_string));
                match pool_name {
                    Some("local_router") => Ok(vec![ModelDescriptor {
                        id: "qwen3-coder-30b-a3b".into(),
                        display_name: None,
                        provider: crate::config::ProviderKind::OpenAiCompat,
                        owned_by: Some("vllm".into()),
                    }]),
                    None => Ok(vec![
                        ModelDescriptor {
                            id: "gemini-helium".into(),
                            display_name: None,
                            provider: crate::config::ProviderKind::Gemini,
                            owned_by: Some("google".into()),
                        },
                        ModelDescriptor {
                            id: "gemini-4-carbon".into(),
                            display_name: None,
                            provider: crate::config::ProviderKind::Gemini,
                            owned_by: Some("google".into()),
                        },
                    ]),
                    other => Err(HadronError::Config(format!("unexpected pool {other:?}"))),
                }
            }

            async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
                match (ctx.ring, ctx.role) {
                    (RingKind::Linac, ModelRole::SpecArchitect) => {
                        assert_eq!(ctx.pool_name, None);
                        assert_eq!(ctx.model_id, "gemini-4-carbon");
                        SimLlm.execute_rf_impulse(ctx).await
                    }
                    (RingKind::Ps, ModelRole::AntimatterFalsifier) => {
                        assert_eq!(ctx.pool_name.as_deref(), Some("local_router"));
                        assert_eq!(ctx.model_id, "qwen3-coder-30b-a3b");
                        SimLlm.execute_rf_impulse(ctx).await
                    }
                    (RingKind::Ps, ModelRole::MatterCoder | ModelRole::Healer) => {
                        let n = self
                            .ps_matter_calls
                            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let content = match n {
                            0 => {
                                assert_eq!(ctx.pool_name.as_deref(), Some("local_router"));
                                assert_eq!(ctx.model_id, "qwen3-coder-30b-a3b");
                                "pub fn add(a: u32, b: u32) -> u32 { a + b } // COMPILE_ERR_V1"
                            }
                            1 => {
                                assert_eq!(ctx.pool_name.as_deref(), Some("local_router"));
                                assert_eq!(ctx.model_id, "qwen3-coder-30b-a3b");
                                "pub fn add(a: u32, b: u32) -> u32 { a + b } // COMPILE_ERR_V2"
                            }
                            2 => {
                                // Coulomb rescue tunnels across pools to Cloud Gemini Carbon!
                                assert_eq!(ctx.pool_name, None);
                                assert_eq!(ctx.model_id, "gemini-4-carbon");
                                "pub fn add(a: u32, b: u32) -> u32 { a + b + 1 } // LOW_FOCUS BUGGY_V1"
                            }
                            _ => {
                                // Immediate ground-state relaxation back to local_router Helium!
                                assert_eq!(ctx.pool_name.as_deref(), Some("local_router"));
                                assert_eq!(ctx.model_id, "qwen3-coder-30b-a3b");
                                "pub fn add(a: u32, b: u32) -> u32 { a + b + 1 } // BUGGY_V1"
                            }
                        };
                        Ok(RfImpulseResponse {
                            summary: format!("Hybrid PS step {n}"),
                            files: vec![FileMutation {
                                path: PathBuf::from("src/impl_mod.rs"),
                                content: content.to_string(),
                            }],
                            delete_files: Vec::new(),
                            bunch_plan: None,
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 180,
                        })
                    }
                    (RingKind::Sps, ModelRole::Healer) => {
                        let n = self
                            .sps_healer_calls
                            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let content = match n {
                            0 => {
                                assert_eq!(ctx.pool_name.as_deref(), Some("local_router"));
                                "pub fn add(a: u32, b: u32) -> u32 { a + b + 2 } // BUGGY_V1_STILL"
                            }
                            _ => {
                                assert_eq!(ctx.pool_name, None);
                                assert_eq!(ctx.model_id, "gemini-4-carbon");
                                "pub fn add(a: u32, b: u32) -> u32 { a + b }"
                            }
                        };
                        Ok(RfImpulseResponse {
                            summary: "Hybrid SPS repair".into(),
                            files: vec![FileMutation {
                                path: PathBuf::from("src/impl_mod.rs"),
                                content: content.to_string(),
                            }],
                            delete_files: Vec::new(),
                            bunch_plan: None,
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 240,
                        })
                    }
                    _ => SimLlm.execute_rf_impulse(ctx).await,
                }
            }

            async fn evaluate_coherence(&self, req: &CoherenceRequest) -> Result<CoherenceVerdict> {
                assert_eq!(req.pool_name, None);
                assert_eq!(req.model_id, "gemini-4-carbon");
                Ok(CoherenceVerdict {
                    coherence_score: 0.96,
                    rationale: "Hybrid local+cloud extracted cleanly".into(),
                    tokens_used: 90,
                })
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let toml_src = format!(
            r#"
            data_dir = "{}"

            [llm]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            api_key_env = "GEMINI_API_KEY"
            default_model = "gemini-helium"

            [llm.pools.local_router]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:8888/v1"
            locality = "local"
            max_concurrent = 2

            [topology]
            default_reaction = "oxygen"
            coulomb_barrier_attempts = 2

            [topology.elements.helium]
            pool = "local_router"
            model = "qwen3-coder-30b-a3b"
            reasoning_effort = "medium"
            "#,
            tmp.path().join("hadron_data").display()
        );
        let cfg = HadronConfig::from_toml_str(&toml_src).unwrap();
        let llm = Arc::new(HybridPoolSimLlm::default());
        let bus = Arc::new(BroadcastEventBus::default());
        let mut rx = bus.subscribe();
        let coord = OrganismCoordinator::new(
            cfg,
            Arc::new(SimMemory::default()),
            Arc::new(CoulombOxygenSimSandbox),
            llm.clone(),
            bus,
        );

        let rep = coord
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Hybrid local+cloud Coulomb rescue test".into(),
                workspace_path: tmp.path().join("ws"),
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
        assert!(rep.extracted);

        // Both reachable pools (`None` + `Some("local_router")`) must have been probed at `t = 0`!
        let mut probed = llm.probed_pools.lock().unwrap().clone();
        probed.sort();
        assert_eq!(probed, vec![None, Some("local_router".to_string())]);

        // Verify emitted `RfImpulseCompleted` carries exact `pool_name` & `locality`
        let mut local_impulses = 0usize;
        let mut cloud_impulses = 0usize;
        while let Ok(ev) = rx.try_recv() {
            if let HadronEvent::RfImpulseCompleted {
                pool_name,
                locality,
                element_tier,
                ..
            } = ev
            {
                match element_tier {
                    ElementTier::Helium => {
                        assert_eq!(pool_name.as_deref(), Some("local_router"));
                        assert_eq!(locality, Some(EndpointLocality::Local));
                        local_impulses += 1;
                    }
                    ElementTier::Carbon => {
                        assert_eq!(pool_name, None);
                        assert_eq!(locality, Some(EndpointLocality::Cloud));
                        cloud_impulses += 1;
                    }
                    other => panic!("unexpected tier {other:?}"),
                }
            }
        }
        assert!(local_impulses >= 4 && cloud_impulses >= 3);
    }

    type RecordedCortexWrite = (String, Option<f32>, CerebroMemoryType, String);
    type RecordedCortexAssoc = (String, String, String, f32, String);

    #[derive(Default)]
    struct D24CortexSimMemory {
        shared_writes: Mutex<Vec<RecordedCortexWrite>>,
        private_writes: Mutex<Vec<RecordedCortexWrite>>,
        episode_steps: Mutex<Vec<(String, String)>>,
        episode_ended: Mutex<Option<String>>,
        associations: Mutex<Vec<RecordedCortexAssoc>>,
        outcomes: Mutex<Vec<(String, bool)>>,
        schemas_created: Mutex<Vec<(String, Vec<String>)>>,
        dreams: Mutex<Vec<(Option<String>, usize)>>,
    }

    #[async_trait]
    impl MemoryPort for D24CortexSimMemory {
        async fn bootstrap_session(&self, _q: &str, _a: &str) -> Result<String> {
            Ok(concat!(
                "## Skills (distilled competence)\n",
                "- Prefer saturating arithmetic in Rust u32 contracts\n\n",
                "## Critical alerts (BTSP / RPE)\n",
                "- [BTSP] [lang:rust] Avoid unchecked `+` on adversarial boundary u32 inputs\n",
                "- [BTSP] [lang:typescript] Always write `import type` under Node 22 ESM\n\n",
                "## Relevant procedures\n",
                "- [lang:rust] Replace `+` with `.saturating_add(...)`\n",
                "- [lang:typescript] Explicit `.ts` import extensions required\n"
            )
            .to_string())
        }

        async fn remember(&self, req: RememberRequest) -> Result<String> {
            let out = self.remember_with_outcome(req).await?;
            Ok(out.id)
        }

        async fn remember_with_outcome(&self, req: RememberRequest) -> Result<RememberOutcome> {
            let (agent, vis) = req.scope.wire_agent_and_visibility();
            let is_anomaly = req.content.contains("CRITICAL ANOMALY");
            let id = format!("mem_{}", Uuid::new_v4().simple());
            if vis == "shared" {
                self.shared_writes.lock().unwrap().push((
                    agent,
                    req.salience,
                    req.memory_type,
                    req.content,
                ));
            } else {
                self.private_writes.lock().unwrap().push((
                    agent,
                    req.salience,
                    req.memory_type,
                    req.content,
                ));
            }
            Ok(RememberOutcome {
                id,
                layer: if is_anomaly && req.salience.is_none() {
                    "long_term".to_string()
                } else {
                    "working".to_string()
                },
                salience: req.salience.unwrap_or(0.85),
                jepa_prediction_error: is_anomaly.then_some(0.74),
                jepa_surprise_z: is_anomaly.then_some(3.15),
                btsp_plateau: is_anomaly && req.salience.is_none(),
            })
        }

        async fn recall(&self, _q: RecallQuery) -> Result<Vec<RecalledMemory>> {
            Ok(Vec::new())
        }

        async fn find_relevant_procedures(
            &self,
            query: crate::ports::ProcedureQuery,
        ) -> Result<Vec<RecalledMemory>> {
            let candidates = vec![
                RecalledMemory {
                    id: "proc_rust_bad".to_string(),
                    content: "[lang:rust] Stale repair hint".to_string(),
                    memory_type: CerebroMemoryType::Procedural,
                    score: 0.80,
                    tags: vec![
                        "hadron:repair".to_string(),
                        "lang:rust".to_string(),
                        "diag:test:test-fail".to_string(),
                    ],
                    is_skill_champion: true,
                    btsp_plateau: false,
                    rpe_alert: false,
                    last_rpe: None,
                },
                RecalledMemory {
                    id: "proc_ts_foreign".to_string(),
                    content: "[lang:typescript] Foreign TS import type fix".to_string(),
                    memory_type: CerebroMemoryType::Procedural,
                    score: 0.99,
                    tags: vec!["hadron:repair".to_string(), "lang:typescript".to_string()],
                    is_skill_champion: true,
                    btsp_plateau: false,
                    rpe_alert: false,
                    last_rpe: None,
                },
            ];
            Ok(crate::ports::filter_and_rank_procedures_for_language(
                candidates,
                query.target_language,
                query.limit,
            ))
        }

        async fn find_matching_schemas(&self, query: SchemaQuery) -> Result<Vec<RecalledMemory>> {
            let candidates = vec![
                RecalledMemory {
                    id: "schema_rust_1".to_string(),
                    content: "[lang:rust] Trait methods should specify overflow semantics"
                        .to_string(),
                    memory_type: CerebroMemoryType::Schematic,
                    score: 0.88,
                    tags: vec!["hadron:schema".to_string(), "lang:rust".to_string()],
                    ..Default::default()
                },
                RecalledMemory {
                    id: "schema_ts_1".to_string(),
                    content: "[lang:typescript] Foreign TS schema".to_string(),
                    memory_type: CerebroMemoryType::Schematic,
                    score: 0.95,
                    tags: vec!["hadron:schema".to_string(), "lang:typescript".to_string()],
                    ..Default::default()
                },
            ];
            Ok(crate::ports::filter_schemas_for_language(
                candidates,
                query.target_language,
                query.limit,
            ))
        }

        async fn store_repair_skill(&self, _req: StoreSkillRequest) -> Result<String> {
            Ok("proc_rust_win".to_string())
        }

        async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
            self.outcomes
                .lock()
                .unwrap()
                .push((procedure_id.to_string(), won));
            Ok(())
        }

        async fn associate_memories(
            &self,
            source_id: &str,
            target_id: &str,
            link_type: &str,
            weight: f32,
            agent_id: &str,
        ) -> Result<()> {
            self.associations.lock().unwrap().push((
                source_id.to_string(),
                target_id.to_string(),
                link_type.to_string(),
                weight,
                agent_id.to_string(),
            ));
            Ok(())
        }

        async fn episode_start(&self, _title: &str, agent_id: &str) -> Result<String> {
            assert_eq!(agent_id, HADRON_CORTEX_AGENT_ID);
            Ok("ep_d24_1".to_string())
        }

        async fn episode_add_step(
            &self,
            episode_id: &str,
            description: &str,
            memory_id: Option<&str>,
            agent_id: &str,
        ) -> Result<u32> {
            assert_eq!(episode_id, "ep_d24_1");
            assert_eq!(agent_id, HADRON_CORTEX_AGENT_ID);
            let mut guard = self.episode_steps.lock().unwrap();
            guard.push((
                description.to_string(),
                memory_id.unwrap_or_default().to_string(),
            ));
            Ok(guard.len() as u32)
        }

        async fn episode_end(
            &self,
            episode_id: &str,
            summary: Option<&str>,
            agent_id: &str,
        ) -> Result<()> {
            assert_eq!(episode_id, "ep_d24_1");
            assert_eq!(agent_id, HADRON_CORTEX_AGENT_ID);
            *self.episode_ended.lock().unwrap() = summary.map(str::to_string);
            Ok(())
        }

        async fn create_schema(&self, req: CreateSchemaRequest) -> Result<String> {
            self.schemas_created
                .lock()
                .unwrap()
                .push((req.content, req.tags));
            Ok("schema_distilled_1".to_string())
        }

        async fn ingest_reference_file(&self, _p: &Path, _t: Vec<String>) -> Result<usize> {
            Ok(0)
        }

        async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
            self.trigger_dream_with_budget(agent_id, 10).await
        }

        async fn trigger_dream_with_budget(
            &self,
            agent_id: Option<&str>,
            max_llm_calls: usize,
        ) -> Result<DreamReport> {
            self.dreams
                .lock()
                .unwrap()
                .push((agent_id.map(str::to_string), max_llm_calls));
            Ok(DreamReport {
                summary: "micro-dream ok".to_string(),
                consolidated_count: 4,
                jepa_steps: 3,
                jepa_pairs_trained: 10,
                jepa_loss: Some(1.42),
                cerebellum_steps: 2,
            })
        }
    }

    #[derive(Default)]
    struct D24TwoStepHealerSimLlm {
        sps_heals: std::sync::atomic::AtomicU32,
        linac_saw_it: std::sync::atomic::AtomicBool,
        lhc_saw_it: std::sync::atomic::AtomicBool,
    }

    #[async_trait]
    impl LlmPort for D24TwoStepHealerSimLlm {
        async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
            Ok(Vec::new())
        }

        async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
            match ctx.role {
                ModelRole::SpecArchitect => {
                    let it = ctx.l5_it_context.as_deref().unwrap_or("");
                    assert!(
                        it.contains("Prefer saturating arithmetic")
                            && it.contains("schema_rust_1")
                            && !it.contains("schema_ts_1"),
                        "Linac must receive Rust IT context + Rust schema and exclude foreign TS schema, got: {it}"
                    );
                    assert!(
                        ctx.l5_pt_directives.is_none(),
                        "Linac must not receive raw PT effector directives"
                    );
                    self.linac_saw_it
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    SimLlm.execute_rf_impulse(ctx).await
                }
                ModelRole::MatterCoder | ModelRole::AntimatterFalsifier => {
                    let pt = ctx.l5_pt_directives.as_deref().unwrap_or("");
                    assert!(
                        pt.contains("[lang:rust]") && !pt.contains("[lang:typescript]"),
                        "PS effector prompts must receive language-firewalled PT directives without foreign TS bullets, got: {pt}"
                    );
                    assert!(ctx.l5_it_context.is_none());
                    SimLlm.execute_rf_impulse(ctx).await
                }
                ModelRole::Healer => {
                    let pt = ctx.l5_pt_directives.as_deref().unwrap_or("");
                    assert!(pt.contains("[lang:rust]") && !pt.contains("[lang:typescript]"));
                    assert!(
                        ctx.recalled_memories
                            .iter()
                            .any(|m| m.id == "proc_rust_bad")
                            && !ctx
                                .recalled_memories
                                .iter()
                                .any(|m| m.id == "proc_ts_foreign"),
                        "SPS Healer must receive language-firewalled Rust PT procedures only"
                    );
                    let attempt = self
                        .sps_heals
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if attempt == 0 {
                        // Attempt 1 fails to resolve `BUGGY_V1` -> triggers negative RPE (`false`) on `proc_rust_bad`!
                        Ok(RfImpulseResponse {
                            summary: "Applied stale add+2 repair".to_string(),
                            files: vec![FileMutation {
                                path: PathBuf::from("src/impl_mod.rs"),
                                content:
                                    "pub fn add(a: u32, b: u32) -> u32 { a + b + 2 } // BUGGY_V1"
                                        .to_string(),
                            }],
                            delete_files: Vec::new(),
                            bunch_plan: None,
                            applied_skill_id: None,
                            contract_amendment_requested: None,
                            contract_compliant: false,
                            tokens_used: 180,
                        })
                    } else {
                        SimLlm.execute_rf_impulse(ctx).await
                    }
                }
                _ => unreachable!(),
            }
        }

        async fn evaluate_coherence(&self, req: &CoherenceRequest) -> Result<CoherenceVerdict> {
            let it = req.l5_it_context.as_deref().unwrap_or("");
            assert!(
                it.contains("Prefer saturating arithmetic") && it.contains("schema_rust_1"),
                "LHC CoherenceCritic must receive IT architectural context"
            );
            self.lhc_saw_it
                .store(true, std::sync::atomic::Ordering::SeqCst);
            SimLlm.evaluate_coherence(req).await
        }
    }

    #[tokio::test]
    async fn d24_layer5_it_pt_routing_bidirectional_rpe_causal_episode_and_zero_cost_micro_dream_work()
     {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = HadronConfig {
            data_dir: tmp.path().join("hadron_data"),
            ..Default::default()
        };

        let memory = Arc::new(D24CortexSimMemory::default());
        let sandbox = Arc::new(SimSandbox);
        let llm = Arc::new(D24TwoStepHealerSimLlm::default());
        let bus = Arc::new(BroadcastEventBus::default());
        let mut rx = bus.subscribe();

        let coord = OrganismCoordinator::new(cfg, memory.clone(), sandbox, llm.clone(), bus);
        let rep = coord
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Build saturating u32 adder with D24 Layer-5 cognition".into(),
                workspace_path: tmp.path().join("ws"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: false,
                focus_paths: Vec::new(),
                reaction: None,
            })
            .await
            .unwrap();
        assert!(rep.extracted);
        assert!(llm.linac_saw_it.load(std::sync::atomic::Ordering::SeqCst));
        assert!(llm.lhc_saw_it.load(std::sync::atomic::Ordering::SeqCst));

        // 1. Four-identity D3 & BTSP salience contract:
        //    - Every Shared write uses `"hadron:cortex"` and `salience == None` (never leaking raw `BUGGY_V1` / `HEALED_V2` source!)
        //    - Every Private beam write uses `"hadron:matter:*"` / `"hadron:antimatter:*"` and `salience == Some(0.25)`
        {
            let shared = memory.shared_writes.lock().unwrap();
            assert!(!shared.is_empty());
            for (agent, sal, _kind, body) in shared.iter() {
                assert_eq!(agent, HADRON_CORTEX_AGENT_ID);
                assert_eq!(
                    *sal, None,
                    "shared hadron:cortex writes must leave salience: None for BTSP"
                );
                assert!(
                    !body.contains("BUGGY_V1") && !body.contains("HEALED_V2"),
                    "shared hadron:cortex steps must remain 100% D3-clean, got: {body}"
                );
            }
            let private = memory.private_writes.lock().unwrap();
            assert!(!private.is_empty());
            for (agent, sal, _kind, _body) in private.iter() {
                assert!(
                    agent.starts_with("hadron:matter:") || agent.starts_with("hadron:antimatter:")
                );
                assert_eq!(*sal, Some(0.25));
            }
        }

        // 2. Bidirectional `cerebellum_v1` RPE supervision:
        //    Attempt 1 failed -> penalized `("proc_rust_bad", false)`
        //    Attempt 2 succeeded -> minted & rewarded `("proc_rust_win", true)`
        assert_eq!(
            *memory.outcomes.lock().unwrap(),
            vec![
                ("proc_rust_bad".to_string(), false),
                ("proc_rust_win".to_string(), true),
            ]
        );

        // 3. `>= 8`-step causal episode spine (`MIN_TRAIN_PAIRS = 8` readiness in 1 run) + LHC schema + `$0` micro-dream:
        let steps = memory.episode_steps.lock().unwrap().clone();
        assert!(
            steps.len() >= 9,
            "expected >= 9 causal episode steps (>= 8 pairs) in 1 run, got {}: {steps:?}",
            steps.len()
        );
        assert!(memory.episode_ended.lock().unwrap().is_some());
        assert!(memory.associations.lock().unwrap().len() >= 7);

        let schemas = memory.schemas_created.lock().unwrap().clone();
        assert_eq!(schemas.len(), 1);
        assert!(schemas[0].1.contains(&"lang:rust".to_string()));

        assert_eq!(
            *memory.dreams.lock().unwrap(),
            vec![(Some(HADRON_DREAM_AGENT_ID.to_string()), 0)],
            "post-extraction auto_micro_dream must run under hadron:dream with $0 max_llm_calls = 0"
        );

        let mut saw_btsp_event = false;
        let mut saw_micro_dream_event = false;
        while let Ok(ev) = rx.try_recv() {
            if let HadronEvent::CerebroActivity { op, .. } = ev {
                if op == "btsp_plateau" {
                    saw_btsp_event = true;
                } else if op == "micro_dream" {
                    saw_micro_dream_event = true;
                }
            }
        }
        assert!(
            saw_btsp_event,
            "expected btsp_plateau CerebroActivity event"
        );
        assert!(
            saw_micro_dream_event,
            "expected micro_dream CerebroActivity event before RunCompleted"
        );
    }

    #[tokio::test]
    async fn d25_spin_schedule_exhausts_local_loops_and_efforts_before_coulomb_escalation() {
        type RecordedSpinCall = (String, Option<u32>, Option<String>);

        #[derive(Default)]
        struct SpinTrackingLlm {
            matter_calls: std::sync::Mutex<Vec<RecordedSpinCall>>,
        }

        #[async_trait::async_trait]
        impl LlmPort for SpinTrackingLlm {
            async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
                Ok(vec![
                    ModelDescriptor {
                        id: "dory2-loopdraft:4b".into(),
                        display_name: None,
                        provider: crate::ProviderKind::OpenAiCompat,
                        owned_by: Some("flm".into()),
                    },
                    ModelDescriptor {
                        id: "gemini-helium".into(),
                        display_name: None,
                        provider: crate::ProviderKind::Gemini,
                        owned_by: Some("google".into()),
                    },
                    ModelDescriptor {
                        id: "gemini-4-carbon".into(),
                        display_name: None,
                        provider: crate::ProviderKind::Gemini,
                        owned_by: Some("google".into()),
                    },
                ])
            }

            async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
                match ctx.role {
                    ModelRole::SpecArchitect => SimLlm.execute_rf_impulse(ctx).await,
                    ModelRole::AntimatterFalsifier => SimLlm.execute_rf_impulse(ctx).await,
                    ModelRole::MatterCoder | ModelRole::Healer
                        if ctx.polarity == Polarity::Matter =>
                    {
                        let call_num = {
                            let mut guard = self.matter_calls.lock().unwrap();
                            guard.push((
                                ctx.model_id.clone(),
                                ctx.active_num_loops,
                                ctx.reasoning_effort.clone(),
                            ));
                            guard.len()
                        };
                        // Fail first 3 local Hydrogen spin steps (`k = 1, 2, 4`) in PS, then succeed cleanly ("HEALED_V2") on Orbit 4 (`Carbon⚡` Coulomb rescue)!
                        if call_num <= 3 {
                            let pad = "x".repeat(call_num);
                            Ok(RfImpulseResponse {
                                summary: format!("Local spin attempt {call_num}"),
                                files: vec![FileMutation {
                                    path: PathBuf::from("src/impl_mod.rs"),
                                    content: format!(
                                        "pub fn add_clamped(a: u32, b: u32) -> u32 {{ a + b }} // COMPILE_ERR_{pad}"
                                    ),
                                }],
                                delete_files: Vec::new(),
                                bunch_plan: None,
                                applied_skill_id: None,
                                contract_amendment_requested: None,
                                contract_compliant: false,
                                tokens_used: 110,
                            })
                        } else {
                            Ok(RfImpulseResponse {
                                summary: "Coulomb Carbon rescue".into(),
                                files: vec![FileMutation {
                                    path: PathBuf::from("src/impl_mod.rs"),
                                    content: "pub fn add_clamped(a: u32, b: u32) -> u32 { a.saturating_add(b) } // HEALED_V2".into(),
                                }],
                                delete_files: Vec::new(),
                                bunch_plan: None,
                                applied_skill_id: None,
                                contract_amendment_requested: None,
                                contract_compliant: false,
                                tokens_used: 240,
                            })
                        }
                    }
                    _ => SimLlm.execute_rf_impulse(ctx).await,
                }
            }

            async fn evaluate_coherence(&self, req: &CoherenceRequest) -> Result<CoherenceVerdict> {
                SimLlm.evaluate_coherence(req).await
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let toml_src = r#"
            [llm.pools.local_npu]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:52625/v1"
            locality = "local"
            max_concurrent = 1

            [llm.pools.cloud_gemini]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            api_key_env = "GEMINI_API_KEY"
            locality = "cloud"

            [topology]
            default_reaction = "cno_cycle"
            coulomb_barrier_attempts = 2
            verify_ignition_models = false

            [topology.elements]
            helium = { pool = "cloud_gemini", model = "gemini-helium" }
            carbon = { pool = "cloud_gemini", model = "gemini-4-carbon" }

            [topology.elements.hydrogen]
            pool = "local_npu"
            model = "dory2-loopdraft:4b"
            envelope_format = "fenced_files"
            loop_schedule = [1, 2, 4]
            effort_schedule = ["none", "low", "high"]
        "#;
        let mut cfg = HadronConfig::from_toml_str(toml_src).unwrap();
        cfg.data_dir = tmp.path().join("hadron_data");

        let memory = Arc::new(SimMemory::default());
        let sandbox = Arc::new(CoulombOxygenSimSandbox);
        let llm = Arc::new(SpinTrackingLlm::default());
        let bus = Arc::new(BroadcastEventBus::default());
        let mut rx = bus.subscribe();

        let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm.clone(), bus);
        let rep = coord
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Verify D25 spin escalation before Coulomb".into(),
                workspace_path: tmp.path().join("ws"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: false,
                focus_paths: Vec::new(),
                reaction: Some("cno_cycle".into()),
            })
            .await
            .unwrap();
        assert!(rep.extracted);

        let calls = llm.matter_calls.lock().unwrap().clone();
        assert_eq!(
            calls,
            vec![
                (
                    "dory2-loopdraft:4b".to_string(),
                    Some(1),
                    Some("none".to_string())
                ),
                (
                    "dory2-loopdraft:4b".to_string(),
                    Some(2),
                    Some("low".to_string())
                ),
                (
                    "dory2-loopdraft:4b".to_string(),
                    Some(4),
                    Some("high".to_string())
                ),
                ("gemini-4-carbon".to_string(), None, None),
            ],
            "PF-02 must exhaust all 3 local spin steps [1/none -> 2/low -> 4/high] before firing Carbon Coulomb!"
        );

        let mut observed_loops = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let HadronEvent::RfImpulseCompleted {
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                active_num_loops,
                active_reasoning_effort,
                ..
            } = ev
            {
                observed_loops.push((active_num_loops, active_reasoning_effort));
            }
        }
        assert_eq!(
            observed_loops,
            vec![
                (Some(1), Some("none".to_string())),
                (Some(2), Some("low".to_string())),
                (Some(4), Some("high".to_string())),
                (None, None),
            ]
        );
    }

    #[tokio::test]
    async fn d25_opt_in_harvest_vault_records_ps_and_sps_trajectories_btsp_and_d3_rollout_bundle() {
        use crate::distill::EnvelopeFormat;
        use crate::distill_vault::{
            DistillExportFormat, DistillExportOptions, DistillPriorityFilter,
            compute_distill_stats, export_distill_dataset, load_harvest_corpus,
        };

        let tmp = tempfile::tempdir().unwrap();
        let harvest_dir = tmp.path().join("harvest_vault");
        let mut cfg = HadronConfig {
            data_dir: tmp.path().join("hadron_data"),
            ..Default::default()
        };
        cfg.distill.enabled = true;
        cfg.distill.harvest_dir = Some(harvest_dir.clone());

        let memory = Arc::new(D24CortexSimMemory::default());
        let sandbox = Arc::new(SimSandbox);
        let llm = Arc::new(D24TwoStepHealerSimLlm::default());
        let bus = Arc::new(BroadcastEventBus::default());

        let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm, bus);
        let rep = coord
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Build saturating u32 adder and harvest RLVR trajectory".into(),
                workspace_path: tmp.path().join("ws"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: false,
                focus_paths: Vec::new(),
                reaction: None,
            })
            .await
            .unwrap();
        assert!(rep.extracted);

        let (records, bundles) = load_harvest_corpus(&harvest_dir).unwrap();
        assert_eq!(
            records.len(),
            3,
            "expected 1 PS Matter impulse + 2 SPS Matter Healer impulses in harvest.jsonl"
        );
        assert!(records.iter().all(|r| r.polarity == Polarity::Matter));
        assert!(records.iter().all(|r| r.terminal_extracted));
        assert!(records.iter().any(|r| r.btsp_plateau));
        assert!(
            records.last().unwrap().reward.raw_reward > records[0].reward.raw_reward,
            "winning SPS repair must score strictly higher than initial buggy draft"
        );
        assert_eq!(bundles.len(), 1, "expected 1 D3-sealed RolloutBundle");
        let (bundle_dir, manifest) = &bundles[0];
        assert!(bundle_dir.join("base_workspace").is_dir());
        assert!(bundle_dir.join("antimatter_overlay").is_dir());
        assert!(!manifest.student_prompt.user.contains("adversarial"));

        // Export all 4 schemas and verify non-empty valid JSONL!
        for (fmt, fname) in [
            (DistillExportFormat::SftDirect, "sft_direct.jsonl"),
            (DistillExportFormat::SftRepair, "sft_repair.jsonl"),
            (DistillExportFormat::Dpo, "dpo.jsonl"),
            (DistillExportFormat::Grpo, "grpo.jsonl"),
        ] {
            let out_p = tmp.path().join(fname);
            let er = export_distill_dataset(&DistillExportOptions {
                in_dir: harvest_dir.clone(),
                out_file: out_p.clone(),
                format: fmt,
                envelope: EnvelopeFormat::FencedFiles,
                priority_filter: DistillPriorityFilter::All,
                min_dpo_margin: 0.15,
            })
            .unwrap();
            assert!(
                er.exported_rows >= 1,
                "expected >= 1 exported row for {fmt:?}, got 0"
            );
        }

        let stats = compute_distill_stats(&harvest_dir).unwrap();
        assert_eq!(stats.extracted_particles, 1);
        assert_eq!(stats.total_bundles, 1);
        assert!(stats.btsp_records >= 1);
    }

    #[tokio::test]
    async fn d25_local_student_sse_stall_fails_over_to_coulomb_carbon_without_aborting_run() {
        use crate::EnvelopeFormat;
        use crate::config::{EndpointLocality, LlmPoolConfig};
        use crate::distill_vault::load_harvest_corpus;
        use crate::topology::{ElementBinding, ElementEndpointConfig};

        struct LocalStallThenCarbonRescueLlm {
            local_calls: std::sync::atomic::AtomicU32,
            carbon_calls: std::sync::atomic::AtomicU32,
        }

        #[async_trait]
        impl LlmPort for LocalStallThenCarbonRescueLlm {
            async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
                Ok(vec![
                    ModelDescriptor {
                        id: "dory2-loopdraft:4b".into(),
                        display_name: None,
                        provider: crate::ProviderKind::OpenAiCompat,
                        owned_by: None,
                    },
                    ModelDescriptor {
                        id: "gemini-helium".into(),
                        display_name: None,
                        provider: crate::ProviderKind::Gemini,
                        owned_by: None,
                    },
                    ModelDescriptor {
                        id: "gemini-4-carbon".into(),
                        display_name: None,
                        provider: crate::ProviderKind::Gemini,
                        owned_by: None,
                    },
                ])
            }

            async fn list_pool_models(
                &self,
                _pool_name: Option<&str>,
            ) -> Result<Vec<ModelDescriptor>> {
                self.list_models().await
            }

            async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
                match ctx.role {
                    ModelRole::SpecArchitect => Ok(RfImpulseResponse {
                        summary: "Contract".into(),
                        files: vec![
                            FileMutation {
                                path: PathBuf::from("src/lib.rs"),
                                content: "pub mod impl_mod;\n".into(),
                            },
                            FileMutation {
                                path: PathBuf::from("src/impl_mod.rs"),
                                content: "pub fn f() -> u32 { todo!() }\n".into(),
                            },
                        ],
                        delete_files: vec![],
                        bunch_plan: Some(BunchPlan {
                            goal_summary: "test".into(),
                            contract_paths: vec![PathBuf::from("src/lib.rs")],
                            modules: vec![PlannedModule {
                                module_name: "impl_mod".into(),
                                matter_paths: vec![PathBuf::from("src/impl_mod.rs")],
                                antimatter_paths: vec![PathBuf::from("tests/adv.rs")],
                                depends_on: vec![],
                            }],
                        }),
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 120,
                    }),
                    ModelRole::AntimatterFalsifier => Ok(RfImpulseResponse {
                        summary: "Tests".into(),
                        files: vec![FileMutation {
                            path: PathBuf::from("tests/adv.rs"),
                            content: "#[test]\nfn t() { assert_eq!(1, 1); }\n".into(),
                        }],
                        delete_files: vec![],
                        bunch_plan: None,
                        applied_skill_id: None,
                        contract_amendment_requested: None,
                        contract_compliant: false,
                        tokens_used: 100,
                    }),
                    ModelRole::MatterCoder | ModelRole::Healer => {
                        if ctx.model_id == "dory2-loopdraft:4b" {
                            self.local_calls
                                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            Err(HadronError::Llm(
                                "OpenAI-compat SSE `dory2-loopdraft:4b` (pool 'local_npu') went idle for >180s (1854477 bytes received)"
                                    .into(),
                            ))
                        } else {
                            self.carbon_calls
                                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            Ok(RfImpulseResponse {
                                summary: "Carbon Coulomb rescue".into(),
                                files: vec![FileMutation {
                                    path: PathBuf::from("src/impl_mod.rs"),
                                    content: "pub fn f() -> u32 { 42 } // HEALED_V2\n".into(),
                                }],
                                delete_files: vec![],
                                bunch_plan: None,
                                applied_skill_id: None,
                                contract_amendment_requested: None,
                                contract_compliant: false,
                                tokens_used: 200,
                            })
                        }
                    }
                    _ => unreachable!(),
                }
            }

            async fn evaluate_coherence(
                &self,
                _req: &CoherenceRequest,
            ) -> Result<CoherenceVerdict> {
                Ok(CoherenceVerdict {
                    coherence_score: 0.96,
                    rationale: "Clean rescue".into(),
                    tokens_used: 60,
                })
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let harvest_dir = tmp.path().join("harvest");
        let mut cfg = HadronConfig {
            data_dir: tmp.path().join("data"),
            ..Default::default()
        };
        cfg.llm.provider = crate::ProviderKind::Gemini;
        cfg.llm.default_model = "gemini-helium".into();
        cfg.llm.pools.insert(
            "local_npu".into(),
            LlmPoolConfig {
                provider: crate::ProviderKind::OpenAiCompat,
                base_url: "http://127.0.0.1:52625".into(),
                api_key_env: None,
                locality: Some(EndpointLocality::Local),
                max_concurrent: Some(1),
                default_temperature: Some(0.6),
                max_output_tokens: Some(4096),
                ..Default::default()
            },
        );
        cfg.topology.default_reaction = "cno_cycle".into();
        cfg.topology.elements.hydrogen = Some(ElementBinding::Detailed(ElementEndpointConfig {
            pool: Some("local_npu".into()),
            model: Some("dory2-loopdraft:4b".into()),
            temperature: Some(0.6),
            max_output_tokens: Some(4096),
            reasoning_effort: None,
            extra_body: BTreeMap::new(),
            loop_schedule: Vec::new(),
            loop_param: "num_loops".into(),
            effort_schedule: vec!["none".into(), "low".into()],
            max_think_chars: None,
            envelope_format: EnvelopeFormat::FencedFiles,
        }));
        cfg.distill.enabled = true;
        cfg.distill.harvest_dir = Some(harvest_dir.clone());

        let llm = Arc::new(LocalStallThenCarbonRescueLlm {
            local_calls: std::sync::atomic::AtomicU32::new(0),
            carbon_calls: std::sync::atomic::AtomicU32::new(0),
        });
        let coord = OrganismCoordinator::new(
            cfg,
            Arc::new(SimMemory::default()),
            Arc::new(CoulombOxygenSimSandbox),
            llm.clone(),
            Arc::new(BroadcastEventBus::default()),
        );

        let rep = coord
            .inject_and_run(RunRequest {
                run_id: None,
                task: "Verify local SSE stall fails over to Carbon Coulomb".into(),
                workspace_path: tmp.path().join("ws"),
                target_ring: RingKind::Lhc,
                apply_on_extract: false,
                target_package: None,
                target_packages: Vec::new(),
                wavefront_auto: false,
                focus_paths: Vec::new(),
                reaction: Some("cno_cycle".into()),
            })
            .await
            .expect("local SSE stall must fail over to Carbon Coulomb without aborting run");

        assert!(rep.extracted);
        assert_eq!(
            llm.local_calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "local stall must immediately arm Carbon Coulomb on the very next orbit"
        );
        assert!(llm.carbon_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1);

        let (records, bundles) = load_harvest_corpus(&harvest_dir).unwrap();
        assert_eq!(
            records.len(),
            2,
            "expected -0.80 local stall record + Carbon rescue record"
        );
        assert!((records[0].reward.raw_reward - (-0.80)).abs() < 1e-5);
        assert!(records[1].coulomb_ignited);
        assert!(records[1].compiled);
        assert_eq!(bundles.len(), 1);
    }
}
