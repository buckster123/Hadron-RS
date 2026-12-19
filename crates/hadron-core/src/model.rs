use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use uuid::Uuid;

/// Beam polarity modeled after CERN TI 2 / TI 8 counter-rotating injection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    /// Shared specification, public trait definitions, data contracts, Cargo.toml manifest.
    Neutral,
    /// Clockwise Beam A: Concrete module implementations (`src/`).
    Matter,
    /// Counter-clockwise Beam B: Adversarial tests, proptests, invariant checks (`tests/`).
    Antimatter,
}

impl Polarity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Matter => "matter",
            Self::Antimatter => "antimatter",
        }
    }
}

/// Four-axis orthogonal energy vector replacing naive LLM scalar self-grading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct EnergyVector {
    /// [0.0..=1.0] Deterministic: Compilation success + ratio of non-stubbed AST items.
    pub kinetic: f32,
    /// [0.0..=1.0] Deterministic: 1.0 - penalty(clippy_warnings, cyclomatic_complexity, churn).
    pub focus: f32,
    /// [0.0..=1.0] Deterministic: Test survival & assertion density in Matter x Antimatter collisions.
    pub luminosity: f32,
    /// [0.0..=1.0] Gated LLM Critic: Alignment with user intent (computed ONLY when deterministic axes pass).
    pub coherence: f32,
}

impl EnergyVector {
    pub fn clamped(self) -> Self {
        Self {
            kinetic: self.kinetic.clamp(0.0, 1.0),
            focus: self.focus.clamp(0.0, 1.0),
            luminosity: self.luminosity.clamp(0.0, 1.0),
            coherence: self.coherence.clamp(0.0, 1.0),
        }
    }

    /// Multiplicative hard-gating ensures high LLM `coherence` NEVER rescues non-compiling or failing code.
    pub fn composite(&self, ring: RingKind) -> f32 {
        let c = self.clamped();
        let raw = match ring {
            RingKind::Linac => {
                // Linac prioritizes contract compilation (kinetic) and architectural clarity (coherence).
                c.kinetic * (0.55 * c.kinetic + 0.20 * c.focus + 0.25 * c.coherence)
            }
            RingKind::Ps => {
                // PS requires compilation and strong local focus; initial unit/property luminosity ramps up.
                let gate = c.kinetic.sqrt();
                gate * (0.40 * c.kinetic
                    + 0.25 * c.focus
                    + 0.25 * c.luminosity
                    + 0.10 * c.coherence)
            }
            RingKind::Sps | RingKind::Lhc => {
                // High-energy rings enforce strict multiplicative gates on both kinetic and collision luminosity.
                let gate = (c.kinetic * c.luminosity).sqrt();
                gate * (0.30 * c.kinetic
                    + 0.20 * c.focus
                    + 0.35 * c.luminosity
                    + 0.15 * c.coherence)
            }
        };
        raw.clamp(0.0, 1.0)
    }
}

/// Local reaction-diffusion chemical state attached to each node in the module dependency graph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MorphogenState {
    /// [0.0..=1.0] Public signature instability diffusing 1-hop downstream.
    pub churn: f32,
    /// [0.0..=1.0] Persistent error/collimator rejection heat attracting Healer priority.
    pub inflammation: f32,
    /// [0.0..=1.0] AST complexity & LOC pressure; >= 0.85 triggers particle fission (mitosis).
    pub mass: f32,
    /// [0.0..=1.0] Token spend relative to dE gain; high pressure triggers homeostatic conservation.
    pub atp_pressure: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingKind {
    /// Stage 1: Intent expansion -> Neutral ContractParticle + dependency graph + bunch seeding.
    Linac,
    /// Stage 2: Proton Synchrotron -> Counter-rotating Matter & Antimatter single-module orbits.
    Ps,
    /// Stage 3: Super Proton Synchrotron -> Bunch phase-lock + pairwise Matter x Antimatter collisions.
    Sps,
    /// Stage 4: Large Hadron Collider -> Full-workspace assembly, stress harnesses, final S3* audit.
    Lhc,
}

impl RingKind {
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Linac => Some(Self::Ps),
            Self::Ps => Some(Self::Sps),
            Self::Sps => Some(Self::Lhc),
            Self::Lhc => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linac => "linac",
            Self::Ps => "ps",
            Self::Sps => "sps",
            Self::Lhc => "lhc",
        }
    }
}

/// Physical stations traversed deterministically on every single orbit of a ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Octant {
    /// P4: Bounded RF Impulse (the ONLY routine LLM mutation point in an orbit).
    RfCavity,
    /// P3 & P7: Zero-token Collimator (`cargo check`, `rustfmt`, `clippy`, `syn` S3* audit).
    Collimator,
    /// P1 & P5 (ATLAS / CMS): Sandboxed test/collision execution (`cargo test` / `proptest`).
    Detector,
    /// Quadrupole Focusing: Strip conversational bloat, update EnergyVector, write Cerebro trace.
    Quadrupole,
    /// P6: Deterministic Beam Dump check (stagnation or S2 state-hash limit cycle).
    BeamDumpCheck,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DumpReason {
    ZeroVelocityStagnation { stagnant_orbits: u32 },
    LimitCycleOscillation { repeated_hash: u64 },
    BetrayalAuditFailed { violation: String },
    MaxOrbitsExceeded { max_orbits: u32 },
    BudgetExhausted,
    UnrecoverableContractConflict { diagnostic: String },
    ManualAbort { note: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticleStatus {
    Circulating {
        ring: RingKind,
        octant: Octant,
    },
    /// Held at ring extraction gate waiting for lagging peers in the same Bunch.
    PhaseLocked {
        ring: RingKind,
    },
    /// Diverted to Immune/Healer quarantine lane after Detector/Collimator trauma.
    Quarantined {
        ring: RingKind,
        failure_fingerprint: String,
    },
    /// Successfully extracted from target ring as verified production artifact.
    Extracted,
    /// Aborted via P6 Beam Dump (apoptosis); memory recorded in Cerebro.
    Apoptosed {
        ring: RingKind,
        reason: DumpReason,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrbitSnapshot {
    pub orbit: u32,
    pub ring: RingKind,
    pub energy_before: EnergyVector,
    pub energy_after: EnergyVector,
    pub ast_hash: u64,
    pub pub_api_hash: u64,
    pub compiler_errors: u32,
    pub failed_tests: u32,
    pub tokens_used: u32,
    pub summary: String,
    pub timestamp: DateTime<Utc>,
}

/// Primary work artifact circulating through Hadron.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Particle {
    pub id: Uuid,
    pub bunch_id: Uuid,
    pub run_id: Uuid,
    pub polarity: Polarity,
    /// Logical module identifier, e.g. `storage::wal` or `cache::lru`.
    pub module_name: String,
    /// Relative paths owned exclusively by this particle inside its beam worktree.
    pub owned_paths: Vec<PathBuf>,
    /// Beam-isolated Cerebro agent ID (`hadron:matter:<bunch>` or `hadron:antimatter:<bunch>`).
    pub cerebro_agent_scope: String,
    pub energy: EnergyVector,
    pub morphogens: MorphogenState,
    pub orbit_count: u32,
    pub healer_attempts: u32,
    pub baseline_assertions: usize,
    /// Bounded ring buffer of canonical AST hashes for S2 cycle detection.
    pub recent_ast_hashes: VecDeque<u64>,
    pub last_pub_api_hash: u64,
    /// Structured compiler/test diagnostics from the most recent orbit ONLY.
    pub active_diagnostics: Vec<StructuredDiagnostic>,
    pub history: Vec<OrbitSnapshot>,
    pub status: ParticleStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Particle {
    pub fn new(
        bunch_id: Uuid,
        run_id: Uuid,
        polarity: Polarity,
        module_name: impl Into<String>,
        owned_paths: Vec<PathBuf>,
        initial_ring: RingKind,
    ) -> Self {
        let now = Utc::now();
        let cerebro_agent_scope = match polarity {
            Polarity::Neutral => "hadron:spec".to_string(),
            Polarity::Matter => format!("hadron:matter:{bunch_id}"),
            Polarity::Antimatter => format!("hadron:antimatter:{bunch_id}"),
        };
        Self {
            id: Uuid::new_v4(),
            bunch_id,
            run_id,
            polarity,
            module_name: module_name.into(),
            owned_paths,
            cerebro_agent_scope,
            energy: EnergyVector::default(),
            morphogens: MorphogenState::default(),
            orbit_count: 0,
            healer_attempts: 0,
            baseline_assertions: 0,
            recent_ast_hashes: VecDeque::with_capacity(8),
            last_pub_api_hash: 0,
            active_diagnostics: Vec::new(),
            history: Vec::new(),
            status: ParticleStatus::Circulating {
                ring: initial_ring,
                octant: Octant::RfCavity,
            },
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredDiagnostic {
    pub code: Option<String>,
    pub level: DiagnosticLevel,
    pub file: PathBuf,
    pub line: u32,
    pub message: String,
    pub rendered_span: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticLevel {
    Error,
    Warning,
    TestFailure,
    BetrayalViolation,
}

/// Synchrotron RF Bucket grouping coupled particles sharing a ContractParticle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bunch {
    pub id: Uuid,
    pub run_id: Uuid,
    pub goal_summary: String,
    pub current_ring: RingKind,
    pub contract_particle_id: Uuid,
    pub contract_paths: Vec<PathBuf>,
    pub contract_frozen_orbits: u32,
    pub matter_particles: Vec<Uuid>,
    pub antimatter_particles: Vec<Uuid>,
    /// Adjacency edges (`upstream_particle_id -> downstream_particle_id`) for morphogen diffusion.
    pub dependency_edges: Vec<(Uuid, Uuid)>,
    pub worktree_root: PathBuf,
}

/// Single file replacement proposed by an RF Cavity impulse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMutation {
    pub path: PathBuf,
    pub content: String,
}

/// Module layout emitted by `SpecAgent` during `Linac` seeding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedModule {
    pub module_name: String,
    pub matter_paths: Vec<PathBuf>,
    pub antimatter_paths: Vec<PathBuf>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// `Linac` decomposition plan emitted alongside the neutral `ContractParticle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BunchPlan {
    pub goal_summary: String,
    pub contract_paths: Vec<PathBuf>,
    pub modules: Vec<PlannedModule>,
}

/// System 3* AST betrayal violation categories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BetrayalKind {
    TestMuting,
    AssertionHollowing,
    LinterGagging,
    ForbiddenUnsafe,
    ContractTampering,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BetrayalFinding {
    pub kind: BetrayalKind,
    pub file: PathBuf,
    pub line: u32,
    pub detail: String,
}

/// Deterministic `syn` AST inspection metrics returned by VSM System 3*.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AstAuditReport {
    pub total_fn_count: usize,
    pub stub_fn_count: usize,
    pub assertion_count: usize,
    pub loc: usize,
    pub branch_nodes: usize,
    pub canonical_ast_hash: u64,
    pub pub_api_hash: u64,
    pub betrayals: Vec<BetrayalFinding>,
}

impl AstAuditReport {
    /// Computes deterministic `kinetic` cap when compilation succeeds (`[0.30..=1.0]`).
    /// Any `stub_fn_count > 0` strictly caps `kinetic <= 0.85` to block premature `Ps` extraction.
    pub fn kinetic_score(&self, compiled_cleanly: bool) -> f32 {
        if !compiled_cleanly {
            return 0.0;
        }
        if self.total_fn_count == 0 {
            return 1.0;
        }
        if self.stub_fn_count == 0 {
            return 1.0;
        }
        let ratio = self.stub_fn_count as f32 / self.total_fn_count as f32;
        let penalized = 1.0 - (ratio * 0.70);
        penalized.clamp(0.15, 0.85)
    }
}

/// Deterministic output of `Octant::Collimator` (`cargo check`, `clippy`, `S3*` AST audit).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CollimatorReport {
    pub compiled: bool,
    pub error_count: u32,
    pub warning_count: u32,
    pub diagnostics: Vec<StructuredDiagnostic>,
    pub ast_audit: AstAuditReport,
}

/// Deterministic output of `Octant::Detector` (`cargo test` / `proptest` collision run).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DetectorReport {
    pub passed: bool,
    pub total_tests: u32,
    pub passed_tests: u32,
    pub failed_tests: u32,
    pub timed_out: bool,
    pub diagnostics: Vec<StructuredDiagnostic>,
}

/// Streaming telemetry events emitted by `OrganismCoordinator` over `EventSink`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HadronEvent {
    RunStarted {
        run_id: Uuid,
        task: String,
        target_ring: RingKind,
    },
    RingTransition {
        run_id: Uuid,
        bunch_id: Uuid,
        from: RingKind,
        to: RingKind,
    },
    OrbitCompleted {
        run_id: Uuid,
        bunch_id: Uuid,
        particle_id: Uuid,
        module_name: String,
        polarity: Polarity,
        ring: RingKind,
        orbit: u32,
        energy: EnergyVector,
        composite: f32,
        morphogens: MorphogenState,
    },
    ParticleFission {
        run_id: Uuid,
        parent_id: Uuid,
        children: Vec<Uuid>,
        mass: f32,
    },
    ParticleQuarantined {
        run_id: Uuid,
        particle_id: Uuid,
        fingerprint: String,
    },
    ParticleApoptosed {
        run_id: Uuid,
        particle_id: Uuid,
        ring: RingKind,
        reason: DumpReason,
    },
    AlgedonicAlert {
        run_id: Uuid,
        severity: String,
        message: String,
    },
    RunCompleted {
        run_id: Uuid,
        extracted: bool,
        branch_or_patch: Option<String>,
        total_orbits: u32,
        total_tokens: u64,
    },
}

/// Persistent summary of a run stored in `$HADRON_DATA_DIR/runs/<run_id>/state.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunStateSnapshot {
    pub run_id: Uuid,
    pub task: String,
    pub workspace_path: PathBuf,
    pub target_ring: RingKind,
    pub status: String,
    pub bunches: Vec<Bunch>,
    pub particles: Vec<Particle>,
    pub pid_output: f32,
    pub active_permits: usize,
    pub current_diff_cap: usize,
    pub total_tokens_used: u64,
    pub extracted_branch: Option<String>,
    pub algedonic_alerts: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn zero_kinetic_hard_gates_composite_across_all_rings() {
        let e = EnergyVector {
            kinetic: 0.0,
            focus: 1.0,
            luminosity: 1.0,
            coherence: 1.0,
        };
        for ring in [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc] {
            assert_eq!(
                e.composite(ring),
                0.0,
                "kinetic == 0.0 must yield composite == 0.0 in {ring:?}"
            );
        }
    }

    #[test]
    fn zero_luminosity_hard_gates_high_energy_rings() {
        let e = EnergyVector {
            kinetic: 1.0,
            focus: 1.0,
            luminosity: 0.0,
            coherence: 1.0,
        };
        assert_eq!(e.composite(RingKind::Sps), 0.0);
        assert_eq!(e.composite(RingKind::Lhc), 0.0);
        // In Linac & PS, luminosity starts at 0 before collision chambers engage.
        assert!(e.composite(RingKind::Linac) > 0.70);
        assert!(e.composite(RingKind::Ps) > 0.60);
    }

    #[test]
    fn full_unit_energy_reaches_one_in_every_ring() {
        let e = EnergyVector {
            kinetic: 1.0,
            focus: 1.0,
            luminosity: 1.0,
            coherence: 1.0,
        };
        for ring in [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc] {
            assert!((e.composite(ring) - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn ast_audit_stub_cap_blocks_ps_extraction() {
        let mut report = AstAuditReport {
            total_fn_count: 10,
            stub_fn_count: 1,
            ..Default::default()
        };
        let k = report.kinetic_score(true);
        assert!(
            k <= 0.85,
            "any remaining stub must cap kinetic <= 0.85, got {k}"
        );

        report.stub_fn_count = 0;
        assert_eq!(report.kinetic_score(true), 1.0);
        assert_eq!(report.kinetic_score(false), 0.0);
    }

    proptest! {
        #[test]
        fn composite_energy_stays_bounded_and_respects_kinetic_zero(
            f in -0.5f32..1.5f32,
            l in -0.5f32..1.5f32,
            c in -0.5f32..1.5f32,
            k in 0.0f32..1.0f32,
        ) {
            let zero_k = EnergyVector { kinetic: 0.0, focus: f, luminosity: l, coherence: c };
            for ring in [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc] {
                prop_assert_eq!(zero_k.composite(ring), 0.0);
            }

            let e = EnergyVector { kinetic: k, focus: f, luminosity: l, coherence: c };
            for ring in [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc] {
                let comp = e.composite(ring);
                prop_assert!((0.0..=1.0).contains(&comp));
            }
        }
    }
}
