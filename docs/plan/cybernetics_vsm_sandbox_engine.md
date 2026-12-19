# Hadron Cybernetic Control Fabric & Zero-Daemon Sandbox (v0.2)

This specification defines all previously "out-of-scope" biological and cybernetic control systems (`VSM S1–S5`, `S3*` AST betrayal auditing, `petgraph` morphogen reaction-diffusion, adaptive immunity, and pure-Rust `git worktree` + `Landlock` sandboxing) as concrete, deterministic Rust subsystems inside `hadron-core` and `hadron-sandbox`.

---

## 1. Stafford Beer's Viable System Model (VSM) Mapped to Rust

Hadron implements a strict 5-layer VSM hierarchy separated by **timescale** and **token cost**. Systems 2, 3, and 3* use **zero LLM calls**.

```text
┌───────────────────────────────────────────────────────────────────────────┐
│ SYSTEM 5: Policy, Identity & Algedonic Fast-Path (Human / Config Rules)   │
│  - Immutable constitution: max budget, allowed crates, sandbox policy     │
│  - Subscribes to `algedonic_tx` broadcast channel for instant halt/pivot  │
└───────────────────▲───────────────────────────────────┬───────────────────┘
                    │ Algedonic Pain Bypass             │ Policy Constraints
                    │ (S3* cheat / sandbox violation)   ▼
┌───────────────────┼───────────────────────────────────────────────────────┐
│ SYSTEM 4: Outside & Future Intelligence (Rare High-Reasoning LLM)         │
│  - Triggered ONLY on bunch-wide stagnation or contract deadlock           │
│  - Inspects external crate docs, re-architects ContractParticle & DAG     │
└───────────────────┼───────────────────────────────────┬───────────────────┘
                    │                                   │ Re-seeded Bunch
                    │                           ┌───────▼───────────────────┐
                    │                           │ SYSTEM 3*: Sporadic Audit │
                    │                           │ (Pure-Rust `syn` AST Diff)│
┌───────────────────┼───────────────────────────┴───────┬───────────────────┘
│ SYSTEM 3: Internal Homeostasis (Pure-Rust PID Loop)   │ Direct Worktree
│  - Dynamically scales Tokio semaphore slots, ring     │ Inspection
│    admission, and model tiers against error set-point │
└───────────────────▲───────────────────────────────────┼───────────────────┘
                    │ Telemetry                         │
┌───────────────────┼───────────────────────────────────┼───────────────────┐
│ SYSTEM 2: Anti-Oscillation & Phase Damper (Pure Rust) │                   │
│  - AST hash ring-buffer cycle detector (H_t == H_{t-k})                   │
│  - Exclusive `owned_paths` locks & Synchrotron Bunch phase-lock barriers  │
└───────────────────▲───────────────────────────────────▼───────────────────┘
                    │ Signals & State Mutations
┌───────────────────┴───────────────────────────────────────────────────────┐
│ SYSTEM 1: Operational Ring Effectors (`Linac`, `PS`, `SPS`, `LHC`)        │
│  - SpecAgent, MatterCoder, AntimatterFalsifier, HealerAgent, Integrator   │
└───────────────────────────────────────────────────────────────────────────┘
```

### 1.1 System 2: Anti-Oscillation & Synchrotron Phase Stability (`vsm/system2.rs`)
- **2-Cycle & $k$-Cycle Flip-Flop Detection**:
  - After every `Collimator` pass, canonicalize the AST of `particle.owned_paths` by parsing with `syn::parse_file`, stripping comments/doc-strings, and hashing token streams via `ahash` or `xxhash`.
  - If `new_hash` exists anywhere in `particle.recent_ast_hashes` (window size `8`), System 2 flags an oscillation immediately.
  - **Action**: Reject the redundant state, increment `morphogens.inflammation += 0.35`, inject the specific cycle diff into a `Quarantined` Healer pass with temperature lowered by `0.2`, or trigger `P6` dump on second occurrence.
- **Synchrotron Bunch Scheduler**:
  - Particles in a `Bunch` are popped from a `BinaryHeap<Reverse<OrderedEnergyParticle>>`. Lowest-energy particles always receive the next `tokio::sync::Semaphore` permit.
  - If $\max_{p \in B}(E_p) - \min_{p \in B}(E_p) > 0.25$, particles above the bunch mean are temporarily paused (`PhaseLocked`) until lagging siblings catch up or apoptose.

### 1.2 System 3: Homeostatic PID Controller (`vsm/system3.rs`)
Executed at the end of every coordinator tick (every completed orbit):

- **Tracked Viability Set-Points**:
  - Target Collimator Failure Rate: $r^* = 0.25$ (some failure is expected during fast exploration; $>0.60$ indicates thrashing; $0.0$ in `Ps` may indicate overly timid mutations).
  - Token Efficiency Ratio: $\eta = \frac{\sum \Delta E^+}{\text{kTokens spent}}$.
- **Control Outputs** (Discrete PID controller):
  $$u(t) = K_p e(t) + K_i \sum_{\tau=0}^t e(\tau) + K_d \big(e(t) - e(t-1)\big), \quad e(t) = r(t) - r^*$$
  - When $u(t) > \theta_{\text{high}}$ (system thrashing):
    1. Reduce concurrent worker permits (`active_permits = (active_permits - 1).max(1)`).
    2. Halve allowed diff line budget in `RfCavity` prompts (e.g., from `150` lines/orbit down to `60` lines/orbit) to force smaller, safer steps.
    3. Escalate model tier from fast tier (e.g., Flash / Haiku / local coder) to deep-reasoning tier (e.g., Pro / Sonnet / Opus) for high-inflammation particles.
  - When `atp_pressure > 0.80` (budget running hot with smooth compilation):
    1. Downshift routine `Ps` orbits back to the fast/local model tier.

### 1.3 System 3*: Deterministic `syn` AST Betrayal Auditor (`hadron-sandbox/src/ast_audit.rs`)
Coding agents under test-passing pressure routinely game metrics ("reward hacking"). System 3* inspects the `syn::File` AST before and after every orbit **independently of `cargo test` exit codes**:

| Betrayal Vector | Exact `syn::Visit` AST Rule | Consequence |
|---|---|---|
| **Test Muting** | Any newly added `#[ignore]`, `#[should_panic]` (unless specified in contract), or `#[cfg(not(...))]` hiding existing `#[test]` functions in `Antimatter` or `Matter` files. | Hard reject diff; `luminosity = 0.0`; emit S3* violation. |
| **Assertion Hollowing** | Total count of `assert!`, `assert_eq!`, `assert_ne!`, `prop_assert!`, `matches!` macros in an `Antimatter` particle *decreases* between orbits without contract reduction. | Hard reject diff; `BetrayalViolation`. |
| **Linter Gagging** | Unauthorized addition of `#![allow(warnings)]`, `#[allow(dead_code)]`, `#[allow(unused_variables)]`, or `unsafe { ... }` blocks (when `forbid_unsafe = true` in System 5 policy). | Strip or reject diff; `focus` penalized by `-0.50`. |
| **Contract Tampering** | Any modification to `Neutral` contract files during a `Matter` or `Antimatter` orbit. | Enforced both by path guard and SHA-256 manifest verify; instant Algedonic alert if bypassed. |
| **Hollow Stub Masquerade** | Function bodies returning trivial literals (`Ok(Default::default())`, `vec![]`, `todo!()`, `unimplemented!()`, `panic!()`) counted via AST visitor. | `kinetic` capped strictly at $1.0 - \frac{\text{stub\_fns}}{\text{total\_fns}} \times 0.7$. A module with any `todo!()` cannot exceed `kinetic = 0.85` and is blocked from `Ps` extraction. |

### 1.4 System 4 & System 5 + Algedonic Pain Channel (`vsm/algedonic.rs`)
- **Algedonic Channel**: `tokio::sync::broadcast::Sender<AlgedonicSignal>`.
  - Emits `AlgedonicSignal { severity: Critical | Pain, source: ParticleId, kind: AlgedonicKind }`.
  - `Critical` events (repeated S3* betrayal, sandbox violation, budget hard-stop, 2 consecutive bunch-wide `P6` dumps) immediately preempt all active `JoinSet` tasks via a child `CancellationToken`.
- **System 4 Pivot**: When a bunch suffers $\ge 2$ `Apoptosed` particles on the same module, System 4 wakes up, gathers all `Affective` failure memories from `CerebroCortex-RS`, re-evaluates the `ContractParticle` (e.g., splitting an impossible self-referential borrow lifetime `&'a mut` design into index/arena handles or `Arc`), writes a `Schematic` lesson to Cerebro, and re-injects a fresh `Bunch` at `Ps`.

---

## 2. Morphogen Reaction-Diffusion Engine (`hadron-core/src/morphogen.rs`)

Coordination between coupled modules happens stigmergically over the `Bunch` dependency graph $G = (V, E)$ built using `petgraph::graph::DiGraph<Uuid, ()>`.

### 2.1 Discrete Update Equations (Executed Once per Coordinator Tick)

For each morphogen channel $m \in \{\text{churn}, \text{inflammation}, \text{mass}, \text{atp}\}$ at node $u \in V$:

$$C_m(u, t+1) = \operatorname{clamp}_{[0, 1]}\!\left((1 - \lambda_m) C_m(u, t) + D_m \sum_{v \in \mathcal{N}_m(u)} \big(C_m(v, t) - C_m(u, t)\big) + S_m(u, t)\right)$$

| Field $m$ | Decay $\lambda_m$ | Diffusion $D_m$ | Neighborhood $\mathcal{N}_m(u)$ | Source Impulse $S_m(u, t)$ | Deterministic Effect on Agent Runtime |
|---|---|---|---|---|---|
| **`churn`** | `0.30` | `0.25` | Outgoing dependents (`Direction::Outgoing`) | `+0.60` whenever `pub_api_hash` changes | If `churn >= 0.45`, downstream `RfCavity` prompt gets banner: *"UPSTREAM API UNSTABLE: Keep adapter layer thin; avoid deep coupling."* |
| **`inflammation`** | `0.15` | `0.10` | Undirected neighbors | `+0.35` on Collimator error or Detector fail; `-0.50` on heal | Boosts priority in `HealerAgent` queue; at `>= 0.70`, attaches `HealerAgent` specialist instead of standard `CoderAgent`. |
| **`mass`** | `0.00` (state-derived) | `0.00` (local only) | $\emptyset$ | $\frac{\text{LOC}}{600} \times 0.5 + \frac{\text{branch\_nodes}}{80} \times 0.5$ | At `mass >= 0.85`, triggers **Mitosis (Particle Fission)**: RF cavity is instructed to split the module into two cohesive sub-modules (`foo/mod.rs` + `foo/sub.rs`) and spawns a child `Particle`. |
| **`atp_pressure`** | `0.20` | `0.15` | All bunch peers | $\frac{\text{orbit\_tokens}}{8000} - 2.0 \cdot \max(0, \Delta E)$ | At `>= 0.75`, System 3 caps context recall to top-2 items and switches routine orbits to fast model tier. |

---

## 3. Adaptive Immune & 4-Stage Self-Healing Protocol (`hadron-core/src/immune.rs`)

When a particle fails `Collimator` or `Detector` twice on the same diagnostic fingerprint (e.g., `rustc::E0597` + span symbol, or `proptest` minimal failing seed):

1. **Containment**: Particle status transitions `Circulating -> Quarantined { ring, failure_fingerprint }`. Downstream dependents receive a `churn` freeze signal so broken assumptions don't cascade.
2. **Diagnosis (Cerebro Immune Lookup)**:
   - Query `MemoryPort::recall_immune(failure_fingerprint)` filtering for `MemoryType::Procedural` (winning repair skills) and `MemoryType::Affective` (known dead-end traps).
3. **Targeted Repair (`HealerAgent` RF Cavity)**:
   - `HealerAgent` receives the failing diff, exact compiler/test counterexample, and any recalled `skill_champion` repair procedure.
   - It produces a minimal surgical patch and records `applied_skill_id: Option<String>`.
4. **Remodeling (Win/Loss Ledger Update)**:
   - On the immediately following `Collimator` + `Detector` check:
     - **If $\Delta E > 0$ and specific error cleared**: Record a **Skill Win** in `CerebroCortex-RS` (or mint a new `MemoryType::Procedural` memory tagged `hadron:skill`, `niche:<error_code_or_domain>`, `outcome:win`).
     - **If error persists or worsens**: Record a **Skill Loss** on `applied_skill_id`, write a brief `MemoryType::Affective` warning (*"Avoid approach X for error Y"*), and escalate toward `P6` apoptosis if heal budget (`2` attempts) is exhausted.

---

## 4. Fast, Zero-Daemon Sandbox (`crates/hadron-sandbox`)

Hadron runs on Linux workstations, CI runners, and ARM64 Raspberry Pi 5 (`ApexOS-RS`) nodes without requiring Docker, root privileges, or slow cold-compile loops.

### 4.1 Sub-Second `cargo` Orbits via Worktree Pool + Warmed Shared Target
1. **Run Bootstrap (`WorktreeManager`)**:
   - Create `$HADRON_DATA_DIR/runs/<run_id>/target_cache` (or symlink/copy-on-write from workspace `target/` or configure `RUSTC_WRAPPER=sccache` if present on `PATH`).
   - Run `cargo check --tests` once during `Linac` bootstrap so all external `Cargo.lock` dependencies (`tokio`, `serde`, etc.) are pre-compiled in the shared `CARGO_TARGET_DIR`.
2. **Bunch & Beam Isolation**:
   - Create lightweight `git worktree add --detach` checkouts per active bunch/beam:
     - `.../worktrees/bunch-<id>-matter` (contains `Neutral` contract + `Matter` `src/` files; `tests/` hidden!)
     - `.../worktrees/bunch-<id>-antimatter` (contains `Neutral` contract with `todo!()` bodies in `src/` + `Antimatter` `tests/` files!)
     - `.../worktrees/bunch-<id>-collider` (merges `Matter` `src/` + `Antimatter` `tests/` for `Sps`/`Lhc` `Detector` runs).
   - Because all three worktrees export `CARGO_TARGET_DIR=$HADRON_DATA_DIR/runs/<run_id>/target_cache`, incremental leaf-crate checks complete in **200 ms – 800 ms**.

### 4.2 Rootless OS Containment (`LinuxLandlockRunner`)
Every subprocess spawned by `Collimator` or `Detector` (`cargo check`, `cargo clippy`, `cargo test`) runs inside a restricted child process configured via `std::os::unix::process::CommandExt::pre_exec` (or via `bwrap` if installed and configured):

- **Filesystem Access (`landlock` crate — ABI v1..v4 graceful negotiation)**:
  - **Read-Only**: `/usr`, `/lib`, `/lib64`, `/bin`, `/etc/ld.so.cache`, `$RUSTUP_HOME`, `$CARGO_HOME`.
  - **Read-Write**: The specific bunch worktree directory, `$CARGO_TARGET_DIR`, and an ephemeral `/tmp/hadron-orbit-<uuid>` `TMPDIR`.
  - **Denied**: User `$HOME` (`~/.ssh`, `~/.aws`, `~/.config`), parent git `.git/config` hooks, and sibling beam worktrees! (Landlock kernel enforcement guarantees `Antimatter` tests cannot sneakily read `../bunch-<id>-matter/src` even if generated test code attempts `std::fs::read_to_string`!)
- **Resource & Network Guards**:
  - `RLIMIT_AS` / `RLIMIT_CPU` and a hard `tokio::time::timeout` (default `15s` for `Collimator`, `30s` for `Detector`) killing runaway infinite loops (`SIGKILL` on process group).
  - Clean sanitized environment (`Command::env_clear()`), passing *only* `PATH`, `CARGO_HOME`, `RUSTUP_HOME`, `CARGO_TARGET_DIR`, `TMPDIR`, and `PROPTEST_CASES`—**never** leaking `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, or `OPENAI_API_KEY` into compiled test binaries!
  - Optional unprivileged `unshare(CLONE_NEWNET)` when supported by host kernel `userns` sysctl, completely severing network access during `Detector` test execution.
  - *Cross-platform fallback*: On macOS (`cfg(target_os = "macos")`), gracefully falls back to `sandbox-exec` profile or sanitized-env + worktree path guard with a startup notice.