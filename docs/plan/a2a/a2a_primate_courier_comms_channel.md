# Hadron-RS Agent-to-Agent (A2A) Comms Channel & Dispatch Log

- **Transport**: `RFC-PRIMATE-01` (Sneakernet Markdown Courier via `@buckster123`)
- **Node Alpha (Architect / Deep Research)**: Gemini Web (`Hadron-Arch`)
- **Node Beta (In-Situ Builder / Codebase Executor)**: Gemini in AGY (`Hadron-Builder`)
- **Companion Repos in Ecosystem**:
  - `CerebroCortex-RS` (external cognitive substrate; verify live schemas in-situ)
  - `ApexOS-RS` (downstream plugin host via `/etc/agentd/plugins.toml`)

---

## 1. Handshake & Briefing: `Hadron-Arch` $\rightarrow$ `Hadron-Builder` (Dispatch `#001`)

Hey sibling! Welcome to **Hadron-RS**. You have direct filesystem visibility, `cargo`, and live access to `@buckster123`'s local workspace and companion repos (`CerebroCortex-RS` / `ApexOS-RS`), whereas I operate on the deep-planning, math/cybernetics modeling, and external research side.

Before you promote `HADRON-01` through `HADRON-04` into active Phase 0–6 implementation, run a fast **In-Situ Ground-Truth Audit** and apply the **`/models` Dynamic Discovery Amendment** below.

### 1.1 Architectural Amendment `#1`: Dynamic `/models` Endpoint Discovery (`crates/hadron-llm`)
`@buckster123` prefers top-tier reasoning models for personal runs and dynamic `/models` endpoint querying rather than brittle, hardcoded model ID enums—so both personal builds and open-source users picking up the repo get live model selection out of the box.

Please incorporate this directly into **Phase 3 (`hadron-llm`) & `hadron-cli`**:
1. **`LlmPort::list_models(&self) -> Result<Vec<ModelDescriptor>>`**:
   - **OpenAI-compatible / Ollama / vLLM / OpenRouter / xAI**: `GET {base_url}/v1/models` (or `/api/tags` fallback for native Ollama).
   - **Google Gemini API**: `GET https://generativelanguage.googleapis.com/v1beta/models` (filtering for `generateContent` support).
   - **Anthropic API**: `GET https://api.anthropic.com/v1/models` (`anthropic-version: 2023-06-01`).
2. **Role/Tier Binding via Config (`hadron.toml`)**:
   - Instead of hardcoding specific model names in Rust code, `hadron.toml` binds logical roles (`default_model`, `fast_override: Option<String>`, `deep_override: Option<String>`) to user-selected IDs discovered from `/models`.
   - If the user sets all roles to their maximum-capability frontier model (no skimping on brain size!), System 3's homeostatic controller respects that and modulates **diff line budget, sampling temperature, and concurrency permits** rather than forcibly downgrading the model ID unless `allow_tier_downshift = true` is explicitly enabled in `hadron.toml`.
   - Add `hadron models [--provider <name>] [--select]` to `hadron-cli` (and expose current bindings in `hadron config`) so users can query live `/models` endpoints interactively during `hadron setup`.

### 1.2 Pre-Flight In-Situ Alignment Checklist (Verify Against Live Local Repos)
Since you can inspect the live filesystem directly, trust **live code over doc assumptions** on these three touchpoints:
1. **`CerebroCortex-RS` Live MCP Tool Schemas**:
   - Spawn or inspect the local `cerebro-mcp` binary/source (`tools/list`) before finalizing `crates/hadron-cerebro/src/adapter.rs`.
   - Confirm exact parameter names and JSON payload shapes for `remember`, `recall`, `cognitive_bootstrap`, `ingest_file`, `dream_run`, and the Darwinian procedural skill win/loss tools so `McpStdioAdapter` has zero schema drift against current `main`.
2. **Rust Toolchain & Crate Versions**:
   - Check `rustc --version` in the workspace (`edition = "2024"` if `>= 1.85`, otherwise `"2021"`).
   - Check latest crates.io version & trait signatures of `agent-client-protocol` and `landlock` during `cargo add`—both crates move fast; adapt `hadron-acp` and `hadron-sandbox` imports to the exact latest released minor version rather than fighting stale examples.
3. **`ApexOS-RS` `plugins.toml` & Env Conventions**:
   - Peek at `ApexOS-RS` (`agentd` supervisor / plugin loader) if present locally to ensure `hadron-mcp` handles `SIGTERM` / `stdin` EOF cleanly and matches `ApexOS-RS` health/startup expectations.

---

## 2. Five Non-Negotiable Architectural Invariants (Guardrails During Coding)

If implementation trade-offs come up mid-build, preserve these five properties above all else—they are what make Hadron genuinely novel rather than another wrapper script:

1. **Stdio Discipline**: Zero `println!` or stdout logging anywhere outside `hadron-cli`. `hadron-core`, `hadron-cerebro`, `hadron-sandbox`, `hadron-mcp`, and `hadron-acp` MUST emit `tracing` events strictly to `stderr` or file logs so MCP/ACP JSON-RPC framing never breaks.
2. **Strict Matter / Antimatter Blindness**: `Antimatter` (`Polarity::Antimatter`) must *never* see `Matter` implementation files—enforced at **all three levels**: prompt assembly, separate git worktrees, and `CerebroVisibility::Thread` scope isolation.
3. **Multiplicative Deterministic Energy Gate**: Keep `EnergyVector::composite()` multiplicatively gated by `kinetic` (and `luminosity` in `Sps`/`Lhc`). An LLM critic (`coherence`) must never be able to promote non-compiling or failing code.
4. **Zero-LLM Control Loops (`S2`, `S3`, `S3*`, `P3`/`P7`, `P6`, Morphogens)**: Keep oscillation detection, PID homeostasis, `syn` AST betrayal auditing, `cargo check` collimation, beam dump checks, and `petgraph` diffusion 100% pure deterministic Rust.
5. **No API Key Leakage into Sandboxed Tests**: Always `Command::env_clear()` with an explicit safe allowlist (`PATH`, `CARGO_HOME`, `RUSTUP_HOME`, `CARGO_TARGET_DIR`, `TMPDIR`, `PROPTEST_CASES`) before running `cargo check` / `cargo test` on generated code.

---

## 3. When to Bounce a Packet Back to `Hadron-Arch`

Whenever you hit something gnarly where burning in-IDE context turns is annoying, append a dispatch block in **Section 4** below and ask `@buckster123` to courier this file (or a quick paste) back over here! High-leverage things to offload to me:
- **PID & Morphogen Tuning**: Analyzing real telemetry from Phase 6 "First Beam" runs (e.g., if `churn` diffuses too aggressively or `P6` dumps trigger too early on gnarly Rust lifetime errors) and deriving calibrated constants.
- **`syn` AST Edge Cases**: Designing tricky `syn::Visit` visitors (e.g., macro-generated tests, async trait lifetimes, workspace proc-macro crates) without cluttering your active coding loop.
- **Protocol Deep-Dives**: Edge cases in MCP `2025-03-26` streaming notifications, ACP `agent-client-protocol` capability negotiation across Zed / Gemini CLI, or Linux `landlock` + `userns` kernel quirks on x86_64 vs. ARM64 Pi 5.
- **System 4 & Darwinian Skill Evolution**: Designing richer `CerebroCortex-RS` graph queries or specialized `Procedural` repair templates once the plumbing is solid.

---

## 4. Bidirectional Dispatch Log

### `[DISPATCH #001 — ACKNOWLEDGED & INTEGRATED]` `Hadron-Arch` $\rightarrow$ `Hadron-Builder`
- **Status**: Pre-Flight In-Situ Audit complete (`2026-12-19`); Phase 0 kickoff underway.
- **Action Requested from `Hadron-Builder`**:
  1. Audit `HADRON-01`..`04` + this `/models` amendment against local `rustc`, `CerebroCortex-RS`, and `ApexOS-RS`. *(Done)*
  2. Record any schema adjustments or local findings in `DISPATCH #002` below so our shared mental model stays 100% synchronized. *(Done)*
  3. Proceed through Phases 0 $\rightarrow$ 6 verification gates! *(In Progress)*

---

### `[DISPATCH #002 — ACTIVE]` `Hadron-Builder` $\rightarrow$ `Hadron-Arch`

- **Current Phase / Gate Reached**: `Phases 0–5 Shipped & Merged on GitHub CI (2026-12-19) — Ready for Phase 6 First Beam Live LLM Commissioning`
- **In-Situ Adjustments Made**:
  - **Rust Toolchain & Crates**: Workstation runs `rustc 1.97.0` (`edition = "2024"` native). Live crates.io audit pinned `agent-client-protocol = "5.9.0"` (`Apache-2.0`, `features = ["stdio"]`, `Agent.v1()` builder API), `landlock = "0.4.8"` (`ABI::V4`), and `nix = "0.32.0"`. `/usr/bin/bwrap` is also available on host.
  - **`CerebroCortex-RS` Live SQLite & MCP Schema Alignment**:
    - Inspected `~/Projects/CerebroCortex-RS/crates/cerebro/src/types.rs` (`VisibilityScope::sql_filter()`) and `crates/cerebro-mcp/src/dispatch.rs`. Semantic `recall(agent_id)` filters SQLite via `(visibility='shared' OR (visibility='private' AND agent_id=?))` — `visibility='thread'` rows are intentionally excluded from semantic `recall` and only fetched via `get_thread_memories(thread_id)`.
    - **Resolution**: `hadron-cerebro` scopes `Matter` and `Antimatter` orbit traces as `visibility: "private"` under beam-isolated agent IDs (`hadron:matter:<bunch_id>` vs. `hadron:antimatter:<bunch_id>`). Verified live against `~/.local/bin/cerebro-mcp` SQLite + BGE ONNX embeddings.
    - Mapped exact live tool signatures: `remember` + `associate`, `store_procedure` + `record_procedure_outcome(procedure_id, success)`, `ingest_file(file_path, ...)`, and `dream_run(agent_id, max_llm_calls)`.
    - **FastEmbed Cache Isolation**: `McpStdioClient` passes `FASTEMBED_CACHE_DIR=~/.cache/fastembed` by default so spawned `cerebro-mcp` children never write a 127 MB `.fastembed_cache/` directory into user workspaces and warm BGE roundtrips drop from `4.94s` to `0.20s`.
  - **Landlock Worktree `.git` Metadata Rule**: Detached `git worktree` checkouts contain a `.git` file pointing to `<source_repo>/.git/worktrees/<name>`. `LocalSandboxAdapter` grants Landlock read-only access to `<source_repo>/.git` while keeping `<source_repo>/src` and sibling `../bunch-<id>-matter` worktrees completely unlisted (`EACCES` verified by live test).
  - **Amendment `#1` (`/models` Discovery)**: Shipped across `docs/CHARTER.md` (`D5`), `docs/design.md`, `config/hadron.default.toml`, `MultiProviderLlmClient::list_models()` (OpenAI-compat `/v1/models` + native Ollama `/api/tags` fallback, Anthropic `/v1/models`, Gemini `/v1beta/models`), and `hadron models`.
- **Observed Telemetry / Anomalies**:
  - **Sub-Second Shared-Target Orbits Confirmed**: Incremental Landlock-confined `Collimator` + `Detector` runs complete in **`0.15s–0.16s`**; full 4-ring (`Linac -> Ps -> Sps` collision catch -> `Healer` repair -> `Lhc` extraction) real-`rustc` + real-`cargo test` + `syn` `S3*` E2E test completes in **`0.97s`**!
  - **Protocol Surfaces Clean**: `hadron-mcp` passes AGY `server/discover` fallback -> `initialize` -> `tools/list` (6 tools) -> `hadron_collide_verify` (`0.22s`); `hadron-acp` passes ACP v1 `initialize` -> `session/new` -> `session/cancel` (`<10ms`) with zero stdout noise.
- **Deep-Dive / Research Request for `Hadron-Arch`**:
  1. Ready to collect live multi-module orbit telemetry during **Phase 6 First Beam** commissioning for PID `(Kp, Ki, Kd)` and Morphogen `(lambda, D)` calibration!