# HADRON-06 — `ApexOS-RS` (`agentd`) Zero-Fork Integration & Shared-Brain Architecture

> **Status**: Verified against live `~/Projects/ApexOS-RS` (`agentd/crates/plugins/src/{config.rs,mcp.rs,plugin_env.rs}`) and `~/Projects/CerebroCortex-RS` (`crates/cerebro-api/src/main.rs`) for `v0.4-beta` (`D13`).

---

## 1. Runtime Topology on an `ApexOS-RS` Node

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ ApexOS-RS Host (Ubuntu Workstation or ARM64 Raspberry Pi 5)             │
│                                                                         │
│  ┌──────────────────────────┐       HTTP :8765 (Bearer CEREBRO_API_TOKEN)
│  │ agentd (:8787)           │─────────────────────────┐                 │
│  │  └─ McpClient (stdio)    │                         ▼                 │
│  │      ├─ hadron_start     │              ┌──────────────────────┐     │
│  │      ├─ hadron_poll      │              │ cerebro-api (:8765)  │     │
│  │      └─ hadron_abort     │              │  • Single BGE ONNX   │     │
│  └────────────┬─────────────┘              │    (~275 MB RSS)     │     │
│               │ stdin/stdout JSON-RPC 2.0  │  • SQLite WAL +      │     │
│               ▼                            │    PRAGMA data_ver   │     │
│  ┌──────────────────────────┐              └──────────▲───────────┘     │
│  │ hadron-mcp               │   CerebroMode::Auto     │                 │
│  │  • OrganismCoordinator   │───GET /health == 200────┘                 │
│  │  • Landlock Worktrees    │   (0 MB duplicate BGE RSS; auto-fallbacks │
│  │  • FlightRecorderSink    │    to cerebro-mcp stdio if :8765 down/401)│
│  └────────────┬─────────────┘                                           │
│               │ Dual-mirror sequenced JSONL (events.jsonl)              │
│               ▼                                                         │
│  <workspace>/.hadron/runs/<run_id>/events.jsonl ◀── `hadron top` HUD    │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## 2. Verified `/etc/agentd/plugins.toml` & `plugin_env.rs` Secret Boundary

Auditing `ApexOS-RS` `agentd/crates/plugins/src/config.rs` and `plugin_env.rs` surfaced two critical security invariants that `hadron-mcp` aligns with out of the box:

1. **`PluginConfig` Schema**: `agentd` parses `[[plugin]]` entries with `id`, `cmd`, `args`, `restart` (`"always" | "on-failure" | "never"`), `cwd`, `transport` (`"stdio"` default), and `[plugin.env]`.
2. **`plugin_env::NEVER` Denylist**: When spawning MCP plugin children, `agentd` executes `Command::env_clear()`, forwards a minimal `INHERIT` allowlist (`PATH`, `HOME`, `TMPDIR`, `RUST_LOG`, `AGENTD_WORKSPACE`, `AGENTD_GIT_ROOTS`, etc.), overlays `[plugin.env]`, and **unconditionally strips `NEVER` keys**:
   - `AGENTD_TOKEN`
   - `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`
   - `TELEGRAM_BOT_TOKEN`, `DISCORD_BOT_TOKEN`, `SLACK_BOT_TOKEN`

### How Hadron Crossing Works Cleanly (Zero Changes Needed in `ApexOS-RS`)

- **Isolated `0600` Hadron Env File (`HADRON_ENV_FILE`)**: `HadronConfig::load()` self-loads `KEY=VALUE` secrets from `HADRON_ENV_FILE` (defaulting to `~/.config/hadron/env`, falling back to `/etc/hadron/env`) *inside* `hadron-mcp` at startup, while `hadron-sandbox` runs `Command::env_clear()` before every `cargo check` / `clippy` / `test` subprocess. Thus RF Cavity LLM keys (`GEMINI_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`) never sit in `/etc/agentd/plugins.toml`, never enter `agentd`'s environment table, and never leak into sandboxed `Antimatter` test binaries.
- **`CEREBRO_API_TOKEN` vs. `AGENTD_TOKEN`**: `cerebro-api` (`crates/cerebro-api/src/main.rs`) resolves its bearer secret via `CEREBRO_API_TOKEN` first (falling back to `AGENTD_TOKEN`). Because `AGENTD_TOKEN` is stripped by `plugin_env::NEVER` while `CEREBRO_API_TOKEN` is permitted (or loaded from `/etc/hadron/env`), setting `CEREBRO_API_TOKEN` in `/etc/hadron/env` gives `hadron-mcp` authenticated access to `cerebro-api` without ever exposing `agentd`'s master `AGENTD_TOKEN`.

### Production `/etc/agentd/plugins.toml` Entry

```toml
[[plugin]]
id      = "hadron"
cmd     = "/usr/local/bin/hadron-mcp"
args    = []
restart = "always"

[plugin.env]
HADRON_CEREBRO_MODE    = "auto"
HADRON_CEREBRO_API_URL = "http://127.0.0.1:8765"
HADRON_ENV_FILE        = "/etc/hadron/env"
CEREBRO_DATA_DIR       = "/var/lib/agentd/cerebro"
FASTEMBED_CACHE_DIR    = "/var/lib/agentd/cerebro/models"
HADRON_CEREBRO_BIN     = "/usr/local/bin/cerebro-mcp"
HADRON_DATA_DIR        = "/var/lib/agentd/hadron"
RUST_LOG               = "warn"
```

And `/etc/hadron/env` (`chmod 0600`, owned by the `agentd` service user):

```dotenv
# RF Cavity provider key (never leaked to sandboxed cargo children)
GEMINI_API_KEY=...
# Shared cerebro-api bearer token (matches cerebro-api's CEREBRO_API_TOKEN / AGENTD_TOKEN)
CEREBRO_API_TOKEN=...
```

---

## 3. Zero-Duplicate-RAM Shared Brain (`CerebroMode::Auto`)

On 8 GB ARM64 `ApexOS-RS` nodes (Raspberry Pi 5) or busy dev workstations, loading two copies of `fastembed` BGE-small-en-v1.5 (`cerebro-api` + a separate `cerebro-mcp` child) burns ~275 MB of duplicate ONNX RSS.

`CerebroMode::Auto` (`cerebro.mode = "auto"`, default in `v0.4-beta`) resolves transport dynamically on first brain access (and in `hadron doctor`):

1. **Authenticated `GET {api_url}/health` Probe (`1500 ms` timeout)**:
   - Attaches `Authorization: Bearer <token>` if `CEREBRO_API_TOKEN` (or `cfg.cerebro.api_token_env`) is present.
   - Requires **HTTP `200 OK` AND JSON `{"status": "ok"}`**.
   - *Why `200 OK` is mandatory*: `cerebro-api` wraps `GET /health` inside its bearer-auth middleware. If `cerebro-api` is running on `:8765` with auth enabled and `CEREBRO_API_TOKEN` is unset or mismatched, `GET /health` returns `401 Unauthorized`. Treating `401` as "healthy" would bind a broken `HttpApiAdapter`.
2. **Primary Path (`HttpApiAdapter`)**:
   - When `/health` returns `200 OK`, `AutoMemoryAdapter` binds `HttpApiAdapter` against `127.0.0.1:8765` (**0 MB extra embedding RSS**).
   - `HttpApiAdapter::record_skill_outcome` performs a read-modify-write (`GET /memory/{id}?agent_id=hadron:healer` → preserve `"procedure"` & failure-fingerprint tags + update `outcome:win`/`skill_champion` or `outcome:loss` + adjust salience → `PUT /memory/{id}?agent_id=hadron:healer`) because `cerebro-api`'s `PUT /memory/{id}` replaces the full `tags` vector.
3. **Resilient Fallback (`McpStdioAdapter`)**:
   - When `:8765` is unreachable (`ECONNREFUSED`) or returns `401`/`5xx`, `AutoMemoryAdapter` logs a single structured diagnostic to `stderr` and spawns `McpStdioAdapter` (`cerebro-mcp` with `CEREBRO_DATA_DIR` and `FASTEMBED_CACHE_DIR`). SQLite WAL + `PRAGMA data_version` inside `CerebroCortex-RS` keeps concurrent readers/writers coherent.

---

## 4. Non-Blocking `agentd` Supervisor Lifecycle (`hadron_start` / `hadron_poll` / `hadron_abort`)

### Why Blocking `tools/call` Is Unsuitable for Daemon Supervisors

In `ApexOS-RS` `agentd/crates/plugins/src/mcp.rs`:
- Startup `initialize` + `tools/list` enforce `HANDSHAKE_TIMEOUT_SECS = 15` (`hadron-mcp` responds in `< 5 ms` because `AutoMemoryAdapter` probes lazily on first tool call, never blocking `initialize`).
- `McpClient` ignores JSON-RPC frames lacking an integer `id` (`notifications/progress` frames emitted during `hadron_accelerate(wait: true)` are invisible to `agentd`).
- Blocking an `agentd` worker turn for a 3–8 minute multi-ring `Linac -> LHC` acceleration starves supervisor heartbeat/cancellation loops and risks hitting tight `AGENTD_TOOL_RESULT_TIMEOUT_SECS` budgets.

### Three-Tool Non-Blocking Supervisor Protocol

1. **`hadron_start`** (`< 50 ms` return):
   - Arguments: `{ "task": string, "workspace_path": string, "target_ring"?: "linac"|"ps"|"sps"|"lhc", "apply_on_extract"?: bool, "mass_ceiling_loc"?: int }`
   - Pre-allocates `run_id`, initializes `<workspace>/.hadron/runs/<run_id>/events.jsonl` + `$HADRON_DATA_DIR/runs/<run_id>/state.json` (`status = "circulating"`), spawns `OrganismCoordinator::inject_and_run` on a background `tokio` task, and returns:
     ```json
     {
       "run_id": "f7b018c8-bc8c-43fc-8f02-92842860b407",
       "bunch_id": "f7b018c8-bc8c-43fc-8f02-92842860b407",
       "status": "circulating",
       "events_path": "/path/to/repo/.hadron/runs/f7b018c8-.../events.jsonl",
       "workspace_events_path": "/path/to/repo/.hadron/runs/f7b018c8-.../events.jsonl",
       "data_events_path": "/var/lib/agentd/hadron/runs/f7b018c8-.../events.jsonl"
     }
     ```
2. **`hadron_poll`** (`< 10 ms` cursor-based incremental fold):
   - Arguments: `{ "run_id": string, "since_seq"?: int, "max_events"?: int }` (also accepts `"bunch_id"` as alias for `"run_id"`).
   - Reads `events.jsonl` via `FlightTailReader`, folds the full stream into `hadron_core::hud::HudState` for live ring/particle/energy/`S3Homeostat` telemetry, and returns strictly new `FlightRecordEnvelope` entries where `seq > since_seq` (`next_seq = hud.last_seq`), plus the final `RunReport` / `extracted_diff` once `phase` reaches `"extracted"` or `"beam_dumped"`.
   - Meanwhile, a human operator on SSH can simultaneously run `hadron top --workspace /path/to/repo` to watch the exact same run live in 4-pane `ratatui`!
3. **`hadron_abort`** (Preemptive VSM System 5 Beam Dump):
   - Arguments: `{ "run_id": string, "note"?: string }` (also accepts `"bunch_id"` as alias).
   - Fires `AlgedonicChannel` (`CancellationToken::cancel()`), preempting in-flight RF Cavity HTTP requests or sandbox subprocesses immediately, cleaning up ephemeral git worktrees, updating `state.json` to `"aborted"`, appending `RunCompleted { extracted: false }` to `events.jsonl`, and recording a shared `Episodic` abort trace (`tags: ["hadron:abort", "hadron:p6_dump"]`) in `CerebroCortex-RS`.
