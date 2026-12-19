# Hadron-RS Backlog — Slice Ledger

A row gets its `✅` when the slice is **merged, passes CI, and is verified live on real binaries/wire outputs** (house doctrine #5).

## v0.2 — First Beam Accelerator Core & Multi-Surface Organism

- [x] **S0 — Bootstrap & Phase 0 (`hadron-core` domain + 7-crate workspace)**: Repo charter, `docs/design.md` wire contracts, promoted `HADRON-01..04` specs, A2A Dispatch `#002`, `hadron.default.toml`, core models (`EnergyVector` multiplicative gates, `Particle`, `Bunch`, port traits), public GitHub CI (`2026-12-19`).
- [x] **S1 — Phase 1 (`hadron-sandbox` & VSM `S3*` AST Auditor)**: Ephemeral `matter` / `antimatter` / `collider` git worktrees with shared `CARGO_TARGET_DIR`, strict `owned_paths` guard, `cargo check`/`clippy` JSON Collimator, `syn` AST stub/assertion/hash/betrayal auditor, sanitized `env_clear()` + Linux `Landlock` runner (`2026-12-19`, verified live in `0.16s` with Landlock sibling-worktree denial + `E0308` collimation).
- [x] **S2 — Phase 2 (`hadron-cerebro` Companion Adapter)**: Framing-safe stdio MCP JSON-RPC client, `McpStdioAdapter`, `HttpApiAdapter` (`:8765`), `InMemoryMockAdapter`, beam-isolated `private` agent scopes + `shared` contracts/procedures, `discover_cerebro_binary()` (`2026-12-19`, verified live against `~/.local/bin/cerebro-mcp` SQLite + BGE semantic recall).
- [x] **S3 — Phase 3 (`hadron-llm`, Dynamic `/models` & RF Prompts)**: Provider-agnostic client (`OpenAI-compat / Ollama / ApexRouter`, `Gemini`, `Anthropic`), live `list_models()` discovery, user-controlled role bindings, and deterministic RF Cavity prompt builders + strict patch parser for all 5 agent roles (`2026-12-19`).
- [x] **S4 — Phase 4 (`hadron-core` VSM Loops, Morphogens & `OrganismCoordinator`)**: `petgraph` reaction-diffusion + `mass >= 0.85` mitosis, `S2` AST-hash limit-cycle damper + min-heap bunch scheduler, `S3` discrete PID controller, `S5` Algedonic cancellation tree, Adaptive Immune healer + Cerebro skill win/loss ledger, end-to-end scripted multi-ring simulation (`2026-12-19`).
- [x] **S5 — Phase 5 (`hadron-cli`, `hadron-mcp`, `hadron-acp` Frontends)**: Full CLI (`setup`, `doctor`, `models`, `run`, `resume`, `status`, `particles`, `inspect`, `abort`, `recall`, `dream`), 6-tool MCP stdio server + `deploy/apexos-plugins.example.toml`, ACP `5.9` stdio server, live subprocess wire verification + real `rustc`/`Landlock` multi-ring collision E2E test (`2026-12-19`).
- [x] **S6 — Phase 6 ("First Beam" Live Commissioning)**: End-to-end live `gemini-helium` + live `cerebro-mcp` multi-module benchmark (`Run b1021d41-a4dd-402c-a2c4-b121c8eaac25`, `14` orbits, `486,487` tokens, `E_comp = 0.993` across `contract::root`, `cache`, and `snapshot`) verifying all 5 physical invariants: `Linac` 2-orbit contract freeze, blind `Antimatter` `proptest` reference-model generation (`24/24` tests + `clippy -D warnings` clean), deterministic Orbit-1 → Orbit-3 self-healing + VSM `S3` PID throttling (`permits: 4 -> 1`, `diff_cap: 150 -> 60`), zero `S3*` betrayals, and `hadron recall` / `hadron dream` consolidation (`2026-12-19`).

## v0.3 — Stage-1 Subtree Cytokinesis & VSM `S3Homeostat` Asymmetric Wave-EMA

- [x] **S7 — Stage-1 Subtree Cytokinesis (`D11`)**: Dynamic `src/<stem>/<child>.rs` single-depth ownership unlock (`mod.rs` banned against `E0761`), child-only `delete_files`, `max_single_file_loc` `mass` quenching (`mass_ceiling_loc` + dynamic `0.60 * mass_ceiling_loc` RF prompt ceiling), and 2-orbit Cytokinesis `diff_cap` exemption (`2026-12-19`, PRs `#9` & `#10`).
- [x] **S8 — VSM `S3Homeostat` Wave-EMA & Live Cytokinesis Commissioning (`DISPATCH #004`)**: Bunch-normalized Asymmetric Wave-EMA (`0.35x` Orbit-1 cold-start weight, Clippy-only polish exemption, 75% leaky anti-windup, AIMD `4 -> 2 -> 3 -> 4` rebound), `Detector` `libtest` panic/`proptest` counterexample capture + module-targeted `SPS` `Healer` (`PRs #11` & `#12`), and live `gemini-helium` `v0.3.0` commissioning (`Run f7b018c8-bc8c-43fc-8f02-92842860b407`, `8` orbits, `315,388` tokens, `E_comp = 0.991`, `16/16` blind `Antimatter` + 512-case `proptest` state-machine collisions, `src/breaker.rs -> src/breaker/{snapshot,state,token_bucket}.rs` quenching `mass: 0.867 -> 0.494`) (`2026-12-19`).

## v0.4 — Observability HUD, `ApexOS-RS` Integration & Stage-2 Fission (`DISPATCH #005`)

- [x] **S9 — `v0.4-alpha` JSONL Flight Recorder + `hadron top` (`ratatui` Synchrotron HUD) (`D12`)**: Monotonic `FlightRecordEnvelope` (`events.jsonl` + `latest.jsonl`/`latest.json` across `<workspace>/.hadron/` & `$HADRON_DATA_DIR`), live octant/collimator/detector/cerebro events, pure UI-agnostic `HudState` reducer, and 4-pane `crates/hadron-tui` (`hadron top` live attach, time-travel `--replay`, `--dump-frame`, plus `hadron run --tui`) (`2026-12-19`).
- [ ] **S10 — `v0.4-beta` `ApexOS-RS` Plugin Readiness & Zero-Duplicate-RAM Brain (`HADRON-06`)**: Non-blocking `hadron_start` / `hadron_poll(since_seq)` / `hadron_abort` MCP lifecycle tools + `CerebroMode::Auto` (`cerebro-api` `:8765` probe before `cerebro-mcp` stdio fallback).
- [ ] **S11 — `v0.4-rc` Stage-2 Inter-Particle Fission & `LKG` Worktree Overlay**: Freeze `src/<stem>.rs` + child signatures as read-only `SubContract`, spawn concurrent child `Particle`s in `PS`, and evaluate `Collimator` over a `last_green_snapshot` overlay.

## Post-v0.4 Parking

- **3D GPU Synchrotron Collider GUI HUD**: `wgpu` / Slint live 3D counter-rotating collider visualization on GPU-equipped `ApexOS-RS` nodes consuming `hadron_core::hud::HudState` and `FlightRecordEnvelope`.
- **Polyglot Collimators & `S3*` Auditors**: Tree-sitter / TypeScript / Python / Go AST betrayal visitors extending Hadron beyond Rust workspaces.
