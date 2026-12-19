# Hadron-RS Implementation Roadmap & Coding Agent Playbook (v0.2)

> **Instructions for the Coding Agent (Gemini in AGY)**:
> Execute these phases sequentially. Every phase ends with an explicit **Verification Gate** (`cargo check`, `cargo test`, `cargo clippy`). Do **not** skip ahead, do **not** stub core deterministic math with LLM calls, and do **not** write any stdout logs in library/daemon paths (`tracing` must write to `stderr` only).

---

## 1. Exact Workspace `Cargo.toml` Dependencies

Initialize the root `Cargo.toml` with unified workspace dependencies so all 7 crates stay lean and consistent:

```toml
[workspace]
resolver = "2"
members = [
    "crates/hadron-core",
    "crates/hadron-cerebro",
    "crates/hadron-llm",
    "crates/hadron-sandbox",
    "crates/hadron-cli",
    "crates/hadron-mcp",
    "crates/hadron-acp",
]

[workspace.package]
version = "0.2.0"
edition = "2024" # Use "2021" only if local rustc < 1.85
license = "MIT"
authors = ["buckster123"]

[workspace.dependencies]
# Async & Concurrency
tokio = { version = "1.43", features = ["full"] }
tokio-util = { version = "0.7", features = ["rt", "codec"] }
async-trait = "0.1"
futures = "0.3"

# Serialization & Config
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
toml = "0.8"

# Identifiers, Hashing, Time & Graphs
uuid = { version = "1.13", features = ["v4", "serde"] }
chrono = { version = "0.4", features = ["serde"] }
ahash = "0.8"
sha2 = "0.10"
petgraph = "0.7"

# Rust AST Inspection (System 3* Audit & Kinetic Stub Counting)
syn = { version = "2.0", features = ["full", "visit", "extra-traits"] }
quote = "1.0"
proc-macro2 = "1.0"

# HTTP & Protocols
reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls", "stream"] }
agent-client-protocol = { version = "5.9", features = ["stdio"] } # Verified live on crates.io (Apache-2.0, MSRV 1.88)

# CLI & Observability
clap = { version = "4.5", features = ["derive", "env"] }
owo-colors = "4.1"
indicatif = "0.17"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }
anyhow = "1.0"
thiserror = "2.0"

# Linux Rootless Containment (target-gated in hadron-sandbox)
# [target.'cfg(target_os = "linux")'.dependencies]
# landlock = "0.4.8"
# nix = { version = "0.32", features = ["resource", "sched", "signal", "process"] }

# Testing
proptest = "1.6"
tempfile = "3.16"
```

---

## 2. Step-by-Step Build Phases

### Phase 0: Workspace Skeleton, Config & Domain Models
**Goal**: Compile all 7 crates with core types, port traits, and configuration loading.
- [ ] Create root `Cargo.toml` and `config/hadron.default.toml`.
- [ ] In `crates/hadron-core`:
  - `model.rs`: Implement `Polarity`, `EnergyVector`, `MorphogenState`, `RingKind`, `Octant`, `Particle`, `Bunch`, `StructuredDiagnostic`, `OrbitSnapshot`, `DumpReason`.
  - `ports.rs`: Define `MemoryPort`, `SandboxPort`, `LlmPort`, and `EventSink` (`tokio::sync::broadcast` event bus for CLI/MCP/ACP progress streaming).
  - `config.rs`: `HadronConfig` (serde TOML + env overrides: `HADRON_DATA_DIR`, `CEREBRO_DATA_DIR`, `HADRON_CEREBRO_BIN`, LLM model tiers, ring thresholds, max budget).
- [ ] Add unit tests in `hadron-core` verifying `EnergyVector::composite` multiplicative gating (e.g., `kinetic == 0.0` MUST yield `composite == 0.0` even when `coherence == 1.0`).
- **Verification Gate 0**: `cargo test -p hadron-core && cargo clippy --workspace -- -D warnings`.

---

### Phase 1: `hadron-sandbox` — Worktrees, Cargo JSON Collimator, Landlock & `S3*` AST Auditor
**Goal**: Build the entire zero-token deterministic physics measurement layer *before* touching any LLM agent prompts.
- [ ] `worktree.rs`: Implement `WorktreeManager`:
  - Initialize ephemeral git worktrees (`matter`, `antimatter`, `collider`) sharing a common `CARGO_TARGET_DIR`.
  - Enforce strict file-ownership guard: `apply_patch(worktree, allowed_paths, files)` rejects writes outside `particle.owned_paths` or path-traversal (`..`).
- [ ] `collimator.rs`:
  - Execute `cargo check --message-format=json` and `cargo clippy --message-format=json`.
  - Parse `compiler-message` JSON lines into `Vec<StructuredDiagnostic>` (extracting error codes like `E0308`, `E0597`, primary file/line spans, and warning counts).
- [ ] `ast_audit.rs` (**VSM System 3***):
  - Implement `syn::visit::Visit` over Rust source files to compute:
    1. `total_fn_count` vs. `stub_fn_count` (`todo!()`, `unimplemented!()`, trivial empty bodies).
    2. `assertion_count` in test modules (`assert*!`, `prop_assert*!`).
    3. `canonical_ast_hash` (`u64` via `ahash` over `quote::ToTokens` token strings, invariant to whitespace/comments).
    4. `pub_api_hash` (`u64` hashing only `pub` item signatures—drives `MorphogenState::churn`!).
    5. `BetrayalViolation` checks: new `#[ignore]`, assertion count drop vs. baseline, banned `#[allow(...)]`, or `unsafe` blocks.
- [ ] `runner.rs`:
  - Wrap subprocess execution with `env_clear()` (stripping all API keys), `tokio::time::timeout` process-group `SIGKILL`, and Linux `landlock` filesystem rules (`#[cfg(target_os = "linux")]`) preventing `Antimatter` processes from reading sibling `Matter` worktrees.
- **Verification Gate 1**: Integration tests using `tempfile` mini-crates verifying:
  1. Broken Rust code produces `kinetic == 0.0` and structured `E0308` diagnostics.
  2. Compilable code with `todo!()` caps `kinetic <= 0.85`.
  3. Adding `#[ignore]` to a failing test triggers `BetrayalViolation` and zeroes `luminosity`.
  4. Comment-only edits produce the exact same `canonical_ast_hash`.

---

### Phase 2: `hadron-cerebro` — Companion Brain Adapter & Provisioner
**Goal**: Wire out-of-process `CerebroCortex-RS` over stdio JSON-RPC and HTTP with full scope isolation.
- [ ] `mcp_client.rs`: Implement framing-safe newline-delimited JSON-RPC 2.0 client over `tokio::process::Command` (`stdin`/`stdout`), capturing `cerebro-mcp` `stderr` into `tracing::debug!`.
- [ ] `adapter.rs`: Implement `McpStdioAdapter`, `HttpApiAdapter` (for `cerebro-api` `127.0.0.1:8765`), and `InMemoryMockAdapter`.
  - Enforce `CerebroVisibility::Thread(thread_id)` on every `Matter` and `Antimatter` `remember`/`recall` call.
  - Implement automatic reconnect if child `cerebro-mcp` restarts.
- [ ] `provision.rs`: Implement `discover_or_install_cerebro()` supporting `hadron setup` and `hadron doctor`.
- **Verification Gate 2**:
  1. Unit tests against `InMemoryMockAdapter` proving `Thread("matter-1")` memories never leak into `Thread("antimatter-1")` queries, while `Shared` memories appear in both.
  2. Live integration test (`#[ignore]` unless `cerebro-mcp` is on `PATH`) verifying `initialize` $\rightarrow$ `tools/list` $\rightarrow$ `remember` $\rightarrow$ `recall` roundtrip against a temporary `CEREBRO_DATA_DIR`.

---

### Phase 3: `hadron-llm`, Dynamic `/models` Discovery & Bounded RF Cavity Prompts
**Goal**: Provider-agnostic LLM client (`Anthropic`, `Gemini`, `OpenAI-compatible / Ollama / ApexRouter`) with live `/models` endpoint discovery, user-controlled role bindings, structured file-mutation output, and token accounting.
- [ ] `provider.rs`: Implement `LlmPort` (`list_models()` + `complete_rf_impulse()`) supporting user-bound logical roles in `hadron.toml`:
  - `default_model` (primary frontier model chosen via `/models`, never forcibly downshifted unless `allow_tier_downshift = true`).
  - `fast_override: Option<String>` and `deep_override: Option<String>` (optional role overrides).
- [ ] `rf_prompts.rs`: Implement deterministic prompt builders for the 5 operational roles:
  1. **`SpecAgent` (`Linac`)**: Takes task + repo tree $\rightarrow$ outputs `BunchPlan` JSON (module DAG + owned paths) and compiles a complete `Neutral` `ContractParticle` (traits, structs, error enums, doc invariants, `todo!()` method stubs).
  2. **`MatterCoder` (`Ps`/`Sps`)**: Receives read-only `ContractParticle` + current `owned_paths` + top 5 `StructuredDiagnostic`s + Morphogen banners + top 3 `Cerebro` memories $\rightarrow$ outputs bounded file replacements/diffs for `owned_paths` only.
  3. **`AntimatterFalsifier` (`Ps`/`Sps`)**: Receives **only** `ContractParticle` + doc invariants (zero `Matter` source!) $\rightarrow$ writes unit + `proptest` property suites designed to falsify flawed implementations of the trait contract.
  4. **`HealerAgent` (Quarantine Lane)**: Receives failing diff, collision counterexample, and recalled `Cerebro` `Procedural` `skill_champion` + `Affective` warnings $\rightarrow$ outputs surgical fix + `applied_skill_id`.
  5. **`System4Architect` (Stagnation Pivot)**: Receives bunch post-mortem + `Affective` immune memories $\rightarrow$ refactors `ContractParticle` to break borrow-checker or architectural deadlocks.
- **Verification Gate 3**: Mock-response parser tests + token-budget accounting tests verifying malformed or out-of-scope file edits are cleanly rejected before touching disk.

---

### Phase 4: `hadron-core` — Rings, Cybernetic VSM Loops (`S2`/`S3`/`S5`) & Morphogens
**Goal**: Assemble the complete `OrganismCoordinator` loop connecting Phases 0–3.
- [ ] `morphogen.rs`: Implement `petgraph::DiGraph` reaction-diffusion tick (`churn`, `inflammation`, `mass`, `atp_pressure`) + automatic **Particle Fission** trigger when `mass >= 0.85`.
- [ ] `vsm/system2.rs`: Implement AST-hash limit-cycle detector and `BinaryHeap` lowest-energy-first bunch scheduler + phase-lock extraction barrier ($\max(E) - \min(E) \le 0.15$).
- [ ] `vsm/system3.rs`: Implement discrete PID controller modulating semaphore concurrency permits, diff-size caps, and `fast_tier` vs. `deep_tier` routing.
- [ ] `vsm/algedonic.rs`: Implement `CancellationToken` tree + `AlgedonicSignal` fast-path halting on `S3*` repeated betrayal, budget cap, or user abort.
- [ ] `coordinator.rs`: Implement full `Linac -> Ps -> Sps -> Lhc` progression, `Matter × Antimatter` `Detector` collision merging, immune healing + Cerebro `Procedural` win/loss ledger updates, and final git branch/patch extraction.
- **Verification Gate 4**: End-to-end deterministic simulation test (using scripted `MockLlmAdapter` that emits a buggy implementation on Orbit 1, gets caught by `Antimatter` test in `Sps` `Detector`, gets healed on Orbit 2, and passes `S3*` audit) asserting all ring transitions, morphogen updates, and Cerebro `Procedural`/`Affective` writes occur in exact order.

---

### Phase 5: Multi-Surface Frontends (`hadron-cli`, `hadron-mcp`, `hadron-acp`)
**Goal**: Expose `OrganismCoordinator` cleanly across CLI, MCP (`ApexOS-RS` ready), and ACP (IDE ready).
- [ ] `crates/hadron-cli`:
  - Implement `setup`, `doctor`, `run`, `resume`, `status`, `particles`, `inspect`, `abort`, `recall`, `dream`.
  - Render live terminal progress bars (`indicatif` + `owo-colors`) showing active Ring, Octant, `Matter` vs. `Antimatter` `EnergyVector` gauges, and Morphogen alerts.
- [ ] `crates/hadron-mcp`:
  - Implement stdio JSON-RPC 2.0 MCP server exposing `hadron_accelerate`, `hadron_status`, `hadron_inspect_particle`, `hadron_intervene`, `hadron_collide_verify`, and `hadron_dream`.
  - Stream MCP `notifications/progress` events from `OrganismCoordinator`'s `EventSink`.
  - Add `deploy/apexos-plugins.example.toml` documenting the `/etc/agentd/plugins.toml` snippet.
- [ ] `crates/hadron-acp`:
  - Wire `agent-client-protocol` stdio `Agent` builder: `initialize`, `session/new`, `session/prompt` (streaming orbit updates via `session/update`), `session/request_permission` (gating final `Lhc` workspace patch apply), and `session/cancel` (triggering Algedonic abort).
- **Verification Gate 5**:
  1. Subprocess stdio test spawning `hadron-mcp`, sending `initialize` and `tools/list`, and executing `hadron_status` with zero stdout pollution.
  2. Subprocess stdio test spawning `hadron-acp` and completing an ACP `initialize` $\rightarrow$ `session/new` $\rightarrow$ `session/cancel` handshake cleanly.

---

### Phase 6: First Real-World Beam Commissioning ("First Beam" Benchmark)
**Goal**: Prove the organism end-to-end on a real multi-module Rust task with live `cerebro-mcp` and live LLMs.
- [ ] Run `hadron setup` and `hadron doctor` on the target host.
- [ ] Execute Commissioning Task 1:
  ```bash
  hadron run "Build a thread-safe LRU + TTL cache crate with custom eviction callbacks and serialization support" --repo /tmp/hadron-first-beam
  ```
- [ ] Verify all 5 physical invariants in the run report:
  1. `Linac` froze a shared trait/struct contract before spawning `Matter` and `Antimatter`.
  2. `Antimatter` generated `proptest` state-machine checks without ever viewing `Matter`'s implementation files.
  3. At least one collision failure or compiler error was caught deterministically by `Collimator`/`Detector` and resolved by `HealerAgent`.
  4. `S3*` recorded zero betrayal violations.
  5. `hadron recall "LRU eviction repair"` returns activation-weighted memories from `CerebroCortex-RS`, and `hadron dream` consolidates the run cleanly.