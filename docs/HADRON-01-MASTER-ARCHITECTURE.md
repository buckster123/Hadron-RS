# Hadron-RS Master Architecture Specification (v0.2)

- **Repository Target**: `Hadron-RS` (Standalone pure-Rust multi-surface organism, `ApexOS-RS` plugin-ready)
- **Edition / MSRV**: Rust 2024 Edition (or Rust 2021, MSRV `1.85+`), async runtime `tokio`
- **Memory Companion**: [`CerebroCortex-RS`](https://github.com/buckster123/CerebroCortex-RS) (`cerebro-mcp` / `cerebro-api`, decoupled via `hadron-cerebro` adapter crate; pulled/linked during `hadron setup`, never forked inside Hadron)
- **Primary Surfaces**:
  1. `hadron` — Interactive & scriptable CLI
  2. `hadron-mcp` — MCP-over-stdio server (universal harness tool + zero-friction `/etc/agentd/plugins.toml` drop-in for `ApexOS-RS`)
  3. `hadron-acp` — Agent Client Protocol (ACP) stdio agent (native integration with Zed, JetBrains, Gemini CLI, and ACP-compliant IDEs)

---

## 1. Core Architectural Philosophy (Disarming Multi-Agent Traps)

Hadron models autonomous software engineering as a **cybernetic particle accelerator** rather than a Kanban board or linear DAG assembly line. Every design invariant exists to eliminate a known failure mode in multi-agent coding systems:

1. **Deterministic Physics, Bounded LLM Impulses**:
   - **Rule**: Physics, routing, scoring gates, morphogen diffusion, oscillation damping, and apoptosis (`P6` Beam Dump) are **100% deterministic sub-millisecond Rust code**.
   - **Rule**: LLMs *never* manage loops, *never* emit raw scalar energy scores without deterministic gates, and *never* communicate via free-form agent chat. LLMs are invoked strictly inside **`P4` RF Cavities** (bounded single-module mutations) and **System 4 Intelligence Pivots** (rare architectural re-planning on global stagnation).
2. **Counter-Rotating Beams (`TI 2` Matter vs. `TI 8` Antimatter)**:
   - Once `Linac` produces a neutral `ContractParticle` (Rust traits, public structs, error enums, invariants), work splits into two isolated, counter-rotating beams:
     - **Matter (`Polarity::Matter`)**: Writes implementation code (`src/`).
     - **Antimatter (`Polarity::Antimatter`)**: Writes adversarial tests, `proptest` property suites, and edge-case falsifiers (`tests/`).
   - Enforced via `CerebroCortex-RS` `Visibility::Thread` scopes and isolated filesystem views: Antimatter *never* reads Matter's implementation body—only the `Shared` `ContractParticle`. Tautological tests that mirror implementation bugs become structurally impossible.
3. **Synchrotron Bunches & Phase Stability**:
   - Coupled modules travel in a **`Bunch`**. A min-heap scheduler prioritizes lagging (low-energy) particles so no single module races to `0.90` while its upstream trait contract is still mutating at `0.25`.
4. **Decoupled Brain (`CerebroAdapter`)**:
   - Hadron treats `CerebroCortex-RS` as an external nervous substrate accessed through an async `MemoryPort` trait. Standalone installations pull/spawn `cerebro-mcp` alongside Hadron; `ApexOS-RS` deployments point Hadron at the live system brain (`CEREBRO_DATA_DIR` / `cerebro-api` / `agentd` bridge) with zero code duplication.

---

## 2. Cargo Workspace Topology

```text
Hadron-RS/
├── Cargo.toml                      # Workspace root, shared dependencies & lints
├── config/
│   └── hadron.default.toml         # Default ring thresholds, PID gains, LLM tiers, paths
├── scripts/
│   └── install-with-cerebro.sh     # Bootstrapper: locates/installs cerebro-mcp + hadron binaries
├── crates/
│   ├── hadron-core/                # Pure domain models, Rings, Octants, EnergyVector, VSM S1-S5, Morphogens
│   ├── hadron-cerebro/             # MemoryPort trait + McpStdioAdapter + HttpApiAdapter + MockAdapter
│   ├── hadron-llm/                 # Provider-agnostic RF Cavity client (Anthropic, Gemini, OpenAI, Ollama)
│   ├── hadron-sandbox/             # Git worktree pool, shared CARGO_TARGET_DIR, cargo JSON parser, Landlock LSM, syn S3* AST auditor
│   ├── hadron-cli/                 # `hadron` binary (clap + ratatui/owo-colors live TUI/CLI)
│   ├── hadron-mcp/                 # `hadron-mcp` binary (JSON-RPC 2.0 MCP-over-stdio server; ApexOS-RS drop-in)
│   └── hadron-acp/                 # `hadron-acp` binary (agent-client-protocol stdio server for IDEs)
└── docs/
    ├── HADRON-01-MASTER-ARCHITECTURE.md
    ├── HADRON-02-CYBERNETICS-AND-SANDBOX.md
    ├── HADRON-03-CEREBRO-AND-SURFACES.md
    └── HADRON-04-BUILD-ROADMAP.md
```

### Dependency Boundaries
- `hadron-core` MUST NOT depend on CLI formatting crates or protocol transports (`clap`, `agent-client-protocol`). It defines pure traits (`MemoryPort`, `SandboxPort`, `LlmPort`, `EventSink`) so every surface (`cli`, `mcp`, `acp`, and a future native `ApexOS-RS` crate) drives the exact same `OrganismCoordinator`.
- All stdout logging in library crates MUST use `tracing` directed exclusively to **`stderr`** (or rotating log files in `$HADRON_DATA_DIR/logs/`) so `hadron-mcp` and `hadron-acp` stdio JSON-RPC streams are never corrupted.

---

## 3. Core Domain Data Structures (`crates/hadron-core/src/model.rs`)

```rust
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
    /// Clockwise Beam A: Concrete module implementations.
    Matter,
    /// Counter-clockwise Beam B: Adversarial tests, proptests, fuzz harnesses, invariant checks.
    Antimatter,
}

/// Four-axis orthogonal energy vector. Replaces naive LLM scalar grading.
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
    /// Multiplicative hard-gating ensures high LLM `coherence` NEVER rescues non-compiling or failing code.
    pub fn composite(&self, ring: RingKind) -> f32 {
        match ring {
            RingKind::Linac => {
                // Linac prioritizes contract compilation (kinetic) and architectural clarity (coherence).
                self.kinetic * (0.55 * self.kinetic + 0.20 * self.focus + 0.25 * self.coherence)
            }
            RingKind::Ps => {
                // PS requires compilation and strong local focus; initial unit/property luminosity ramps up.
                let gate = self.kinetic.sqrt();
                gate * (0.40 * self.kinetic + 0.25 * self.focus + 0.25 * self.luminosity + 0.10 * self.coherence)
            }
            RingKind::Sps | RingKind::Lhc => {
                // High-energy rings enforce strict multiplicative gates on both kinetic and collision luminosity.
                let gate = (self.kinetic * self.luminosity).sqrt();
                gate * (0.30 * self.kinetic + 0.20 * self.focus + 0.35 * self.luminosity + 0.15 * self.coherence)
            }
        }
    }
}

/// Local reaction-diffusion chemical state attached to each node in the module dependency graph.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct MorphogenState {
    /// [0.0..=1.0] Public signature instability diffusing 1-hop downstream.
    pub churn: f32,
    /// [0.0..=1.0] Persistent error/collimator rejection heat attracting Healer priority.
    pub inflammation: f32,
    /// [0.0..=1.0] AST complexity & LOC pressure; > 0.85 triggers particle fission (mitosis).
    pub mass: f32,
    /// [0.0..=1.0] Token spend relative to dE gain; high pressure downshifts model tier/temperature.
    pub atp_pressure: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingKind {
    /// Stage 1: Intent expansion -> Neutral ContractParticle + dependency graph + bunch seeding.
    Linac,
    /// Stage 2: Proton Synchrotron -> Counter-rotating Matter & Antimatter single-module orbits.
    Ps,
    /// Stage 3: Super Proton Synchrotron -> Bunch phase-lock + pairwise Matter x Antimatter collisions.
    Sps,
    /// Stage 4: Large Hadron Collider -> Full-workspace assembly, chaos/stress harnesses, final S3* audit.
    Lhc,
}

/// Physical stations traversed deterministically on every single orbit of a ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Octant {
    /// P4: Bounded RF Impulse (the ONLY routine LLM mutation point in an orbit).
    RfCavity,
    /// P3 & P7: Zero-token Collimator (`cargo check --message-format=json`, `rustfmt`, `clippy`, `syn` S3* cheat check).
    Collimator,
    /// P1 & P5 (ATLAS / CMS): Sandboxed test/collision execution (`cargo test` / `proptest`).
    Detector,
    /// Quadrupole Focusing: Strip conversational bloat, update EnergyVector, write Cerebro Sensory/Episodic trace.
    Quadrupole,
    /// P6: Deterministic Beam Dump check (dE/dOrbit <= 0 stagnation or S2 state-hash limit cycle).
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticleStatus {
    Circulating { ring: RingKind, octant: Octant },
    /// Held at ring extraction gate waiting for lagging peers in the same Bunch.
    PhaseLocked { ring: RingKind },
    /// Diverted to Immune/Healer quarantine lane after Detector/Collimator trauma.
    Quarantined { ring: RingKind, failure_fingerprint: String },
    /// Successfully extracted from LHC as verified production artifact.
    Extracted,
    /// Aborted via P6 Beam Dump (apoptosis); memory recorded in Cerebro.
    Apoptosed { ring: RingKind, reason: DumpReason },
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
    /// Logical module identifier, e.g., `storage::wal` or `parser::lexer`.
    pub module_name: String,
    /// Relative paths owned exclusively by this particle inside the bunch worktree.
    pub owned_paths: Vec<PathBuf>,
    /// Cerebro thread ID isolating Matter vs. Antimatter recall scopes.
    pub cerebro_thread_id: String,
    pub energy: EnergyVector,
    pub morphogens: MorphogenState,
    pub orbit_count: u32,
    /// Bounded ring buffer (capacity 8) of canonical AST hashes for S2 cycle detection.
    pub recent_ast_hashes: VecDeque<u64>,
    pub last_pub_api_hash: u64,
    /// Structured compiler/test diagnostics from the most recent orbit ONLY (prevents context bloat).
    pub active_diagnostics: Vec<StructuredDiagnostic>,
    pub history: Vec<OrbitSnapshot>,
    pub status: ParticleStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructuredDiagnostic {
    pub code: Option<String>, // e.g., Some("E0597")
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
    pub contract_frozen_orbits: u32,
    pub matter_particles: Vec<Uuid>,
    pub antimatter_particles: Vec<Uuid>,
    /// Adjacency edges (upstream_particle_id -> downstream_particle_id) for morphogen diffusion.
    pub dependency_edges: Vec<(Uuid, Uuid)>,
    pub worktree_path: PathBuf,
}
```

---

## 4. Ring Progression & Deterministic Octant Pipeline

### 4.1 Ring Thresholds & Configuration Defaults (`hadron.default.toml`)

| Ring | Input | Active Beams | Max Orbits | Extraction Gate |
|---|---|---|---|---|
| **`Linac`** | Raw task prompt + repo scan | `Neutral` (`SpecAgent`) | `4` | `ContractParticle` compiles cleanly (`kinetic == 1.0` with `todo!()` stubs allowed in method bodies), module DAG acyclic, composite $\ge 0.55$. |
| **`Ps`** | Frozen `ContractParticle` | Concurrent `Matter` & `Antimatter` in separate threads/worktrees | `10` | `Matter`: zero `todo!()`, `kinetic == 1.0`, `focus >= 0.70`. `Antimatter`: test harness compiles against `ContractParticle` stubs, assertion density passes `S3*` floor. Bunch spread $\max(E) - \min(E) \le 0.15$. |
| **`Sps`** | Phase-locked `Matter` + `Antimatter` pairs | Merged Bunch worktree + `HealerAgent` + `IntegratorAgent` | `8` | Pairwise `Matter × Antimatter` collisions pass (`luminosity >= 0.85`), zero `S3*` violations, `ContractParticle` frozen for $\ge 2$ revolutions, composite $\ge 0.82$. |
| **`Lhc`** | All extracted Bunches merged into candidate branch | `IntegratorAgent`, `ChaosAgent` (proptest high-case multiplier), `CriticAgent` | `5` | Full workspace `cargo test` + `cargo clippy -- -D warnings` pass, gated LLM `coherence >= 0.80`, composite $\ge 0.90$. |

### 4.2 Exact Per-Orbit Execution Loop (`Octant` State Machine)

Every single orbit of a circulating `Particle` runs through this five-step Rust state machine:

1. **Pre-Orbit Context Assembly (Zero-LLM)**:
   - Query `hadron-cerebro` (`MemoryPort::recall_scoped`) using `(module_name + error_codes + contract_signature)` bounded strictly to `Visibility::Shared` + the particle's `cerebro_thread_id` (`beam-matter-{run}` or `beam-antimatter-{run}`).
   - Read local `MorphogenState` (`churn`, `inflammation`, `mass`, `atp_pressure`) and render deterministic system directives (e.g., if `mass > 0.85`, pre-empt normal RF impulse with a **Particle Fission** split request).
2. **`Octant::RfCavity` (`P4` — Bounded LLM Mutation)**:
   - Prompt contains **only**:
     1. The read-only `ContractParticle` interface files.
     2. The current content of `particle.owned_paths`.
     3. `particle.active_diagnostics` (capped to top 5 root compiler/test errors).
     4. Top 3 `CerebroCortex-RS` recalled memories (prioritizing crowned `skill_champion` `Procedural` repairs and `Affective` pitfall warnings).
   - **Strict File-Ownership Guard**: Any patch touching paths outside `particle.owned_paths` is rejected immediately before hitting disk. (If a `Matter` particle believes the `Neutral` contract itself is flawed, it must emit `Signal::ContractAmendmentRequested` rather than editing trait files directly.)
3. **`Octant::Collimator` (`P3`/`P7` — Zero-Token Rust Gate)**:
   - Format touched files (`rustfmt --edition 2024`).
   - Run `cargo check --message-format=json` (and `cargo check --tests` for `Antimatter`).
   - Parse `rustc` JSON diagnostics into `Vec<StructuredDiagnostic>`.
   - If compilation succeeds, run `cargo clippy --message-format=json` and `S3*` `syn` AST audit (checking stub counts, cyclomatic estimates, and banned cheat attributes).
   - Compute deterministic `energy.kinetic` and `energy.focus`. If `kinetic < 1.0`, skip `Detector` (saves CPU/time) and jump straight to `Quadrupole`.
4. **`Octant::Detector` (`P1`/`P5` — Sandboxed Collision Chamber)**:
   - Executed inside `hadron-sandbox` (`Landlock` + `rlimit` timeout, network disabled).
   - In `Ps`: runs module-local unit tests.
   - In `Sps` & `Lhc`: mounts `Antimatter` test files against `Matter` implementation files and executes `cargo test` + `proptest`.
   - Captures failing counterexamples/seeds as "collision debris" into `active_diagnostics` and updates `energy.luminosity`.
   - *Gated Critic*: Only if `kinetic == 1.0 && focus >= 0.75 && luminosity >= 0.85` in `Sps`/`Lhc`, invoke `CriticAgent` once to score `energy.coherence`.
5. **`Octant::Quadrupole` & `Octant::BeamDumpCheck` (`P6`)**:
   - Discard raw LLM prompt/response transcript (emittance cooling).
   - Compute canonical AST hash (`syn` token stream hash ignoring comments/whitespace) and push to `recent_ast_hashes`.
   - Write compact `OrbitSnapshot` and dispatch async `MemoryPort` event (Sensory/Episodic on normal orbit; Procedural win/loss update if a recalled skill was applied).
   - Evaluate **`P6` Beam Dump conditions**:
     - `recent_ast_hashes` contains a duplicate hash $\rightarrow$ System 2 Oscillation detected! Divert to `Quarantined` (first occurrence) or `Apoptosed(LimitCycleOscillation)`.
     - Last 3 orbits yielded $\Delta E_{\text{composite}} \le 0.01$ $\rightarrow$ divert to `HealerAgent` once; if already healed without gain, `Apoptosed(ZeroVelocityStagnation)`.
     - `orbit_count >= ring.max_orbits` $\rightarrow$ `Apoptosed(MaxOrbitsExceeded)`.

---

## 5. Collision & Extraction Mechanics (Artifact Delivery)

When a `Bunch` clears `RingKind::Lhc`:
1. Hadron generates a clean unified Git patch / branch (`hadron/<run-id>`) from the winning worktree—preserving both `Matter` implementations and `Antimatter` regression/property suites.
2. Depending on invocation mode (`--apply`, ACP permission prompt, or MCP parameter), Hadron either merges cleanly into the user's working tree or leaves the verified branch ready for review.
3. All victorious repair traces and architectural choices receive high-salience reinforcement in `CerebroCortex-RS`, ready for nightly `dream_run` consolidation.