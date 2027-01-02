//! `hadron-core` — Pure deterministic domain models, accelerator ring state machines,
//! multiplicative `EnergyVector`, port boundaries, and cybernetic control fabric for Hadron-RS.
//!
//! Stdio invariant: this crate never writes to `stdout`. All diagnostic events use `tracing`.

pub mod bench;
pub mod compare;
pub mod config;
pub mod coordinator;
pub mod digest;
pub mod distill;
pub mod distill_vault;
pub mod dossier;
pub mod error;
pub mod flight;
pub mod hud;
pub mod immune;
pub mod leaderboard;
pub mod model;
pub mod morphogen;
pub mod observatory;
pub mod ports;
pub mod topology;
pub mod vsm;
pub mod wavefront;

pub use bench::{
    BenchAdapterPorts, BenchCellSummary, BenchDryRunEntry, BenchDryRunPlan, BenchMatrixCell,
    BenchSuiteReport, BenchSuiteSpec, BenchTaskSpec, BenchTrialOutcome, PlannedBenchTrial,
    execute_bench_suite, materialize_bench_scratch_workspace, sanitize_bench_slug,
};
pub use compare::{
    ElementCrossSectionDelta, RingComparisonBreakdown, RingMetricsDelta, RunComparison,
    compare_run_dossiers,
};
pub use config::{
    CerebroMode, EndpointLocality, HadronConfig, LlmPoolConfig, ModelRole, PolyglotOrder,
    PolyglotWorkspaceConfig, ProviderKind, TsAnyPolicy, WorkspaceConfig, is_loopback_base_url,
    normalize_provider_base_url,
};
pub use coordinator::{
    InterventionAction, OrganismCoordinator, RunReport, RunRequest, list_run_snapshots,
    load_run_snapshot, save_run_snapshot,
};
pub use digest::{FleetDigest, IsotopeDigestRow, ReactionDigestRow, build_fleet_digest};
pub use distill::{
    DEFAULT_LOCAL_MAX_THINK_CHARS, DistillConfig, DistillRecord, EnvelopeFormat,
    GOTCHA_REFLEX_PROBE_CHARS, GOTCHA_REFLEX_SECTION_HEADER, GradeRequest, GradeResponse,
    ImpulseCapture, ORDER_A_HEAD_MAX_BYTES, ORDER_A_TAIL_MAX_BYTES, ORDER_A_THINK_MAX_BYTES,
    ParsedFencedEnvelope, PromptSnapshot, RewardDisqualifier, RewardInput, RewardVector,
    RolloutBundleManifest, append_gotcha_reflex_tail, build_order_a_gotcha_query,
    compute_rlvr_reward, deterministic_prompt_hash, format_fenced_files,
    normalize_declarative_summary, parse_fenced_files_raw, snap_think_to_clause_boundary,
};
pub use distill_vault::{
    BundleMaterializeRequest, DistillExportFormat, DistillExportOptions, DistillExportReport,
    DistillPriorityFilter, DistillStatsReport, LanguageDistillStats, TrajectoryVault,
    adapt_prompt_to_envelope, compute_distill_stats, distinctive_antimatter_probe_line,
    export_distill_dataset, load_harvest_corpus, normalize_diag_tags_for_harvest,
    render_assistant_envelope,
};
pub use dossier::{
    CerebroOpsSummary, CognitiveSubstrateSummary, ContractAmendmentEntry, ContractAmendmentSummary,
    ElementCrossSection, PackageWavefrontEntry, ParticleSummary, RingBreakdown, RingMetrics,
    RunDossier, S3HomeostatSummary, build_run_dossier,
};
pub use error::{HadronError, Result};
pub use flight::{
    FlightRecordEnvelope, FlightRecorderSink, FlightTailReader, LatestFlightPointer,
    external_runs_dir_from_latest, publish_external_latest_pointer, read_flight_events_since,
    resolve_flight_jsonl_path,
};
pub use hud::{
    ActiveBeamStation, HudBunchAssignment, HudFeedEntry, HudFeedKind, HudParticleRow, HudRunPhase,
    HudState,
};
pub use immune::{
    HealingRemodelingReport, PolyglotFailureNiche, compute_failure_fingerprint,
    compute_polyglot_failure_niche, diagnostic_level_slug, normalize_diagnostic_code,
    recall_immune_remedies, recall_immune_remedies_for_language, record_healing_remodeling,
    record_polyglot_healing_remodeling,
};
pub use leaderboard::{
    LeaderboardRow, RunLeaderboard, build_run_leaderboard, load_dossiers_from_runs_dir,
};
pub use model::{
    AstAuditReport, BetrayalFinding, BetrayalKind, Bunch, BunchPlan, CollimatorReport,
    DetectorReport, DiagnosticLevel, DumpReason, EnergyVector, FileMutation, HadronEvent,
    HeadFileBaseline, HudParticleFinal, LanguageKind, MorphogenState, Octant, OrbitSnapshot,
    Particle, ParticleStatus, PlannedModule, Polarity, RepoSkeleton, RingKind, RunStateSnapshot,
    StructuredDiagnostic, SubContract, go_module_short_name, path_matches_managed_token,
    sanitize_clean_relative_path, validate_particle_deletion_path, validate_particle_mutation_path,
};
pub use morphogen::{MorphogenTickReport, OrbitMorphogenImpulse, compute_mass, tick_morphogens};
pub use observatory::{
    BunchDeck3D, CameraPose, CollisionShockwave3D, CoulombFlare3D, DECK_ELEVATION_STEP,
    ElementVisualPalette, OctantStation3D, ParticleBody3D, ProjectedPoint, RING_RADII, RingTrack3D,
    SIBLING_DECK_OFFSET, SUPER_LHC_RADIUS, SceneSnapshot, SuperLhcTorus, TransferConduit3D, Vec3,
    element_visual_palette, octant_polar_angle, project_hud_scene, render_scene_svg,
    ring_track_radius,
};
pub use ports::{
    BootstrapPayload, BroadcastEventBus, BunchWorktrees, CapturedRfImpulse, CerebroMemoryType,
    CoherenceRequest, CoherenceVerdict, CortexStatsSnapshot, CreateSchemaRequest,
    CrossCrateAmendmentPetition, CrossCrateSystem4Request, CrossCrateSystem4Response,
    CrossCrateSystem4Verdict, DreamReport, EventSink, GotchaReflexHit, GotchaReflexProbe,
    HADRON_CORTEX_AGENT_ID, HADRON_DREAM_AGENT_ID, JepaModelSummary, LandlockStatus,
    LanguageDoctorRow, LlmPort, MemoryPort, MemoryScope, ModelDescriptor, ProcedureQuery,
    RecallQuery, RecalledMemory, RememberOutcome, RememberRequest, RfImpulseResponse,
    RfPromptContext, SandboxPackageScope, SandboxPort, SchemaQuery, StoreSkillRequest,
    SuperBunchPlannerRequest, SuperBunchPlannerResponse, System4Request,
    estimate_jepa_maturity_gamma, filter_and_rank_procedures_for_language,
    filter_schemas_for_language, item_matches_language_firewall, norm_cerebro_tag,
    split_bootstrap_assembled_sections,
};
pub use topology::{
    CustomReactionConfig, DORY_LOCAL_DEFAULT_EFFORT_SCHEDULE, ElementBinding,
    ElementEndpointConfig, ElementTier, ElementsConfig, ReactionTopology, ResolvedReactionPlan,
    ResolvedTierBinding, TopologyConfig, TopologyRolesConfig, reachable_reaction_pools,
    reasoning_effort_is_active, resolve_and_validate_multi_pool_reaction_plan,
    resolve_and_validate_reaction_plan,
};
pub use vsm::{
    AlgedonicChannel, AlgedonicKind, AlgedonicSeverity, AlgedonicSignal, AmendmentPetition,
    BunchSchedule, ContractAmendmentKind, CycleCheckOutcome, HomeostaticDirective,
    MAX_PETITION_CHARS, S3Homeostat, System3PidController, System4ArbitrationResponse,
    System4GateTracker, System4Verdict, is_contract_boundary_error,
    record_ast_hash_and_check_cycle, sanitize_amendment_petition, schedule_bunch_particles,
    source_references_any_symbol,
};
pub use wavefront::{
    AutoWavefrontSelection, CrateTargetKind, SuperBunchPlan, WavefrontLevel, WorkspaceDag,
    WorkspacePackageMeta, plan_kahn_wavefronts, select_wavefront_packages_bm25,
    short_package_badge,
};
