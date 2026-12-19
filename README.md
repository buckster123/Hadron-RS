<div align="center">

<h1>⚛️ Hadron-RS</h1>

<p><strong>Autonomous software engineering modeled as a cybernetic particle accelerator.</strong><br>
Deterministic Rust physics, counter-rotating <code>Matter × Antimatter</code> verification beams, Stafford Beer's Viable System Model (<code>VSM S1–S5</code>), and out-of-process cognitive memory via <a href="https://github.com/buckster123/CerebroCortex-RS">CerebroCortex-RS</a>.</p>

<p>
<img alt="license" src="https://img.shields.io/badge/license-MIT-blue">
<img alt="rust" src="https://img.shields.io/badge/rust-2024-orange?logo=rust&logoColor=white">
<img alt="ci" src="https://img.shields.io/github/actions/workflow/status/buckster123/Hadron-RS/ci.yml?label=ci">
<img alt="status" src="https://img.shields.io/badge/status-v0.2%20%C2%B7%20commissioning-brightgreen">
</p>

</div>

---

> [!NOTE]
> **Zero-LLM Control Physics:** Routing, compilation collimation (`P3`/`P7`), `syn` AST betrayal auditing (`S3*`), limit-cycle oscillation damping (`S2`), PID homeostasis (`S3`), `petgraph` morphogen reaction-diffusion, and `P6` Beam Dump apoptosis execute in **100% deterministic pure Rust**. Bounded LLM impulses fire strictly inside `P4` RF Cavities and rare System 4 architectural pivots.

## Why Hadron Exists

Conventional multi-agent coding frameworks suffer from tautological unit tests (where the test author reads the buggy implementation), metric gaming (`#[ignore]`, deleted assertions, `todo!()` stubs), infinite 2-cycle edit flip-flops, and runaway context bloat.

Hadron eliminates those failure modes structurally:

1. **Four Concentric Accelerator Rings (`Linac → PS → SPS → LHC`)**:
   - **`Linac`** expands intent into a compiled, acyclic `Neutral` `ContractParticle` (Rust traits, public structs, error enums, invariants).
   - **`Ps` (Proton Synchrotron)** splits execution into isolated counter-rotating **`Matter`** (`src/` implementations) and **`Antimatter`** (`tests/` adversarial unit + `proptest` falsifiers) beams.
   - **`Sps` (Super Proton Synchrotron)** phase-locks coupled module bunches and collides `Matter × Antimatter` inside a rootless `Landlock` sandbox.
   - **`Lhc` (Large Hadron Collider)** runs full-workspace stress checks, `S3*` AST betrayal audits, and a hard-gated coherence critic before extracting a clean git branch/patch.
2. **Three-Layer `Matter` / `Antimatter` Blindness**:
   - Enforced simultaneously across prompt assembly, separate git worktrees + Linux `Landlock` rules, and `CerebroCortex-RS` beam-isolated memory scopes.
3. **Three First-Class Execution Surfaces**:
   - `hadron` — Interactive & scriptable CLI (`setup`, `doctor`, `models`, `run`, `status`, `particles`, `inspect`, `recall`, `dream`).
   - `hadron-mcp` — Stdio JSON-RPC 2.0 MCP server (universal harness tool + zero-code `/etc/agentd/plugins.toml` drop-in for [`ApexOS-RS`](https://github.com/buckster123/ApexOS-RS)).
   - `hadron-acp` — Native **Agent Client Protocol (ACP)** stdio agent for Zed, JetBrains IDEs, and ACP-compliant editors.

## Workspace Layout

```text
Hadron-RS/
├── config/hadron.default.toml    # Ring gates, VSM S3 PID gains, Morphogen constants, model roles
├── crates/
│   ├── hadron-core/              # Rings, Octants, multiplicative EnergyVector, VSM S1-S5, Morphogens
│   ├── hadron-sandbox/           # Git worktrees, Cargo JSON Collimator, syn S3* auditor, Landlock runner
│   ├── hadron-cerebro/           # MemoryPort + McpStdioAdapter + HttpApiAdapter + InMemoryMockAdapter
│   ├── hadron-llm/               # Multi-provider RF Cavity client + live /models endpoint discovery
│   ├── hadron-cli/               # `hadron` CLI binary
│   ├── hadron-mcp/               # `hadron-mcp` MCP-over-stdio server
│   └── hadron-acp/               # `hadron-acp` ACP-over-stdio server
└── docs/                         # Architecture specifications, wire contracts, charter, invariant ledger
```

## Build & Verify

```sh
git clone https://github.com/buckster123/Hadron-RS
cd Hadron-RS
cargo test --workspace
cargo build --release --workspace
```

## Quick Start

```sh
# Check local Rust toolchain, Landlock ABI, CerebroCortex-RS companion, and configured LLM endpoints
./target/release/hadron doctor

# Discover live models dynamically from OpenAI-compat / Ollama / Anthropic / Gemini endpoints
./target/release/hadron models

# Accelerate a coding task through Linac -> PS -> SPS -> LHC
./target/release/hadron run "Build a thread-safe LRU + TTL cache crate" --repo /path/to/repo
```

## Documentation

| File | Contents |
|---|---|
| [`docs/CHARTER.md`](docs/CHARTER.md) | Binding architectural decisions `D1`–`D10`, scope fence, phase gates |
| [`docs/design.md`](docs/design.md) | Wire/API/schema contracts (`MemoryPort`, `/models`, MCP tools, ACP flow) |
| [`docs/HADRON-01-MASTER-ARCHITECTURE.md`](docs/HADRON-01-MASTER-ARCHITECTURE.md) | Master architecture, domain data structures, ring & octant pipeline |
| [`docs/HADRON-02-CYBERNETICS-AND-SANDBOX.md`](docs/HADRON-02-CYBERNETICS-AND-SANDBOX.md) | Stafford Beer VSM `S1–S5`, `S3*` AST audit, Morphogen math, Landlock sandbox |
| [`docs/HADRON-03-CEREBRO-AND-SURFACES.md`](docs/HADRON-03-CEREBRO-AND-SURFACES.md) | `CerebroCortex-RS` companion integration + CLI / MCP / ACP surfaces |
| [`docs/HADRON-04-BUILD-ROADMAP.md`](docs/HADRON-04-BUILD-ROADMAP.md) | Implementation roadmap & verification gates |
| [`BACKLOG.md`](BACKLOG.md) | Shipped slice ledger & commissioning status |

## License

MIT — see [LICENSE](LICENSE).
