# Hadron-RS — Wire, Port & Schema Contract

> **Contract first** (house doctrine #1). Code follows this specification; any PR that alters wire payloads, tool schemas, config keys, or state transitions updates this document in the same commit.

## 1. Scope

Defines the authoritative contracts between `hadron-core` and its four external boundaries:
1. **`MemoryPort` (`hadron-cerebro`)** — exact mapping onto live `CerebroCortex-RS` MCP (`cerebro-mcp`) and REST (`cerebro-api` `:8765`) payloads.
2. **`LlmPort` (`hadron-llm`)** — dynamic `/models` discovery endpoints, role bindings, and bounded RF Cavity file-mutation payloads.
3. **`SandboxPort` (`hadron-sandbox`)** — git worktree beam layouts, `cargo --message-format=json` diagnostics, `S3*` AST audit metrics, and `Landlock` containment rules.
4. **Execution Surfaces (`hadron-cli`, `hadron-mcp`, `hadron-acp`)** — CLI subcommands, MCP JSON-RPC 2.0 tool schemas, and ACP `5.9` session events.

---

## 2. `MemoryPort` Live `CerebroCortex-RS` Wire Mapping

Verified against `CerebroCortex-RS` `crates/cerebro/src/types.rs` and `crates/cerebro-mcp/src/dispatch.rs`:

### 2.1 Beam Isolation Semantics (`BeamScope`)
In `CerebroCortex-RS`, `recall(agent_id=X)` executes SQL:
`(visibility='shared' OR (visibility='private' AND agent_id=?))`
(`visibility='thread'` rows are excluded from semantic `recall` and accessed only via `get_thread_memories`).

Therefore `hadron-cerebro` maps Hadron scopes onto Cerebro as follows:
- **`MemoryScope::Shared`** → `visibility: "shared"`, `agent_id: "hadron:<role>"` (used for `Linac` frozen contracts, `Procedural` repair skills, `Affective` P6/S3* warnings, `Prospective` integration notes). Visible to both beams.
- **`MemoryScope::Beam { bunch_id, polarity: Matter }`** → `visibility: "private"`, `agent_id: "hadron:matter:<bunch_id>"`. Invisible to `Antimatter` at the SQLite filter layer while supporting full vector + graph spreading-activation `recall`!
- **`MemoryScope::Beam { bunch_id, polarity: Antimatter }`** → `visibility: "private"`, `agent_id: "hadron:antimatter:<bunch_id>"`. Invisible to `Matter` at the SQLite filter layer!

### 2.2 Exact MCP Tool Payloads (`cerebro-mcp`)

| `MemoryPort` Method | `cerebro-mcp` Tool(s) | Wire Arguments |
|---|---|---|
| `bootstrap_session(query, agent_id)` | `cognitive_bootstrap` | `{ "query": query, "agent_id": agent_id, "mode": "standard" }` |
| `remember(req)` | `remember` (+ optional `associate`) | `{ "content": req.content, "memory_type": req.memory_type, "salience": req.salience, "tags": req.tags, "agent_id": effective_agent_id, "visibility": "shared" \| "private" }`, followed by `associate { "source_id": id, "target_id": dst, "link_type": "derived_from", "weight": 0.7 }` for each `link_to_ids`. |
| `recall(query)` | `recall` | `{ "query": q.query, "agent_id": effective_agent_id, "top_k": q.limit }` (plus `"visibility": "shared"` when `SharedOnly` is requested); client post-filters optional `memory_types` / `tags_filter`. |
| `store_repair_skill(req)` | `store_procedure` | `{ "content": req.content, "agent_id": "hadron:healer", "tags": req.tags, "derived_from": req.derived_from }` |
| `record_skill_outcome(id, won)` | `record_procedure_outcome` | `{ "procedure_id": id, "success": won, "agent_id": "hadron:healer" }` |
| `ingest_reference_file(path, tags)` | `ingest_file` | `{ "file_path": abs_path_str, "agent_id": "hadron:s4", "tags": tags }` |
| `trigger_dream(agent_id)` | `dream_run` | `{ "agent_id": agent_id, "max_llm_calls": 20 }` |

### 2.3 `CerebroMode::Auto` & `HttpApiAdapter` Shared-Brain Contract (`v0.4-beta`)
- **`CerebroMode::Auto` (Default)**: Lazily probes `GET {api_url}/health` (`1500 ms` timeout, attaching `Authorization: Bearer <token>` from `cfg.cerebro.api_token_env` when set) on first `MemoryPort` invocation:
  - Binds `HttpApiAdapter` **strictly when `HTTP 200 OK` and `{"status":"ok"}`** (saving ~275 MB duplicate BGE ONNX RSS when `cerebro-api` `:8765` is running and authorized).
  - Falls back automatically to `McpStdioAdapter` (`cerebro-mcp` with `CEREBRO_DATA_DIR` + `FASTEMBED_CACHE_DIR`) on connection refusal, timeout, or `401 Unauthorized`.
- **`HttpApiAdapter::record_skill_outcome` Tag Preservation**: Because `cerebro-api` `PUT /memory/{id}` replaces `node.tags` wholesale, `HttpApiAdapter` performs `GET /memory/{id}?agent_id=hadron:healer`, merges existing `"procedure"` and failure-fingerprint tags with `outcome:win` + `skill_champion` (or `outcome:loss`) and updated `salience`, and writes back via `PUT /memory/{id}?agent_id=hadron:healer`. `store_repair_skill` also links `derived_from` IDs via `POST /associate`.

---

## 3. `LlmPort` & Dynamic `/models` Contract (`hadron-llm`)

### 3.1 Live `/models` Endpoint Discovery
- **`ProviderKind::OpenAiCompat`** (OpenAI, Ollama, `apexrouter` `:8888`, vLLM, OpenRouter, xAI):
  - `GET {base_url}/v1/models` with optional `Authorization: Bearer {key}` → parses `{ "data": [{ "id": "...", "owned_by": "..." }] }`.
  - Fallback for native Ollama base URLs: `GET {base_url}/api/tags` → parses `{ "models": [{ "name": "..." }] }`.
- **`ProviderKind::Anthropic`**:
  - `GET {base_url}/v1/models` with `x-api-key` + `anthropic-version: 2023-06-01` → parses `{ "data": [{ "id": "...", "display_name": "..." }] }`.
- **`ProviderKind::Gemini`**:
  - `GET {base_url}/v1beta/models` with `x-goog-api-key: {key}` header → filters models whose `supportedGenerationMethods` includes `"generateContent"`, stripping `"models/"` prefix for clean IDs.

### 3.2 Role Resolution Rules
`HadronConfig.llm`:
- `provider`: `"openai_compat" | "anthropic" | "gemini"`
- `base_url`: endpoint URL (e.g. `"http://127.0.0.1:8888"` or `"https://api.openai.com"`)
- `api_key_env`: environment variable name holding the secret (never the raw secret in `hadron.toml`!)
- `default_model`: primary frontier model ID chosen by user
- `fast_override`: `Option<String>` (defaults to `None` → uses `default_model`)
- `deep_override`: `Option<String>` (defaults to `None` → uses `default_model`)
- `allow_tier_downshift`: `bool` (default `false`; VSM `S3` only downshifts to `fast_override` if `true` AND `fast_override.is_some()`).

### 3.3 Structured RF Cavity Mutation Envelope
Every RF Cavity LLM response is parsed into deterministic JSON (extracting fenced ```` ```json ```` blocks or strict JSON):
```json
{
  "summary": "Split cache core into store and ttl child modules via Stage-1 cytokinesis",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "delete_files": [],
  "files": [
    {
      "path": "src/cache.rs",
      "content": "// lean facade re-exporting child submodules..."
    },
    {
      "path": "src/cache/store.rs",
      "content": "// single-depth child module (<child> != \"mod\")..."
    }
  ]
}
```
Any entry in `files` whose normalized relative `path` contains `..`, is absolute, or is not in `particle.owned_paths` is **hard-rejected before touching disk**. When Stage-1 Cytokinesis unlocks `src/<stem>` on a compiling `Matter` particle (`mass >= 0.85 && kinetic == 1.0`), only single-depth `src/<stem>/<child>.rs` files (`<child> != "mod"`) are permitted, and `delete_files` may reap child `src/<stem>/<child>.rs` paths (never the anchor `src/<stem>.rs`).

### 3.4 Stage-2 Inter-Particle Fission (`SubContract`) & `LKG` Worktree Overlay (`v0.4-rc`, `D14`)
- **Stage-2 Fission Entry Gate**: Fires in `PS` when a `Matter` particle (`parent_id.is_none()`) has `cytokinesis_unlocked == true`, `>= 3` child files `src/<stem>/<child>.rs`, `energy.kinetic == 1.0 && energy.focus >= min_focus`, and `aggregate_subtree_loc >= 1.25 * mass_ceiling_loc` (or `morphogens.mass >= mitosis_mass_threshold`).
- **`SubContract` Freeze & Blindness**: `SandboxPort::extract_subcontract_signatures` extracts `pub` / `pub(super)` / `pub(crate)` item signatures via `syn`. `src/<stem>.rs` (`anchor_path`) + sibling signature stubs are stored in `Bunch.sub_contracts` and injected as read-only `contract_files` exclusively for spawned `Matter` child particles (`module_name = "<stem>::<child>"`, `owned_paths = ["src/<stem>/<child>.rs"]`), never for `Antimatter` (`D3`). The parent transitions to `ParticleStatus::Fissioned { children }` (excluded from scheduling, morphogen diffusion, and ring barriers, while `SubContract.anchor_path` remains included in `SPS`/`LHC` collider sync).
- **`Last-Known-Good` (`LKG`) Worktree Overlay**: `Bunch.last_green_snapshot` (`BTreeMap<PathBuf, Vec<u8>>`) is seeded at `Linac` contract freeze and updated strictly when a `Matter` particle achieves `kinetic == 1.0` with zero `S3*` betrayals (mirrored for `Antimatter`). Concurrent `PS` permits evaluate `Collimator` (`cargo check` / `clippy` / `S3*`) inside isolated per-orbit scratch overlays hydrated from `LKG` + `Particle::pending_draft` + candidate RF mutations; if `kinetic < 1.0`, `LKG` stays untouched and candidate files remain inside `Particle::pending_draft` for the particle's next self-heal orbit.

---

## 4. `hadron-mcp` JSON-RPC 2.0 Surface

Protocol: newline-delimited JSON-RPC 2.0 over `stdin`/`stdout` (`"2024-11-05"` & `"2025-03-26"` compatible).

| Tool Name | Input Schema | Output / Behavior |
|---|---|---|
| `hadron_accelerate` | `{ "task": string, "workspace_path": string, "target_ring"?: "linac"\|"ps"\|"sps"\|"lhc", "apply_on_extract"?: bool, "mass_ceiling_loc"?: int, "wait"?: bool }` | Injects task into `Linac`. `wait: false` delegates to `hadron_start`; `wait: true` streams `notifications/progress` per orbit and returns final report + branch/diff. |
| `hadron_start` | `{ "task": string, "workspace_path": string, "target_ring"?: "linac"\|"ps"\|"sps"\|"lhc", "apply_on_extract"?: bool, "mass_ceiling_loc"?: int }` | Non-blocking supervisor launch (`< 50 ms`). Pre-allocates `run_id`, initializes `.hadron/runs/<run_id>/events.jsonl` + `"circulating"` snapshot, spawns `OrganismCoordinator` on a background `tokio` task, and returns `{ "run_id", "bunch_id", "status": "circulating", "events_path", "workspace_events_path", "data_events_path" }`. |
| `hadron_poll` | `{ "run_id"?: string, "bunch_id"?: string, "since_seq"?: int, "max_events"?: int }` | Cursor-based incremental poll (`< 10 ms`). Folds `events.jsonl` into `HudState` (`phase`, `current_ring`, `reaction`, `coulomb_ignitions`, `cloud_tokens`/`local_tokens`, `active_*` beam stations, per-particle `octant`/`fissioned`/`element_tier`/`coulomb_active`, `EnergyVector` summary, `S3Homeostat` + `s3_ema_sparkline`, `D24` `cognitive` JEPA/L5/BTSP/RPE lift, and `feed` tail), returns new `FlightRecordEnvelope` records with `seq > since_seq` + `next_seq`, and includes final `RunReport` / `extracted_diff` once `Extracted` or `BeamDumped`. |
| `hadron_abort` | `{ "run_id"?: string, "bunch_id"?: string, "note"?: string }` | Preemptively triggers VSM System 5 `CancellationToken` (`P6` manual beam dump), cleans up worktrees, updates `state.json` to `"aborted"`, emits `RunCompleted(extracted: false)`, and records a shared `Episodic` abort trace in `CerebroCortex-RS`. |
| `hadron_status` | `{ "run_id"?: string, "dossier"?: bool, "leaderboard"?: bool, "digest"?: bool, "limit"?: int, "workspace_path"?: string }` | Active bunches, rings, per-particle `EnergyVector`, `MorphogenState`, `S3` PID state, and Algedonic alerts; when `"dossier": true`, `"leaderboard": true`, or `"digest": true`, folds recorded flight logs into deterministic `RunDossier`, `RunLeaderboard`, or `FleetDigest` JSON + Markdown. |
| `hadron_inspect_particle` | `{ "particle_id": string }` | Orbit history, `StructuredDiagnostic`s, `S3*` AST audit metrics, and current owned file paths. |
| `hadron_intervene` | `{ "run_id": string, "action": "abort"\|"amend_contract"\|"force_extract"\|"trigger_s4_pivot", "note"?: string }` | VSM System 5 supervisory hook. |
| `hadron_collide_verify` | `{ "workspace_path": string, "module_path": string }` | Runs standalone `S3*` AST betrayal audit + sandboxed `Collimator`/`Detector` verification against an existing module. |
| `hadron_dream` | `{ "agent_id"?: string }` | Triggers `MemoryPort::trigger_dream` consolidation. |

---

## 4.5 Out-of-Process Flight Recorder & `HudState` Contract (`v0.4-alpha`)

Every run executed by `OrganismCoordinator` streams newline-delimited `FlightRecordEnvelope` records to both `<workspace>/.hadron/runs/<run_id>/events.jsonl` (with `<workspace>/.hadron/.gitignore` set to `"*\n"` so target repositories stay clean) and `$HADRON_DATA_DIR/runs/<run_id>/events.jsonl`, updating `latest.jsonl` and `latest.json` (`LatestFlightPointer`):

```json
{
  "seq": 14,
  "timestamp": "2026-12-19T04:12:03.412Z",
  "run_id": "f7b018c8-bc8c-43fc-8f02-92842860b407",
  "event": {
    "type": "octant_entered",
    "run_id": "f7b018c8-bc8c-43fc-8f02-92842860b407",
    "particle_id": "5c343309-7498-4725-8908-72530bd9b22c",
    "module_name": "breaker",
    "polarity": "matter",
    "ring": "ps",
    "octant": "rf_cavity",
    "orbit": 2,
    "detail": "model=gemini-helium diff_cap=624"
  }
}
```

- **Pure State Fold (`hadron_core::hud::HudState`)**: Folds `FlightRecordEnvelope` lines deterministically with zero UI/terminal dependencies so `hadron top` (`ratatui`), `hadron_poll(since_seq)`, and future 3D GPU collider HUDs consume one shared state machine.
- **TUI Surfaces (`crates/hadron-tui`)**:
  - `hadron top [--workspace <path>] [--replay <run_id|path>]`: Attaches out-of-process to a live headless MCP/ACP/CLI run (`q` detaches safely without interrupting the run) or replays a recorded `events.jsonl` deterministically (`Space` pause/play, `n` single-step, `+/-` speed, `r` restart).
  - `hadron run --tui <task>`: Runs `OrganismCoordinator` inline inside the 4-pane Synchrotron HUD (`Ctrl+C` wires directly to VSM System 5 Algedonic cancellation).

---

## 4.6 `v0.5` Wire & Schema Extensions (`D15` HUD Seeding, `D16` `RFQ` Brownfield, `D17` `System 4`)

### 4.6.1 `D15` Zero-Orbit (`ORB = 0`) HUD Seeding & Terminal Parity (`v0.5-alpha`)
- **`HadronEvent::ParticleSpawned`** adds backward-compatible `#[serde(default)]` fields:
  - `initial_energy: Option<EnergyVector>`
  - `initial_morphogens: Option<MorphogenState>`
  - `initial_loc: Option<(usize, usize)>` (`(max_file_loc, total_loc)`)
- **`HadronEvent::RunCompleted`** adds backward-compatible `#[serde(default)]` fields:
  - `final_energy: Option<EnergyVector>`
  - `final_particles: Vec<HudParticleFinal>` (`{ particle_id, energy, composite, morphogens, max_file_loc, loc }`)
- **Retroactive `HudState::apply_envelope` Backfill** (keeps `v0.4.0` JSONL logs lossless):
  - Passing full-bunch `CollimatorCompleted` (`module_name` starting with `"collider::"`, `compiled && error_count == 0 && betrayals == 0`) backfills `kinetic = 1.0` and `focus = focus.max(collider_focus)` onto active (`!fissioned && !apoptosed`) `Polarity::Matter` rows where `orbit == 0 && energy.kinetic == 0.0`.
  - Passing `DetectorCompleted` updates `luminosity` + `composite` on active non-`Neutral` rows; `RunCompleted` applies `final_particles` when present or backfills verified `coherence`/`luminosity` onto extracted legacy rows.

### 4.6.2 `D16` `RFQ` Pre-Injector & Brownfield Multi-Crate Workspaces (`v0.5-beta`)
- **`RunRequest` / CLI / MCP Extensions**:
  - `target_package: Option<String>` (`hadron run --package <name>`, MCP `target_package`)
  - `focus_paths: Vec<PathBuf>` (`hadron run --focus <path>`, MCP `focus_paths`)
- **Deterministic `RfqIndexer` (`RepoSkeleton`)**:
  - Runs `cargo metadata --no-deps --format-version 1` to resolve `workspace_root` vs. `target_package` (`target_crate_rel_dir`), extracts `syn` `pub`/`pub(crate)` signature skeletons + per-file `HEAD` `S3*` baseline (`baseline_fns`, `baseline_stubs`, `baseline_assertions`, `baseline_ignores`), selects top-4 BM25/symbol-ranked `focus_files`, and runs a pre-Linac `cargo check -p <target_package> --tests` sanity gate.
  - Enforces `BetrayalKind::AmbientSymbolDeletion` whenever a touched existing file deletes/hides pre-existing `HEAD` `pub` items or `mod` declarations, drops assertions below `HEAD`, or adds `#[ignore]`.

### 4.6.3 `D17` `D3`-Firewalled VSM `System 4` Contract Amendment Loop (`v0.5-rc`)
- **`AmendmentPetition`**: `{ symbol: String, compiler_code: Option<String>, rationale: String }` (sanitized to `<= 500` chars with fenced/inline raw implementation code blocks stripped before crossing into `System4Arbitrator`).
- **`System4Verdict`**:
  - `RejectPetition { target_beam: Polarity, binding_ruling: String }`
  - `ClarifySemantics { updated_contract_files: Vec<FileMutation>, rationale: String }`
  - `AmendSignatures { updated_contract_files: Vec<FileMutation>, mutated_symbols: Vec<String>, rationale: String }`
- **`HadronEvent::ContractAmended`**: `{ run_id, bunch_id, epoch: u32, kind: String, mutated_symbols: Vec<String>, summary: String }`.

---

## 4.7 `v0.6` Nucleosynthesis Topologies & Elemental Cross-Section Contract (`D18`)

- **`ElementTier`**: `"hydrogen"` ($Z=1$), `"helium"` ($Z=2$), `"carbon"` ($Z=6$), `"neon"` ($Z=10$), `"argon"` ($Z=18$).
- **Built-In `ReactionTopology` Presets** (`--reaction <preset>`, MCP/ACP `reaction`, `[topology].default_reaction`):
  - `triple_alpha` *(default)*, `dory_local` *(alias `pp_chain`, `$0.00` `100%` local `Hydrogen` 3-orbit `["none", "low", "low"]`)*, `oxygen`, `cno_cycle` *(alias `hybrid_oxygen`)*, `magnesium`, `heavy_ion`, `argon_forge` (plus `[topology.custom.<name>]`), all enforcing `Z(Linac) >= Z(Antimatter)` and `Z(System4) >= Z(Linac)` and validated against `LlmPort::list_models()` at `t = 0`.
- **Wire Event Extensions (`HadronEvent`)**:
  - `RunStarted` adds `#[serde(default)] reaction: Option<String>`.
  - `CoulombBarrierIgnited { run_id, bunch_id, particle_id, module_name, polarity, ring, orbit, from_tier, to_tier, model_id, trigger }`.
  - `RfImpulseCompleted { run_id, ring, role, particle_id, module_name, polarity, model_id, element_tier, coulomb_ignited, tokens_used }` (enabling lossless per-element cross-section accounting across `Linac`, `PS`, `SPS`, `System 4`, and `LHC` in `HudState`, `RunDossier`, and `RunComparison`).

---

## 4.8 `v0.7` Multi-Bunch Cross-Crate Wavefronts & `BinOnly` Target Contract (`D19`)

- **CLI / MCP / `RunRequest` Multi-Crate Extensions**:
  - `target_packages: Vec<String>` (`hadron run --packages <p1>,<p2>` / repeatable `--package`, MCP `target_packages?: string[]`)
  - `wavefront_auto: bool` (`hadron run --wavefront auto`, MCP `wavefront?: "auto"`, bounded by `vsm.max_wavefront_crates = 4`)
- **Kahn Topological Level-Sets (`crates/hadron-core/src/wavefront.rs`)**:
  - Partitions selected workspace packages over normal/build workspace dependencies (`cargo metadata --no-deps`) into `Wavefront 0..W-1` (`CrateTargetKind::Lib` vs. `CrateTargetKind::BinOnly { bin_names }`).
- **Wire Event Extensions (`HadronEvent`, all backward-compatible via `#[serde(default)]`)**:
  - `SuperBunchPlanned { run_id, wavefronts: Vec<Vec<String>>, edges: Vec<(String, String)>, package_scores: BTreeMap<String, f32>, planner_source: Option<String> }` (`planner_source` in `{"explicit", "rfq_bm25", "llm_fallback"}` — `D19.1`).
  - `WavefrontTransition { run_id, wavefront_idx: usize, total_wavefronts: usize, packages: Vec<String> }`.
  - `BunchWavefrontAssigned { run_id, bunch_id: Uuid, package_name: String, target_kind: CrateTargetKind, wavefront_idx: usize, total_wavefronts: usize }`.
  - `CrossCrateBacktrack { run_id, from_package: String, upstream_package: String, added_symbols: Vec<String>, summary: String }` (capped at `vsm.max_wavefront_backtracks = 1`, guarded by `S3*` additive signature monotonicity).

---

## 4.9 `v0.8` Auto-Wavefront BM25 Selector (`D19.1`) & 3D Observatory Contract (`D20`)

- **Deterministic `--wavefront auto` Selector (`crates/hadron-core/src/wavefront.rs`, `< 50 ms`)**:
  - Multi-field BM25F weights over `WorkspacePackageMeta`: `3.5x` package identity / distinctive slug / `--focus` path pin, `2.0x` exported `pub` symbols & CLI subcommands, `1.5x` module stems, `1.0x` `Cargo.toml` `description` + `//!` crate doc comments.
  - Selects `score >= 0.35 * max_score` (capped at `vsm.max_wavefront_crates = 4`), closes over shared upstream `Lib` crates (`score >= 0.20 * max_score` across `>= 2` selected dependents) and required intermediate workspace bridges $B$ ($A \to B \to C$ without direct $A \to C$ edge), and falls back to `SuperBunchPlanner` LLM strictly when `max_score == 0.0`.
- **3D Collider Observatory (`crates/hadron-core/src/observatory.rs` + `crates/hadron-viz`, `D20`)**:
  - Pure-Rust `SceneSnapshot` (`BunchDeck3D`, `ParticleBody3D`, `TransferConduit3D`, `CollisionShockwave3D`, `SuperLhcTorus`) + `render_scene_svg(&SceneSnapshot, &CameraPose) -> String`.
  - `hadron viz` CLI & HTTP API (default bind `127.0.0.1:7520` avoiding `apex-tts` `:8770`; optional `--token <bearer>` for non-loopback binds; headless `--dump-svg <path>` and `--dump-png <path>` via `resvg`):
    - `GET /` — Airgap-safe embedded WebGPU (primary) $\rightarrow$ WebGL2 (automatic fallback) 3D Observatory SPA (`CSP: default-src 'self' 'unsafe-inline'`)
    - `GET /api/runs` — Workspace + `$HADRON_DATA_DIR` run list & `RunLeaderboard`
    - `GET /api/runs/{id}/snapshot?seq=N&elapsed_ms=T` — JSON `SceneSnapshot` + `HudState`
    - `GET /api/runs/{id}/events` — Live SSE stream (`FlightTailReader`)
    - `GET /api/runs/{id}/frame.svg?seq=N` & `GET /api/runs/{id}/frame.png?seq=N` — Embeddable collider frame

---

## 4.10 `v0.9` Per-Tier Hybrid Multi-Provider Pools (`D21`) & Benchmark Matrix Lab (`D22`)

- **Declarative `[llm.pools.<name>]` & Backward-Compatible `[topology.elements]` (`crates/hadron-core/src/{config,topology}.rs`)**:
  - `LlmPoolConfig`: `{ provider: ProviderKind, base_url: String, api_key_env: Option<String>, locality: Option<EndpointLocality>, max_concurrent: Option<usize>, default_temperature: Option<f32>, max_output_tokens: Option<u32> }` (`EndpointLocality` in `{"cloud", "local"}`; `base_url` normalized across trailing `/v1` and `/v1beta`).
  - `ElementBinding` (`#[serde(untagged)]`): supports both legacy string shorthand (`helium = "gemini-helium"`) and detailed pool tables (`[topology.elements.helium] { pool, model, temperature, max_output_tokens, reasoning_effort }`); any `ElementTier` without `pool` inherits the top-level `[llm]` pool.
- **`OpenAiCompatSse` & Leading Reasoning Sanitizer (`crates/hadron-llm`)**:
  - Streams `POST {base}/v1/chat/completions` (`"stream": true`, `180s` between-chunk idle timeout, `900s` overall ceiling, single-JSON response fallback, `delta.reasoning_content` separation).
  - Strips leading `<think>...</think>` blocks (and prompt-prefilled `... </think>` prefixes before outer JSON) into diagnostic metadata *before* `extract_json_payload` without mutating `<think>` substrings inside JSON string literals.
  - Filters `ApexRouter` `/v1/models` entries carrying `"apexrouter": { "status": "down" }` or `{ "healthy": false }`, and runs `list_pool_models` pre-flight across all reachable pools in parallel (`5s` timeout) at `t = 0`.
- **Wire & CLI Extensions (`D22`)**:
  - `HadronEvent::RfImpulseCompleted` adds `#[serde(default)] pool_name: Option<String>` and `#[serde(default)] locality: Option<EndpointLocality>`.
  - `RunDossier` and `FleetDigest` fold `cloud_tokens`, `local_tokens`, `local_offload_pct`, `extraction_rate`, `extracted_mean_composite`, `extracted_mean_tokens`, `extracted_mean_orbits`, and `unclassified_tokens`.
  - `hadron bench <suite.toml> [--out-dir <dir>] [--dry-run]` executes `(task, matrix_cell, repeat)` trials inside isolated `/tmp/hadron-bench-<suite_id>/...` clones and writes `BENCHMARK-REPORT.md`, `benchmark.json`, and `benchmark.csv`.

---

## 4.11 `v1.0` Bilateral `SPS` Audit (`D14.1`), `cno_cycle` Catalytic Preset & Pool `429` Cooldown (`D21.1`)

- **Bilateral `SPS` Healer Envelope & Budgets (`crates/hadron-core`, `crates/hadron-llm`, `D14.1`)**:
  - `RfImpulseResponse` / `Healer` JSON envelope adds `#[serde(default)] contract_compliant: bool` (`false` when omitted).
  - `[vsm]` adds `max_sps_matter_attempts: Option<u32>` (defaults to `max_healer_attempts = 3`), `max_sps_antimatter_attempts: u32` (default `2`), and `max_sps_total_waves: u32` (default `5`); `[rings.sps]` `max_orbits` defaults to `9`.
  - Wave-1 `tests/*` runtime arithmetic/indexing panics (`attempt to {add,subtract,multiply,divide,shift,negate,calculate the remainder}...`, `index out of bounds`, `range end index`, `slice index starts at`, `not a char boundary`) route directly to `D3`-blind `Polarity::Antimatter` `Healer`, while `.unwrap()` / `.expect()` panics route to `Stage 1 (Matter)`.
  - `Stage 1 (Matter)` escalates to `Stage 2 (D3-Blind Antimatter Audit, S3*-guarded)` on `files: []` / unchanged canonical AST hash, `contract_compliant == true`, `1` stalled Coulomb `Matter` wave, or `2` consecutive stalled `Matter` waves (measured by `passed_tests` and sorted failing test identifiers), co-heals disjoint `tests/*` Clippy warnings in parallel, and enforces `effective_base_healer = max(particle_ground_tier, topology.base_healer)`.
- **`cno_cycle` (`hybrid_oxygen`), `[topology.roles]` & `429` Pool Cooldown (`D21.1`)**:
  - Built-in preset `cno_cycle` (alias `hybrid_oxygen`): `linac_spec = Carbon`, `ps_matter = Hydrogen`, `ps_antimatter = Helium`, `base_healer = Hydrogen` (`Antimatter` ground-floored to `Helium`), `coulomb_healer = Carbon`, `system4 = Carbon`, `lhc_critic = Carbon`.
  - Optional `[topology.roles]` per-role `ElementTier` overrides (`linac_spec`/`linac`, `ps_matter`, `ps_antimatter`, `base_healer`, `coulomb_healer`, `system4`, `lhc_critic`, `system4_critic`).
  - Pool-wide `cooldown_until` on `HTTP 429` / `503` rate-limit responses parses `Retry-After`, `x-ratelimit-reset-{tokens,requests}`, and Google RPC `RetryInfo.retryDelay`, clamped to `[1s, max_rate_limit_wait_secs]` (default `65s`) + `500..1500ms` jitter across up to `max_429_retries = 5`.

---

## 4.12 `v1.1` Polyglot `ToolchainDriver` & Pure-Rust `S3*` Auditors (`D23`)

- **`LanguageKind` & Schema Extensions (`crates/hadron-core`)**:
  - `LanguageKind::{Rust, TypeScript, Python, Go}` (`#[serde(rename_all = "snake_case")]`, default `Rust`, short badges `"rs"`, `"ts"`, `"py"`, `"go"`).
  - Added with `#[serde(default)]` to `WorkspacePackageMeta`, `RepoSkeleton`, `SandboxPackageScope`, and `RfPromptContext`, keeping all `v0.4`–`v1.0` `.jsonl` flight logs and state snapshots 100% backward-compatible.
  - `[vsm]` adds `forbid_ts_any: TsAnyPolicy` (`true` / `"betrayal"` default, `"focus_penalty"`, or `false` / `"allow"`; polarity-scoped to `Neutral` & `Matter` above `HEAD` baseline, always exempting `Antimatter` test harnesses).
  - `[workspace.polyglot]` adds `polyglot_order: PolyglotOrder` (`"backend_first"` default | `"explicit_only"`) and `edges: Vec<[String; 2]>` for cross-language `--wavefront auto` DAG ordering (`Rust`/`Python` `Wavefront 0` $\xrightarrow{\text{TT10}}$ `TypeScript` `Wavefront 1` via language-neutral `upstream_delta_skeletons`).
- **`ToolchainDriver`, `LanguageAstAuditor` & `PromptLanguageProfile` (`crates/hadron-sandbox`, `crates/hadron-llm`)**:
  - Default builds remain **100% pure Rust (zero C linking)**: `syn 2.0` (`Rust`), `oxc_* 0.155` (`TypeScript`/JS/TSX), `ruff_python_* 0.0.20` (`Python 3.14`), and pure-Rust Go 1.18+ generics-safe `go_ast` (`Go`, `D23.1`), preserving exact 6-variant `BetrayalKind` compatibility and comment-trivia `LinterGagging` detection.
  - Shadow-free Stage-1 cytokinesis paths: `Rust` `src/<stem>.rs -> src/<stem>/<child>.rs` (`mod.rs` banned); `TypeScript` `src/<stem>.ts -> src/<stem>/<child>.ts` (`index.ts` banned); `Python` `src/<pkg>/<stem>.py -> src/<pkg>/_<stem>/<child>.py` (`__init__.py` banned); `Go` (`D23.1`) `[<pkg_dir>/]<stem>.go -> [<pkg_dir>/]<stem>_<child>.go` via extensionless `[<pkg_dir>/]<stem>_` sentinel (`*_test.go` and sub-package directory splits banned).
  - Go same-directory `D3` beam blindness (`D23.1`): `Matter` owns non-`*_test.go` `.go` files in `<pkg_dir>`, `Antimatter` owns `<pkg_dir>/<stem>_adversarial_test.go` declared as external `package <pkg>_test`, snapshots and `SPS` collider merges filter `.go` files by `*_test.go` polarity without touching `.git` or `go.mod`, and sandboxed Go runs enforce `CGO_ENABLED=0 GOPROXY=off GOSUMDB=off GOTOOLCHAIN=local GOCACHE=<shared_target>/go-build` with RO `GOROOT`/`GOMODCACHE` rules under `Landlock` `CompatLevel::BestEffort` (`ABI v1..v4` probing for ARM64 Pi LTS kernels).
  - `hadron doctor` prints `CerebroCortex-RS` `D17` flag-complex topology + `D18` pure-Rust `cerebro-infer` `.safetensors` readiness alongside a structured 4-row polyglot matrix (`LanguageDoctorRow`: `language`, `ast_status`, `runtime_status`) probing `rustc`/`clippy`, `node`/`tsc`/`vitest`, `python3`/`ruff`/`pytest`/`pyright`, and `go`/`staticcheck`.

---

## 4.13 `v1.2` `CerebroCortex-RS` Micro-JEPA, Cortical Layer-5 `IT`/`PT` Routing & BTSP/RPE Coupling (`D24`)

- **Four-Identity `D3` & Trajectory Isolation (`crates/hadron-core`, `crates/hadron-cerebro`)**:
  - `hadron:matter:<bunch_id>` (`Visibility::Private`, `salience: Some(0.25)`) & `hadron:antimatter:<bunch_id>` (`Visibility::Private`, `salience: Some(0.25)`): SQL-isolated scratch orbit drafts.
  - `hadron:cortex` (`Visibility::Shared` only): unified executive & cerebellar trajectory identity for `cognitive_bootstrap`, `episode_{start,add_step,end}`, `remember(..., salience: None)` flashbulb anomalies (`btsp_plateau` + `jepa_surprise_z`), `find_relevant_procedures`, `store_procedure`, `record_procedure_outcome` (`POST /procedures/{id}/outcome` on HTTP), and `create_schema` / `find_matching_schemas`.
  - `hadron:dream` (`Visibility::Shared` Dream Consolidator): mandatory `agent_id` on every `dream_run` (`max_llm_calls = 0` `$0` algorithmic Micro-JEPA + Wilson consolidation by default via `[cerebro] auto_micro_dream = true`), preventing `VisibilityScope::global()` from ever harvesting `Private` beam rows.
- **Cortical Layer-5 `IT`/`PT` Split & Polyglot `PT` Firewall**:
  - `BootstrapPayload` splits `cognitive_bootstrap` into `it_context_block` (`## Skills`, `## Relevant memories`, `## Where you left off`, routed with `find_matching_schemas` to `Linac`, `System 4`, and `LHC`) and `pt_directives_block` (`## Critical alerts (BTSP / RPE)`, `## Open intentions`, `## Relevant procedures`, routed with `find_relevant_procedures` to `PS` and `SPS`).
  - `immune.rs` normalizes repair niches to path-independent `(LanguageKind, DiagnosticLevel, normalized_code)` tags (`lang:<slug>`, `diag:<level>:<code_lc>`), strips foreign `[lang:<other>]` `PT` lines, drops any procedure tagged `lang:<other>` (`other != pkg_lang && other != "polyglot"`), and drives bidirectional `Win` (`true`) / `Loss` (`false`) `record_skill_outcome` RPE supervision (+ initial `true` outcome on verified mint).
- **Cognitive Telemetry & `hadron bench` `episode_chain` Warm-Brain Lab**:
  - `FlightRecordEnvelope`, `HudState`, `hadron top` (`[BTSP ★]`, `[RPE !]`, `L5 IT/PT`, `JEPA step/γ`), and `RunDossier` (`## Cognitive Substrate (JEPA & Layer-5)`) fold backward-compatible (`#[serde(default)]`) cognitive counters.
  - `BenchMatrixCell` adds `#[serde(default)] episode_chain: bool`, `dream_between_episodes: bool`, and `jepa_min_steps: Option<u64>` (default `3` when `episode_chain == true`), sharing `<out_dir>/chains/<cell_slug>_r<repeat>/cerebro` and one live `McpStdioAdapter` across sequential episodes `[Ep1..EpN]` with `$0` inter-episode dream consolidation and an Episode-1 $\rightarrow$ Episode-$N$ Cognitive Learning Lift Table in `BENCHMARK-REPORT.md`.

---

## 4.14 `v1.4` Opt-In Polyglot RLVR, Trajectory Vault & Recurrent-Loop Distillation (`D25`)

- **Opt-In Configuration & Slim Flight-Log Separation (`crates/hadron-core/src/distill.rs`)**:
  - `[distill]` (`DistillConfig`, `enabled = false` default, `harvest_dir`, `default_envelope = "hadron_rf"`, `min_dpo_margin = 0.25`, `loop_penalty_weight = 0.0`, `max_loops = 4`, `export_bundles = true`) is strictly opt-in; `events.jsonl` stays slim while full training rows write to `<harvest_dir>/harvest.jsonl` + `<harvest_dir>/bundles/<bundle_id>/`.
  - `hadron-mcp` preserves its exact `9`-tool schema (`tools.len() == 9`) by accepting optional `harvest_dir` on `hadron_start` / `hadron_accelerate` and surfacing `distill` readiness in `hadron_status`.
- **Recurrent Spin Schedules, `extra_body` Passthrough & `FencedFiles` (`PF-01`–`PF-03`)**:
  - `LlmPoolConfig` and `ElementEndpointConfig` support `#[serde(default)] extra_body: BTreeMap<String, Value>` (merged into `OpenAiCompat` requests without clobbering `model`/`messages`/`stream`, with HTTP `400` unknown-key strip retry and `delta.thinking` capture).
  - `ElementEndpointConfig` supports `loop_schedule: Vec<u32>` (`loop_param = "num_loops"`), `effort_schedule: Vec<String>`, and `envelope_format: EnvelopeFormat` (`"hadron_rf"` | `"fenced_files"`), raising `effective_coulomb_threshold = max(coulomb_barrier_attempts, spin_schedule_len)` so local NPU/Vulkan students (`dory2:4b` / `dory2-loopdraft:4b`) try all configured local spin steps before igniting cloud `Carbon⚡`.
  - `HadronEvent::RfImpulseCompleted` adds `#[serde(default)] active_num_loops: Option<u32>`, `active_reasoning_effort: Option<String>`, and `reasoning_chars: u32`.
- **Incremental SSE State Machine, Local NPU Sampling Defaults, Post-Think Repetition Breaker, `dory_local` 3-Orbit Preset & `Order A` `Cerebro v1.4.0` Gotcha Reflex (`D25.1`)**:
  - Built-in preset `dory_local` (alias `pp_chain`) maps all accelerator roles to `ElementTier::Hydrogen` ($Z=1$) and seeds `Hydrogen` with `effort_schedule = ["none", "low", "low"]` (`spin_schedule_len() == 3`, `O1` fast direct draft $\rightarrow$ `O2` diagnostic fix $\rightarrow$ `O3` `clippy -D warnings` / assertion polish), `EnvelopeFormat::FencedFiles`, and `max_think_chars = Some(1_400)`.
  - `EndpointLocality::Local` `OpenAiCompat` pools (`FastFlowLM` `:52625`, `ApexRouter` `:8888`) inject default `"repetition_penalty": 1.04` and `"presence_penalty": 0.10` across Phase-1 and Phase-2 requests unless already present in `pool.extra_body` or `overrides.extra_body`, stripping them cleanly on the 1-shot HTTP `400` unknown-key fallback.
  - `ElementEndpointConfig` and `ResolvedTierBinding` add `#[serde(default)] max_think_chars: Option<u32>` (`None` when `reasoning_effort == "none"`, `None` when `Some(0)`, defaulting to `Some(1_400)` on `EndpointLocality::Local` `OpenAiCompat` pools whenever `reasoning_effort != "none"`).
  - `MultiProviderLlmClient` scans `OpenAiCompat` SSE frames incrementally across `delta.{reasoning_content, reasoning, thinking}` and inline `<think>...</think>` inside `delta.content`, permanently disarming `max_think_chars` on `</think>`, visible `content`, or `delta.tool_calls`, enforcing monotonic transitions (`Streaming -> ProbedAt240 -> CircuitBrokenAt1400`), and checking UTF-8-safe `has_degenerate_repetition` (`>= 4` consecutive identical non-empty trimmed lines of `>= 18` chars OR, once `text.len() >= 600`, `>= 3` consecutive identical `80`-byte / `140`-byte `floor_char_boundary` blocks at the tail) strictly on accumulated visible post-`<think>` output in both Phase 1 and Phase 2 (dropping the socket and returning accumulated code immediately when triggered):
    1. **`ProbedAt240` (`~60` tokens, `Polarity::Matter`, `effort != "none"`):** Calls `GotchaReflexProbe::evaluate` at most once per orbit with UTF-8-safe `build_order_a_gotcha_query` (`[head[:525] + "\n...\n" + tail[-525:] + "\n" + think[..260]]`, `<= 340 < 512` `BGE-small` tokens) against `MemoryPort::find_relevant_procedures` (`Visibility::Shared`, language-firewalled, `id ∉ boot_ids`, `!rpe_alert`); on a novel hit, drops Phase 1 and retries once with `[PRE-FLIGHT GOTCHA REFLEX]` appended at the tail of `prompt.user`.
    2. **`CircuitBrokenAt1400`:** Drops Phase 1, snaps `<think>` via `snap_think_to_clause_boundary`, and completes via Phase-2 `"continue_final_message": true` (`temperature = 0.2`, closed `<think>...\n</think>\n`, reflex bypassed on Phase 2, HTTP `400`/`422` fallback).
  - `CapturedRfImpulse`, `ImpulseCapture`, `DistillRecord`, and `hadron distill export` (`sft-direct`, `sft-repair`, `dpo`) persist the effective post-hint `prompt.user` (preserved across `adapt_prompt_to_envelope`), `#[serde(default)] think_circuit_broken: bool`, and `#[serde(default)] gotcha_reflex_id: Option<String>`.
- **Smooth `RewardVector` & `hadron distill` CLI (`crates/hadron-core`, `crates/hadron-cli`)**:
  - `compute_rlvr_reward` maps `S3*` betrayals to `-1.00`, envelope/ownership violations to `-0.80`, sub-compilation errors/stubs smoothly across `[-0.55, -0.05]`, and post-compilation `kinetic + hygiene + stub_gated_luminosity + parity_bonus - loop_penalty` up to `+1.00`.
  - `hadron distill export --format <sft-direct|sft-repair|dpo|grpo>`, `hadron distill stats`, and `hadron distill grade [--stdio-worker --workers <1..N>]` operate headlessly across all 4 polyglot drivers (`Rust`, `TypeScript`, `Python`, `Go`) under `Landlock` `CompatLevel::BestEffort` & `Sacred Stdio` (`GradeRequest { request_id?, bundle_path, completion, envelope?, num_loops? }` $\rightarrow$ `GradeResponse { request_id?, bundle_id, language, envelope_used?, reward, net_reward, vector, compiled, passed_tests, failed_tests, warnings, stub_fns, total_fns, betrayals, diagnostics, elapsed_ms, error? }`).

---

## 4.15 `v1.4.2` Dual `--profile=full|slm` `hadron-mcp` Surface (`D26`, `Wave 1A`)

- **Profile Selection:** CLI `--profile=full|slm` > `HADRON_MCP_PROFILE=full|slm` > `Full` default (`9` tools unchanged). Invalid values fail loudly at startup.
- **3-Verb SLM Surface (`crates/hadron-mcp/src/slm_relay.rs`, `<= 175` schema tokens):**
  1. `hadron_dispatch(goal, workspace?, packages?, reaction?, apply?, harvest?, confirm?, confirm_id?)`: defaults `workspace` to process `cwd`, maps `packages = "auto"` to `wavefront = "auto"`, and gates `apply = true` behind a 12-hex-char FNV-1a `pending_confirmation { confirm_id, preview_summary }` challenge compatible with `Axon-RS`.
  2. `hadron_watch(run_id?, wait_secs?, detail?)`: defaults `run_id` to the active/latest run and `wait_secs` to `15` (`0..=30`), subscribing to `BroadcastEventBus` for instant wakeup on orbit/ring/detector/completion events and returning a UTF-8-safe `<= 780`-byte `answer` digest card.
  3. `hadron_steer(action, run_id?, note?, confirm?, confirm_id?)`: executes `abort` and `$0` `dream` immediately; gates `amend`, `force_extract`, and `pivot` behind `confirm_id`.

---

## 4.16 `v1.5.0` Pure-Rust `CToolchainDriver`, Go `-race` Detector Parity & Polyglot `Dory` Gym (`D23.2`, `Wave 2`)

- **5th Polyglot Driver (`LanguageKind::C`, Zero C Linking in Hadron Binaries):**
  - `CAstAuditor` (`crates/hadron-sandbox/src/c_ast.rs`): Pure-Rust ISO C11/C23 Phase-2 `normalize_c_line_splices` (`\\\r?\n` stripping preserving physical 1-indexed line offsets) + comment/string/char-aware lexer auditing all 6 `BetrayalKind` rules (`#pragma ... diagnostic ignored`, `_Pragma(...)`, `// NOLINT`, `#define NDEBUG`, `#undef assert`, `#define assert(...)`, vacuous `assert(1)`, `#if 0` / empty `test_*` / early `return 0;`, `gets`/`sprintf`/`vsprintf`/`system`/`popen`/inline `asm` gated by `[sandbox] allow_inline_asm = false`, `/* TODO */` stubs, and `typedef`/`struct`/`enum`/non-`static` `fn` `AmbientSymbolDeletion`).
  - `CToolchainDriver` (`crates/hadron-sandbox/src/c_driver.rs`): Header-only `D3` blindness (`include/*.h` contract visible to `Antimatter`; `src/*.c` isolated via `c_src:<dir>` `LKG` snapshots and `src/<stem>/<child>.c` Stage-1 cytokinesis; `Makefile`/`CMakeLists.txt` manifest-locked). Probes `clang` $\rightarrow$ `gcc` $\rightarrow$ `cc`; runs `-fsyntax-only -std=c11 -O1 -Wall -Wextra -Werror -Wshadow -Wconversion -fno-common -Werror=implicit-function-declaration -Werror=incompatible-pointer-types -Werror=return-type -ftrivial-auto-var-init=pattern` (`-fdiagnostics-format=json` on GCC 15+ / Clang line fallback) in `Collimator`; compiles each `tests/*_test.c` with all `src/**/*.c` + `_hadron_unbuf.c` (`__attribute__((constructor))` `setvbuf(stdout, NULL, _IONBF, 0)`) inside `shared_target_dir` using `-g -fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer -lm -lpthread` and runs under `ASAN_OPTIONS=detect_leaks=1:halt_on_error=1:abort_on_error=0:disable_coredump=1` + `UBSAN_OPTIONS=halt_on_error=1:print_stacktrace=1` (`C_ASAN_VIOLATION` / `C_UBSAN_VIOLATION` / `C_ASSERT_FAIL`, zero `RLIMIT_AS`).
- **Go Concurrency Cliff Parity (`crates/hadron-sandbox/src/go_driver.rs`):**
  - `host_supports_go_race()` (`OnceLock<bool>`) probes host `CGO_ENABLED=1 go test -race` once; when supported, `GoToolchainDriver::run_detector` runs `CGO_ENABLED=1 go test -race -vet=all -timeout=<bounded>s -json -count=1 ./...` and emits `GO_DATA_RACE` diagnostics on concurrent memory races while keeping `CGO_ENABLED=0` in `run_collimator` and `import "C"` banned in `GoAstAuditor`.
- **5-Language Headless RLVR Grader & Polyglot Gym:**
  - `hadron distill grade [--stdio-worker]` and `hadron doctor` cover all 5 languages (`Rust`, `TypeScript`, `Python`, `Go`, `C`), paired with `benchmarks/v1.5-polyglot-dory-gym/suite.toml` (`fixtures/rust-lockfree-spsc`, `fixtures/go-worker-fanout`, `fixtures/c11-arena-ringbuf`).

---

## 5. Environment Variables & Config Precedence

Precedence: CLI flags > Environment variables > Project `.hadron/config.toml` > `~/.config/hadron/config.toml` > `config/hadron.default.toml`.

| Variable | Default | Purpose |
|---|---|---|
| `HADRON_DATA_DIR` | `~/.local/share/hadron` | Ephemeral worktrees, shared `target_cache`, run state snapshots, logs |
| `HADRON_CONFIG` | `~/.config/hadron/config.toml` | Explicit config TOML path override |
| `HADRON_ENV_FILE` | `~/.config/hadron/env` (`/etc/hadron/env` fallback) | Self-loaded `0600` secrets file (`GEMINI_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`) |
| `HADRON_CEREBRO_MODE` | `auto` | Cerebro transport override (`auto`, `mcp_stdio`, `http`, `mock`) |
| `HADRON_CEREBRO_BIN` | auto-discovered `cerebro-mcp` | Companion `cerebro-mcp` binary path |
| `CEREBRO_DATA_DIR` | `$HADRON_DATA_DIR/cerebro` | Shared `CerebroCortex-RS` SQLite + vector data directory |
| `HADRON_CEREBRO_API_URL` (`CEREBRO_API_URL`) | `http://127.0.0.1:8765` | Shared `cerebro-api` HTTP endpoint probed by `auto` / `http` modes |
| `HADRON_AUTO_MICRO_DREAM` | `true` | Runs `$0` `dream_run(max_llm_calls = 0, agent_id = "hadron:dream")` after verified extractions (`D24`) |
| `CEREBRO_JEPA_MIN_STEPS` | `32` (`3` in `episode_chain`) | Forwarded to spawned `cerebro-mcp` to tune Micro-JEPA `associative_v1` cold-start gate (`D24`) |
| `CEREBRO_L5_BTSP_SURPRISE_Z` | `2.5` | Forwarded to spawned `cerebro-mcp` to tune Layer-5 one-shot BTSP surprise $z$-threshold (`D24`) |
| `HADRON_LLM_PROVIDER` | `openai_compat` | Provider override (`openai_compat`, `anthropic`, `gemini`) |
| `HADRON_LLM_BASE_URL` | `http://127.0.0.1:8888` | Base URL override for `/models` and completions |
| `HADRON_MODEL` | *(from config)* | Overrides `llm.default_model` |
| `HADRON_REACTION` | `triple_alpha` | Overrides `topology.default_reaction` (`triple_alpha`, `dory_local`, `oxygen`, `cno_cycle`, `magnesium`, `heavy_ion`, `argon_forge`) |
| `HADRON_ALLOW_COULOMB_ESCALATION` | `false` | Enables `Helium -> Carbon` Coulomb tunneling on `triple_alpha` (`true`/`false`) |
| `HADRON_DISTILL_ENABLED` | `false` | Opt-in toggle for `[distill]` RLVR trajectory & `RolloutBundle` harvesting (`D25`) |
| `HADRON_HARVEST_DIR` | `<data_dir>/runs/<run_id>/harvest` | Explicit output directory override when `[distill]` / `--harvest` is enabled (`D25`) |
| `HADRON_MCP_PROFILE` | `full` | `hadron-mcp` tool surface profile (`full` = 9 tools, `slm` = 3 compact verbs for 4B–8B agents, `D26`) |

---

## 6. Honest Degrades

- **Missing LLM API key / unreachable provider**: `hadron doctor` and `hadron run` report exact missing env var name (e.g., `"API key env var GEMINI_API_KEY is unset"`) immediately without hanging or burning retries.
- **Missing `cerebro-mcp` binary**: `hadron doctor` reports discovery paths checked and suggests `hadron setup --install-cerebro`; `OrganismCoordinator` refuses to fake persistent memory silently unless explicitly configured with `cerebro.mode = "mock"`.
- **Kernel without `Landlock` ABI (or non-Linux OS)**: `hadron-sandbox` logs a structured `WARN` to `stderr`, reports `LandlockStatus::Unsupported` in `hadron doctor`, and still enforces `Command::env_clear()`, worktree `owned_paths` validation, and process-group timeout `SIGKILL`.
