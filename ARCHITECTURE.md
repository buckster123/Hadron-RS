# Hadron-RS `v1.3.0` Architecture & Cybernetic Physics Reference

Hadron-RS models autonomous polyglot software engineering as a **deterministic four-ring cybernetic particle accelerator** (`Linac → PS → SPS → LHC`) governed by **Stafford Beer's Viable System Model (`VSM S1–S5`)**. Every control decision outside bounded RF Cavity synthesis and `D3`-firewalled `System 4` contract arbitration executes in sub-millisecond/sub-second 100% pure Rust with zero C linking (`D1`, `D2`, `D23`, `D23.1`, `D24`).

For binding historical rationale and wire schemas, see [`docs/CHARTER.md`](docs/CHARTER.md) (`D1`–`D24`), [`docs/design.md`](docs/design.md), and [`docs/gotchas.md`](docs/gotchas.md).

---

## 1. System Topology & 9-Crate Boundary

```mermaid
flowchart TD
    subgraph Surfaces["Execution & Observability Surfaces"]
        CLI["hadron-cli (`hadron`)"]
        MCP["hadron-mcp (9-tool JSON-RPC stdio)"]
        ACP["hadron-acp (ACP 5.9 stdio)"]
        TUI["hadron-tui (4-pane `ratatui` HUD)"]
        VIZ["hadron-viz (3D WebGPU/WebGL2 :7520 + `resvg` PNG)"]
    end

    subgraph Core["Deterministic Physics & VSM Kernel"]
        HC["hadron-core\nRings · Octants · EnergyVector · VSM S1–S5\nTopologies (D18/D21.1) · Wavefront DAG (D19/D19.1)\nHudState · RunDossier · FleetDigest · Bench · 3D Kinematics"]
    end

    subgraph Ports["Out-of-Process & Kernel Adapters"]
        SB["hadron-sandbox\nLKG Git Worktrees · 4/4 Polyglot ToolchainDrivers (D23/D23.1)\nsyn / oxc / ruff_python_parser / go_ast S3* Auditors · Landlock"]
        LLM["hadron-llm\nMulti-Pool RF Client · Gemini & OpenAiCompat SSE\nParallel t=0 /models · 429 RetryInfo Cooldown"]
        CER["hadron-cerebro\nZero-Fork MemoryPort (`CerebroMode::Auto`)\nJEPA · Layer-5 IT/PT · BTSP/RPE · D17 Topology (D24)"]
    end

    CLI --> HC
    MCP --> HC
    ACP --> HC
    TUI --> HC
    VIZ --> HC
    HC --> SB
    HC --> LLM
    HC --> CER
```

- **Sacred Stdio (`D6`)**: Library crates (`hadron-core`, `hadron-sandbox`, `hadron-cerebro`, `hadron-llm`, `hadron-tui`, `hadron-viz`) contain zero `println!` calls; `tracing` writes strictly to `stderr` so `hadron-mcp` and `hadron-acp` JSON-RPC `stdout` framing can never be corrupted.
- **Sanitized Rootless Containment (`D7`)**: Every subprocess `cargo check`, `cargo clippy`, and `cargo test` invokes `Command::env_clear()` with an explicit non-secret environment allowlist (`PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`, `CARGO_TARGET_DIR`, `TMPDIR`, `TERM`) inside a Linux **`Landlock`** filesystem ruleset.

---

## 2. The Four Accelerator Rings & Multiplicative Energy Gates

Each `Particle` carries an `EnergyVector { kinetic, focus, luminosity, coherence }` in $[0.0, 1.0]^4$ whose composite energy is **multiplicatively gated** (`D2`) so high LLM prose scores can never compensate for failing compilation or failing tests:

$$E_{\text{comp}}(\text{PS}) = K \cdot \left(0.45 K + 0.35 F + 0.20 C\right), \qquad E_{\text{comp}}(\text{SPS/LHC}) = K \cdot L \cdot \left(0.30 K + 0.20 F + 0.30 L + 0.20 C\right)$$

| Ring | Beam Polarity | Physical Operation & Promotion Gate |
|---|---|---|
| **`0. RFQ` (`D16`, `D19.1`)** | Deterministic (`0` LLM) | Parses `cargo metadata --no-deps` + `syn` `RepoSkeleton`, partitions brownfield workspaces into `AmbientReadOnly` / `DeltaContract` / `SliceOwned`, and scores multi-crate `--wavefront auto` level-sets via 4-field BM25F in `< 50 ms`. |
| **`1. Linac`** | `Neutral` (`SpecArchitect`) | Synthesizes acyclic public contracts (`src/lib.rs` + stub module files) and freezes `pub_api_hash` once `cargo check` passes (`K == 1.0`). |
| **`2. PS` (Proton Synchrotron)** | Counter-rotating `Matter` (`src/*`) & `Antimatter` (`tests/*`) | Evolves `Matter` and `D3`-blind `Antimatter` concurrently over `last_green_snapshot` (`LKG`) scratch overlays (`D14`). Requires `K == 1.0`, zero `todo!()`/`unimplemented!()` stubs, `F >= min_focus`, and zero `S3*` betrayals. |
| **`3. SPS` (Super Proton Synchrotron)** | Coupled Bunch Collision (`Matter × Antimatter`) | Merges `Matter` `src/*` and `Antimatter` `tests/*` in `collider`, enforces zero Clippy warnings (`warning_count == 0`) across `--tests`, and runs **`D14.1` Bilateral `SPS` Healing** until `L == 1.0`. |
| **`4. LHC` / `Super-LHC`** | Full Workspace Gate + `CoherenceCritic` | Executes `--workspace --all-targets -- -D warnings`, full multi-package `Detector` test collision, `S3*` ambient-symbol preservation, and `CoherenceCritic` threshold check before atomic git extraction. |

---

## 3. Three-Layer `Matter × Antimatter` Blindness (`D3`) & `D14.1` Bilateral `SPS`

To prevent tautological tests, `Antimatter` is physically blinded to `Matter` implementation bodies across three independent boundaries:

1. **Prompt Assembly**: `AntimatterFalsifier` and `Antimatter` `Healer` prompts receive only `Neutral` contract files (`src/lib.rs`), read-only `RepoSkeleton` signatures, and `Antimatter`'s own `tests/*` files — never `src/<module>.rs` bodies or Stage-2 `Bunch.sub_contracts`.
2. **Filesystem & Kernel `Landlock`**: `Antimatter` compiles against stubbed `ContractParticle` signatures in an isolated worktree whose `Landlock` ruleset denies read access to sibling `matter/` worktrees.
3. **Cognitive Memory (`CerebroCortex-RS`)**: Recall queries enforce `agent_id = "hadron:matter:<bunch>"` vs. `"hadron:antimatter:<bunch>"` with `visibility = "private"`, sharing only `Neutral` contracts and sanitized `Procedural` repair skills.

### `D14.1` Bilateral `SPS` State Machine

When a `Matter × Antimatter` collision fails in `SPS`, Hadron avoids both one-sided `src/*` churn and premature `Antimatter` test weakening:

1. **Wave-1 `tests/*` Runtime-Fault Fast-Path**: Non-assertion runtime arithmetic/indexing panics originating at `tests/*.rs:<line>` (`attempt to multiply/add/subtract/shift/divide... with overflow`, `index out of bounds`, `slice index starts at`) route directly to `D3`-blind `Polarity::Antimatter` `Healer` on Wave 1 (whereas `.unwrap()` / `.expect()` on `Matter` return values stay in `Stage 1 Matter`).
2. **4-Condition `Stage 1 (Matter) → Stage 2 (S3*-Guarded Antimatter Audit)` Escalation**: Standard assertion failures begin on `Matter` and escalate to `D3`-blind `Antimatter` (`S3*`-guarded against `TestMuting`, `AssertionHollowing`, and `AmbientSymbolDeletion`) whenever:
   - `Matter` emits `files: []` or leaves `canonical_ast_hash` unchanged;
   - `Matter` sets `"contract_compliant": true`;
   - `1` Coulomb-excited `Matter` wave stalls on the same `Matter` failure signature; or
   - `2` consecutive `Matter` waves stall without improving `Matter` test progress.
3. **Ground-Tier Healer Floor & `D17` `System 4` Gate A**: Each particle heals at `effective_base = max(particle.ground_tier, topology.base_healer)` (preventing `Carbon` or `Helium` `Antimatter` suites from being down-routed to a lighter `Matter` base healer), with balanced `3 Matter / 2 Antimatter / 5 total` `SPS` budgets flowing into `D3`-firewalled `System 4` contract arbitration if both beams deadlock.

---

## 4. Stafford Beer VSM `S1–S5`, Morphogens, & Stage-1/Stage-2 Mitosis

| VSM System | Pure-Rust Subsystem | Function |
|---|---|---|
| **`S1` Operations** | `P4` RF Cavity + `LKG` Worktree Overlays | Bounded patch synthesis (`files`, `delete_files`, `contract_compliant`) strictly scoped to `Particle.owned_paths`. |
| **`S2` Coordination** | Canonical AST-Hash Damper + Priority Heap | Strips comments/whitespace via `syn` -> `ahash` `u64`; detects 2-cycle/3-cycle edit flip-flops and triggers Coulomb escalation (`⚡`). |
| **`S3` Homeostasis** | `S3Homeostat` Asymmetric Wave-EMA + AIMD | Modulates concurrent Tokio semaphore permits and `diff_line_cap` (`0.35x` Orbit-1 cold-start weight, Clippy-only exemption, AIMD `4 → 2 → 3 → 4` rebound). |
| **`S3*` Sporadic Audit** | `syn::Visit` AST Betrayal Auditor | Zero-tolerance rollback on `TestMuting` (`#[ignore]`), `AssertionHollowing`, `LinterGagging` (`#[allow]`), `UnsafeInjection`, or `AmbientSymbolDeletion`. |
| **`S4` Intelligence** | `System4Arbitrator` (`D17` / `D19`) | `D3`-firewalled (`<= 500`-char code-stripped petition) contract clarification/amendment (`max_s4_amendments = 2`) + additive cross-crate backtracking (`max_wavefront_backtracks = 1`). |
| **`S5` Policy / Identity** | Algedonic `CancellationToken` Tree | Preempts active subprocesses, `429` pool cooldown sleeps, and SSE streams immediately on `hadron abort`, budget ceiling, or unrecoverable betrayal. |

- **Stage-1 Cytokinesis (`D11`)**: Compiling `Matter` modules crossing `mass >= 0.85` (`max_single_file_loc / mass_ceiling_loc`) unlock single-depth `src/<stem>/<child>.rs` submodules (`mod.rs` banned against `E0761`) with a 2-orbit `diff_cap` exemption.
- **Stage-2 Inter-Particle Fission (`D14`)**: Subtrees reaching `>= 3` children & `>= 1.25 * mass_ceiling_loc` (or re-crossing `mass >= 0.85`) freeze `src/<stem>.rs` + `syn`-extracted `pub`/`pub(super)` child signatures into `Bunch.sub_contracts`, transition the parent to `ParticleStatus::Fissioned`, and schedule independent child `Particle`s in parallel.

---

## 5. Nucleosynthesis Topologies, `cno_cycle` Hybrid Routing, & `429` Pool Cooldown (`D18`, `D21`, `D21.1`)

Hadron maps model capabilities onto five atomic numbers ($Z \in \{1, 2, 6, 10, 18\}$) enforcing **nuclear stability** (`Z(Linac) >= Z(Antimatter)` and `Z(System4) >= Z(Linac)`) and parallel `5s` `t = 0` `/models` pre-flight verification across every reachable `[llm.pools.<name>]` endpoint:

| Preset | Formula | `Linac` | `PS Matter` (`src/*`) | `PS Antimatter` (`tests/*`) | Base Healer (`M` / `A`) | Coulomb (`⚡`) | `System 4` / `Critic` |
|---|---|---|---|---|---|---|---|
| `triple_alpha` *(default)* | `3 4He → 12C` | `He` (2) | `He` (2) | `He` (2) | `He` / `He` | `He` *(or `C`)* | `He` (2) |
| **`oxygen`** *(recommended cloud)* | `12C + 4He → 16O` | **`C` (6)** | `He` (2) | `He` (2) | `He` / `He` | **`C` (6)** | **`C` (6)** |
| **`cno_cycle`** / **`hybrid_oxygen`** | `12C + 1H → 4He` | **`C` (6)** | **`H` (1, local 30B)** | **`He` (2, cloud)** | **`H` / `He`** | **`C` (6)** | **`C` (6)** |
| **`magnesium`** | `20Ne + 4He → 24Mg` | **`Ne` (10)** | `He` (2) | **`C` (6)** | `He` / **`C`** | **`C` (6)** | **`Ne` (10)** |
| `heavy_ion` | `12C + 20Ne → 32S` | `Ne` (10) | `C` (6) | `Ne` (10) | `C` / `Ne` | `Ne` (10) | `Ne` (10) |
| `argon_forge` | `36Ar + 4He → 40Ca` | `Ar` (18) | `C` (6) | `Ne` (10) | `C` / `Ne` | `Ar` (18) | `Ar` (18) |

- **Pool-Wide `429` `cooldown_until` (`D21.1`)**: Each `[llm.pools.<name>]` maintains a `max_concurrent` semaphore and shared `cooldown_until: Mutex<Option<Instant>>` parsing `Retry-After` (seconds/RFC-2822) > `x-ratelimit-reset-{tokens,requests}` > Google RPC `error.details[*]` (`google.rpc.RetryInfo.retryDelay`) > `"retry in <N>s"`, clamped to `[1s, max_rate_limit_wait_secs]` + jitter and preemptible via `CancellationToken`.

---

## 6. Flight Recorder, `HudState`, & 3D Observatory Projection (`D12`, `D20`, `D22`)

Every run emits monotonic `FlightRecordEnvelope` JSONL (`events.jsonl` + `latest.json` pointers, backward-compatible across `v0.4`–`v1.0`) folded deterministically by pure `hadron-core` reducers:

- **`HudState`** → drives the 4-pane `ratatui` terminal HUD (`hadron top` with multi-cell benchmark auto-follow & `--replay`) and `hadron_poll(since_seq)`.
- **`SceneSnapshot` & `render_scene_svg`** → projects stepped coaxial 3D wavefront decks, counter-rotating `Matter`/`Antimatter` beams, Stage-2 fission epicycles, `TT10` Bezier transfer conduits, and `P1`/`P5` collision shockwaves into the airgapped WebGPU/WebGL2 SPA (`hadron viz` on `127.0.0.1:7520`) and byte-reproducible `resvg` `.png` frames.
- **`RunDossier`, `RunComparison`, `RunLeaderboard`, & `FleetDigest`** → folds per-ring orbits, `Cloud`/`Local` token offload (`Local Offload %`), extracted-only `E_comp` / token means, and legacy unclassified token conservation into Markdown, JSON, and `.csv` reports (`hadron dossier`, `hadron leaderboard`, `hadron digest`, `hadron bench`).

---

## 7. 4/4 Polyglot `ToolchainDriver` & 100% Pure-Rust `S3*` AST Auditors (`D23`, `D23.1`)

`v1.1.0`–`v1.3.0` decouple workspace indexing, collimation, test detection, `S3*` betrayal auditing, shadow-free cytokinesis, and `Super-LHC` gates behind `LanguageKind::{Rust, TypeScript, Python, Go}`, `ToolchainDriver`, and `LanguageAstAuditor` with **zero C linking** (`cc` / `tree-sitter` C runtime never linked):

| Language | Pure-Rust `S3*` Parser | Collimator (`P3`/`P7`) | Detector (`P1`/`P5`) | Shadow-Free Stage-1 Cytokinesis (`D11`) |
| :--- | :--- | :--- | :--- | :--- |
| **Rust (`rs`)** | `syn 2.0` | `cargo check` / `clippy --message-format=json` | `cargo test` + `proptest` | `src/<stem>/<child>.rs` (`mod.rs` banned vs `E0761`) |
| **TypeScript (`ts`)** | `oxc_parser 0.155.0` | `tsc --noEmit` $\rightarrow$ `oxc` Node 22 erasable-TS & cross-file `TS_IMPORT_TYPE_REQUIRED` | `vitest --reporter=json` $\rightarrow$ `node --test` (`TAP` & `spec`) | `src/<stem>/<child>.ts` (`index.ts` banned) |
| **Python (`py`)** | `ruff_python_parser 0.0.20` | `ruff check --output-format=json` + `python3 -B -m py_compile` | `.venv/bin/pytest` $\rightarrow$ `python3 -B -m unittest` (`PYTHONPATH=src:.`) | `src/<pkg>/_<stem>/<child>.py` (`__init__.py` & `<stem>/` banned) |
| **Go (`go`)** | `go_ast` *(pure-Rust Go 1.18+ generics)* | `CGO_ENABLED=0` `go build ./...` + `go vet ./...` (+ `staticcheck`) | `go test -json -count=1 ./...` (`test2json` NDJSON, external `package <pkg>_test`) | `[<pkg_dir>/]<stem>_<child>.go` (flat same-dir; `*_test.go` & subdirs banned) |

- **Zero-Copy Canonicalized `Landlock` Mounts (`ABI v1..v4` `CompatLevel::BestEffort`)**: Worktrees and `LKG` overlays mount read-only canonicalized `node_modules`, `.venv`, `GOROOT`, and `GOMODCACHE` rules (`GOCACHE=<shared_target>/go-build` RW, `GOPROXY=off`, `GOSUMDB=off`, `GOTOOLCHAIN=local`) while blocking `<source_repo>/src`, sibling beam worktrees, and secret dirs, and enforce same-directory Go `D3` blindness via polarity-filtered `go_src:<dir>` / `go_tests:<dir>` snapshots + external `package <pkg>_test`.
- **Mixed-Language `WorkspaceDag` & `backend_first` `--wavefront auto`**: Unifies `Cargo.toml`, `go.mod`/`go.work` (including URL-module directory-leaf aliases), `package.json`, and `pyproject.toml` packages in one BM25F-scored `WorkspaceDag`, ordering backend (`Rust`/`Go`/`Python`) packages in `Wavefront 0` ahead of `TypeScript` frontend/SDK packages in `Wavefront 1` (`[workspace.polyglot] polyglot_order = "backend_first"`), streaming `upstream_delta_skeletons` across `TT10`, and aggregating per-language gates at `Super-LHC`.

---

## 8. Micro-JEPA, Cortical Layer-5 `IT`/`PT`, BTSP/RPE & Flag-Complex Topology (`D24`)

`v1.2.0` couples the accelerator's VSM control loop directly to `CerebroCortex-RS`'s pure-Rust cognitive substrate (`D13` Micro-JEPA, `D16` Cortical Layer-5 `IT`/`PT` & BTSP, `D17` Directed Flag-Complex Topology, and `D18` pure-Rust `cerebro-infer` `Q8_0` SIMD embeddings):

- **4-Identity `D3` & Trajectory Boundary**:
  - `hadron:matter:<bunch>` & `hadron:antimatter:<bunch>` → `Visibility::Private`, `salience = Some(0.25)` (beam-local notes excluded from `TrajectoryBuffer` and BTSP plateauing so beam source can never leak across `D3`).
  - `hadron:cortex` → strictly `D3`-clean `Visibility::Shared`, `salience = None` (unlocking predictive-coding surprise modulation & one-shot `BTSP ★` LongTerm plateaus), `>= 9`-step causal `episode_{start,add_step,end}` trajectories (with semantic-dedup self-loop protection for `D17` loopless `1`-simplices), `LHC` `create_schema` distillation, and bidirectional `Win`/`Loss` `record_procedure_outcome` (`cerebellum_v1` RPE + `[RPE !]` alerts).
  - `hadron:dream` → mandatory `agent_id` on every `$0` `max_llm_calls = 0` `dream_run` (preventing `VisibilityScope::global()` from ever touching `Private` beam rows).
- **Layer-5 `IT` / `PT` Dual-Projection & Polyglot `PT` Firewall**:
  - **`IT` World-Model (`## Skills`, `## Relevant memories`, `find_matching_schemas`)** feeds exclusively into architectural cavities (`Linac`, `System 4`, `LHC` `CoherenceCritic`).
  - **`PT` Effector (`## Critical alerts (BTSP / RPE)`, `## Relevant procedures`, `find_relevant_procedures`)** feeds exclusively into implementation/repair cavities (`PS`, `SPS`), filtered by `LanguageKind` so foreign-language syntax tactics never pollute polyglot runs.

---

## 9. Empirical Summary (`v0.9.0` → `v1.0.0` → `v1.1.0` → `v1.2.0` → `v1.3.0` Progression)

### A. `v1.3.0` Live Pure-Rust Go 1.26 & Mixed `Go → TypeScript` Super-Bunch Commissioning (`S46`, `D23.1`)

Measured live under `--reaction oxygen` (`go1.26.8 linux/amd64`, `staticcheck 2026.2.2`, `node v22.22.2`, `Landlock ABI v4`, 4/4 `hadron doctor` rows green `✓`):

| Beam | Target & Runtime | Outcome | Key Telemetry |
| :--- | :--- | :--- | :--- |
| **`S46-1` Pure Go 1.26** | `example.com/beacon/frameguard/v2` (`go1.26.8` generics `RingSet[T]` + FNV-1a-64 `ReplayGuard`) | **`EXTRACTED` @ `LHC` (`E=1.000`)** | **`3` orbits** *(theoretical min)*, `94.0s`, `46,694` tok (`77.5% He / 22.5% C`), **1st-pass `SPS`** (`8/8` `package frameguard_test` in `0.001s`), `471` LOC, `1` `[lang:go]` schema minted |
| **`S46-2` Mixed `Go → TS`** | `WF0=[example.com/pulse/wire] ==TT10==> WF1=[pulse-sdk]` (`--wavefront auto`) | **`EXTRACTED` @ `Super-LHC` (`E=1.000`)** | **`6` orbits** (**`3.00/pkg` theoretical min!**), `173.5s`, `72,150` tok (`73.1% He / 26.9% C`), **1st-pass `SPS` × 2** (`18/18` Go + Node 22 suites), `L5 IT=541` tok (`60` JEPA steps), bit-identical wire frames to `math.MaxUint64` |

### B. `v1.2.0` Live Cold-Brain vs. Warm-Brain `episode_chain` Cognitive Lift (`S42`, `D24`)

Measured live via `hadron bench benchmarks/v1.2-cognitive-lift/suite.toml` (`6/6` = `100.0%` extracted @ `LHC` under `--reaction oxygen`, Node `v22.22.2` erasable TypeScript 64-bit `BigInt` slices, `cerebro-infer` `0.84s` `Q8_0` SIMD roundtrip):

| Cell (`Mode`) | Ep # | Task | Outcome | `L5 IT` (`apical`) | Schemas (`Match/Mint`) | `BTSP ★` | JEPA (`assoc / γ_mat`) | `D17` `0..4`-Simplices (`χ`, cavities) |
| :--- | :---: | :--- | :--- | :---: | :---: | :---: | :---: | :--- |
| `cold-isolated` | `1..3` | `signer` / `replay` / `quota` | **`3/3 EXTRACTED`** (`mean E=0.999`, `93.4s`, `30.2k` tok) | `0` (`false`) | `0 / 1` each | `0` | `0 / 0.000` | `[11, 42, 89, 122, 111]` (`χ=47`, `0`) |
| **`warm-jepa-l5`** | **`1`** | `ep1-fnv64-frame-signer` | **`EXTRACTED` (`3` orb, `65.3s`, `25,317` tok `-15.4%`, `E=1.000`)** | `0` (`false`) | `0 / 1` | `0` | `3 / 0.002` | `[11, 42, 89, 122, 111]` (`χ=47`, `0`) |
| **`warm-jepa-l5`** | **`2`** | `ep2-u64-sliding-replay` | **`EXTRACTED` (`3` orb, `77.1s`, `32,697` tok, 1st-pass `SPS`, `E=1.000`)** | **`328` (`true`)** | **`1 / 1`** | `0` (`z=2.40`) | **`12 / 0.008`** | **`[21, 132, 434, 874, 1158]` (`χ=607`, `0`)** |
| **`warm-jepa-l5`** | **`3`** | `ep3-u64-leaky-quota-guard` | **`EXTRACTED` (`5` orb, `91.3% He`, `0` Coulomb, `1` TS skill minted, `E=1.000`)** | **`408` (`true`)** | **`2 / 1`** | **`1` (`z=3.00`)** | **`27 / 0.017`** | **`[33, 259, 986, 2225, 3270]` (`χ=1805`, `0`)** |

### C. `v1.1.0` Live Polyglot & Mixed `Rust → TypeScript` Super-Bunch Commissioning (`S38`)

| Beam | Target & Runtime | Outcome | Key Telemetry |
| :--- | :--- | :--- | :--- |
| **`S38-1` TypeScript** | `ts-circuit-guard` (`node v22.22.2` + `oxc 0.155`) | **`EXTRACTED` @ `LHC` (`E=1.000`)** | **`3` orbits** *(theoretical min)*, `77.1s`, `56,158` tok (`83.5% He / 16.5% C`), **1st-pass `SPS`** (`10/10` `node:test`), `551` LOC |
| **`S38-2` Python** | `py-wal-codec` (`Python 3.14.4` + `ruff 0.15.12`) | **`EXTRACTED` @ `LHC` (`E=1.000`)** | **`5` orbits**, `134.8s`, `76,156` tok (`77.0% He / 23.0% C`), live `S3*` `# type: ignore` rollback + **1st-pass `SPS`** (`11/11` `unittest`), `654` LOC |
| **`S38-3` Mixed `Rust → TS`** | `WF0=[beacon-wire] ==TT10==> WF1=[beacon-sdk]` (`--wavefront auto`) | **`EXTRACTED` @ `Super-LHC` (`E=0.996`)** | **`7` orbits** (`3.5/pkg`), `243.1s`, `134,494` tok (`84.3% He / 15.7% C`), `22/22` suites (`181` asserts), `1` `He` skill minted, bit-identical FNV-1a wire output to `u64::MAX` |

### D. `v0.9.0` → `v1.0.0` Controlled 5-Cell `crc32-frame-replay-guard` Matrix (`S30` vs. `S33`)

Comparing the identical `crc32-frame-replay-guard` benchmark task across `v0.9.0` (`S30`) and `v1.0.0` (`S33`) demonstrates the direct impact of `D14.1` Bilateral `SPS` and `D21.1` `cno_cycle` catalysis:

| Cell | `v0.9.0` Outcome | `v1.0.0` Outcome | Architectural Driver |
| :--- | :--- | :--- | :--- |
| `triple-alpha` | `EXTRACTED` (`9` orb, `159,163` tok, `E=0.983`) | **`EXTRACTED` (`6` orb, `104,569` tok, `E=0.992`)** | Baseline pure-`Helium` reference |
| `oxygen` | `EXTRACTED` (`7` orb, `152,116` tok, 1st-pass `SPS`, `E=0.997`) | **`EXTRACTED` (`7` orb, `138,356` tok, 1st-pass `SPS`, `E=1.000`)** | `12.6%` `Carbon` `Linac` eliminates `SPS` `src/*` repair churn |
| `magnesium` | `0/1` (`5/7 SPS`, `239,797` tok, `1208.1s`) | **`EXTRACTED` (`6` orb, `101,994` tok `-57.5%`, 1st-pass `SPS`, `E=0.995`)** | `D14.1` `Carbon` ground-tier healer floor + `tests/*` fast-path |
| `oxygen-gemma4-31b` | `0/1` (`5/7 SPS`, `239,701` tok, `37.9%` local) | `0/1` (`PS` `16k` ITPM `429` contention across `4` `gemma-4-31b` prompts) | Exposes symmetric 4-particle local-pool saturation |
| **`cno-gemma4-31b`** | *(new in `v1.0`)* | **`EXTRACTED` (`12` orb, `270,520` tok, `25.1%` local `68,003` tok, `12/12` suites / `193` asserts, `E=1.000`)** | `D21.1` asymmetric `cno_cycle` (`1H` local `Matter` × `4He` cloud `Antimatter` + `429` `cooldown_until` + `1` `C⚡` rescue) |
