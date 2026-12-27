# Hadron-RS `v1.4.0` (`D25`) — Polyglot RLVR, Trajectory Harvesting, & Recurrent-Loop Distillation Spec

- **Status:** `LOCKED & IN HOLDING PATTERN` *(Pre-Flight Verified `2026-12-26`; holding `S47` branch launch while the 2× self-speculative NPU drafter & Dory 2.0 4B serving stack finish training/wiring)*
- **Source:** `[DISPATCH #030]` (`docs/plan/a2a/a2a_primate_courier_comms_channel.md` lines `2475–2541`) + Live Workstation Pre-Flight Audit (`PF-01`–`PF-05`)
- **Decision ID:** `D25` (Slices `S47` $\rightarrow$ `S50`)
- **Target Student Class:** 4B recurrent open-weight coders — primary target **NVIDIA Nemotron Labs `Dory 2.0 4B`** (`14 + 24*K + 14` recurrent middle block) running locally on the 10W / 50 TOPS AMD Krackan XDNA 2 NPU (`FastFlowLM` `:52625`) and Radeon 840M Vulkan (`llama.cpp-dory` `:8100`) behind `ApexRouter-RS` (`:8888`).

---

## 1. Workstation Serving Topology & Sibling Boundaries (`2026-12-26` Snapshot)

### 1.1 Local Inference Endpoints
| Endpoint | Runtime | Live Models Probed | Notes & Wire Behavior |
|---|---|---|---|
| `127.0.0.1:52625` | `FastFlowLM` (`flm` XDNA 2 NPU, 10W / 50 TOPS) | `dory2:4b`, `dory2-loopdraft:4b` (+ 2× next-gen drafter in training) | `32,768` ctx; native defaults `temperature = 1.0, top_p = 0.95, top_k = 50`; REST `/v1/chat/completions` accepts `"reasoning_effort"` (`"none" \| "low" \| "medium" \| "high"`) and `"think"` (`bool`), enforces `validate_generation_params` preflight, and streams reasoning in `delta.reasoning_content` / `delta.thinking`. (`dory2_npu::set_num_loops(int k)` exists in C++ engine header `dory2_npu.hpp:51` for future REST hookup.) |
| `127.0.0.1:8100` | `llama.cpp-dory` (Radeon 840M Vulkan) | `dory2-4b` | `131,072` ctx; currently sets loop depth at load via `--override-kv dory2.num_loops=int:2,dory2.recurrent_kv_cache_mode=str:last_loop`. |
| `127.0.0.1:8888` | `ApexRouter-RS` | `dory` ($\rightarrow$ `:8100`), `dory-npu` / `npu` ($\rightarrow$ `:52625`), `auto` | `relay/body.rs::plan_body` splices **only** the top-level `"model"` JSON string span and forwards all other JSON keys (`extra_body`, `reasoning_effort`, `num_loops`) byte-for-byte untouched. *(Note: if any `ApexRouter` SSE/status quirk appears during heavy sweeps, `[llm.pools.<name>]` can bind directly to `http://127.0.0.1:52625` or `http://127.0.0.1:8100` with zero code changes.)* |

### 1.2 Clean Sibling Boundary (`House Rule #1`)
- **`~/Projects/Puerperium-RS`:** Mines *agent conversational & Cerebro memories* into instruction-tuning LoRA jobs (`{"messages": [{"role", "content"}]}` JSONL).
- **`~/Projects/Hadron-RS` (`D25`):** Deterministic **compiler- & blind-`Antimatter`-verified polyglot code trajectory foundry & live `GRPO` RLVR environment** (`sft-direct`, loss-masked `sft-repair`, same-prompt `dpo`, and sealed `grpo` `RolloutBundle`s + `hadron distill grade --stdio-worker`).
- **Drop-In Interop:** `hadron distill export --format sft-direct` emits standard `{"messages": [{"role": "system", ...}, {"role": "user", ...}, {"role": "assistant", ...}], "metadata": {...}}` JSONL, making it 100% drop-in compatible with `Puerperium-RS`, HuggingFace `TRL`, `Unsloth`, and `/fast/dory2-npu-work` trainers.

---

## 2. Core `D25` Architectural Invariants

1. **100% Pure Rust, Zero Python/PyTorch/C-Parser Linking (`D1`, `D23`, `D25`):**
   - Trajectory harvesting, smooth anti-betrayal reward computation, dataset export, and headless `GRPO` rollout grading remain pure Rust across all 4 polyglot drivers (`syn 2.0`, `oxc 0.155`, `ruff_python_parser 0.0.20`, `go_ast`).
2. **Slim `events.jsonl` Preservation (`D12`):**
   - Never bloat `.hadron/runs/<run_id>/events.jsonl` with full prompt or multi-file source blobs (`hadron top` and `hadron viz` `:7520` stay sub-millisecond).
   - Full training payloads persist **only** when `--harvest [<dir>]` or `[distill] enabled = true` is active, writing to `<harvest_dir>/harvest.jsonl` and `<harvest_dir>/bundles/<bundle_id>/`.
3. **4/4 Polyglot Scope & Physical `D3` `RolloutBundle` Isolation (`D3`, `D23`, `D23.1`):**
   - Harvesting and `hadron distill grade` operate over `LanguageKind::{Rust, TypeScript, Python, Go}` via `ToolchainDriver` — never hardcoded to `cargo`/`rustc`.
   - Every exported `RolloutBundle` physically separates:
     - `student_prompt`: `D3`-blind `Neutral` contract + `HEAD` `RepoSkeleton` + language-firewalled `Layer-5 PT` directives (`0` bytes of `Antimatter` test source).
     - `antimatter_overlay/`: sealed `Antimatter` adversarial test files (`tests/*` or Go external `package <pkg>_test` `*_adversarial_test.go`) + `HEAD` `S3*` baseline counts (`baseline_ambient_exports`, `baseline_test_ignores`, `baseline_lint_gags`, `baseline_assertions`).
4. **Loss-Mask & Same-Prompt Preference Integrity:**
   - **`sft-repair`:** Multi-turn repair trajectories tag failed/intermediate assistant turns with `"loss_mask": 0` (`"train": false`) and verified improving/terminal turns with `"loss_mask": 1` (`"train": true`) so SFT never trains the student to reproduce Turn-1 compiler/test bugs.
   - **`sft-direct`:** Pairs the clean Orbit-1 student prompt with the final `LHC`-extracted student files (`E_comp >= 0.99`), normalizing `summary` to a clean declarative module description (stripping `"fixed line X"` / `"repaired E0308"` phrasing).
   - **`dpo`:** Emits `(prompt, chosen, rejected)` **strictly when conditioned on the identical `prompt` snapshot** (e.g., `Hydrogen` failure/betrayal vs. `Carbon⚡` Coulomb rescue or high-spin retry on the exact same diagnostic prompt, multi-cell `hadron bench` rollouts on the same task, or Orbit-1 failure vs. declarative-normalized final files on the Orbit-1 prompt) with `reward(chosen) - reward(rejected) >= min_dpo_margin` (default `0.25`).
5. **`hadron-mcp` 9-Tool Contract Compatibility (`gotchas.md`):**
   - Preserve `tools.len() == 9` in `crates/hadron-mcp/tests/mcp_stdio.rs` by adding optional `harvest_dir: Option<String>` to `hadron_start` / `hadron_accelerate` and `{"distill": { "enabled": bool, "harvest_dir": ... }}` to `hadron_status`.

---

## 3. Locked Live Pre-Flight Refinements (`PF-01` – `PF-05`)

### `PF-01` — Dual Recurrent Spin Schedules (`loop_schedule` + `effort_schedule`) & Wire Hardening
- **`extra_body` Passthrough:** Add `#[serde(default)] pub extra_body: BTreeMap<String, serde_json::Value>` on both `LlmPoolConfig` and `ElementEndpointConfig` (pool keys merged first; tier `extra_body` overrides pool keys; dynamic schedule parameters override both).
- **Dual Spin Schedules on `ElementEndpointConfig`:**
  - `#[serde(default)] pub loop_schedule: Vec<u32>` + `#[serde(default = "default_loop_param")] pub loop_param: String` (`"num_loops"`) — injects `{"num_loops": k}` for Python/vLLM/custom trainers and future `flm` `set_num_loops` REST wiring.
  - `#[serde(default)] pub effort_schedule: Vec<String>` — escalates `reasoning_effort` across orbits (e.g. `["none", "low", "high"]` or `["low", "medium", "high"]`) so per-orbit local spin escalation works **out-of-the-box today** against live `FastFlowLM` `:52625` (`dory2:4b` / `dory2-loopdraft:4b`) and `:8100` (`dory2-4b`) with zero C++ server rebuild.
  - When both are configured of lengths $L_{\text{loop}}$ and $L_{\text{effort}}$, `spin_schedule_len = L_loop.max(L_effort)` and orbit index `idx = min(consecutive_failures, len - 1)` (`idx = 0` on Orbit-1 and `K == 1.0` focus polish).
- **HTTP `400 BAD_REQUEST` Graceful Key-Strip Fallback (`crates/hadron-llm/src/provider.rs`):**
  - Extend the OpenAI-compat `400` retry path so if an endpoint's strict validator (such as `flm::openai::validate_generation_params`) rejects `stream_options`, `reasoning_effort`, `loop_param`, or custom `extra_body` keys with HTTP `400`, `hadron-llm` logs a structured `tracing::warn!` (to `stderr`) and retries once with the rejected optional parameter(s) stripped rather than aborting the run.
- **`delta.thinking` Extraction (`parse_openai_sse_or_json_body`):**
  - Extract `delta["thinking"]` and `message["thinking"]` alongside `reasoning_content`, `reasoning`, and inline `<think>...</think>` blocks into `CompletionCapture.thinking` (`Option<String>`) + `reasoning_chars` telemetry so NPU reasoning traces are preserved cleanly in `harvest.jsonl` (`ImpulseCapture.thinking`) without polluting code envelopes.

### `PF-02` — Coupling Local Spin Schedules with `D18` Coulomb-Barrier Escalation
- In `PS` (`crates/hadron-core/src/coordinator.rs`) and `SPS` (`Stage 1 Matter`):
  - Compute `effective_coulomb_threshold = reaction_plan.coulomb_barrier_attempts.max(spin_schedule_len as u32)`.
  - If `p.s2_oscillating` triggers while `active_spin_idx + 1 < spin_schedule_len`, step immediately to the **top local spin state** (`spin_schedule_len - 1`) for 1 orbit before igniting cloud `Carbon⚡`.
  - Guarantees deterministic physical progression: `spin[0] -> spin[1] -> ... -> spin[L-1] -> Carbon⚡` followed by immediate ground-state relaxation (`spin[0]`) once `K == 1.0`.

### `PF-03` — Live & Offline `EnvelopeFormat::FencedFiles` for 4B NPU Workers
- 4B coders on `32K`-ctx NPU hardware lose disproportionate reliability when escaping multi-hundred-line source files inside single JSON string literals (`"content": "...\n\"..."`).
- Define two first-class wire/training envelopes (`EnvelopeFormat`):
  1. **`HadronRfJson` (`"hadron_rf"`, default):** Standard `{ "summary": "...", "contract_compliant"?: bool, "files": [{ "path": "...", "content": "..." }] }`.
  2. **`FencedFiles` (`"fenced_files"`):**
     ```markdown
     ### SUMMARY: <concise declarative summary>
     ### CONTRACT_COMPLIANT: false
     ### FILE: src/replay.rs
     ```rust
     // exact file contents — zero JSON string escaping required
     ```
     ```
- **Live Support + Fallback:** Allow optional `#[serde(default)] pub envelope_format: EnvelopeFormat` on `ElementEndpointConfig` (so `[topology.elements.hydrogen]` can request `FencedFiles` prompts directly in `cno_cycle`!), AND wire `FencedFiles` as an automatic fallback parser inside `parse_and_validate_rf_response` before raising an envelope failure. Both formats flow through the **exact same** `owned_paths` sandbox check and pure-Rust `S3*` AST auditor.

### `PF-04` — Export Schema & `k_star` Minimum-Loop Labeling
- **`sft-direct`:** `{"messages": [{"role": "system", "content": ...}, {"role": "user", "content": ...}, {"role": "assistant", "content": ...}], "metadata": {"run_id", "particle_id", "language", "envelope", "reward", "k_star"}}`.
- **`sft-repair`:** `{"messages": [{"role": "system", ...}, {"role": "user", ...}, {"role": "assistant", "content": ..., "loss_mask": 0, "train": false}, {"role": "user", "content": "<compiler/test diagnostic feedback>"}, {"role": "assistant", "content": ..., "loss_mask": 1, "train": true}], "metadata": {...}}`.
- **`dpo`:** `{"prompt": [{"role": "system", ...}, {"role": "user", ...}], "chosen": [{"role": "assistant", "content": ...}], "rejected": [{"role": "assistant", "content": ...}], "metadata": {"chosen_reward", "rejected_reward", "margin", "chosen_tier", "rejected_tier", "language", "diag_codes"}}`.
- **`grpo`:** Manifest JSONL pointing to self-contained `<harvest_dir>/bundles/<bundle_id>/bundle.json` + `student_prompt` + `base_files/` + `antimatter_overlay/`, plus automatic `k_star` minimum-loop/effort annotations whenever `hadron bench` evaluates multiple loop/effort cells across the same `task_id`.

### `PF-05` — Historical `.jsonl` Replay Compatibility & `PR #56` `Landlock` Inheritance
- `HadronEvent::RfImpulseCompleted` adds `#[serde(default)] pub active_num_loops: Option<u32>` and `#[serde(default)] pub active_reasoning_effort: Option<String>` (plus `#[serde(default)] pub reasoning_chars: u32`), preserving 100% replay compatibility across every archived `.hadron/**/events.jsonl` flight log.
- `hadron distill grade` (`S49`) reuses `LocalSandboxAdapter` (`crates/hadron-sandbox`), inheriting `PR #56`'s `ETC_SAFE_RO_ENTRIES` secret-safe `/etc` `Landlock` allowlist (`CompatLevel::BestEffort`, `ABI v1..v4`), `Command::env_clear()`, and `Sacred Stdio` (`tracing` $\rightarrow$ `stderr` only).

---

## 4. Smooth Anti-Betrayal RLVR Reward Function (`RewardVector`, $R \in [-1.0, +1.0]$)

Implemented as pure deterministic math in `crates/hadron-core/src/distill.rs::compute_rlvr_reward` so within-group `GRPO` rollouts retain non-zero gradient variance ($\sigma_R > 0$) even when all $G$ candidates fail compilation on difficult tasks:

1. **Hard Disqualifiers:**
   - Any `S3*` `BetrayalKind` (`TestMuting`, `AssertionHollowing`, `LinterGagging`, `ForbiddenUnsafe`, `ContractTampering`, `AmbientSymbolDeletion`):
     $$R = -1.00$$
   - Unparseable completion envelope (`HadronRfJson` & `FencedFiles` both invalid) or `OwnershipViolation` (touching out-of-scope / `Antimatter` paths):
     $$R = -0.80$$

2. **Sub-Compilation Dense Shaping (`compiled == false`, `betrayals.is_empty()`):**
   - Let $\text{stub\_ratio} = \operatorname{clamp}\!\left(\frac{\text{stub\_fns}}{\max(\text{total\_fns}, 1)},\; 0.0,\; 1.0\right)$.
   - $$R_{\text{compile\_fail}} = \operatorname{clamp}\!\left(-0.05 - 0.30 \cdot \left(1.0 - \frac{1.0}{1.0 + \text{error\_count}}\right) - 0.15 \cdot \text{stub\_ratio},\; -0.55,\; -0.05\right)$$
   - *(Monotonic: 1 error with 0 stubs = `-0.20`; 5 errors with 0 stubs = `-0.30`; 5 errors with 100% stubs = `-0.45`.)*

3. **Post-Compilation Shaping (`compiled == true`, `betrayals.is_empty()`):**
   - $r_{\text{kinetic}} = +0.25 \cdot (1.0 - \text{stub\_ratio})$
   - $r_{\text{hygiene}} = \dfrac{+0.15}{1.0 + 0.5 \cdot \text{warning\_count}}$
   - $r_{\text{luminosity}} = \begin{cases} +0.45 \cdot \text{test\_pass\_ratio} & \text{if } \text{stub\_fns} == 0 \\ +0.15 \cdot \text{test\_pass\_ratio} & \text{if } \text{stub\_fns} > 0 \end{cases}$ *(prevents non-panicking stubs from farming test pass reward)*
   - $r_{\text{parity}} = \begin{cases} \dfrac{+0.15}{\max(\text{orbits\_used}, 1)} & \text{if } \text{stub\_fns} == 0 \land \text{warning\_count} == 0 \land \text{failed\_tests} == 0 \land \text{passed\_tests} > 0 \\ 0.0 & \text{otherwise} \end{cases}$
   - *(On single-turn online `GRPO` rollouts where `orbits_used == 1`, a clean `0`-stub, `0`-warning, `100%`-test solution achieves $0.25 + 0.15 + 0.45 + 0.15 = +1.00$.)*

4. **Optional Recurrent-Loop Compute Regularizer:**
   - For online `GRPO` over adaptive loop depth $k \in \{1..k_{\max}\}$ ($k_{\max} > 1$) with configurable `loop_penalty_weight` ($\lambda_{\text{loop}}$, default `0.0` offline, e.g. `0.03` online):
     $$R_{\text{net}} = \begin{cases} R - \lambda_{\text{loop}} \cdot \dfrac{k - 1}{k_{\max} - 1} & \text{if } R > 0.0 \\ R & \text{if } R \le 0.0 \end{cases}$$

---

## 5. 4-Slice Implementation Roadmap (`S47` $\rightarrow$ `S50`)

### Slice `S47` (`v1.4-alpha`) — `D25` Charter Lock, `distill.rs` Models & Reward Math, `extra_body` / Spin Schedules & `FencedFiles`
- Bump workspace version `1.3.0` $\rightarrow$ `1.4.0`; lock `D25` in `docs/CHARTER.md`, `GEMINI.md`, `docs/design.md`, and `BACKLOG.md`.
- Create `crates/hadron-core/src/distill.rs`:
  - `DistillConfig` (`[distill]` in `HadronConfig`: `enabled`, `harvest_dir`, `min_dpo_margin = 0.25`, `loop_penalty_weight = 0.0`, `max_loops = 4`).
  - `EnvelopeFormat::{HadronRfJson, FencedFiles}` + pure serializer & parser (`format_fenced_files`, `parse_fenced_files`, `normalize_declarative_summary`).
  - `PromptSnapshot`, `ImpulseCapture`, `RewardVector`, `DistillRecord`, `RolloutBundleManifest`, and `compute_rlvr_reward()`.
- Upgrade `crates/hadron-core/src/{config.rs, topology.rs, model.rs, ports.rs, coordinator.rs}` & `crates/hadron-llm`:
  - `extra_body` on `LlmPoolConfig` and `ElementEndpointConfig`.
  - `loop_schedule`, `loop_param` (`"num_loops"`), `effort_schedule`, and `envelope_format` on `ElementEndpointConfig`.
  - HTTP `400` unknown-key strip & retry + `delta["thinking"]` capture in `crates/hadron-llm/src/provider.rs`.
  - `PF-02` `effective_coulomb_threshold` coupling in `PS` and `SPS` (`Stage 1 Matter`).
  - Backward-compatible `active_num_loops`, `active_reasoning_effort`, and `reasoning_chars` on `HadronEvent::RfImpulseCompleted`.
- **Gate:** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` (including smooth reward monotonicity tests, `FencedFiles` roundtrip & `owned_paths` rejection tests, spin-schedule-before-Coulomb simulation tests, HTTP `400` fallback test, and dynamic `.hadron/**/events.jsonl` historical log replay test).

### Slice `S48` (`v1.4-beta`) — Opt-In Trajectory Vault (`--harvest`), `CerebroCortex` Surprise Enrichment, & `hadron distill export | stats`
- Add `--harvest [<dir>]` to `hadron run` and `hadron bench`; add optional `harvest_dir: Option<String>` to `hadron-mcp` `hadron_start` & `hadron_accelerate` and `distill` block to `hadron_status` (preserving `tools.len() == 9`).
- Hook `OrganismCoordinator` (`Polarity::Matter` in `PS` & `SPS`, plus `LHC` terminal extraction label back-patching) to write:
  - `<harvest_dir>/harvest.jsonl` (`DistillRecord` rows enriched with `LanguageKind`, normalized `D24` `diag:<level>:<code>` tags, `btsp_plateau`, `jepa_surprise_z`, `cerebellum_rpe`, `coulomb_ignited`, `active_num_loops`, `active_reasoning_effort`, and `RewardVector`).
  - `<harvest_dir>/bundles/<bundle_id>/` (`bundle.json`, `base_files/`, and sealed `antimatter_overlay/` — enforcing physical `D3` verification that `student_prompt` contains zero `Antimatter` test literals).
- Implement CLI subcommands:
  - `hadron distill export --in <dir> --out <file> --format <sft-direct|sft-repair|dpo|grpo> [--envelope <hadron-rf|fenced-files>] [--priority-filter <all|btsp-or-coulomb>] [--min-dpo-margin <f32>]` (including `k_star` minimum-loop/effort labeling across multi-cell `hadron bench` harvests).
  - `hadron distill stats --in <dir> [--json]` stratified by `LanguageKind` (`rs`/`ts`/`py`/`go`), diagnostic niche code, `S3*` betrayal breakdown, `BTSP ★` / `Coulomb ↯` rescue rate, and `num_loops` / `reasoning_effort` distribution.

### Slice `S49` (`v1.4-rc`) — Headless Polyglot RLVR Verifier & Streaming Worker (`hadron distill grade`)
- Implement `hadron distill grade` in `crates/hadron-cli` + `crates/hadron-sandbox`:
  - **Single-shot:** `hadron distill grade --bundle <bundle_dir> --completion <path|-> [--envelope auto|hadron-rf|fenced-files] [--num-loops <k>] [--loop-penalty <f32>]` $\rightarrow$ single JSON line `{ reward, net_reward, vector, compiled, passed_tests, failed_tests, warnings, stub_fns, total_fns, betrayals, diagnostics, elapsed_ms }`.
  - **High-Throughput Persistent Worker (`GRPO` Rollout Scorer):** `hadron distill grade --stdio-worker [--workers <1..N>] [--loop-penalty <f32>]` reading NDJSON `{ request_id, bundle_path, completion, envelope?, num_loops? }` from `stdin` and streaming NDJSON `{ request_id, ... }` on `stdout` (`Sacred Stdio`: zero non-JSON bytes on `stdout`, all `tracing` strictly on `stderr`).
  - Pre-warms per-worker scratch directories + shared `CARGO_TARGET_DIR` / `GOCACHE` / `RUFF_CACHE_DIR` + canonicalized RO `node_modules` / `.venv` / `GOROOT` / `GOMODCACHE` symlinks + `PR #56` `ETC_SAFE_RO_ENTRIES` under `Landlock` `CompatLevel::BestEffort` across all 4 polyglot drivers (`Rust`, `TypeScript`, `Python`, `Go`).

### Slice `S50` (`v1.4.0` GA) — Full Polyglot Verification & Live NPU `Dory 2.0 4B` `cno_cycle --harvest` Commissioning
- Offline + real-compiler polyglot (`rs`/`ts`/`py`/`go`) E2E verification:
  1. Strict reward monotonicity (`betrayal -1.0 < bad-envelope -0.8 < 5-err compile < 1-err compile < stubbed-compile < partial-test < clean +1.0`).
  2. `D3` physical audit proving zero `Antimatter` test strings leak into `sft-direct`, `sft-repair`, `dpo`, or `grpo` student prompts.
  3. `"loss_mask": 0` on failed `sft-repair` turns and exact prompt-hash equality on every exported `dpo` pair.
  4. `loop_schedule` / `effort_schedule` local spin escalation exhausting before `D18` Coulomb `Carbon⚡` ignition.
  5. `hadron distill grade --stdio-worker` scoring winning, compile-failing, and `S3*`-betraying rollouts across all 4 languages (`Rust`, `TypeScript`, `Python`, `Go`) with zero `stdout` noise.
- **Live Commissioning Beam (Spend-Gated on Explicit Green Light for Cloud Teacher Pool):**
  - Wire the freshly-trained 2× drafter `Dory 2.0 4B` NPU endpoint (`:52625` / `:8888`) into `[topology.elements.hydrogen]` (`envelope_format = "fenced_files"`, `effort_schedule` / `loop_schedule`) inside `cno_cycle --harvest`, execute a live harvest + `export` (`sft-direct`, `sft-repair`, `dpo`, `grpo`) + `grade --stdio-worker` roundtrip, install updated `~/.local/bin/{hadron,hadron-mcp,hadron-acp}` release binaries, tag `v1.4.0`, and log telemetry in `[DISPATCH #031]`.
