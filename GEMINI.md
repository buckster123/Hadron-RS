---
description: "Project operating charter for Hadron-RS — locked decisions, 9-crate accelerator architecture, verification gate, CerebroCortex loop, and self-evolutionary maintenance rules."
---

# GEMINI.md — Hadron-RS Agent & Developer Guide

> **Agent Identity:** `HADRON` (⚛️ — Hadron-RS Cybernetic Accelerator Agent)
> **Repository:** `buckster123/Hadron-RS`
> **Core Mission:** Autonomous software engineering modeled as a deterministic cybernetic particle accelerator (`Linac -> Ps -> Sps -> Lhc`) with counter-rotating `Matter` vs. `Antimatter` verification beams across CLI, MCP, and ACP surfaces.

Bootstrapped `2026-12-19` from `~/Projects/Launchpad-RS/`. Machine-wide rules (`~/.gemini/GEMINI.md`) and modular domain rules (`~/.gemini/config/rules/*.md`) are active in Antigravity (`agy`).

**Read [`docs/CHARTER.md`](docs/CHARTER.md) before any non-trivial change — its decisions log (`D1`–`D25`) is binding.** Amend it with a dated entry when a decision changes, never silently. Where the charter and this file disagree, the charter wins.

Siblings: `../CerebroCortex-RS` (external cognitive substrate via `hadron-cerebro`, never forked) · `../ApexOS-RS` (downstream `/etc/agentd/plugins.toml` plugin host).

---

## 1. What This Is

Hadron-RS replaces fragile multi-agent chat loops and linear Kanban DAGs with deterministic Rust physics and Stafford Beer's Viable System Model (`VSM S1–S5`). Bounded LLM impulses fire strictly inside `P4` RF Cavities and rare System 4 architectural pivots, while compilation collimation, `syn` AST betrayal auditing (`S3*`), oscillation damping (`S2`), PID homeostasis (`S3`), `petgraph` morphogen diffusion, and `Landlock`-isolated `Matter × Antimatter` test collisions execute in sub-millisecond/sub-second pure Rust.

```text
crates/
  hadron-core/      # Pure domain models, Rings, Octants, EnergyVector, VSM S1-S5, Morphogens, Coordinator
  hadron-sandbox/   # Git worktrees, shared CARGO_TARGET_DIR, Cargo JSON Collimator, syn S3* audit, Landlock
  hadron-cerebro/   # Zero-fork MemoryPort adapters (McpStdioAdapter, HttpApiAdapter, InMemoryMockAdapter)
  hadron-llm/       # Multi-provider RF Cavity client + live /models discovery + 5 role prompt builders
  hadron-tui/       # 4-pane `ratatui` Synchrotron HUD (`hadron top` attach/replay + `hadron run --tui`)
  hadron-viz/       # 3D WebGPU/WebGL2 Synchrotron Observatory SPA (`hadron viz` on :7520 + `resvg` PNG)
  hadron-cli/       # `hadron` interactive & scriptable CLI
  hadron-mcp/       # `hadron-mcp` JSON-RPC 2.0 MCP-over-stdio server (ApexOS-RS drop-in)
  hadron-acp/       # `hadron-acp` Agent Client Protocol stdio server for Zed / JetBrains / ACP IDEs
config/hadron.default.toml
ARCHITECTURE.md     # v1.0.0 cybernetic physics, VSM S1-S5, cno_cycle & benchmark reference
docs/CHARTER.md     # Binding decisions D1-D25, scope fence, phase gates
docs/design.md      # Wire/API/schema contract (MemoryPort, /models, MCP tools, ACP lifecycle, Observatory, Bench, Polyglot, JEPA/L5, RLVR Distill)
docs/gotchas.md     # Failure-earned invariant ledger — grep BEFORE touching a subsystem
BACKLOG.md          # Slice ledger S0-S50 + post-v1.4 parking
```

---

## 2. Locked Decisions

Summary of load-bearing locks (`docs/CHARTER.md` `D1`–`D25` holds full rationale):

- **Language & Baseline (`D1`):** Rust (`edition = "2024"`, MSRV `1.97+`), single 9-crate Cargo workspace, `rustfmt` and `clippy --all-targets -- -D warnings` clean from commit 0.
- **Deterministic Physics, Bounded RF Impulses (`D2`):** `S2`, `S3`, `S3*`, `P3`/`P7` Collimator, `P6` Beam Dump, and `petgraph` morphogens use **zero LLM calls**. `EnergyVector::composite()` is multiplicatively gated by `kinetic` (and `luminosity` in `Sps`/`Lhc`).
- **3-Layer Matter / Antimatter Blindness (`D3`):** `Antimatter` never sees `Matter` implementation source — enforced across prompt assembly, separate git worktrees + Linux `Landlock`, and Cerebro beam-scoped `private` visibility (`hadron:matter:<bunch>` vs. `hadron:antimatter:<bunch>`).
- **Zero-Fork Companion Brain (`D4`):** `CerebroCortex-RS` is consumed strictly out-of-process over `cerebro-mcp` stdio or `cerebro-api` HTTP (`127.0.0.1:8765`), plus `InMemoryMockAdapter` for offline deterministic tests.
- **Dynamic `/models` Discovery & Role Respect (`D5`):** `hadron-llm` queries live `/models` endpoints (OpenAI-compat/Ollama/ApexRouter, Anthropic, Gemini). `S3` respects user frontier model choices and never downgrades model tiers unless `allow_tier_downshift = true`.
- **Sacred Stdio & Sanitized Sandboxes (`D6`, `D7`):** Zero `println!` outside `hadron-cli` (`tracing` → `stderr` only). Subprocess `cargo` checks/tests always call `Command::env_clear()` with an explicit non-secret env allowlist.
- **Autonomous Green-CI Merge (`D10`):** Feature slices branch off fresh `origin/main` (`feat/…`, `fix/…`), open a PR via `gh pr create`, and may be merged autonomously once both local verification gates and GitHub Actions CI are green.
- **Stage-1 Cytokinesis & Wave-EMA `S3Homeostat` (`D11`):** Compiling `Matter` modules hitting `mass >= 0.85` unlock single-depth `src/<stem>/<child>.rs` (`mod.rs` banned to prevent `E0761`) with `max_single_file_loc` mass quenching and a 2-orbit `diff_cap` exemption; `S3` uses bunch-normalized Asymmetric Wave-EMA + AIMD permit rebound.
- **Sequenced Flight Recorder & UI-Agnostic `HudState` (`D12`):** Every run writes monotonic `FlightRecordEnvelope` JSONL (`events.jsonl` + `latest.jsonl`) folded by pure `hadron_core::hud::HudState` (shared across `hadron-tui` `ratatui` HUD, `hadron_poll`, and future 3D GPU collider HUDs).
- **Async MCP Supervisor Lifecycle & `CerebroMode::Auto` (`D13`):** `hadron-mcp` exposes non-blocking `hadron_start` / `hadron_poll(since_seq)` / `hadron_abort` tools for `ApexOS-RS` (`agentd`), and `hadron-cerebro` defaults to `CerebroMode::Auto` (probing authenticated `cerebro-api` `:8765/health` for 0 MB duplicate BGE RSS before `cerebro-mcp` stdio fallback).
- **Stage-2 Inter-Particle Fission, `LKG` Overlay & Bilateral `SPS` (`D14`, `D14.1`):** Compiling Stage-1 subtrees (`>= 3` children & `>= 1.25 * mass_ceiling_loc` or re-crossed `mass >= 0.85`) freeze `src/<stem>.rs` + `syn`-extracted `pub`/`pub(super)` signatures into `Bunch.sub_contracts`, transition the parent to `ParticleStatus::Fissioned`, and run concurrent `PS` permits over `last_green_snapshot` (`LKG`) scratch overlays (`pending_draft` isolation until `K == 1.0`). In `SPS`, non-assertion `tests/*` arithmetic/indexing panics fast-path to `D3`-blind `Antimatter` on Wave 1, `Stage 1 (Matter)` escalates to `Stage 2 (S3*-guarded Antimatter Audit)` on `files: []`/unchanged AST hash, `contract_compliant: true`, `1` stalled Coulomb `Matter` wave, or `2` stalled `Matter` waves (`3 Matter / 2 Antimatter / 5 total` budgets + parallel `tests/*` lint co-healing + `max(particle_ground_tier, base_healer)` floor).
- **`ORB = 0` HUD Seeding, `RFQ` Brownfield Mode & `D3`-Firewalled `System 4` (`D15`–`D17`):** `ParticleSpawned` seeds initial child energy/morphogens/LOC with retroactive `HudState` replay backfill (`D15`); deterministic `RfqIndexer` (`cargo metadata` + `syn` `RepoSkeleton` + `AmbientSymbolDeletion` `S3*` guard) injects tasks safely into existing multi-crate workspaces (`D16`); and `System4Arbitrator` (`max_s4_amendments = 2`, code-stripped petitions) resolves verified bilateral `SPS`/`PS` contract deadlocks without leaking beam source (`D17`).
- **Nucleosynthesis Reaction Topologies & Coulomb-Barrier Escalation (`D18`):** Maps RF roles across `ElementTier::{Hydrogen, Helium, Carbon, Neon, Argon}` ($Z \in \{1,2,6,10,18\}$) and 5 presets (`triple_alpha` default, `oxygen`, `magnesium`, `heavy_ion`, `argon_forge` enforcing `Z(Linac) >= Z(Antimatter)`), validates all reachable tiers against `/models` at `t = 0`, streams heavy-isotope Gemini completions over `:streamGenerateContent?alt=sse`, fires orbit-scoped `PS`/`SPS` Coulomb tunneling with immediate ground-state relaxation (`Coulomb > S3 Hydrogen polish > 1 Coulomb attempt before System 4`), and tracks elemental cross-sections in `HudState` and `hadron dossier` (`--compare`).
- **Multi-Bunch Cross-Crate Wavefronts, `BinOnly` Targets & BM25 Auto-Wavefront (`D19`, `D19.1`):** Partitions multi-crate runs (`--packages` / `--wavefront auto`) into Kahn topological level-sets (`Wavefront 0..W-1`), selects `--wavefront auto` crates deterministically in `< 50 ms` via a 4-field BM25F scorer (`3.5x` pkg/slug/`--focus`, `2.0x` `pub` symbols, `1.5x` stems, `1.0x` docs) + `0.35` knee + shared-upstream (`0.20`) & bridge closure (`max_score == 0.0` LLM fallback), handles `CrateTargetKind::BinOnly` (`main.rs` -> `src/<slice>.rs` + `CARGO_BIN_EXE_<bin>` `Antimatter` harness + `main.rs` variant `S3*` guard), stages green `SPS` (`warning_count == 0`) deltas into `SuperBunchOverlay`, allows at most `max_wavefront_backtracks = 1` strictly-additive cross-crate `System 4` amendment, gates on unified `Super-LHC`, and renders `TT10` Transfer-Line telemetry across `hadron top`, `hadron dossier`, `hadron leaderboard`, and `hadron digest`.
- **3D GPU Synchrotron Collider Observatory (`D20`):** Projects `HudState` into pure-Rust 3D stepped coaxial wavefront kinematics (`SceneSnapshot` + `render_scene_svg` in `hadron-core::observatory`), served by `crates/hadron-viz` (`hadron viz` on default `127.0.0.1:7520`, embedded airgapped WebGPU $\rightarrow$ WebGL2 fallback 3D SPA + live SSE + `resvg` `--dump-png`).
- **Per-Tier Hybrid Multi-Provider Routing, `cno_cycle` & `hadron bench` Matrix Lab (`D21`, `D21.1`, `D22`):** Binds `[llm.pools.<name>]` (`locality: Cloud | Local`, per-pool `max_concurrent` semaphores, normalized `/v1`/`/v1beta` `base_url`, shared `Retry-After`/`RetryInfo.retryDelay` `429` `cooldown_until`) to `[topology.elements.<tier>]` (`Slug` or `{ pool, model, temperature, max_output_tokens, reasoning_effort }`) and `cno_cycle` (`hybrid_oxygen`: `Carbon` `Linac`/Coulomb + local `Hydrogen` `ps_matter` + cloud `Helium` `ps_antimatter` + optional `[topology.roles]`), streams `OpenAiCompatSse` (`180s` idle / `900s` ceiling + leading `<think>`/fence stripping + `ApexRouter` health filtering), runs parallel `5s` `t = 0` `/models` pre-flight across reachable pools, tracks `Cloud`/`Local` token offload + extracted-only `FleetDigest` metrics, and executes isolated `/tmp/hadron-bench-*` matrix evaluations via `hadron bench`.
- **Polyglot `ToolchainDriver` & 100% Pure-Rust `S3*` Auditors (`D23`, `D23.1`):** Decouples `RfqIndexer`, `Collimator`, `Detector`, `S3*` AST auditing, shadow-free cytokinesis (`Rust` `src/<stem>/<child>.rs`, `TS` `src/<stem>/<child>.ts`, `Python` `src/<pkg>/_<stem>/<child>.py`, `Go` flat same-dir `[<pkg_dir>/]<stem>_<child>.go` banning `*_test.go`), and `PromptLanguageProfile` behind `LanguageKind::{Rust, TypeScript, Python, Go}`, `ToolchainDriver`, and `LanguageAstAuditor` with zero C linking (`syn`, `oxc_*`, `ruff_python_*`, pure-Rust `go_ast`), external `package <pkg>_test` same-dir Go `D3` blindness, canonicalized `.venv`/`node_modules`/`GOROOT`/`GOMODCACHE` RO `Landlock` rules (`ABI v1..v4` `CompatLevel::BestEffort`), mixed-language `[workspace.polyglot]` wavefronts, and `hadron doctor` polyglot + `cerebro-infer` probing.
- **`CerebroCortex-RS` Micro-JEPA, Cortical Layer-5 `IT`/`PT` & BTSP/RPE Coupling (`D24`):** Enforces 4-identity `D3` & trajectory isolation (`hadron:matter:<bunch>` / `hadron:antimatter:<bunch>` `Private` `salience=0.25`; `hadron:cortex` `Shared`-only `salience=None` BTSP anomalies, causal `episode_*` spine, & bidirectional `cerebellum_v1` `Win`/`Loss` RPE; `hadron:dream` mandatory on `$0` `max_llm_calls=0` `dream_run`), routes `IT` schemas (`lang:<slug>` / `lang:polyglot`) to `Linac`/`System 4`/`LHC` and language-firewalled `PT` directives (`find_relevant_procedures`) to `PS`/`SPS`, surfaces `JEPA`/`L5` telemetry in `HudState`/`hadron top`/`RunDossier`, and benchmarks cognitive lift via `hadron bench` `episode_chain`.
- **Opt-In Polyglot RLVR, Trajectory Vault & Recurrent-Loop Distillation (`D25`):** Strictly opt-in (`[distill] enabled = false` default, `--harvest [<dir>]`, MCP `harvest_dir`, zero `events.jsonl` bloat, zero Python/PyTorch/C linking) pure-Rust trajectory foundry & `GRPO` verifier across `Rust`/`TS`/`Python`/`Go`; smooth anti-betrayal `RewardVector` ($R \in [-1.0, +1.0]$, `-1.0` `S3*` cliff, `-0.8` envelope/ownership cliff, stub-gated `+0.45` luminosity, optional `loop_penalty_weight`); `extra_body` + dual `loop_schedule`/`effort_schedule` local spin escalation before `D18` Coulomb ignition + HTTP `400` unknown-key fallback + `delta.thinking` capture; live & offline `EnvelopeFormat::FencedFiles`; and `hadron distill export | stats | grade [--stdio-worker]`.

---

## 3. House Playbook & Git Discipline

1. **Ask Prefrontal first** (`prefrontal` `search` / `colony_status`) before reinventing utilities present in `~/Projects/`.
2. **Contract first; docs travel with code.** Pin wire/API/schema in `docs/design.md`; update docs and `docs/gotchas.md` in the same PR.
3. **Slices, not marathons.** Branch off freshly-fetched `origin/main`. Never stack PRs onto feature branches. Never amend pushed commits or force-push. Merge only after local gate + GitHub CI pass (`D10`).
4. **Pure-fn tests + field truth.** Unit-test deterministic cores and fixtures offline; mark a `BACKLOG.md` slice `✅` only after live binary/wire verification.
5. **Secrets & spend hygiene.** Never print secrets or leak API keys into sandboxed subprocesses. Paid LLM runs never auto-fire from `cargo test`.

---

## 4. Verification & Dev Commands

Every commit/PR must pass offline with zero warnings:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
```

Live smoke commands:
```bash
cargo run -p hadron-cli -- doctor
printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}\n{"jsonrpc":"2.0","id":2,"method":"tools/list"}\n' | cargo run -p hadron-mcp
```

---

## 5. Dynamic CerebroCortex Exo-Brain Protocol

All builder Cerebro calls in this repo use **`agent_id="HADRON"`**:

1. **Session Boot:** `cognitive_bootstrap(query="Hadron-RS build status slice progress", agent_id="HADRON", mode="standard")`.
2. **During Work:** Record architectural *why*/*how* via `remember(..., agent_id="HADRON", visibility="shared", tags=["project:hadron", ...])` and `associate()`.
3. **Procedures & Grading:** Save reusable workflows via `store_procedure(...)` and grade exercised procedures via `record_procedure_outcome(...)`.
4. **Milestones & Wrap-Up:** Call `session_save(agent_id="HADRON", priority="HIGH", session_type="technical", ...)` and manage follow-ups via `store_intention` / `resolve_intention`.

---

## 6. Docs Map (Load On Demand)

| File | Load when working on |
|---|---|
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | **`v1.0.0` cybernetic physics, VSM `S1–S5`, `cno_cycle`, wavefronts & empirical benchmarks** |
| [`docs/CHARTER.md`](docs/CHARTER.md) | **Binding decisions `D1`–`D25`, scope fence, phase gates** |
| [`docs/design.md`](docs/design.md) | **Wire/API contract** — Cerebro schema mapping, `/models`, MCP tools, ACP session flow, Observatory, Bench, Polyglot, JEPA/L5, RLVR Distill |
| [`docs/gotchas.md`](docs/gotchas.md) | **Failure-earned invariant ledger — grep before editing any subsystem** |
| [`BACKLOG.md`](BACKLOG.md) | Slice ledger `S0`–`S50` and post-`v1.4` parking |
| [`docs/HADRON-01-MASTER-ARCHITECTURE.md`](docs/HADRON-01-MASTER-ARCHITECTURE.md) | Ring progression, Octant pipeline, domain models |
| [`docs/HADRON-02-CYBERNETICS-AND-SANDBOX.md`](docs/HADRON-02-CYBERNETICS-AND-SANDBOX.md) | VSM `S1–S5`, `S3*` AST audit rules, Morphogens, Landlock worktrees |
| [`docs/HADRON-03-CEREBRO-AND-SURFACES.md`](docs/HADRON-03-CEREBRO-AND-SURFACES.md) | `MemoryPort`, CLI commands, MCP tools (`ApexOS-RS`), ACP integration |
| [`docs/HADRON-04-BUILD-ROADMAP.md`](docs/HADRON-04-BUILD-ROADMAP.md) | Sequential build phases 0–6 & verification gates |
| [`docs/HADRON-06-APEXOS-INTEGRATION.md`](docs/HADRON-06-APEXOS-INTEGRATION.md) | `ApexOS-RS` `plugins.toml` boundary, `CerebroMode::Auto`, async `hadron_start`/`poll`/`abort` |
| [`docs/plan/a2a/a2a_primate_courier_comms_channel.md`](docs/plan/a2a/a2a_primate_courier_comms_channel.md) | `RFC-PRIMATE-01` A2A dispatch log between `Hadron-Arch` and `Hadron-Builder` |

---

## 7. Self-Evolutionary Charter Loop (MANDATORY — Unprompted)

1. **Decision Locked or Amended** → Record a dated entry in `docs/CHARTER.md`, then sync `## 2. Locked Decisions` here in the same PR.
2. **Failure / Sharp Edge Encountered** → Append a bold-lead **"don't do X"** invariant to `docs/gotchas.md` in the same PR.
3. **Architecture / Command / Doc Drift** → Update `## 1`, `## 4`, or `## 6` in the same commit whenever crates, binaries, env vars, or docs change.
4. **Anti-Bloat Governor** → Keep `GEMINI.md` under ~175 lines / 12 KB; never store session logs, commit SHAs, or credentials here.
