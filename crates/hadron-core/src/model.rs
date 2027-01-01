use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

use crate::config::{EndpointLocality, ModelRole};
use crate::error::{HadronError, Result};
use crate::topology::ElementTier;
use crate::wavefront::CrateTargetKind;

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

/// Primary language & toolchain family for a workspace package or source file (`D23`).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LanguageKind {
    #[default]
    Rust,
    TypeScript,
    Python,
    Go,
    C,
}

impl LanguageKind {
    pub const ALL: [Self; 5] = [
        Self::Rust,
        Self::TypeScript,
        Self::Python,
        Self::Go,
        Self::C,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::Go => "go",
            Self::C => "c",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Rust => "rs",
            Self::TypeScript => "ts",
            Self::Python => "py",
            Self::Go => "go",
            Self::C => "c",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::TypeScript => "TypeScript",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::C => "C",
        }
    }

    pub fn is_tier1_supported(self) -> bool {
        matches!(
            self,
            Self::Rust | Self::TypeScript | Self::Python | Self::Go | Self::C
        )
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.trim().to_ascii_lowercase().as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
            "py" => Some(Self::Python),
            "go" => Some(Self::Go),
            "c" | "h" => Some(Self::C),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }

    /// Infers a dominant [`LanguageKind`] from a collection of paths (defaulting to [`Self::Rust`]).
    pub fn infer_from_paths<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Self {
        for p in paths {
            if let Some(lang) = Self::from_path(p) {
                return lang;
            }
        }
        Self::Rust
    }

    /// Returns `true` when `path` is a Go test file (`*_test.go`).
    pub fn is_go_test_path(path: &Path) -> bool {
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.ends_with("_test.go"))
    }
}

/// Extracts the short package/module leaf from a Go module path (`example.com/acme/wire/v2` -> `wire`).
pub fn go_module_short_name(module_path: &str) -> &str {
    let trimmed = module_path.trim().trim_end_matches('/');
    let mut parts = trimmed.rsplit('/');
    let Some(last) = parts.next() else {
        return trimmed;
    };
    if last.len() >= 2
        && last.starts_with('v')
        && last[1..].chars().all(|c| c.is_ascii_digit())
        && let Some(prev) = parts.next()
        && !prev.is_empty()
    {
        return prev;
    }
    last
}

/// Matches a workspace-relative path against a directory root (`src`, `crates/foo/src`) or a
/// Go/C polarity-filtered managed-root sentinel (`go_src:<rel_dir>` / `go_tests:<rel_dir>` / `c_src:<rel_dir>`).
pub fn path_matches_managed_token(path: &Path, managed_token: &str) -> bool {
    if let Some(dir_rel) = managed_token.strip_prefix("go_src:") {
        let in_dir = dir_rel.is_empty() || path.starts_with(dir_rel);
        return in_dir
            && path.extension().and_then(|e| e.to_str()) == Some("go")
            && !LanguageKind::is_go_test_path(path);
    }
    if let Some(dir_rel) = managed_token.strip_prefix("go_tests:") {
        let in_dir = dir_rel.is_empty() || path.starts_with(dir_rel);
        return in_dir && LanguageKind::is_go_test_path(path);
    }
    if let Some(dir_rel) = managed_token.strip_prefix("c_src:") {
        let src_dir = if dir_rel.is_empty() {
            PathBuf::from("src")
        } else {
            PathBuf::from(dir_rel).join("src")
        };
        let inc_dir = if dir_rel.is_empty() {
            PathBuf::from("include")
        } else {
            PathBuf::from(dir_rel).join("include")
        };
        return (path.starts_with(&src_dir) || path.starts_with(&inc_dir))
            && matches!(path.extension().and_then(|e| e.to_str()), Some("c" | "h"));
    }
    path.starts_with(managed_token)
}

impl LanguageKind {
    /// Computes `(subtree_or_prefix_sentinel, stem)` for Stage-1 Cytokinesis (`D11` / `D23` / `D23.1`):
    /// - `Rust`: `[<pkg>/]src/<stem>.rs` -> `([<pkg>/]src/<stem>, <stem>)` (`<stem>` not in `lib|main|mod`)
    /// - `TypeScript`: `[<pkg>/]src/<stem>.ts` -> `([<pkg>/]src/<stem>, <stem>)` (`<stem>` not in `index|main`)
    /// - `Python`: `[<pkg>/]src/[<mod>/]<stem>.py` -> `([<pkg>/]src/[<mod>/]_<stem>, <stem>)`
    ///   (leading `_` prevents shadowing `<stem>.py` with `<stem>/__init__.py`!).
    /// - `Go` (`D23.1`): `[<pkg_dir>/]<stem>.go` -> `([<pkg_dir>/]<stem>_, <stem>)` (extensionless same-directory
    ///   prefix sentinel unlocking `[<pkg_dir>/]<stem>_<child>.go`, banning `*_test.go` & sub-package splits!).
    pub fn cytokinesis_subtree_for_anchor(anchor_path: &Path) -> Option<(PathBuf, String)> {
        let lang = Self::from_path(anchor_path)?;
        let stem = anchor_path.file_stem()?.to_str()?;
        if lang == Self::Go {
            if matches!(stem, "contract" | "doc" | "main")
                || stem.ends_with("_test")
                || stem.contains('_')
                || !is_valid_rust_ident(stem)
            {
                return None;
            }
            let prefix_name = format!("{stem}_");
            let sentinel = match anchor_path.parent() {
                Some(p) if !p.as_os_str().is_empty() => p.join(prefix_name),
                _ => PathBuf::from(prefix_name),
            };
            return Some((sentinel, stem.to_string()));
        }

        let comps: Vec<_> = anchor_path.components().collect();
        if comps.len() < 2
            || !comps
                .iter()
                .take(comps.len() - 1)
                .any(|c| matches!(c, Component::Normal(s) if *s == "src"))
        {
            return None;
        }
        let parent = anchor_path.parent().unwrap_or_else(|| Path::new("src"));
        match lang {
            Self::Rust => {
                // Rust anchor modules live directly under `[<crate>/]src/<stem>.rs`
                let parent_name = parent.file_name().and_then(|s| s.to_str());
                if parent_name != Some("src")
                    || matches!(stem, "lib" | "main" | "mod")
                    || !is_valid_rust_ident(stem)
                {
                    return None;
                }
                Some((parent.join(stem), stem.to_string()))
            }
            Self::TypeScript => {
                let parent_name = parent.file_name().and_then(|s| s.to_str());
                if parent_name != Some("src")
                    || matches!(stem, "index" | "main")
                    || stem.contains('.')
                    || !is_valid_ts_module_stem(stem)
                {
                    return None;
                }
                Some((parent.join(stem), stem.to_string()))
            }
            Self::Python => {
                if matches!(stem, "__init__" | "__main__")
                    || stem.starts_with('_')
                    || !is_valid_rust_ident(stem)
                {
                    return None;
                }
                Some((parent.join(format!("_{stem}")), stem.to_string()))
            }
            Self::C => {
                let parent_name = parent.file_name().and_then(|s| s.to_str());
                if parent_name != Some("src")
                    || anchor_path.extension().and_then(|e| e.to_str()) != Some("c")
                    || matches!(stem, "main" | "contract")
                    || !is_valid_rust_ident(stem)
                {
                    return None;
                }
                Some((parent.join(stem), stem.to_string()))
            }
            Self::Go => unreachable!(),
        }
    }

    /// Validates a single-depth Stage-1 Cytokinesis child path under `subtree_dir` (or Go's
    /// extensionless same-directory `<stem>_` prefix sentinel, `D11` / `D23` / `D23.1`).
    pub fn is_valid_cytokinesis_child_path(self, candidate: &Path, subtree_dir: &Path) -> bool {
        let Some(ext) = candidate.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let Some(stem) = candidate.file_stem().and_then(|s| s.to_str()) else {
            return false;
        };
        if self == Self::Go {
            let cand_parent = candidate.parent().unwrap_or_else(|| Path::new(""));
            let sent_parent = subtree_dir.parent().unwrap_or_else(|| Path::new(""));
            let Some(prefix) = subtree_dir.file_name().and_then(|s| s.to_str()) else {
                return false;
            };
            if cand_parent != sent_parent
                || ext != "go"
                || !prefix.ends_with('_')
                || prefix.len() <= 1
                || stem.ends_with("_test")
            {
                return false;
            }
            let Some(child_suffix) = stem.strip_prefix(prefix) else {
                return false;
            };
            return !child_suffix.is_empty() && is_valid_rust_ident(child_suffix);
        }

        if candidate.parent() != Some(subtree_dir) {
            return false;
        }
        match self {
            Self::Rust => ext == "rs" && stem != "mod" && is_valid_rust_ident(stem),
            Self::TypeScript => {
                matches!(ext, "ts" | "tsx" | "mts")
                    && stem != "index"
                    && !stem.contains('.')
                    && is_valid_ts_module_stem(stem)
            }
            Self::Python => {
                let dir_name = subtree_dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                ext == "py"
                    && dir_name.starts_with('_')
                    && dir_name.len() > 1
                    && stem != "__init__"
                    && stem != "__main__"
                    && is_valid_rust_ident(stem)
            }
            Self::C => matches!(ext, "c" | "h") && stem != "main" && is_valid_rust_ident(stem),
            Self::Go => unreachable!(),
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

impl Octant {
    pub fn short_badge(self) -> &'static str {
        match self {
            Self::RfCavity => "RF",
            Self::Collimator => "COLL",
            Self::Detector => "DET",
            Self::Quadrupole => "QUAD",
            Self::BeamDumpCheck => "DUMP",
        }
    }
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
    /// Stage-2 Inter-Particle Fission (`D14`): parent subtree froze its `SubContract` and was
    /// replaced in active scheduling and ring barriers by concurrent child `Particle`s.
    Fissioned {
        children: Vec<Uuid>,
    },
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
    #[serde(default)]
    pub cytokinesis_unlocked: bool,
    #[serde(default)]
    pub cytokinesis_orbits_used: u32,
    #[serde(default)]
    pub max_single_file_loc: usize,
    /// Optional parent `Particle` ID when spawned via Stage-2 Inter-Particle Fission (`D14`).
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    /// Isolated unpromoted candidate files (`kinetic < 1.0`) held out of `last_green_snapshot`
    /// so concurrent `PS` siblings never suffer collateral `cargo check` failures (`D14`).
    #[serde(default)]
    pub pending_draft: BTreeMap<PathBuf, String>,
    /// Unlocked child paths deleted inside `pending_draft` awaiting `kinetic == 1.0` commit.
    #[serde(default)]
    pub pending_deletions: Vec<PathBuf>,
    /// Bounded ring buffer of canonical AST hashes for S2 cycle detection.
    pub recent_ast_hashes: VecDeque<u64>,
    pub last_pub_api_hash: u64,
    /// Structured compiler/test diagnostics from the most recent orbit ONLY.
    pub active_diagnostics: Vec<StructuredDiagnostic>,
    /// Optional VSM `System 4` binding ruling injected on the particle's next RF orbit (`D17`).
    #[serde(default)]
    pub pending_s4_ruling: Option<String>,
    /// Active failure fingerprint tracked for orbit-scoped Coulomb-barrier tunneling (`D18`).
    #[serde(default)]
    pub active_failure_fingerprint: Option<String>,
    /// Consecutive orbits failing on `active_failure_fingerprint` (`D18`).
    #[serde(default)]
    pub consecutive_fingerprint_failures: u32,
    /// Total consecutive non-compiling `PS` orbits since last `K == 1.0` or Coulomb rescue (`D25` cross-fingerprint local ping-pong ceiling).
    #[serde(default)]
    pub consecutive_compile_failures: u32,
    /// Set when `VSM S2` detects an AST-hash limit cycle on `K < 1.0`, igniting Coulomb tunneling (`D18`).
    #[serde(default)]
    pub s2_oscillating: bool,
    /// Completed Coulomb-tier repair impulses on `active_failure_fingerprint` (`D18` gate before `System 4`).
    #[serde(default)]
    pub coulomb_attempts_on_fingerprint: u32,
    /// Most recent `ElementTier` executed by this particle (`D18`).
    #[serde(default)]
    pub current_element_tier: Option<ElementTier>,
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
            Polarity::Neutral => "hadron:cortex".to_string(),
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
            cytokinesis_unlocked: false,
            cytokinesis_orbits_used: 0,
            max_single_file_loc: 0,
            parent_id: None,
            pending_draft: BTreeMap::new(),
            pending_deletions: Vec::new(),
            recent_ast_hashes: VecDeque::with_capacity(8),
            last_pub_api_hash: 0,
            active_diagnostics: Vec::new(),
            pending_s4_ruling: None,
            active_failure_fingerprint: None,
            consecutive_fingerprint_failures: 0,
            consecutive_compile_failures: 0,
            s2_oscillating: false,
            coulomb_attempts_on_fingerprint: 0,
            current_element_tier: None,
            history: Vec::new(),
            status: ParticleStatus::Circulating {
                ring: initial_ring,
                octant: Octant::RfCavity,
            },
            created_at: now,
            updated_at: now,
        }
    }

    /// Returns `true` when this particle has undergone Stage-2 Inter-Particle Fission (`D14`)
    /// and been replaced in scheduling, morphogens, and ring barriers by its child particles.
    pub fn is_fissioned(&self) -> bool {
        matches!(self.status, ParticleStatus::Fissioned { .. })
    }

    /// Returns `(anchor_path, subtree_dir, stem)` if this `Matter` particle owns an anchor
    /// module eligible for shadow-free Stage-1 Subtree Cytokinesis (`D11` / `D23`):
    /// - Rust: `[<pkg>/]src/<stem>.rs` -> `[<pkg>/]src/<stem>` (`mod.rs` banned)
    /// - TypeScript: `[<pkg>/]src/<stem>.ts` -> `[<pkg>/]src/<stem>` (`index.ts` banned)
    /// - Python: `[<pkg>/]src/[<mod>/]<stem>.py` -> `[<pkg>/]src/[<mod>/]_<stem>` (`__init__.py` banned)
    pub fn primary_cytokinesis_target(&self) -> Option<(PathBuf, PathBuf, String)> {
        if self.polarity != Polarity::Matter {
            return None;
        }
        for p in &self.owned_paths {
            if let Some((subtree_dir, stem)) = LanguageKind::cytokinesis_subtree_for_anchor(p) {
                return Some((p.clone(), subtree_dir, stem));
            }
        }
        None
    }

    /// Returns `<stem>` if this `Matter` particle owns an anchor `[<crate_rel_dir>/]src/<stem>.rs`
    /// eligible for Stage-1 Subtree Cytokinesis (`<stem>` not in `["lib", "main", "mod"]`).
    pub fn primary_cytokinesis_stem(&self) -> Option<String> {
        self.primary_cytokinesis_target().map(|(_, _, stem)| stem)
    }

    /// Dynamically unlocks single-depth child directory ownership `[<crate_rel_dir>/]src/<stem>`
    /// (`.../<stem>/<child>.rs`) when a compiling `Matter` particle reaches `mass >= mitosis_threshold`.
    pub fn try_unlock_cytokinesis(&mut self, mitosis_threshold: f32) -> Option<String> {
        if self.polarity != Polarity::Matter
            || self.energy.kinetic < 1.0
            || self.morphogens.mass < mitosis_threshold
        {
            return None;
        }
        let (_, subtree_dir, stem) = self.primary_cytokinesis_target()?;
        if !self.owned_paths.contains(&subtree_dir) {
            self.owned_paths.push(subtree_dir);
        }
        self.cytokinesis_unlocked = true;
        Some(stem)
    }
}

/// Validates a relative file mutation path against `owned_paths`, enforcing Rust 2024 Stage-1
/// Cytokinesis rules (`src/<stem>/<child>.rs` single depth, `<child> != "mod"` to prevent `E0761`).
pub fn validate_particle_mutation_path(
    candidate: &Path,
    owned_paths: &[PathBuf],
) -> Result<PathBuf> {
    let normalized = sanitize_clean_relative_path(candidate)?;

    let allowed = owned_paths.iter().any(|owned| {
        let Ok(owned_norm) = sanitize_clean_relative_path(owned) else {
            return false;
        };
        if owned_norm.extension().is_some() {
            normalized == owned_norm
        } else {
            is_valid_cytokinesis_child(&normalized, &owned_norm)
        }
    });

    if !allowed {
        return Err(HadronError::OwnershipViolation {
            attempted: normalized,
            owned: owned_paths.to_vec(),
        });
    }
    Ok(normalized)
}

/// Validates a `delete_files` path: strictly restricted to unlocked single-depth child paths
/// `src/<stem>/<child>.rs` (`<child> != "mod"`), NEVER anchor files (`src/<stem>.rs` or `src/lib.rs`).
pub fn validate_particle_deletion_path(
    candidate: &Path,
    owned_paths: &[PathBuf],
) -> Result<PathBuf> {
    let normalized = sanitize_clean_relative_path(candidate)?;

    let allowed_child = owned_paths.iter().any(|owned| {
        let Ok(owned_norm) = sanitize_clean_relative_path(owned) else {
            return false;
        };
        owned_norm.extension().is_none() && is_valid_cytokinesis_child(&normalized, &owned_norm)
    });

    if !allowed_child {
        return Err(HadronError::OwnershipViolation {
            attempted: normalized,
            owned: owned_paths.to_vec(),
        });
    }
    Ok(normalized)
}

pub fn sanitize_clean_relative_path(candidate: &Path) -> Result<PathBuf> {
    if candidate.is_absolute() {
        return Err(HadronError::UnsafePath(candidate.to_path_buf()));
    }
    let mut normalized = PathBuf::new();
    for comp in candidate.components() {
        match comp {
            Component::Normal(seg) => {
                if seg == ".git" {
                    return Err(HadronError::UnsafePath(candidate.to_path_buf()));
                }
                normalized.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(HadronError::UnsafePath(candidate.to_path_buf()));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(HadronError::UnsafePath(candidate.to_path_buf()));
    }
    Ok(normalized)
}

fn is_valid_cytokinesis_child(candidate: &Path, subtree_dir: &Path) -> bool {
    let Some(lang) = LanguageKind::from_path(candidate) else {
        return false;
    };
    lang.is_valid_cytokinesis_child_path(candidate, subtree_dir)
}

fn is_valid_rust_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_valid_ts_module_stem(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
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

/// Frozen Stage-2 Inter-Particle Fission interface (`D14`): read-only `src/<stem>.rs` anchor
/// facade plus `syn`-extracted `pub` / `pub(super)` / `pub(crate)` child item signatures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubContract {
    pub parent_particle_id: Uuid,
    pub stem: String,
    pub anchor_path: PathBuf,
    pub anchor_source: String,
    pub child_signatures: BTreeMap<PathBuf, String>,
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
    #[serde(default = "default_contract_epoch")]
    pub contract_epoch: u32,
    #[serde(default)]
    pub s4_amendments_used: u32,
    pub matter_particles: Vec<Uuid>,
    pub antimatter_particles: Vec<Uuid>,
    /// Adjacency edges (`upstream_particle_id -> downstream_particle_id`) for morphogen diffusion.
    pub dependency_edges: Vec<(Uuid, Uuid)>,
    /// Read-only Stage-2 `SubContract`s frozen when multi-file subtrees fission into child particles.
    #[serde(default)]
    pub sub_contracts: Vec<SubContract>,
    /// Last-Known-Good (`LKG`) compiling `Matter` file snapshot (`path -> raw bytes`), updated
    /// strictly on `Linac` contract freeze and `kinetic == 1.0` `PS` commits (`D14`).
    #[serde(skip)]
    pub last_green_snapshot: BTreeMap<PathBuf, Vec<u8>>,
    /// Monotonic counter incremented each time a `kinetic == 1.0` `Matter` commit advances `LKG`.
    #[serde(default)]
    pub lkg_generation: u32,
    pub worktree_root: PathBuf,
}

fn default_contract_epoch() -> u32 {
    1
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
    /// Brownfield `D16` guard: deleted or hid a pre-existing `HEAD` public symbol, `mod`
    /// declaration, file, or baseline assertion in an existing workspace crate.
    AmbientSymbolDeletion,
}

/// Per-file `HEAD` baseline captured by `RfqIndexer` before `Linac` Orbit 1 (`D16`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadFileBaseline {
    pub rel_path: PathBuf,
    pub loc: usize,
    pub total_fn_count: usize,
    pub stub_fn_count: usize,
    pub assertion_count: usize,
    pub ignore_count: usize,
    /// Brownfield `HEAD` count of TypeScript `: any` / `as any` / `as unknown as T` escapes (`D23`).
    #[serde(default)]
    pub ts_any_count: usize,
    /// Brownfield `HEAD` count of linter-suppression comments/attributes (`D23`).
    #[serde(default)]
    pub lint_gag_count: usize,
    /// Deterministic `pub` item markers (`fn foo`, `struct Bar`, `trait Baz`, `enum Qux`, etc.) at `HEAD`.
    pub pub_symbols: Vec<String>,
    /// Deterministic `mod <ident>` declarations (both `pub mod` and private `mod`) at `HEAD`.
    pub mod_declarations: Vec<String>,
    /// Body-stripped `pub` / `pub(crate)` signature stub rendered into `RepoSkeleton`.
    pub signature_stub: String,
}

/// Deterministic zero-token brownfield workspace index produced by `RfqIndexer` (`< 100 ms`, `D16`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSkeleton {
    pub workspace_root: PathBuf,
    pub target_package: String,
    pub crate_rel_dir: PathBuf,
    #[serde(default)]
    pub language: LanguageKind,
    #[serde(default)]
    pub target_kind: CrateTargetKind,
    pub is_brownfield: bool,
    pub is_multi_crate_workspace: bool,
    pub entry_rel_path: PathBuf,
    pub manifest_rel_path: PathBuf,
    pub head_files: BTreeMap<PathBuf, HeadFileBaseline>,
    pub focus_files: Vec<PathBuf>,
    pub rendered_summary: String,
}

impl RepoSkeleton {
    pub fn src_root(&self) -> PathBuf {
        if self.language == LanguageKind::Go {
            return self.crate_rel_dir.clone();
        }
        if self.crate_rel_dir.as_os_str().is_empty() {
            PathBuf::from("src")
        } else {
            self.crate_rel_dir.join("src")
        }
    }

    pub fn tests_root(&self) -> PathBuf {
        if self.language == LanguageKind::Go {
            return self.crate_rel_dir.clone();
        }
        if self.crate_rel_dir.as_os_str().is_empty() {
            PathBuf::from("tests")
        } else {
            self.crate_rel_dir.join("tests")
        }
    }

    /// Managed snapshot/overlay token for source implementation files (`src`, `go_src:<dir>`, or `c_src:<dir>`).
    pub fn managed_src_token(&self) -> String {
        if self.language == LanguageKind::Go {
            format!("go_src:{}", self.crate_rel_dir.display())
        } else if self.language == LanguageKind::C {
            format!("c_src:{}", self.crate_rel_dir.display())
        } else {
            self.src_root().to_string_lossy().into_owned()
        }
    }

    /// Managed snapshot/overlay token for test files (`tests` or `go_tests:<dir>`, `D23.1`).
    pub fn managed_tests_token(&self) -> String {
        if self.language == LanguageKind::Go {
            format!("go_tests:{}", self.crate_rel_dir.display())
        } else {
            self.tests_root().to_string_lossy().into_owned()
        }
    }

    /// Normalizes a model-emitted crate-relative path (`src/foo.rs`, `tests/foo_adv.rs`, `signer.go`)
    /// into a workspace-relative path (`crates/<pkg>/src/foo.rs`, `services/<pkg>/signer.go`) when
    /// `crate_rel_dir` is non-empty.
    pub fn normalize_crate_rel_path(&self, candidate: &Path) -> PathBuf {
        if self.crate_rel_dir.as_os_str().is_empty() || candidate.starts_with(&self.crate_rel_dir) {
            candidate.to_path_buf()
        } else if candidate.starts_with("src")
            || candidate.starts_with("include")
            || candidate.starts_with("tests")
            || candidate == Path::new("Cargo.toml")
            || candidate == Path::new("Makefile")
            || candidate == Path::new("CMakeLists.txt")
            || (self.language == LanguageKind::Go
                && (candidate == Path::new("go.mod")
                    || candidate.extension().and_then(|e| e.to_str()) == Some("go")))
        {
            self.crate_rel_dir.join(candidate)
        } else {
            candidate.to_path_buf()
        }
    }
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
    #[serde(default)]
    pub file_locs: Vec<usize>,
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

/// Final per-particle energy/LOC summary carried on `HadronEvent::RunCompleted` (`D15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HudParticleFinal {
    pub particle_id: Uuid,
    pub energy: EnergyVector,
    pub composite: f32,
    pub morphogens: MorphogenState,
    pub max_file_loc: usize,
    pub loc: usize,
}

/// Streaming telemetry events emitted by `OrganismCoordinator` over `EventSink`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HadronEvent {
    RunStarted {
        run_id: Uuid,
        task: String,
        target_ring: RingKind,
        #[serde(default)]
        workspace_path: Option<PathBuf>,
        #[serde(default)]
        reaction: Option<String>,
    },
    ParticleSpawned {
        run_id: Uuid,
        bunch_id: Uuid,
        particle_id: Uuid,
        module_name: String,
        polarity: Polarity,
        ring: RingKind,
        owned_paths: Vec<PathBuf>,
        #[serde(default)]
        initial_energy: Option<EnergyVector>,
        #[serde(default)]
        initial_morphogens: Option<MorphogenState>,
        #[serde(default)]
        initial_loc: Option<(usize, usize)>,
    },
    OctantEntered {
        run_id: Uuid,
        particle_id: Uuid,
        module_name: String,
        polarity: Polarity,
        ring: RingKind,
        octant: Octant,
        orbit: u32,
        detail: String,
    },
    PhaseLockUpdated {
        run_id: Uuid,
        ring: RingKind,
        ready_particles: Vec<Uuid>,
        phase_locked_particles: Vec<Uuid>,
        energy_spread: f32,
    },
    CollimatorCompleted {
        run_id: Uuid,
        particle_id: Uuid,
        module_name: String,
        polarity: Polarity,
        ring: RingKind,
        compiled: bool,
        error_count: u32,
        warning_count: u32,
        total_fn_count: usize,
        stub_fn_count: usize,
        assertion_count: usize,
        loc: usize,
        max_file_loc: usize,
        betrayals: usize,
        top_diagnostic: Option<String>,
    },
    DetectorCompleted {
        run_id: Uuid,
        #[serde(default)]
        bunch_id: Option<Uuid>,
        ring: RingKind,
        passed: bool,
        passed_tests: u32,
        total_tests: u32,
        failed_tests: u32,
        timed_out: bool,
        top_failure: Option<String>,
    },
    CerebroActivity {
        run_id: Uuid,
        op: String,
        scope_label: String,
        count: usize,
        has_champion: bool,
        detail: String,
    },
    /// Structured `D24` Micro-JEPA, Cortical Layer-5 `IT`/`PT`, BTSP, & Procedural RPE telemetry.
    CognitiveTelemetry {
        run_id: Uuid,
        #[serde(default)]
        l5_it_tokens: usize,
        #[serde(default)]
        l5_pt_tokens: usize,
        #[serde(default)]
        schemas_matched: usize,
        #[serde(default)]
        schemas_minted: u64,
        #[serde(default)]
        apical_active: bool,
        #[serde(default)]
        btsp_plateau: bool,
        #[serde(default)]
        rpe_alert: bool,
        #[serde(default)]
        jepa_surprise_z: Option<f32>,
        #[serde(default)]
        jepa_steps: Option<u64>,
        #[serde(default)]
        cerebellum_steps: Option<u64>,
        #[serde(default)]
        maturity_gamma: Option<f32>,
        #[serde(default)]
        btsp_total: Option<u64>,
        #[serde(default)]
        rpe_total: Option<u64>,
        #[serde(default)]
        micro_dream: bool,
        detail: String,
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
        #[serde(default)]
        unlocked_subtree: Option<String>,
        #[serde(default)]
        max_file_loc: usize,
    },
    S3HomeostatWave {
        run_id: Uuid,
        ring: RingKind,
        wave: u32,
        u_output: f32,
        ema_failure: f32,
        active_permits: usize,
        diff_line_cap: usize,
        consecutive_green_waves: u32,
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
    ContractAmended {
        run_id: Uuid,
        bunch_id: Uuid,
        epoch: u32,
        kind: String,
        #[serde(default)]
        mutated_symbols: Vec<String>,
        summary: String,
    },
    CoulombBarrierIgnited {
        run_id: Uuid,
        bunch_id: Uuid,
        particle_id: Uuid,
        module_name: String,
        polarity: Polarity,
        ring: RingKind,
        orbit: u32,
        from_tier: ElementTier,
        to_tier: ElementTier,
        model_id: String,
        trigger: String,
    },
    RfImpulseCompleted {
        run_id: Uuid,
        ring: RingKind,
        role: ModelRole,
        #[serde(default)]
        particle_id: Option<Uuid>,
        module_name: String,
        polarity: Polarity,
        model_id: String,
        element_tier: ElementTier,
        #[serde(default)]
        coulomb_ignited: bool,
        #[serde(default)]
        pool_name: Option<String>,
        #[serde(default)]
        locality: Option<EndpointLocality>,
        #[serde(default)]
        active_num_loops: Option<u32>,
        #[serde(default)]
        active_reasoning_effort: Option<String>,
        #[serde(default)]
        reasoning_chars: u32,
        tokens_used: u32,
    },
    SuperBunchPlanned {
        run_id: Uuid,
        wavefronts: Vec<Vec<String>>,
        edges: Vec<(String, String)>,
        #[serde(default)]
        package_scores: BTreeMap<String, f32>,
        #[serde(default)]
        planner_source: Option<String>,
    },
    WavefrontTransition {
        run_id: Uuid,
        wavefront_idx: usize,
        total_wavefronts: usize,
        packages: Vec<String>,
    },
    BunchWavefrontAssigned {
        run_id: Uuid,
        bunch_id: Uuid,
        package_name: String,
        target_kind: CrateTargetKind,
        wavefront_idx: usize,
        total_wavefronts: usize,
    },
    CrossCrateBacktrack {
        run_id: Uuid,
        from_package: String,
        upstream_package: String,
        #[serde(default)]
        added_symbols: Vec<String>,
        summary: String,
    },
    RunCompleted {
        run_id: Uuid,
        extracted: bool,
        branch_or_patch: Option<String>,
        total_orbits: u32,
        total_tokens: u64,
        #[serde(default)]
        final_energy: Option<EnergyVector>,
        #[serde(default)]
        final_particles: Vec<HudParticleFinal>,
    },
}

impl HadronEvent {
    pub fn run_id(&self) -> Uuid {
        match self {
            Self::RunStarted { run_id, .. }
            | Self::ParticleSpawned { run_id, .. }
            | Self::OctantEntered { run_id, .. }
            | Self::PhaseLockUpdated { run_id, .. }
            | Self::CollimatorCompleted { run_id, .. }
            | Self::DetectorCompleted { run_id, .. }
            | Self::CerebroActivity { run_id, .. }
            | Self::CognitiveTelemetry { run_id, .. }
            | Self::RingTransition { run_id, .. }
            | Self::OrbitCompleted { run_id, .. }
            | Self::ParticleFission { run_id, .. }
            | Self::S3HomeostatWave { run_id, .. }
            | Self::ParticleQuarantined { run_id, .. }
            | Self::ParticleApoptosed { run_id, .. }
            | Self::AlgedonicAlert { run_id, .. }
            | Self::ContractAmended { run_id, .. }
            | Self::CoulombBarrierIgnited { run_id, .. }
            | Self::RfImpulseCompleted { run_id, .. }
            | Self::SuperBunchPlanned { run_id, .. }
            | Self::WavefrontTransition { run_id, .. }
            | Self::BunchWavefrontAssigned { run_id, .. }
            | Self::CrossCrateBacktrack { run_id, .. }
            | Self::RunCompleted { run_id, .. } => *run_id,
        }
    }
}

/// Persistent summary of a run stored in `$HADRON_DATA_DIR/runs/<run_id>/state.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunStateSnapshot {
    pub run_id: Uuid,
    pub task: String,
    pub workspace_path: PathBuf,
    pub target_ring: RingKind,
    #[serde(default)]
    pub reaction: Option<String>,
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

    #[test]
    fn d23_polyglot_cytokinesis_paths_prevent_rust_ts_and_python_module_shadowing() {
        // 1. Rust: `src/breaker.rs` -> `src/breaker/<child>.rs` (`mod.rs` banned)
        let mut rs_p = Particle::new(
            Uuid::new_v4(),
            Uuid::new_v4(),
            Polarity::Matter,
            "breaker",
            vec![PathBuf::from("src/breaker.rs")],
            RingKind::Ps,
        );
        rs_p.energy.kinetic = 1.0;
        rs_p.morphogens.mass = 0.90;
        assert_eq!(rs_p.try_unlock_cytokinesis(0.85), Some("breaker".into()));
        assert!(
            validate_particle_mutation_path(Path::new("src/breaker/state.rs"), &rs_p.owned_paths)
                .is_ok()
        );
        assert!(
            validate_particle_mutation_path(Path::new("src/breaker/mod.rs"), &rs_p.owned_paths)
                .is_err()
        );

        // 2. TypeScript: `src/codec.ts` -> `src/codec/<child>.ts` (`index.ts` & `*.test.ts` banned)
        let mut ts_p = Particle::new(
            Uuid::new_v4(),
            Uuid::new_v4(),
            Polarity::Matter,
            "codec",
            vec![PathBuf::from("src/codec.ts")],
            RingKind::Ps,
        );
        ts_p.energy.kinetic = 1.0;
        ts_p.morphogens.mass = 0.92;
        assert_eq!(ts_p.try_unlock_cytokinesis(0.85), Some("codec".into()));
        assert_eq!(ts_p.owned_paths[1], PathBuf::from("src/codec"));
        assert!(
            validate_particle_mutation_path(Path::new("src/codec/deframer.ts"), &ts_p.owned_paths)
                .is_ok()
        );
        assert!(
            validate_particle_mutation_path(Path::new("src/codec/index.ts"), &ts_p.owned_paths)
                .is_err()
        );
        assert!(
            validate_particle_mutation_path(
                Path::new("src/codec/deframer.test.ts"),
                &ts_p.owned_paths
            )
            .is_err()
        );
        assert!(
            validate_particle_deletion_path(Path::new("src/codec.ts"), &ts_p.owned_paths).is_err()
        );
        assert!(
            validate_particle_deletion_path(Path::new("src/codec/deframer.ts"), &ts_p.owned_paths)
                .is_ok()
        );

        // 3. Python: `src/transport/replay.py` -> `src/transport/_replay/<child>.py` (`__init__.py` & unprefixed `replay/` banned!)
        let mut py_p = Particle::new(
            Uuid::new_v4(),
            Uuid::new_v4(),
            Polarity::Matter,
            "replay",
            vec![PathBuf::from("src/transport/replay.py")],
            RingKind::Ps,
        );
        py_p.energy.kinetic = 1.0;
        py_p.morphogens.mass = 0.95;
        assert_eq!(py_p.try_unlock_cytokinesis(0.85), Some("replay".into()));
        assert_eq!(py_p.owned_paths[1], PathBuf::from("src/transport/_replay"));
        assert!(
            validate_particle_mutation_path(
                Path::new("src/transport/_replay/window.py"),
                &py_p.owned_paths
            )
            .is_ok()
        );
        assert!(
            validate_particle_mutation_path(
                Path::new("src/transport/replay/window.py"),
                &py_p.owned_paths
            )
            .is_err()
        );
        assert!(
            validate_particle_mutation_path(
                Path::new("src/transport/_replay/__init__.py"),
                &py_p.owned_paths
            )
            .is_err()
        );

        // 4. Go (`D23.1`): flat same-directory `<stem>.go` -> `<stem>_<child>.go` (both root and nested package dirs;
        //    `*_test.go`, subdirectory `<stem>/<child>.go`, and anchor deletion hard-banned!)
        let mut go_root = Particle::new(
            Uuid::new_v4(),
            Uuid::new_v4(),
            Polarity::Matter,
            "breaker",
            vec![PathBuf::from("breaker.go")],
            RingKind::Ps,
        );
        go_root.energy.kinetic = 1.0;
        go_root.morphogens.mass = 0.90;
        assert_eq!(go_root.try_unlock_cytokinesis(0.85), Some("breaker".into()));
        assert_eq!(go_root.owned_paths[1], PathBuf::from("breaker_"));
        assert!(
            validate_particle_mutation_path(Path::new("breaker_state.go"), &go_root.owned_paths)
                .is_ok()
        );
        assert!(
            validate_particle_mutation_path(
                Path::new("breaker_state_test.go"),
                &go_root.owned_paths
            )
            .is_err()
        );
        assert!(
            validate_particle_mutation_path(Path::new("breaker/state.go"), &go_root.owned_paths)
                .is_err()
        );
        assert!(
            validate_particle_deletion_path(Path::new("breaker.go"), &go_root.owned_paths).is_err()
        );
        assert!(
            validate_particle_deletion_path(Path::new("breaker_state.go"), &go_root.owned_paths)
                .is_ok()
        );

        let mut go_pkg = Particle::new(
            Uuid::new_v4(),
            Uuid::new_v4(),
            Polarity::Matter,
            "quota",
            vec![PathBuf::from("internal/transport/quota.go")],
            RingKind::Ps,
        );
        go_pkg.energy.kinetic = 1.0;
        go_pkg.morphogens.mass = 0.88;
        assert_eq!(go_pkg.try_unlock_cytokinesis(0.85), Some("quota".into()));
        assert_eq!(
            go_pkg.owned_paths[1],
            PathBuf::from("internal/transport/quota_")
        );
        assert!(
            validate_particle_mutation_path(
                Path::new("internal/transport/quota_bucket.go"),
                &go_pkg.owned_paths
            )
            .is_ok()
        );
        assert!(
            validate_particle_mutation_path(
                Path::new("internal/transport/quota_bucket_test.go"),
                &go_pkg.owned_paths
            )
            .is_err()
        );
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
