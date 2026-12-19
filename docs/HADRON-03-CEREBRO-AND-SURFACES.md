# Hadron CerebroCortex-RS Adapter & CLI / MCP / ACP Surfaces (v0.2)

This specification defines:
1. How Hadron installs, connects to, and exploits **`CerebroCortex-RS`** out-of-process without duplicating or forking Cerebro's engine code.
2. Exact tool/method contracts for Hadron's three execution surfaces (**CLI**, **MCP**, **ACP**) and its drop-in integration path into **`ApexOS-RS`**.

---

## 1. Companion Brain Strategy & Setup Lifecycle

Hadron **does not vendor or fork `crates/cerebro`**. Instead, `crates/hadron-cerebro` defines a clean `MemoryPort` trait backed by interchangeable wire adapters:

1. **`McpStdioAdapter` (Default Standalone Mode)**:
   - Spawns `cerebro-mcp` as a managed child process over stdio JSON-RPC 2.0, passing `CEREBRO_DATA_DIR` (defaults to `~/.local/share/hadron/cerebro` or project-local `.hadron/cerebro`, overrideable via `$CEREBRO_DATA_DIR`).
   - Because `CerebroCortex-RS` uses SQLite as the single source of truth and synchronizes derived caches across processes via `PRAGMA data_version`, multiple tools (e.g., `hadron`, `cerebro-api` Lucida observatory, or `ApexOS-RS` `agentd`) can safely point at the same `CEREBRO_DATA_DIR` SQLite file!
2. **`HttpApiAdapter` (Shared Daemon / `ApexOS-RS` Lucida Mode)**:
   - Connects to a running `cerebro-api` daemon (`http://127.0.0.1:8765` with Bearer token auth) over `reqwest` when `cerebro.mode = "http"` is configured—zero cold-start embedding model reload (`~4.4s` saved per short CLI invocation).
3. **`InMemoryMockAdapter` (Deterministic CI & Unit Testing)**:
   - Fast in-process mock implementing `MemoryPort` so `cargo test --workspace` runs in milliseconds without needing external binaries.

### 1.1 `hadron setup` Provisioning Command
Running `hadron setup` performs seamless companion discovery:
1. Checks `$HADRON_CEREBRO_BIN`, then `which cerebro-mcp`, then `~/.cargo/bin/cerebro-mcp`, then `/usr/local/bin/cerebro-mcp` (standard `ApexOS-RS` binary path).
2. If missing, prompts (or runs automatically with `--install-cerebro`):
   - Clones/updates `https://github.com/buckster123/CerebroCortex-RS` (or runs `cargo install --git https://github.com/buckster123/CerebroCortex-RS cerebro-mcp cerebro-cli`) and places `cerebro-mcp` in `~/.local/bin/` or `~/.cargo/bin/`.
3. Writes verified paths and `CEREBRO_DATA_DIR` into `~/.config/hadron/config.toml` and executes a round-trip health check (`initialize` $\rightarrow$ `tools/list` verifying Cerebro's 67 tools $\rightarrow$ `stats`).

---

## 2. `MemoryPort` Trait & Full 6-Type / 4-Layer Cerebro Mapping

### 2.1 Rust Adapter Trait (`crates/hadron-cerebro/src/lib.rs`)

```rust
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CerebroMemoryType {
    Episodic,
    Semantic,
    Procedural,
    Affective,
    Prospective,
    Schematic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CerebroLayer {
    Sensory,
    Working,
    #[serde(rename = "long_term")]
    LongTerm,
    Cortex,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", content = "thread_id", rename_all = "lowercase")]
pub enum CerebroVisibility {
    Private,
    Shared,
    /// Enforces SQL-level fail-closed isolation between Matter and Antimatter beams!
    Thread(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RememberRequest {
    pub content: String,
    pub memory_type: CerebroMemoryType,
    pub layer: Option<CerebroLayer>,
    pub salience: Option<f32>,          // 0.0..=1.0
    pub valence: Option<f32>,           // -1.0..=1.0 (Amygdala emotional tagging)
    pub arousal: Option<f32>,           // 0.0..=1.0
    pub tags: Vec<String>,              // e.g., ["hadron", "ring:ps", "err:E0597", "niche:rust-borrow"]
    pub agent_id: String,               // e.g., "hadron:matter-coder" or "hadron:healer"
    pub visibility: CerebroVisibility,
    pub link_to_ids: Vec<String>,       // Explicit associative graph edges
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallQuery {
    pub query: String,
    pub agent_id: String,
    pub visibility: CerebroVisibility,
    pub memory_types: Option<Vec<CerebroMemoryType>>,
    pub tags_filter: Vec<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecalledMemory {
    pub id: String,
    pub content: String,
    pub memory_type: CerebroMemoryType,
    pub score: f32,
    pub tags: Vec<String>,
    pub is_skill_champion: bool,
}

#[async_trait]
pub trait MemoryPort: Send + Sync {
    async fn bootstrap_session(&self, project_tag: &str) -> anyhow::Result<Vec<RecalledMemory>>;
    async fn remember(&self, req: RememberRequest) -> anyhow::Result<String>;
    async fn recall(&self, query: RecallQuery) -> anyhow::Result<Vec<RecalledMemory>>;
    async fn record_skill_outcome(&self, memory_id: &str, won: bool, context_note: &str) -> anyhow::Result<()>;
    async fn ingest_reference_file(&self, path: &std::path::Path, tags: Vec<String>) -> anyhow::Result<usize>;
    async fn trigger_dream(&self) -> anyhow::Result<DreamReport>;
}
```

### 2.2 Complete Cognitive Event Mapping Table

Every feature of `CerebroCortex-RS` is put to work without forcing unnatural workarounds:

| Hadron Lifecycle Event | Cerebro Tool(s) Called | `MemoryType` & `Layer` | `Visibility` & `agent_id` | Salience / Valence / Tags & Purpose |
|---|---|---|---|---|
| **Run Start (`hadron run`)** | `cognitive_bootstrap` + `recall` | `Schematic`, `Prospective`, `Procedural` | `Shared` · `hadron:coordinator` | Loads permanent project invariants (`Cortex`), crowned `skill_champion` procedures, and pending `Prospective` reminders. |
| **Repo Docs / Context Load** | `ingest_file` | `Semantic` (`Working`/`LongTerm`) | `Shared` · `hadron:s4` | Chunks local architecture `.md` or crate specs with `provenance`; reversible via `find_by_tags` + `bulk_delete`. |
| **`Linac` Contract Frozen** | `remember` + associative link | `Semantic` (`Working`) | `Shared` · `hadron:spec` | `salience: 0.85`. Visible to **both** `Matter` and `Antimatter` beams as the single shared truth. |
| **Routine `Matter` Orbit Trace** | `remember` | `Episodic` (`Sensory`) | `Thread("matter-<bunch>")` · `hadron:matter` | `salience: 0.25`. Decays within minutes if next orbit succeeds—zero RAG self-poisoning and **invisible** to `Antimatter`. |
| **Routine `Antimatter` Orbit Trace** | `remember` | `Episodic` (`Sensory`) | `Thread("antimatter-<bunch>")` · `hadron:antimatter` | `salience: 0.25`. Isolated counter-rotating falsification history; **invisible** to `Matter`. |
| **`HealerAgent` Fix Succeeds ($\Delta E > 0$)** | `remember` / skill win ledger tool | `Procedural` (`LongTerm`) | `Shared` · `hadron:healer` | `salience: 0.85`, `valence: +0.7`, tags `["hadron:repair", "niche:<err_code>"]`. Enters **Darwinian skill competition** (Phase 8 of `dream_run`) to crown `skill_champion` via Wilson lower bound! |
| **`HealerAgent` Fix Fails ($\Delta E \le 0$)** | Skill loss ledger update | `Procedural` (`LongTerm`) | `Shared` · `hadron:healer` | Records loss on recalled procedure so dominated skills decay toward retirement or get mutated in Dream Phase 7 (`Variation`). |
| **`P6` Beam Dump or `S3*` Betrayal** | `remember` | `Affective` (`LongTerm`) | `Shared` · `hadron:immune` | `salience: 0.95`, `valence: -0.9`, `arousal: 0.85`. High-arousal negative marker acts as adaptive immune memory against repeating dead-end architectures. |
| **Cross-Module Follow-up Needed** | `remember` | `Prospective` (`Working`) | `Shared` · `hadron:integrator` | e.g., *"Once `storage::wal` extracts, wire CLI `--sync` flag in `cli.rs`."* Recalled on `Sps` transition. |
| **Post-Run / Idle Consolidation** | `dream_run` | All 8 Dream Phases $\rightarrow$ `Schematic` (`Cortex`) | Engine-wide | Replays `SWS` episodes, extracts new procedures (with `>= 0.86` cosine semantic re-discovery gate), prunes stale `Sensory` debris, mutates struggling skills, and crowns `skill_champion`s. |

> **In-Situ Verified Wire Contract (`2026-12-19`)**: Audited directly against live `CerebroCortex-RS` (`crates/cerebro/src/types.rs` and `crates/cerebro-mcp/src/dispatch.rs`). Semantic `recall(agent_id)` evaluates SQL `(visibility='shared' OR (visibility='private' AND agent_id=?))` (`visibility='thread'` rows are excluded from `recall`). Therefore `hadron-cerebro` maps `Matter` and `Antimatter` orbit scopes to `visibility: "private"` under beam-specific `agent_id`s (`hadron:matter:<bunch>` vs. `hadron:antimatter:<bunch>`), giving fail-closed SQL blindness *plus* full vector + spreading-activation `recall`. Procedural repairs map directly onto `store_procedure` and `record_procedure_outcome(procedure_id, success)`. See [`docs/design.md`](design.md) for the exact wire payload table.

---

## 3. Surface 1: Standalone CLI (`crates/hadron-cli`)

```bash
# Provisioning, model discovery & diagnostics
hadron setup [--install-cerebro]       # Discover/install cerebro-mcp, init config, test roundtrip
hadron doctor                          # Verify rustc, clippy, git worktree, Landlock ABI, LLM keys, Cerebro connection
hadron models [--provider <name>]      # Query live /models endpoints (OpenAI-compat/Ollama, Anthropic, Gemini)

# Core execution
hadron run "<task>" [--repo <path>] [--apply] [--max-budget-usd <f32>] [--fast]
hadron resume <run-id>                 # Resume a paused or Algedonically-halted organism run

# Live observability & inspection
hadron status [--run <run-id>]         # Ring occupancy, EnergyVector bars, Morphogen heat, VSM S3 PID state
hadron particles [--run <run-id>]      # Table of Matter/Antimatter/Neutral particles, orbits, composite E
hadron inspect <particle-id>           # AST hash history, active diagnostics, recalled Cerebro hits
hadron abort <run-id>                  # Trigger manual System 5 Algedonic halt & clean worktrees

# Cognitive maintenance
hadron recall "<query>"                # Query Hadron-tagged memories via CerebroAdapter
hadron dream                           # Trigger CerebroCortex-RS 8-phase dream_run consolidation
```

---

## 4. Surface 2: MCP Server (`crates/hadron-mcp`) & `ApexOS-RS` Integration

`hadron-mcp` speaks newline-delimited JSON-RPC 2.0 over `stdio` (protocol revision `2025-03-26` / backward compatible with `2024-11-05`). Because multi-ring acceleration takes seconds to minutes, `hadron-mcp` exposes **both** blocking convenience tools (with MCP `notifications/progress` streaming) and async job-handle tools so `ApexOS-RS` `agentd` or Claude Code never hits tool-call timeouts!

### 4.1 Exposed MCP Tools (`tools/list`)

1. **`hadron_accelerate`** *(Async or Blocking via `wait: bool`)*
   - **Args**: `{ "task": string, "workspace_path": string, "target_ring"?: "ps"|"sps"|"lhc", "apply_on_extract"?: bool, "wait"?: bool }`
   - **Behavior**: Injects intent into `Linac`. If `wait == true`, streams `notifications/progress` on every orbit completion and returns final diff/branch + `EnergyVector` report. If `wait == false` (ideal for `ApexOS-RS` `Supervisor`), returns `{ "run_id": uuid, "status": "circulating" }` immediately.
2. **`hadron_status`**
   - **Args**: `{ "run_id"?: string }`
   - **Returns**: Structured JSON of active bunches, rings, per-particle `EnergyVector`, morphogen concentrations, S3 PID metrics, and any pending Algedonic alerts.
3. **`hadron_inspect_particle`**
   - **Args**: `{ "particle_id": string }`
   - **Returns**: Detailed orbit history, `StructuredDiagnostic` list, S3* AST audit report, and current owned file diffs.
4. **`hadron_intervene`** *(System 5 Control Hook)*
   - **Args**: `{ "run_id": string, "action": "abort" | "amend_contract" | "force_extract" | "trigger_s4_pivot", "note"?: string }`
   - **Behavior**: Allows an external orchestrator (like `ApexOS-RS` FORGE or a human supervisor) to act as **VSM System 5** over the organism.
5. **`hadron_collide_verify`** *(Standalone Antimatter Stress Tool)*
   - **Args**: `{ "workspace_path": string, "module_path": string }`
   - **Behavior**: Spawns *only* an `Antimatter` falsification particle + `S3*` betrayal audit against an already-written module to stress-test existing code without rewriting it.
6. **`hadron_dream`**
   - **Args**: `{}` $\rightarrow$ Proxies consolidation trigger to `CerebroAdapter::trigger_dream()`.

### 4.2 Zero-Code Drop-In for `ApexOS-RS` (`/etc/agentd/plugins.toml`)

Because `ApexOS-RS` already runs `cerebro-mcp` via `plugins.toml` against a live `CEREBRO_DATA_DIR`, dropping Hadron onto an `ApexOS-RS` node requires **zero changes to `ApexOS-RS` source code**:

```toml
# /etc/agentd/plugins.toml on ApexOS-RS
[[plugin]]
id = "hadron"
cmd = "/usr/local/bin/hadron-mcp"
restart = "always"

[plugin.env]
# Point Hadron's CerebroAdapter at the exact same brain SQLite directory used by ApexOS's cerebro-mcp!
# Cerebro's PRAGMA data_version cache sync keeps both processes 100% coherent.
CEREBRO_DATA_DIR = "/var/lib/apexos/cerebro"
HADRON_CEREBRO_BIN = "/usr/local/bin/cerebro-mcp"
HADRON_DATA_DIR = "/var/lib/apexos/hadron"
```

### 4.3 Phase-2 Native `ApexOS-RS` Integration Path (Post-Landing)
Once `Hadron-RS` v0.2 is battle-tested standalone:
- An optional `ApexSupervisorMemoryAdapter` (~120 LOC) can route `MemoryPort` calls over `ApexOS-RS`'s internal `Supervisor` bus or `cerebro-api` loopback so `hadron-mcp` doesn't even need to spawn a second `cerebro-mcp` reader process on memory-constrained Pi 5 boards (saving the 23 MB bare / 275 MB BGE RSS of a second embedding process!).

---

## 5. Surface 3: ACP Server (`crates/hadron-acp`)

`hadron-acp` implements the open **Agent Client Protocol** using the official Rust `agent-client-protocol` crate (`features = ["stdio"]`), allowing Zed, JetBrains IDEs, and ACP clients to drive Hadron natively as a first-class coding agent:

- **`initialize` & `session/new`**:
  - Bootstraps `OrganismCoordinator` bound to the workspace root URI supplied by the editor.
  - Inspects any MCP server configs passed inside the ACP session handshake: if the editor already provides a `cerebro-cortex` MCP connection, Hadron can optionally bind to it; otherwise it spawns its configured companion `cerebro-mcp`.
- **`session/prompt`**:
  - Translates user coding prompts into `OrganismCoordinator::inject_and_run(...)`.
  - Streams live accelerator telemetry back to the IDE chat/agent panel via ACP `session/update` notifications:
    - Ring transitions (`Linac -> PS -> SPS -> LHC`) rendered as structured tool/step status updates.
    - `EnergyVector` (`kinetic`, `focus`, `luminosity`, `coherence`) and `S3*` audit passes streamed per orbit so the user sees tangible deterministic progress instead of an opaque spinner.
- **Cooperative Permission & Diff Application (`session/request_permission`)**:
  - All speculative intermediate orbits (`Linac`, `Ps`, `Sps`, `Lhc`) run silently inside Hadron's isolated `$HADRON_DATA_DIR` git worktrees—**never thrashing the user's open editor buffers mid-orbit!**
  - Only when a `Bunch` achieves `Extracted` status from `Lhc` does `hadron-acp` call `session/request_permission` (presenting the clean unified diff + collision survival metrics) before applying the verified files to the user's live workspace.
- **Cancellation (`session/cancel`)**:
  - Wired directly to Hadron's **System 5 Algedonic `CancellationToken`**, cleanly aborting in-flight child `cargo` sandboxes and pruning ephemeral worktrees within `<100 ms`.