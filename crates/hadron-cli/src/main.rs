mod bench_cmd;
mod digest_cmd;
mod distill_cmd;
mod distill_grade;
mod leaderboard_cmd;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use hadron_cerebro::{
    CerebroProbeResult, build_memory_adapter, discover_cerebro_binary, install_cerebro_from_git,
    probe_auto_transport, verify_cerebro_roundtrip,
};
use hadron_core::config::{default_user_config_path, default_user_env_path};
use hadron_core::{
    BroadcastEventBus, ElementTier, EventSink, FlightTailReader, HadronConfig, HadronEvent,
    HudState, LandlockStatus, LlmPort, MemoryScope, OrganismCoordinator, ProviderKind, RecallQuery,
    RingKind, RunRequest, SandboxPort, build_run_dossier, list_run_snapshots, load_run_snapshot,
    reachable_reaction_pools, resolve_and_validate_multi_pool_reaction_plan,
    resolve_flight_jsonl_path, save_run_snapshot,
};
use hadron_llm::MultiProviderLlmClient;
use hadron_sandbox::LocalSandboxAdapter;
use hadron_tui::{
    HudModeKind, HudViewState, ReplayUiInfo, render_hud_snapshot_string, run_inline_tui,
    run_static_snapshot_tui, run_top_attach_following, run_top_replay,
};
use owo_colors::OwoColorize;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::process::Command;
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(
    name = "hadron",
    version,
    about = "Hadron-RS — Autonomous Cybernetic Particle Accelerator (Linac -> PS -> SPS -> LHC)"
)]
struct Cli {
    /// Optional explicit path to `hadron.toml`
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliRing {
    Linac,
    Ps,
    Sps,
    Lhc,
}

impl From<CliRing> for RingKind {
    fn from(v: CliRing) -> Self {
        match v {
            CliRing::Linac => RingKind::Linac,
            CliRing::Ps => RingKind::Ps,
            CliRing::Sps => RingKind::Sps,
            CliRing::Lhc => RingKind::Lhc,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliProvider {
    OpenaiCompat,
    Anthropic,
    Gemini,
}

impl From<CliProvider> for ProviderKind {
    fn from(v: CliProvider) -> Self {
        match v {
            CliProvider::OpenaiCompat => ProviderKind::OpenAiCompat,
            CliProvider::Anthropic => ProviderKind::Anthropic,
            CliProvider::Gemini => ProviderKind::Gemini,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliWavefrontMode {
    Single,
    Auto,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Discover or install `cerebro-mcp`, initialize user config, and verify live roundtrip
    Setup {
        #[arg(long)]
        install_cerebro: bool,
    },
    /// Verify rustc, clippy, git worktrees, Landlock ABI, Cerebro companion, and LLM settings
    Doctor,
    /// Query live `/models` endpoints dynamically and show configured role bindings
    Models {
        #[arg(long, value_enum)]
        provider: Option<CliProvider>,
        #[arg(long)]
        base_url: Option<String>,
    },
    /// Accelerate a coding task through Linac -> PS -> SPS -> LHC
    Run {
        task: String,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Optional target Cargo `[package]` name inside a multi-crate workspace (`D16` RFQ mode)
        #[arg(short = 'p', long = "package")]
        package: Option<String>,
        /// Comma-separated or repeatable multi-crate target packages (`--packages hadron-core,hadron-cli` — `D19`)
        #[arg(long = "packages", value_delimiter = ',')]
        packages: Vec<String>,
        /// Multi-crate wavefront planner mode (`single` or `auto` — `D19`)
        #[arg(long = "wavefront", value_enum, default_value = "single")]
        wavefront: CliWavefrontMode,
        /// Optional existing focus file(s) (`--focus src/foo.rs`) to hydrate for `Linac` `SpecArchitect` (`D16`)
        #[arg(long = "focus")]
        focus: Vec<PathBuf>,
        /// Nucleosynthesis reaction preset (`triple_alpha`, `dory_local`, `oxygen`, `cno_cycle`, `magnesium`, `heavy_ion`, `argon_forge` — `D18`/`D25.1`)
        #[arg(long = "reaction")]
        reaction: Option<String>,
        /// Optional `default_model` override for `triple_alpha` / `Helium` ground state
        #[arg(long = "model")]
        model: Option<String>,
        #[arg(long, value_enum, default_value = "lhc")]
        target_ring: CliRing,
        #[arg(long)]
        apply: bool,
        #[arg(long)]
        max_budget_usd: Option<f32>,
        /// Optional single-file LOC ceiling before Stage-1 Subtree Cytokinesis unlocks (`mass >= 0.85`)
        #[arg(long)]
        mass_ceiling_loc: Option<usize>,
        /// Launch the 4-pane Ratatui Synchrotron HUD inline during execution
        #[arg(long)]
        tui: bool,
        /// When `--tui` is set, automatically exit the HUD as soon as extraction/dump finishes
        #[arg(long)]
        auto_exit_tui: bool,
        /// Opt-in `D25` RLVR trajectory & `RolloutBundle` harvesting (`--harvest` or `--harvest <dir>`)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        harvest: Option<String>,
    },
    /// Attach out-of-process to the live 4-pane Ratatui Synchrotron HUD or replay a recorded flight
    Top {
        /// Optional workspace path whose `.hadron/runs/` flight recorder should be attached
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Deterministically replay a recorded run ID (full or prefix) or `events.jsonl` path
        #[arg(long)]
        replay: Option<String>,
        /// Initial replay speed multiplier (`1`..`64`)
        #[arg(long, default_value_t = 4)]
        speed: u32,
        /// Render a single headless 4-pane HUD frame to stdout and exit (no raw TTY required)
        #[arg(long)]
        dump_frame: bool,
        #[arg(long, default_value_t = 132)]
        width: u16,
        #[arg(long, default_value_t = 36)]
        height: u16,
    },
    /// Resume a previously persisted run toward its target ring
    Resume { run_id: Uuid },
    /// Show ring occupancy, EnergyVector bars, Morphogen heat, and VSM S3 PID state
    Status {
        #[arg(long)]
        run: Option<Uuid>,
    },
    /// List Neutral, Matter, and Antimatter particles for a run
    Particles {
        #[arg(long)]
        run: Option<Uuid>,
    },
    /// Inspect AST hash history, active diagnostics, and orbit snapshots of a particle
    Inspect { particle_id: Uuid },
    /// Trigger System 5 manual Algedonic halt on a run snapshot
    Abort {
        run_id: Uuid,
        #[arg(long)]
        note: Option<String>,
    },
    /// Query Hadron memories from CerebroCortex-RS
    Recall {
        query: String,
        #[arg(long, default_value_t = 5)]
        limit: usize,
    },
    /// Trigger CerebroCortex-RS dream consolidation cycle
    Dream {
        #[arg(long)]
        agent_id: Option<String>,
    },
    /// Render a deterministic Markdown or JSON Run Dossier (or A/B Run Comparison) folded from recorded `events.jsonl`
    Dossier {
        /// Optional workspace path whose `.hadron/runs/` flight recorder should be read
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Optional candidate run ID (full or prefix) or `events.jsonl` path (defaults to latest run)
        #[arg(long)]
        run: Option<String>,
        /// Optional baseline run ID (full or prefix) or `events.jsonl` path for A/B `RunComparison`
        #[arg(long)]
        compare: Option<String>,
        /// Emit pretty-printed JSON instead of Markdown
        #[arg(long)]
        json: bool,
    },
    /// Render a deterministic multi-run leaderboard across recorded flight logs
    Leaderboard {
        /// Optional workspace path whose `.hadron/runs/` flight logs should be included
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Optional top-N row truncation limit
        #[arg(long)]
        limit: Option<usize>,
        /// Emit pretty-printed JSON instead of Markdown
        #[arg(long)]
        json: bool,
    },
    /// Render a deterministic multi-run fleet and isotope digest across recorded flight logs
    Digest {
        /// Optional workspace path whose `.hadron/runs/` flight logs should be included
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Emit pretty-printed JSON instead of Markdown
        #[arg(long)]
        json: bool,
    },
    /// Execute a reproducible multi-cell reaction & hybrid-routing benchmark matrix (`D22`)
    Bench {
        /// Path to the benchmark suite TOML manifest (`<suite>.toml`)
        suite: PathBuf,
        /// Output directory for `BENCHMARK-REPORT.md`, `benchmark.json`, `benchmark.csv`, and archived trials
        #[arg(long)]
        out_dir: Option<PathBuf>,
        /// Validate the suite manifest and print the expanded trial plan without executing LLM impulses
        #[arg(long)]
        dry_run: bool,
        /// Emit pretty-printed JSON to stdout instead of Markdown
        #[arg(long)]
        json: bool,
        /// Opt-in `D25` RLVR trajectory & `RolloutBundle` harvesting across all benchmark trials (`--harvest` or `--harvest <dir>`)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        harvest: Option<String>,
    },
    /// Export harvested RLVR trajectories (`sft-direct`, `sft-repair`, `dpo`, `grpo`) or inspect vault stats (`D25`)
    Distill {
        #[command(subcommand)]
        subcommand: distill_cmd::DistillCommands,
    },
    /// Launch the 3D WebGPU/WebGL2 Synchrotron Collider Observatory (`127.0.0.1:7520`) or export headless `.svg`/`.png` frames (`D20`)
    #[cfg(feature = "viz")]
    Viz {
        /// Optional workspace path whose `.hadron/runs/` flight logs should be observed
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Optional run ID (full or prefix), `"latest"`, or `events.jsonl` path
        #[arg(long)]
        run: Option<String>,
        /// Optional sequence ceiling (`seq <= N`) for headless frame export
        #[arg(long)]
        seq: Option<u64>,
        /// Optional orbital timestamp (`elapsed_ms`) for headless frame export
        #[arg(long)]
        elapsed_ms: Option<u64>,
        /// Export a deterministic dark-space `.svg` collider frame and exit without starting the HTTP server
        #[arg(long)]
        dump_svg: Option<PathBuf>,
        /// Export a deterministic pure-Rust `resvg` `.png` collider frame and exit without starting the HTTP server
        #[arg(long)]
        dump_png: Option<PathBuf>,
        /// Bind address for the Observatory HTTP + live SSE server (default `127.0.0.1:7520`)
        #[arg(long, default_value = hadron_viz::DEFAULT_VIZ_BIND)]
        bind: String,
        /// Optional bearer token required on `/api/*` and `/frame*` (recommended for non-loopback LAN binds)
        #[arg(long)]
        token: Option<String>,
        /// Open the Observatory URL in the system browser after binding
        #[arg(long)]
        open: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let mut cfg = HadronConfig::load(cli.config.as_deref())?;

    match cli.command {
        Commands::Setup { install_cerebro } => cmd_setup(&cfg, install_cerebro).await,
        Commands::Doctor => cmd_doctor(&cfg).await,
        Commands::Models { provider, base_url } => {
            if let Some(p) = provider {
                cfg.llm.provider = p.into();
            }
            if let Some(u) = base_url {
                cfg.llm.base_url = u;
            }
            cmd_models(&cfg).await
        }
        Commands::Run {
            task,
            repo,
            package,
            packages,
            wavefront,
            focus,
            reaction,
            model,
            target_ring,
            apply,
            max_budget_usd,
            mass_ceiling_loc,
            tui,
            auto_exit_tui,
            harvest,
        } => {
            if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
                cfg.llm.default_model = m;
            }
            if let Some(b) = max_budget_usd {
                cfg.max_budget_usd = b;
            }
            if let Some(loc) = mass_ceiling_loc {
                cfg.morphogens.mass_ceiling_loc = loc.max(20);
            }
            apply_cli_harvest_flag(&mut cfg, harvest);
            cmd_run(
                cfg,
                task,
                repo,
                package,
                packages,
                wavefront == CliWavefrontMode::Auto,
                focus,
                reaction,
                target_ring.into(),
                apply,
                tui,
                auto_exit_tui,
            )
            .await
        }
        Commands::Top {
            workspace,
            replay,
            speed,
            dump_frame,
            width,
            height,
        } => cmd_top(&cfg, workspace, replay, speed, dump_frame, width, height).await,
        Commands::Resume { run_id } => {
            let snap = load_run_snapshot(&cfg.data_dir, run_id)?;
            println!(
                "{} Resuming run {} (`{}`)",
                "⚛".cyan().bold(),
                run_id,
                snap.task
            );
            cmd_run(
                cfg,
                snap.task,
                snap.workspace_path,
                None,
                Vec::new(),
                false,
                Vec::new(),
                snap.reaction,
                snap.target_ring,
                false,
                false,
                false,
            )
            .await
        }
        Commands::Status { run } => cmd_status(&cfg, run),
        Commands::Particles { run } => cmd_particles(&cfg, run),
        Commands::Inspect { particle_id } => cmd_inspect(&cfg, particle_id),
        Commands::Abort { run_id, note } => cmd_abort(&cfg, run_id, note),
        Commands::Recall { query, limit } => cmd_recall(&cfg, &query, limit).await,
        Commands::Dream { agent_id } => cmd_dream(&cfg, agent_id.as_deref()).await,
        Commands::Dossier {
            workspace,
            run,
            compare,
            json,
        } => cmd_dossier(&cfg, workspace, run.as_deref(), compare.as_deref(), json),
        Commands::Leaderboard {
            workspace,
            limit,
            json,
        } => leaderboard_cmd::cmd_leaderboard(&cfg, workspace, limit, json),
        Commands::Digest { workspace, json } => digest_cmd::cmd_digest(&cfg, workspace, json),
        Commands::Bench {
            suite,
            out_dir,
            dry_run,
            json,
            harvest,
        } => {
            apply_cli_harvest_flag(&mut cfg, harvest);
            bench_cmd::cmd_bench(&cfg, suite, out_dir, dry_run, json).await
        }
        Commands::Distill { subcommand } => distill_cmd::cmd_distill(&cfg, subcommand).await,
        #[cfg(feature = "viz")]
        Commands::Viz {
            workspace,
            run,
            seq,
            elapsed_ms,
            dump_svg,
            dump_png,
            bind,
            token,
            open,
        } => {
            cmd_viz(
                &cfg, workspace, run, seq, elapsed_ms, dump_svg, dump_png, &bind, token, open,
            )
            .await
        }
    }
}

fn apply_cli_harvest_flag(cfg: &mut HadronConfig, harvest: Option<String>) {
    if let Some(raw) = harvest {
        cfg.distill.enabled = true;
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
            cfg.distill.harvest_dir = Some(hadron_core::config::expand_tilde(
                std::path::Path::new(trimmed),
            ));
        }
    }
}

async fn cmd_setup(cfg: &HadronConfig, install_cerebro: bool) -> Result<()> {
    println!("{}", "⚛ Hadron-RS Companion Setup".cyan().bold());
    let bin = match discover_cerebro_binary(cfg.cerebro.binary_path.as_deref()) {
        Some(found) => {
            println!("  {} cerebro-mcp found at {}", "✓".green(), found.display());
            found
        }
        None if install_cerebro => {
            println!("  {} Installing cerebro-mcp from GitHub...", "→".yellow());
            let installed = install_cerebro_from_git().await?;
            println!(
                "  {} Installed cerebro-mcp at {}",
                "✓".green(),
                installed.display()
            );
            installed
        }
        None => {
            bail!(
                "cerebro-mcp not found on PATH. Re-run `hadron setup --install-cerebro` or set HADRON_CEREBRO_BIN."
            );
        }
    };

    let cerebro_dir = cfg.effective_cerebro_data_dir();
    std::fs::create_dir_all(&cerebro_dir)?;
    let tools = verify_cerebro_roundtrip(&bin, &cerebro_dir).await?;
    println!(
        "  {} Verified live cerebro-mcp roundtrip ({} tools advertised, data_dir: {})",
        "✓".green(),
        tools.len(),
        cerebro_dir.display()
    );

    let user_cfg_path = default_user_config_path();
    if !user_cfg_path.exists() {
        if let Some(parent) = user_cfg_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(
            &user_cfg_path,
            include_str!("../../../config/hadron.default.toml"),
        )?;
        println!(
            "  {} Wrote default config to {}",
            "✓".green(),
            user_cfg_path.display()
        );
    } else {
        println!(
            "  {} Existing config preserved at {}",
            "•".blue(),
            user_cfg_path.display()
        );
    }
    Ok(())
}

async fn cmd_doctor(cfg: &HadronConfig) -> Result<()> {
    println!(
        "{} (v{})",
        "⚛ Hadron-RS System Doctor".cyan().bold(),
        env!("CARGO_PKG_VERSION")
    );

    for (label, prog, args) in [
        ("rustc", "rustc", &["--version"][..]),
        ("clippy", "cargo", &["clippy", "--version"][..]),
        ("git", "git", &["--version"][..]),
    ] {
        match Command::new(prog).args(args).output().await {
            Ok(out) if out.status.success() => {
                let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
                println!("  {} {:<14} {}", "✓".green(), label, ver);
            }
            _ => println!("  {} {:<14} MISSING", "✗".red(), label),
        }
    }

    let sandbox = LocalSandboxAdapter::new(
        cfg.data_dir.clone(),
        cfg.sandbox.clone(),
        cfg.vsm.forbid_unsafe,
    )
    .with_ts_any_policy(cfg.vsm.forbid_ts_any);
    match sandbox.landlock_status() {
        LandlockStatus::Enforced { abi_version } => println!(
            "  {} {:<14} Enforced (Linux Landlock ABI v{})",
            "✓".green(),
            "sandbox",
            abi_version
        ),
        LandlockStatus::DisabledByConfig => {
            println!("  {} {:<14} Disabled by config", "!".yellow(), "sandbox")
        }
        LandlockStatus::Unsupported { reason } => println!(
            "  {} {:<14} Fallback env_clear mode ({})",
            "!".yellow(),
            "sandbox",
            reason
        ),
    }

    match cfg.cerebro.mode {
        hadron_core::CerebroMode::Auto => match probe_auto_transport(cfg).await {
            CerebroProbeResult::SharedHttp { api_url } => println!(
                "  {} {:<14} mode=auto -> shared HttpApiAdapter @ {} (0 MB extra BGE RSS)",
                "✓".green(),
                "cerebro-mode",
                api_url
            ),
            CerebroProbeResult::FallbackMcpStdio {
                reason,
                binary_path,
            } => println!(
                "  {} {:<14} mode=auto -> fallback McpStdioAdapter ({}) [{} {}]",
                "✓".green(),
                "cerebro-mode",
                binary_path.display(),
                cfg.cerebro.api_url,
                reason
            ),
            CerebroProbeResult::MissingFallbackBinary { http_reason } => println!(
                "  {} {:<14} mode=auto -> UNAVAILABLE ({} {}, cerebro-mcp missing)",
                "✗".red(),
                "cerebro-mode",
                cfg.cerebro.api_url,
                http_reason
            ),
        },
        other => println!(
            "  {} {:<14} mode={} (api_url={})",
            "•".cyan(),
            "cerebro-mode",
            other.as_str(),
            cfg.cerebro.api_url
        ),
    }

    match discover_cerebro_binary(cfg.cerebro.binary_path.as_deref()) {
        Some(bin) => {
            let cerebro_dir = cfg.effective_cerebro_data_dir();
            match hadron_cerebro::probe_cerebro_doctor(&bin, &cerebro_dir).await {
                Ok(probe) => {
                    println!(
                        "  {} {:<14} {} ({} MCP tools live | JEPA={} | D17-topology={})",
                        "✓".green(),
                        "cerebro-mcp",
                        bin.display(),
                        probe.tool_names.len(),
                        if probe.jepa_enabled { "on" } else { "off" },
                        if probe.topology_enabled { "on" } else { "off" }
                    );
                    let infer_note = if probe.infer_models_cached.is_empty() {
                        "pure-Rust SIMD ready (models download on first embed)".to_string()
                    } else {
                        format!(
                            "pure-Rust .safetensors cached [{}]",
                            probe.infer_models_cached.join(", ")
                        )
                    };
                    println!("  {} {:<14} {}", "✓".green(), "cerebro-infer", infer_note);
                }
                Err(e) => println!(
                    "  {} {:<14} {} (handshake error: {})",
                    "!".yellow(),
                    "cerebro-mcp",
                    bin.display(),
                    e
                ),
            }
        }
        None => println!(
            "  {} {:<14} not found (run `hadron setup --install-cerebro`)",
            "!".yellow(),
            "cerebro-mcp"
        ),
    }

    // Secrets hygiene: NEVER print API key values — report presence, byte length, and env file source!
    let env_file = default_user_env_path();
    let env_file_note = if env_file.is_file() {
        format!(" (env file: {})", env_file.display())
    } else {
        String::new()
    };
    let key_status = match std::env::var(&cfg.llm.api_key_env) {
        Ok(val) if !val.trim().is_empty() => {
            format!("SET ({} chars){}", val.trim().len(), env_file_note)
        }
        _ => "UNSET (loopback/local endpoints still usable)".to_string(),
    };
    println!(
        "  {} {:<14} provider={} base_url={} locality={} model={} reaction={} {}=[{}]",
        "•".cyan(),
        "rf-cavity",
        cfg.llm.provider.as_str(),
        cfg.llm.base_url,
        cfg.llm.default_pool_config().effective_locality().as_str(),
        cfg.llm.default_model,
        cfg.topology.default_reaction,
        cfg.llm.api_key_env,
        key_status
    );
    if cfg.distill.enabled {
        let dir_note = cfg
            .distill
            .harvest_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<workspace>/.hadron/runs/<run_id>/harvest".to_string());
        println!(
            "  {} {:<14} ENABLED -> {} (envelope={} bundles={})",
            "✓".green(),
            "distill-rlvr",
            dir_note,
            cfg.distill.default_envelope.as_str(),
            cfg.distill.export_bundles
        );
    } else {
        println!(
            "  {} {:<14} off (opt-in via `--harvest [<dir>]` or `[distill] enabled = true`)",
            "•".cyan(),
            "distill-rlvr"
        );
    }
    for (pool_name, pool_cfg) in &cfg.llm.pools {
        let pool_key_label = pool_cfg
            .api_key_env
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("<none>");
        let pool_key_status = match pool_cfg
            .api_key_env
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|k| std::env::var(k).ok())
        {
            Some(val) if !val.trim().is_empty() => {
                format!("SET ({} chars){}", val.trim().len(), env_file_note)
            }
            _ => "UNSET (optional on local/loopback)".to_string(),
        };
        let cap_label = pool_cfg
            .max_concurrent
            .map(|c| c.to_string())
            .unwrap_or_else(|| "unbounded".to_string());
        println!(
            "  {} {:<14} name={} provider={} base_url={} locality={} max_concurrent={} {}=[{}]",
            "•".cyan(),
            "rf-pool",
            pool_name,
            pool_cfg.provider.as_str(),
            pool_cfg.base_url,
            pool_cfg.effective_locality().as_str(),
            cap_label,
            pool_key_label,
            pool_key_status
        );
    }

    println!("\n  {}", "Polyglot Toolchains (D23):".cyan().bold());
    let cwd = std::env::current_dir().ok();
    for row in hadron_sandbox::probe_polyglot_toolchains(cwd.as_deref()).await {
        let icon = if row.ast_ready && row.runtime_ready {
            "✓".green().to_string()
        } else if row.runtime_ready || row.ast_ready {
            "•".cyan().to_string()
        } else {
            "-".yellow().to_string()
        };
        println!(
            "  {} {:<14} AST: {:<43} | Runtime: {}",
            icon,
            format!("{} ({})", row.language.as_str(), row.language.short_badge()),
            row.ast_status,
            row.runtime_status
        );
    }
    Ok(())
}

async fn cmd_models(cfg: &HadronConfig) -> Result<()> {
    println!(
        "{} ({} @ {})",
        "⚛ Live /models Discovery".cyan().bold(),
        cfg.llm.provider.as_str(),
        cfg.llm.base_url
    );
    println!(
        "  Role bindings: default=`{}` reaction=`{}` coulomb_escalation={} allow_tier_downshift={}",
        cfg.llm.default_model,
        cfg.topology.default_reaction,
        cfg.topology.allow_coulomb_escalation,
        cfg.llm.allow_tier_downshift
    );

    let client = MultiProviderLlmClient::new(cfg.llm.clone())?;
    let mut pools_to_query = reachable_reaction_pools(&cfg.llm, &cfg.topology, None)
        .unwrap_or_else(|_| std::collections::BTreeSet::from([None]));
    pools_to_query.insert(None);
    for name in cfg.llm.pools.keys() {
        pools_to_query.insert(Some(name.clone()));
    }

    let mut by_pool = std::collections::BTreeMap::new();
    for pool_opt in &pools_to_query {
        match client.list_pool_models(pool_opt.as_deref()).await {
            Ok(list) => {
                by_pool.insert(pool_opt.clone(), list);
            }
            Err(e) if pool_opt.is_none() => return Err(e.into()),
            Err(e) => {
                println!(
                    "  {} pool `{}` discovery warning: {}",
                    "!".yellow(),
                    pool_opt.as_deref().unwrap_or("default"),
                    e
                );
            }
        }
    }

    let models = by_pool.get(&None).cloned().unwrap_or_default();
    if let Ok(plan) =
        resolve_and_validate_multi_pool_reaction_plan(&cfg.llm, &cfg.topology, None, &by_pool)
    {
        let bindings: Vec<String> = ElementTier::ALL
            .into_iter()
            .filter_map(|t| {
                plan.tier_bindings.get(&t).map(|b| {
                    let pool_tag = b
                        .pool_name
                        .as_deref()
                        .map(|p| format!("@{p}:{}", b.locality.as_str()))
                        .unwrap_or_else(|| format!("@default:{}", b.locality.as_str()));
                    format!(
                        "{}(Z={})=`{}`{}",
                        t.symbol(),
                        t.atomic_number(),
                        b.model_id,
                        pool_tag
                    )
                })
            })
            .collect();
        println!(
            "  Active reaction `{}` ({}): {}",
            plan.topology.name,
            plan.topology.formula,
            bindings.join(", ")
        );
    }
    println!("  Discovered {} models:", models.len());
    for m in models.iter().take(50) {
        let active_marker = if m.id == cfg.llm.default_model {
            " [ACTIVE DEFAULT]".green().bold().to_string()
        } else {
            String::new()
        };
        let label = m
            .display_name
            .as_deref()
            .map(|d| format!(" ({d})"))
            .unwrap_or_default();
        println!("    - {}{}{}", m.id, label, active_marker);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn cmd_run(
    cfg: HadronConfig,
    task: String,
    repo: PathBuf,
    target_package: Option<String>,
    target_packages: Vec<String>,
    wavefront_auto: bool,
    focus_paths: Vec<PathBuf>,
    reaction: Option<String>,
    target_ring: RingKind,
    apply: bool,
    use_tui: bool,
    auto_exit_tui: bool,
) -> Result<()> {
    let workspace_path = std::fs::canonicalize(&repo)
        .with_context(|| format!("failed resolving repo path '{}'", repo.display()))?;

    let memory = build_memory_adapter(&cfg)?;
    let sandbox = Arc::new(
        LocalSandboxAdapter::new(
            cfg.data_dir.clone(),
            cfg.sandbox.clone(),
            cfg.vsm.forbid_unsafe,
        )
        .with_ts_any_policy(cfg.vsm.forbid_ts_any),
    );
    let llm = Arc::new(MultiProviderLlmClient::new(cfg.llm.clone())?);
    let bus = Arc::new(BroadcastEventBus::default());

    if use_tui {
        let coord = Arc::new(OrganismCoordinator::new(cfg, memory, sandbox, llm, bus));
        let report = run_inline_tui(
            coord,
            RunRequest {
                run_id: None,
                task,
                workspace_path,
                target_ring,
                apply_on_extract: apply,
                target_package,
                target_packages,
                wavefront_auto,
                focus_paths,
                reaction,
            },
            auto_exit_tui,
        )
        .await?;
        println!(
            "{} Run {} finished (extracted={}, orbits={}, tokens={})",
            "⚛".cyan().bold(),
            report.run_id,
            report.extracted,
            report.total_orbits,
            report.total_tokens_used
        );
        return Ok(());
    }

    let mut rx = bus.subscribe();

    let telemetry_handle = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            match ev {
                HadronEvent::RunStarted {
                    run_id,
                    target_ring,
                    ..
                } => {
                    println!(
                        "{} Run {} injected -> target ring `{}`",
                        "⚛".cyan().bold(),
                        run_id,
                        target_ring.as_str()
                    );
                }
                HadronEvent::RingTransition { from, to, .. } => {
                    println!(
                        "  {} Ring transition: {} -> {}",
                        "⇒".green().bold(),
                        from.as_str().to_uppercase(),
                        to.as_str().to_uppercase()
                    );
                }
                HadronEvent::OrbitCompleted {
                    module_name,
                    polarity,
                    ring,
                    orbit,
                    energy,
                    composite,
                    morphogens,
                    ..
                } => {
                    println!(
                        "  [{} · {} · orbit {}] `{}` E_comp={:.2} (K={:.2} F={:.2} L={:.2} C={:.2}) morph(churn={:.2} inflam={:.2} mass={:.2})",
                        ring.as_str(),
                        polarity.as_str(),
                        orbit,
                        module_name,
                        composite,
                        energy.kinetic,
                        energy.focus,
                        energy.luminosity,
                        energy.coherence,
                        morphogens.churn,
                        morphogens.inflammation,
                        morphogens.mass
                    );
                }
                HadronEvent::ParticleQuarantined {
                    particle_id,
                    fingerprint,
                    ..
                } => {
                    println!(
                        "  {} Quarantine engaged on {}: `{}`",
                        "⚕".yellow().bold(),
                        particle_id,
                        fingerprint
                    );
                }
                HadronEvent::ParticleFission {
                    parent_id,
                    mass,
                    unlocked_subtree,
                    max_file_loc,
                    ..
                } => {
                    if let Some(sub) = unlocked_subtree {
                        println!(
                            "  {} Stage-1 Cytokinesis unlocked `{}` on {} (mass={:.2}, max_file_loc={})",
                            "✂".magenta().bold(),
                            sub,
                            parent_id,
                            mass,
                            max_file_loc
                        );
                    } else {
                        println!(
                            "  {} Mitosis requested on {} (mass={:.2}, max_file_loc={})",
                            "✂".magenta().bold(),
                            parent_id,
                            mass,
                            max_file_loc
                        );
                    }
                }
                HadronEvent::S3HomeostatWave {
                    ring,
                    wave,
                    u_output,
                    ema_failure,
                    active_permits,
                    diff_line_cap,
                    consecutive_green_waves,
                    ..
                } => {
                    println!(
                        "  {} [{} · s3 · wave {}] u={:+.3} ema_fail={:.3} permits={} diff_cap={} green_waves={}",
                        "⚙".blue().bold(),
                        ring.as_str(),
                        wave,
                        u_output,
                        ema_failure,
                        active_permits,
                        diff_line_cap,
                        consecutive_green_waves
                    );
                }
                HadronEvent::AlgedonicAlert {
                    severity, message, ..
                } => {
                    println!(
                        "  {} [ALGEDONIC {}] {}",
                        "!".red().bold(),
                        severity,
                        message
                    );
                }
                HadronEvent::RunCompleted {
                    extracted,
                    total_orbits,
                    total_tokens,
                    ..
                } => {
                    println!(
                        "{} Run finished (extracted={}, orbits={}, tokens={})",
                        "⚛".cyan().bold(),
                        extracted,
                        total_orbits,
                        total_tokens
                    );
                    break;
                }
                HadronEvent::CoulombBarrierIgnited {
                    module_name,
                    ring,
                    from_tier,
                    to_tier,
                    model_id,
                    trigger,
                    ..
                } => {
                    println!(
                        "  {} [{}] Coulomb tunneling `{}`: {} -> {} (`{}`) — {}",
                        "⚡".yellow().bold(),
                        ring.as_str().to_uppercase(),
                        module_name,
                        from_tier.symbol(),
                        to_tier.symbol(),
                        model_id,
                        trigger
                    );
                }
                HadronEvent::SuperBunchPlanned { wavefronts, .. } => {
                    let levels: Vec<String> = wavefronts
                        .iter()
                        .enumerate()
                        .map(|(i, pkgs)| format!("WF{}=[{}]", i, pkgs.join(", ")))
                        .collect();
                    println!(
                        "  {} Super-Bunch planned ({} wavefronts): {}",
                        "⇄".cyan().bold(),
                        wavefronts.len(),
                        levels.join(" ==TT10==> ")
                    );
                }
                HadronEvent::WavefrontTransition {
                    wavefront_idx,
                    total_wavefronts,
                    packages,
                    ..
                } => {
                    println!(
                        "  {} Wavefront [{}/{}]: [{}]",
                        "▶".cyan().bold(),
                        wavefront_idx + 1,
                        total_wavefronts,
                        packages.join(" | ")
                    );
                }
                HadronEvent::CrossCrateBacktrack {
                    from_package,
                    upstream_package,
                    added_symbols,
                    summary,
                    ..
                } => {
                    println!(
                        "  {} Cross-crate additive System 4 backtrack `{}` -> `{}` (added={:?}): {}",
                        "↺".magenta().bold(),
                        from_package,
                        upstream_package,
                        added_symbols,
                        summary
                    );
                }
                _ => {}
            }
        }
    });

    let coord = OrganismCoordinator::new(cfg, memory, sandbox, llm, bus);
    let report = coord
        .inject_and_run(RunRequest {
            run_id: None,
            task,
            workspace_path,
            target_ring,
            apply_on_extract: apply,
            target_package,
            target_packages,
            wavefront_auto,
            focus_paths,
            reaction,
        })
        .await?;

    let _ = telemetry_handle.await;

    if let Some(diff) = &report.extracted_diff
        && !diff.trim().is_empty()
    {
        println!("\n{}\n{}", "--- Extracted Diff ---".green().bold(), diff);
    }
    Ok(())
}

async fn cmd_top(
    cfg: &HadronConfig,
    workspace: Option<PathBuf>,
    replay: Option<String>,
    speed: u32,
    dump_frame: bool,
    width: u16,
    height: u16,
) -> Result<()> {
    let ws_canon = match workspace {
        Some(w) => Some(
            std::fs::canonicalize(&w)
                .with_context(|| format!("failed resolving workspace '{}'", w.display()))?,
        ),
        None => None,
    };

    match resolve_flight_jsonl_path(&cfg.data_dir, ws_canon.as_deref(), replay.as_deref()) {
        Ok(events_path) => {
            if dump_frame {
                let mut reader = FlightTailReader::new(events_path.clone());
                let envelopes = reader.poll_next_batch()?;
                let mut state = HudState::new();
                for env in &envelopes {
                    state.apply_envelope(env);
                }
                let mode = if replay.is_some() {
                    HudModeKind::Replay
                } else {
                    HudModeKind::LiveAttach
                };
                let mut view = HudViewState::new(mode, events_path.display().to_string());
                if replay.is_some() {
                    view.replay = Some(ReplayUiInfo {
                        paused: true,
                        speed,
                        cursor: envelopes.len(),
                        total: envelopes.len(),
                    });
                }
                let rendered = render_hud_snapshot_string(&state, &view, width, height)?;
                print!("{rendered}");
                return Ok(());
            }

            if replay.is_some() {
                run_top_replay(events_path, speed).await
            } else {
                run_top_attach_following(events_path, Some(cfg.data_dir.clone()), ws_canon).await
            }
        }
        Err(flight_err) => {
            // Graceful fallback to persisted `state.json` snapshots for pre-v0.4 runs!
            if let Some(snap) = resolve_fallback_snapshot(cfg, replay.as_deref()) {
                let state = HudState::from_snapshot(&snap);
                let label = format!("snapshot:{} (pre-v0.4 state.json)", snap.run_id);
                if dump_frame {
                    let mut view = HudViewState::new(HudModeKind::Replay, label);
                    view.replay = Some(ReplayUiInfo {
                        paused: true,
                        speed: 1,
                        cursor: state.last_seq as usize,
                        total: state.last_seq as usize,
                    });
                    let rendered = render_hud_snapshot_string(&state, &view, width, height)?;
                    print!("{rendered}");
                    return Ok(());
                }
                return run_static_snapshot_tui(state, label).await;
            }
            Err(flight_err.into())
        }
    }
}

fn resolve_fallback_snapshot(
    cfg: &HadronConfig,
    replay_target: Option<&str>,
) -> Option<hadron_core::RunStateSnapshot> {
    let all = list_run_snapshots(&cfg.data_dir).ok()?;
    if let Some(prefix) = replay_target {
        all.into_iter()
            .find(|s| s.run_id.to_string().starts_with(prefix))
    } else {
        all.into_iter().next()
    }
}

fn cmd_status(cfg: &HadronConfig, run_id: Option<Uuid>) -> Result<()> {
    let snap = resolve_snapshot(cfg, run_id)?;
    println!(
        "{} Run {} [{}]",
        "⚛ Hadron Status".cyan().bold(),
        snap.run_id,
        snap.status
    );
    println!("  Task:       {}", snap.task);
    println!("  Workspace:  {}", snap.workspace_path.display());
    println!(
        "  VSM S3 PID: u={:.3} permits={} diff_cap={} lines tokens={}",
        snap.pid_output, snap.active_permits, snap.current_diff_cap, snap.total_tokens_used
    );
    for b in &snap.bunches {
        println!(
            "  Bunch {} @ ring `{}` (frozen_contract_orbits={}, matter={}, antimatter={})",
            b.id,
            b.current_ring.as_str(),
            b.contract_frozen_orbits,
            b.matter_particles.len(),
            b.antimatter_particles.len()
        );
    }
    Ok(())
}

fn cmd_particles(cfg: &HadronConfig, run_id: Option<Uuid>) -> Result<()> {
    let snap = resolve_snapshot(cfg, run_id)?;
    let ring = snap
        .bunches
        .first()
        .map(|b| b.current_ring)
        .unwrap_or(snap.target_ring);
    println!(
        "{:<38} {:<12} {:<18} {:<7} {:<8}",
        "PARTICLE_ID", "POLARITY", "MODULE", "ORBITS", "E_COMP"
    );
    for p in &snap.particles {
        println!(
            "{:<38} {:<12} {:<18} {:<7} {:.3}",
            p.id,
            p.polarity.as_str(),
            p.module_name,
            p.orbit_count,
            p.energy.composite(ring)
        );
    }
    Ok(())
}

fn cmd_inspect(cfg: &HadronConfig, particle_id: Uuid) -> Result<()> {
    let snapshots = list_run_snapshots(&cfg.data_dir)?;
    for snap in snapshots {
        if let Some(p) = snap.particles.into_iter().find(|p| p.id == particle_id) {
            println!("{}", serde_json::to_string_pretty(&p)?);
            return Ok(());
        }
    }
    bail!(
        "particle '{}' not found in {}",
        particle_id,
        cfg.data_dir.display()
    )
}

fn cmd_abort(cfg: &HadronConfig, run_id: Uuid, note: Option<String>) -> Result<()> {
    let mut snap = load_run_snapshot(&cfg.data_dir, run_id)?;
    snap.status = "aborted".to_string();
    snap.algedonic_alerts
        .push(note.unwrap_or_else(|| "Manual CLI System 5 abort".to_string()));
    save_run_snapshot(&cfg.data_dir, &snap)?;
    println!("{} Marked run {} as aborted", "✓".green(), run_id);
    Ok(())
}

async fn cmd_recall(cfg: &HadronConfig, query: &str, limit: usize) -> Result<()> {
    let adapter = build_memory_adapter(cfg)?;
    let hits = adapter
        .recall(RecallQuery {
            query: query.to_string(),
            scope: MemoryScope::Shared {
                role_agent_id: "HADRON".to_string(),
            },
            shared_only: false,
            memory_types: None,
            tags_filter: Vec::new(),
            limit,
        })
        .await?;
    for h in hits {
        let champ = if h.is_skill_champion {
            " [CHAMPION]"
        } else {
            ""
        };
        println!(
            "- [{} · score {:.3}{}] {}: {}",
            h.memory_type.as_str(),
            h.score,
            champ,
            h.id,
            h.content
        );
    }
    Ok(())
}

async fn cmd_dream(cfg: &HadronConfig, agent_id: Option<&str>) -> Result<()> {
    let adapter = build_memory_adapter(cfg)?;
    let safe_agent = agent_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(Some(hadron_core::HADRON_DREAM_AGENT_ID));
    let rep = adapter.trigger_dream(safe_agent).await?;
    println!("{} {}", "✓".green(), rep.summary);
    Ok(())
}

fn cmd_dossier(
    cfg: &HadronConfig,
    workspace: Option<PathBuf>,
    run_selector: Option<&str>,
    compare_baseline: Option<&str>,
    as_json: bool,
) -> Result<()> {
    let ws = workspace.or_else(|| std::env::current_dir().ok());
    let path = resolve_flight_jsonl_path(&cfg.data_dir, ws.as_deref(), run_selector)?;
    let mut reader = FlightTailReader::new(path);
    let envelopes = reader.poll_next_batch()?;
    let dossier = build_run_dossier(&envelopes);

    if let Some(base_sel) = compare_baseline {
        let base_path = resolve_flight_jsonl_path(&cfg.data_dir, ws.as_deref(), Some(base_sel))?;
        let mut base_reader = FlightTailReader::new(base_path);
        let base_envelopes = base_reader.poll_next_batch()?;
        let base_dossier = build_run_dossier(&base_envelopes);
        let cmp = hadron_core::compare_run_dossiers(&base_dossier, &dossier);
        if as_json {
            println!("{}", cmp.to_json()?);
        } else {
            print!("{}", cmp.to_markdown());
        }
        return Ok(());
    }

    if as_json {
        println!("{}", dossier.to_json()?);
    } else {
        print!("{}", dossier.to_markdown());
    }
    Ok(())
}

#[cfg(feature = "viz")]
#[allow(clippy::too_many_arguments)]
async fn cmd_viz(
    cfg: &HadronConfig,
    workspace: Option<PathBuf>,
    run: Option<String>,
    seq: Option<u64>,
    elapsed_ms: Option<u64>,
    dump_svg: Option<PathBuf>,
    dump_png: Option<PathBuf>,
    bind: &str,
    token: Option<String>,
    open_browser: bool,
) -> Result<()> {
    let ws = workspace.or_else(|| std::env::current_dir().ok());
    let viz_cfg = hadron_viz::VizServerConfig {
        workspace_path: ws,
        data_dir: cfg.data_dir.clone(),
        default_run: run.clone(),
        bearer_token: token.clone(),
    };

    if dump_svg.is_some() || dump_png.is_some() {
        let loaded = hadron_viz::export_headless_frames(
            &viz_cfg,
            run.as_deref(),
            seq,
            elapsed_ms,
            dump_svg.as_deref(),
            dump_png.as_deref(),
        )?;
        if let Some(svg_p) = &dump_svg {
            println!(
                "  {} Exported 3D Observatory SVG ({}, seq #{}/{}) -> {}",
                "✓".green(),
                loaded
                    .hud
                    .run_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "n/a".into()),
                loaded.hud.last_seq,
                loaded.max_seq,
                svg_p.display()
            );
        }
        if let Some(png_p) = &dump_png {
            println!(
                "  {} Exported 3D Observatory PNG ({}, seq #{}/{}) -> {}",
                "✓".green(),
                loaded
                    .hud
                    .run_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "n/a".into()),
                loaded.hud.last_seq,
                loaded.max_seq,
                png_p.display()
            );
        }
        return Ok(());
    }

    let addr: std::net::SocketAddr = bind
        .parse()
        .with_context(|| format!("invalid --bind socket address '{bind}'"))?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("failed binding hadron viz to {addr}"))?;
    let local_addr = listener.local_addr()?;

    let url = if let Some(tok) = token.as_deref().filter(|s| !s.is_empty()) {
        format!("http://{local_addr}/?token={tok}")
    } else {
        format!("http://{local_addr}/")
    };
    println!(
        "{} Hadron-RS 3D Synchrotron Observatory listening on {}",
        "⚛".cyan().bold(),
        format!("http://{local_addr}/").green().bold()
    );
    if !local_addr.ip().is_loopback() && token.as_deref().unwrap_or("").is_empty() {
        println!(
            "  {} Non-loopback bind without `--token`; pass `--token <secret>` on shared networks.",
            "!".yellow().bold()
        );
    }

    if open_browser {
        let _ = std::process::Command::new("xdg-open")
            .arg(&url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    hadron_viz::serve_observatory_on_listener(listener, viz_cfg).await
}

fn resolve_snapshot(
    cfg: &HadronConfig,
    explicit: Option<Uuid>,
) -> Result<hadron_core::RunStateSnapshot> {
    if let Some(id) = explicit {
        return Ok(load_run_snapshot(&cfg.data_dir, id)?);
    }
    let all = list_run_snapshots(&cfg.data_dir)?;
    all.into_iter().next().ok_or_else(|| {
        anyhow::anyhow!(
            "no runs recorded yet in {}",
            cfg.data_dir.join("runs").display()
        )
    })
}
