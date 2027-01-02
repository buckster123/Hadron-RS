---
description: "Project operating charter for Hadron-RS — locked decisions, 9-crate accelerator architecture, verification gate, CerebroCortex loop, and self-evolutionary maintenance rules."
---

# GEMINI.md — Hadron-RS Agent & Developer Guide

> **Agent Identity:** `HADRON` (⚛️ — Hadron-RS Cybernetic Accelerator Agent)
> **Repository:** `buckster123/Hadron-RS`
> **Core Mission:** Autonomous software engineering modeled as a deterministic cybernetic particle accelerator (`Linac -> Ps -> Sps -> Lhc`) with counter-rotating `Matter` vs. `Antimatter` verification beams across CLI, MCP, and ACP surfaces.

Bootstrapped `2026-12-19` from `~/Projects/Launchpad-RS/`. Machine-wide rules (`~/.gemini/GEMINI.md`) and modular domain rules (`~/.gemini/config/rules/*.md`) are active in Antigravity (`agy`).

**Read [`docs/CHARTER.md`](docs/CHARTER.md) before any non-trivial change — its decisions log (`D1`–`D26`) is binding.** Amend it with a dated entry when a decision changes, never silently. Where the charter and this file disagree, the charter wins.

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
docs/CHARTER.md     # Binding decisions D1-D26 (incl. D23.2), scope fence, phase gates
docs/design.md      # Wire/API/schema contract (MemoryPort, /models, MCP tools, ACP lifecycle, Observatory, Bench, 5-Lang Polyglot, JEPA/L5, RLVR Distill)
docs/gotchas.md     # Failure-earned invariant ledger — grep BEFORE touching a subsystem
BACKLOG.md          # Slice ledger S0-S53 + post-v1.5 parking
```

---

## 2. Locked Decisions

Summary of load-bearing locks (`docs/CHARTER.md` `D1`–`D26` holds full rationale):

- **Language & Baseline (`D1`):** Rust (`edition = "2024"`, MSRV `1.97+`), single 9-crate Cargo workspace, `rustfmt` and `clippy --all-targets -- -D warnings` clean from commit 0.
- **Deterministic Physics, Bounded RF Impulses (`D2`):** `S2`, `S3`, `S3*`, `P3`/`P7` Collimator, `P6` Beam Dump, and `petgraph` morphogens use **zero LLM calls**. `EnergyVector::composite()` is multiplicatively gated by `kinetic` (and `luminosity` in `Sps`/`Lhc`).
- **3-Layer Matter / Antimatter Blindness (`D3`):** `Antimatter` never sees `Matter` implementation source — enforced across prompt assembly, separate git worktrees + Linux `Landlock`, and Cerebro beam-scoped `private` visibility (`hadron:matter:<bunch>` vs. `hadron:antimatter:<bunch>`).
- **Zero-Fork Companion Brain (`D4`):** `CerebroCortex-RS` is consumed strictly out-of-process over `cerebro-mcp` stdio or `cerebro-api` HTTP (`127.0.0.1:8765`), plus `InMemoryMockAdapter` for offline deterministic tests.
- **Dynamic `/models` Discovery & Role Respect (`D5`):** `hadron-llm` queries live `/models` endpoints (OpenAI-compat/Ollama/ApexRouter, Anthropic, Gemini). `S3` respects user frontier model choices and never downgrades model tiers unless `allow_tier_downshift = true`.
- **Sacred Stdio & Sanitized Sandboxes (`D6`, `D7`):** Zero `println!` outside `hadron-cli` (`tracing` → `stderr` only). Subprocess `cargo` checks/tests always call `Command::env_clear()` with an explicit non-secret env allowlist.
- **Autonomous Green-CI Merge (`D10`):** Feature slices branch off fresh `origin/main` (`feat/…`, `fix/…`), open a PR via `gh pr create`, and may be merged autonomously once both local verification gates and GitHub Actions CI are green.
- **Stage-1 Cytokinesis & Wave-EMA `S3Homeostat` (`D11`):** Compiling `Matter` modules hitting `mass >= 0.85` unlock single-depth `src/<stem>/<child>.rs` (`mod.rs` banned to prevent `E0761`) with `max_single_file_loc` mass quenching and a 2-orbit `diff_cap` exemption; `S3` uses bunch-normalized Asymmetric Wave-EMA + AIMD permit rebound.
- **Stage-1/2 Cytokinesis, `LKG` Overlays & Bilateral `SPS` (`D11`, `D14`, `D14.1`):** Compiling `Matter` modules at `mass >= 0.85` unlock shadow-free Stage-1 subtrees (`mod.rs` banned) and Stage-2 fission (`ParticleStatus::Fissioned` + `Bunch.sub_contracts`) over `last_green_snapshot` (`LKG`) scratch overlays; `S3` uses Asymmetric Wave-EMA + AIMD rebound; `SPS` fast-paths `tests/*` runtime panics to `D3`-blind `Antimatter` and escalates stalled `Stage 1 (Matter)` to `Stage 2 (S3*-guarded Antimatter Audit)` (`3/2/5` budgets + ground-tier healer floor).
- **Flight Recorder, Async MCP, `--profile=slm`, `RFQ` Brownfield & `System 4` (`D12`, `D13`, `D15`–`D17`, `D26`):** Monotonic `FlightRecordEnvelope` JSONL (`events.jsonl` + `ORB=0` `HudState` backfill), non-blocking `hadron_start`/`hadron_poll`/`hadron_abort` (`--profile=full` 9 tools) + 3-verb `--profile=slm` (`HADRON_MCP_PROFILE=slm`: `hadron_dispatch`, event-driven `wait_secs=15` `hadron_watch` `<= 780`-byte card, `confirm_id`-gated `hadron_steer`) + `CerebroMode::Auto` (`:8765/health` probe), `< 100 ms` `RfqIndexer` (`RepoSkeleton` + `AmbientSymbolDeletion` `S3*` guard), and code-stripped `D3`-firewalled `System4Arbitrator` (`max_s4_amendments = 2`).
- **Nucleosynthesis Topologies, Multi-Bunch Wavefronts & 3D Observatory (`D18`–`D20`):** Maps RF roles across `ElementTier::{Hydrogen..Argon}` ($Z \in \{1,2,6,10,18\}$) and presets (`triple_alpha`, `dory_local`, `oxygen`, `cno_cycle`, `magnesium`, `heavy_ion`, `argon_forge`) with `t = 0` `/models` pre-flight & orbit-scoped `PS`/`SPS` Coulomb tunneling; plans Kahn `--packages` / `< 50 ms` BM25F `--wavefront auto` DAGs (`BinOnly` targets, `SuperBunchOverlay`, `max_wavefront_backtracks = 1`, `Super-LHC`); and serves the airgapped WebGPU/WebGL2 3D Observatory (`hadron viz` on `127.0.0.1:7520` + `resvg` PNG).
- **Hybrid Multi-Provider Pools, `cno_cycle` & `hadron bench` (`D21`, `D21.1`, `D22`):** Per-pool `[llm.pools.<name>]` (`Cloud | Local`, semaphores, `Retry-After`/`RetryInfo` `429` cooldown, `OpenAiCompatSse`), asymmetric `cno_cycle` (`Carbon` `Linac`/Coulomb + local `Hydrogen` `Matter` + cloud `Helium` `Antimatter`), `Cloud`/`Local` offload telemetry, and isolated `/tmp/hadron-bench-*` matrix evaluations (`hadron bench`).
- **5/5 Pure-Rust Polyglot `ToolchainDriver`s & `S3*` Auditors (`D23`, `D23.1`, `D23.2`):** Zero-C-linking `Rust` (`syn`), `TypeScript` (`oxc_*` + Node 22), `Python` (`ruff_python_*` + Python 3.14), `Go` (pure-Rust `go_ast` + external `package <pkg>_test` same-dir `D3` blindness + `-race -vet=all` `GO_DATA_RACE` Detector), and `C` (pure-Rust ISO C11/C23 `c_ast` w/ Phase-2 `\\\r?\n` line-splice normalization + header-only `include/*.h` `D3` blindness + `-std=c11 -O1 -Wall -Wextra -Werror -Wshadow -Wconversion -fno-common -ftrivial-auto-var-init=pattern` + `ASan/UBSan -fno-sanitize-recover=all` & `_IONBF` shim without `RLIMIT_AS`) under `Landlock` `ABI v1..v4` `CompatLevel::BestEffort` (`ETC_SAFE_RO_ENTRIES`) and `[workspace.polyglot]` mixed wavefronts.
- **`CerebroCortex-RS` Micro-JEPA, Layer-5 `IT`/`PT` & BTSP/RPE (`D24`):** 4-identity `D3` isolation (`hadron:matter:<bunch>` / `hadron:antimatter:<bunch>` `Private`; `hadron:cortex` `Shared` BTSP/episodes/RPE; `hadron:dream` mandatory on `$0` `max_llm_calls=0` dreams), `IT` schemas $\rightarrow$ `Linac`/`S4`/`LHC`, language-firewalled `PT` procedures $\rightarrow$ `PS`/`SPS`, and `episode_chain` lift benchmarks.
- **Opt-In Polyglot RLVR, Trajectory Vault, SSE Gotcha Reflex, `<think>` & Repetition Breakers, & `dory_local` (`D25`, `D25.1`):** Strictly opt-in (`[distill] enabled = false` default, `--harvest [<dir>]`, MCP `harvest_dir`, zero `events.jsonl` bloat) pure-Rust trajectory foundry & `GRPO` verifier across `rs`/`ts`/`py`/`go`/`c`; smooth anti-betrayal `RewardVector` ($R \in [-1.0, +1.0]$); `extra_body` + `loop_schedule`/`effort_schedule` local spin escalation before Coulomb ignition + built-in `$0.00` 3-orbit `dory_local` (`["none", "low", "low"]`, `FencedFiles`, `max_think_chars = 1,400`) + `EndpointLocality::Local` `OpenAiCompat` `repetition_penalty = 1.04` / `presence_penalty = 0.10` defaults (w/ HTTP `400` strip fallback) + monotonic `Streaming -> ProbedAt240 -> CircuitBrokenAt1400` incremental `OpenAiCompat` SSE scanner (`Order A` `Cerebro v1.4.0` early-`<think>` `GotchaReflexProbe`, `max_think_chars = 1,400` Phase-2 `continue_final_message` completion, UTF-8-safe post-`<think>` `has_degenerate_repetition` early-abort across Phase 1 & Phase 2, post-hint `prompt.user` + `think_circuit_broken`/`gotcha_reflex_id` harvest provenance) + `Local -> Carbon⚡` SSE-stall failover; live/offline `FencedFiles`; and `hadron distill export | stats | grade [--stdio-worker]`.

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
| [`docs/CHARTER.md`](docs/CHARTER.md) | **Binding decisions `D1`–`D26` (incl. `D23.2`), scope fence, phase gates** |
| [`docs/design.md`](docs/design.md) | **Wire/API contract** — Cerebro schema mapping, `/models`, MCP tools, ACP session flow, Observatory, Bench, 5-Lang Polyglot, JEPA/L5, RLVR Distill |
| [`docs/gotchas.md`](docs/gotchas.md) | **Failure-earned invariant ledger — grep before editing any subsystem** |
| [`BACKLOG.md`](BACKLOG.md) | Slice ledger `S0`–`S53` and post-`v1.5` parking |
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
