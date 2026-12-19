# Hadron-RS — Charter

> **The decisions log below is BINDING.** Amend it with a dated entry; never silently.
> Where this document and the code disagree, one of them is a bug — say which.
> Where a later doc and `D1`–`D10` disagree, **`D1`–`D10` win**.

## What This Is

Hadron-RS is a standalone pure-Rust autonomous software engineering engine modeled as a four-ring cybernetic particle accelerator (`Linac → PS → SPS → LHC`) with counter-rotating `Matter` (implementation) and `Antimatter` (adversarial verification) beams, Stafford Beer's Viable System Model (`VSM S1–S5`), and out-of-process cognitive memory backed by `CerebroCortex-RS`. It exposes one `OrganismCoordinator` across three surfaces: CLI (`hadron`), MCP-over-stdio (`hadron-mcp`, drop-in ready for `ApexOS-RS`), and ACP-over-stdio (`hadron-acp`, native IDE integration).

## What It Is Not

- **Not an unconstrained agent chat room.** Agents never converse freely, negotiate requirements over prose, or self-report scalar success scores.
- **Not a fork or vendor copy of `CerebroCortex-RS`.** Cognitive memory lives strictly out-of-process behind `MemoryPort`.
- **Not a Docker-dependent heavy orchestrator.** Sandboxing uses rootless `git worktree` checkouts, a shared warmed `CARGO_TARGET_DIR`, sanitized environments, and Linux `Landlock` LSM rules so it runs cleanly on laptops, CI runners, and ARM64 Raspberry Pi 5 nodes.
- **Not a hardcoded model wrapper.** Model selection uses dynamic `/models` endpoint discovery and respects user-configured frontier model bindings.

## Decisions

- **D1 (2026-12-19) — Rust 2024 Single Cargo Workspace.** Edition `2024` (MSRV `1.88+`), MIT license, zero copyleft dependencies, `rustfmt` and `clippy --workspace --all-targets -- -D warnings` enforced in CI from commit 0. `hadron-core` stays free of CLI/TUI/MCP/ACP transport dependencies.
- **D2 (2026-12-19) — Deterministic Physics, Bounded RF Impulses.** `VSM S2` (oscillation detection & bunch phase-locking), `S3` (PID homeostasis), `S3*` (`syn` AST betrayal auditing), `P3`/`P7` (`cargo check`/`clippy` collimation), `P6` (Beam Dump apoptosis), and `petgraph` morphogen diffusion execute in 100% deterministic Rust with zero LLM calls. `EnergyVector::composite()` is multiplicatively gated by `kinetic` (and `luminosity` in `Sps`/`Lhc`).
- **D3 (2026-12-19) — Three-Layer `Matter` / `Antimatter` Blindness.** `Polarity::Antimatter` never sees `Polarity::Matter` implementation code, enforced simultaneously via: (1) prompt assembly, (2) separate git worktrees (`tests/` hidden from `matter`; `src/` reduced to `ContractParticle` stubs in `antimatter`) + Linux `Landlock` sibling-dir denial, and (3) `CerebroCortex-RS` beam-scoped `private` visibility (`hadron:matter:<bunch>` vs. `hadron:antimatter:<bunch>`).
- **D4 (2026-12-19) — Out-of-Process Companion Brain (`hadron-cerebro`).** Connects to `cerebro-mcp` over stdio JSON-RPC (`McpStdioAdapter`), `cerebro-api` over HTTP (`HttpApiAdapter`, default `127.0.0.1:8765`), or `InMemoryMockAdapter` for fast deterministic tests. Uses live `CerebroCortex-RS` wire semantics (`remember` + `associate`, `recall`, `cognitive_bootstrap`, `store_procedure` + `record_procedure_outcome`, `ingest_file`, `dream_run`).
- **D5 (2026-12-19) — Dynamic `/models` Endpoint Discovery & Role Respect.** `LlmPort::list_models()` queries live `/v1/models` (OpenAI-compatible / Ollama / ApexRouter / OpenRouter / xAI), `/v1beta/models` (Gemini), and `/v1/models` (Anthropic). `hadron.toml` binds logical roles (`default_model`, `fast_override`, `deep_override`) without hardcoded Rust model enums, and VSM System 3 modulates permits/diff-caps/temperature without downgrading the user's chosen model unless `allow_tier_downshift = true`.
- **D6 (2026-12-19) — Sacred `stdout` Discipline.** Library and server crates (`hadron-core`, `hadron-sandbox`, `hadron-cerebro`, `hadron-llm`, `hadron-mcp`, `hadron-acp`) never write to `stdout`; all `tracing` subscribers emit exclusively to `stderr` or log files so stdio JSON-RPC framing is uncorrupted.
- **D7 (2026-12-19) — Sanitized Rootless Sandbox (`env_clear` + `Landlock`).** Every `cargo` subprocess runs with `Command::env_clear()` and a strict non-secret allowlist (`PATH`, `CARGO_HOME`, `RUSTUP_HOME`, `CARGO_TARGET_DIR`, `TMPDIR`, `PROPTEST_CASES`, `RUSTFLAGS`), process-group timeout `SIGKILL`, and Linux `Landlock` filesystem confinement (gracefully degrading when kernel/OS lacks Landlock).
- **D8 (2026-12-19) — Dual Sync/Async MCP Surface (`ApexOS-RS` Ready).** `hadron-mcp` uses hand-rolled newline-delimited JSON-RPC 2.0 (`2024-11-05` / `2025-03-26` compatible), handles `initialize` and `ping` inside the main loop (supporting `agy` CLI `server/discover`), and supports both `wait: true` progress streaming and `wait: false` non-blocking run handles.
- **D9 (2026-12-19) — Repo-Scoped Cerebro Builder Identity (`HADRON`).** Development sessions in this repository use `agent_id = "HADRON"` in `CerebroCortex-RS` so Hadron's engineering history stays cleanly attributable while sharing colony-wide procedures.
- **D10 (2026-12-19) — Public Repo & Autonomous Green-CI PR Merges.** Built in public at `buckster123/Hadron-RS`. Every post-bootstrap slice branches off `origin/main`, opens a PR via `gh pr create`, and is authorized to merge autonomously once local verification gates and GitHub Actions CI are green.
- **D11 (2026-12-19, `v0.3`) — Stage-1 Subtree Cytokinesis (`mod.rs` Ban) & Asymmetric Wave-EMA `S3Homeostat`.** When a compiling (`kinetic == 1.0`) `Matter` particle owning `src/<stem>.rs` (`<stem>` not `lib`/`main`/`mod`) hits `mass >= 0.85`, Hadron unlocks single-depth child module ownership `src/<stem>/<child>.rs` (`<child> != "mod"` to prevent `rustc E0761`), grants a 2-revolution `diff_cap` exemption (`max(diff_cap, max_single_file_loc * 2)`), computes `mass` from `max_single_file_loc / mass_ceiling_loc` (plus sprawl penalty past 5 files) so splitting quenches `mass` automatically, and drives VSM System 3 via bunch-normalized Asymmetric Wave-EMA (`0.35x` Orbit-1 cold-start weight, 75% leaky anti-windup, AIMD fast rebound).
- **D12 (2026-12-19, `v0.4-alpha`) — Sequenced JSONL Flight Recorder, Pure `HudState` Reducer & `hadron-tui` Synchrotron HUD.** `OrganismCoordinator` records every `HadronEvent` as a monotonic `FlightRecordEnvelope` (`seq: u64`, `timestamp`, `run_id`, `event`) to `<workspace>/.hadron/runs/<run_id>/events.jsonl` (guarded by `.hadron/.gitignore = "*"`) and `$HADRON_DATA_DIR/runs/<run_id>/events.jsonl` (+ `latest.jsonl`/`latest.json`). `hadron-core::hud::HudState` folds `FlightRecordEnvelope` streams deterministically with zero UI dependencies (reusable across `ratatui`, `hadron_poll(since_seq)`, and future 3D GPU collider HUDs), while `crates/hadron-tui` renders the 4-pane `ratatui` dashboard for `hadron top` (out-of-process attach & `--replay`) and `hadron run --tui`.
- **D13 (2026-12-19, `v0.4-beta`) — `ApexOS-RS` Non-Blocking MCP Supervisor Lifecycle & `CerebroMode::Auto` Shared Brain (`HADRON-06`).** `hadron-mcp` exposes explicit non-blocking job tools (`hadron_start`, `hadron_poll(run_id, since_seq)`, `hadron_abort`) alongside `hadron_accelerate`, pre-allocating `run_id` and preempting in-flight RF/sandbox futures immediately via VSM System 5 `CancellationToken`. `hadron-cerebro` defaults to `CerebroMode::Auto`, probing authenticated `GET {api_url}/health` (`1500 ms` timeout, requiring `HTTP 200 OK` + `{"status":"ok"}`) to share `ApexOS-RS`'s running `cerebro-api` (`:8765`, 0 MB duplicate BGE ONNX RSS) and falling back seamlessly to `McpStdioAdapter` (`cerebro-mcp`) when `:8765` is down or returns `401`.
- **D14 (2026-12-19, `v0.4-rc`) — Stage-2 Inter-Particle Fission (`SubContract` Freeze), Bilateral `D3`-Blind `SPS` Escalation & `Last-Known-Good` (`LKG`) Worktree Overlay.** When a compiling Stage-1 `Matter` subtree (`cytokinesis_unlocked && kinetic == 1.0 && focus >= min_focus`) has `>= 3` child files (`src/<stem>/<child>.rs`) and `aggregate_subtree_loc >= 1.25 * mass_ceiling_loc` (aligned with Stage-1's `3 * 0.60 * mass_ceiling_loc` per-child budget, or when a child file re-crosses `mass >= 0.85`), Hadron extracts `pub`/`pub(super)`/`pub(crate)` signatures via `syn`, freezes `src/<stem>.rs` + sibling signatures as a read-only `SubContract` on `Bunch` (visible strictly to `Matter` children, never `Antimatter`), transitions the parent to `ParticleStatus::Fissioned { children }`, and spawns one child `Particle` per `src/<stem>/<child>.rs`. Concurrent `PS` permits (`permits > 1`) execute inside per-orbit `LKG` scratch overlays hydrated from `last_green_snapshot` + `Particle::pending_draft` (`K == 1.00` commit gate). In `SPS`, when all implicated `Matter` particles report contract compliance (`files: []`), `SPS` escalates the next revolution to a `D3`-blind `Antimatter` `Healer` test audit guarded by `S3*` anti-hollowing rollback.

## Phases & Checkable Gates

| Phase | Scope | Done When |
|---|---|---|
| **P0** | Workspace skeleton, config, core models & port traits | `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` passes across all 7 crates; `EnergyVector` multiplicative gate tests pass. |
| **P1** | `hadron-sandbox` worktrees, Collimator, `S3*` AST audit, Landlock | Tempfile mini-crate integration tests prove: compile errors → `kinetic == 0.0` + `E0308`; `todo!()` → `kinetic <= 0.85`; added `#[ignore]` → `BetrayalViolation`; comment edits preserve `canonical_ast_hash`. |
| **P2** | `hadron-cerebro` stdio/HTTP/mock adapters & beam isolation | Mock unit tests prove `hadron:matter:<b1>` `private` traces never leak to `hadron:antimatter:<b1>` while `shared` contracts appear in both; live `cerebro-mcp` roundtrip test passes. |
| **P3** | `hadron-llm` providers, `/models` discovery & 5 RF prompt builders | Dynamic `/models` JSON parsers verified across OpenAI/Gemini/Anthropic fixtures; out-of-scope file mutations rejected before touching disk. |
| **P4** | `hadron-core` VSM `S2`/`S3`/`S5`, Morphogens, Immune healer, Coordinator | Deterministic multi-ring simulation with scripted `MockLlmAdapter` drives `Linac → PS → SPS → LHC`, catches Orbit-1 bug via `Antimatter`, heals on Orbit-2, updates Cerebro skill ledger, and extracts git patch. |
| **P5** | `hadron-cli`, `hadron-mcp`, `hadron-acp` frontends | `hadron doctor` succeeds live; `hadron-mcp` passes stdio `initialize` → `tools/list` → `hadron_status` with zero stdout noise; `hadron-acp` passes stdio `initialize` → `session/new` → `session/cancel`. |
| **P6** | First Beam live commissioning | Live multi-module Rust task completes `Linac → LHC` with live LLM + live `cerebro-mcp` satisfying all 5 physical invariants (spend-gated on explicit run approval). |

## Deliberately Out of v0.2

**Permanently out**
- Free-form multi-agent prose chat loops or unconstrained LLM self-grading without deterministic gates.
- Vendoring or forking `CerebroCortex-RS` internals inside `Hadron-RS`.

**Out of v0.2, honestly deferred**
- Non-Rust language collimators and Tree-sitter `S3*` betrayal visitors (deferred until Rust accelerator physics are field-proven in Phase 6).
- `ApexSupervisorMemoryAdapter` in-process bus bridge for `ApexOS-RS` (deferred until standalone `hadron-mcp` drop-in is field-tested).

---

## Amendments

- **2026-12-19** — Charter adopted (`D1`–`D10`), incorporating `Hadron-Arch` Dispatch `#001` dynamic `/models` amendment and live `CerebroCortex-RS` / crates.io pre-flight audit findings.
- **2026-12-19 (`v0.3`)** — Added `D11` (`Hadron-Arch` Dispatch `#003` Stage-1 Subtree Cytokinesis + `S3Homeostat` Asymmetric Wave-EMA) following Phase 6 First Beam empirical telemetry.
- **2026-12-19 (`v0.4-alpha`)** — Added `D12` (`Hadron-Arch` Dispatch `#005` Pillar 1: Sequenced JSONL Flight Recorder, pure UI-agnostic `HudState` reducer, and `crates/hadron-tui` 4-pane `ratatui` Synchrotron HUD).
- **2026-12-19 (`v0.4-beta`)** — Added `D13` (`Hadron-Arch` Dispatch `#005` Pillar 2 / `HADRON-06`: `hadron_start`/`hadron_poll`/`hadron_abort` async MCP job lifecycle, `CerebroMode::Auto` authenticated `/health` probe + stdio fallback, and `HttpApiAdapter` read-modify-write tag preservation).
- **2026-12-19 (`v0.4-rc`)** — Added `D14` (`Hadron-Arch` Dispatch `#005` Pillar 3: Stage-2 Inter-Particle Fission with `syn`-extracted `SubContract` freeze, `ParticleStatus::Fissioned`, and concurrent `Last-Known-Good` (`LKG`) `PS` worktree overlays).
