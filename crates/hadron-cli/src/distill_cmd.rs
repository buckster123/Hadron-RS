use crate::distill_grade::{
    CliGradeEnvelope, GradeSingleShotArgs, GradeWorkerArgs, run_grade_single_shot,
    run_grade_stdio_worker,
};
use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use hadron_core::{
    DistillExportFormat, DistillExportOptions, DistillPriorityFilter, EnvelopeFormat, HadronConfig,
    compute_distill_stats, export_distill_dataset,
};
use owo_colors::OwoColorize;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliDistillFormat {
    #[value(name = "sft-direct", alias = "sft_direct")]
    SftDirect,
    #[value(name = "sft-repair", alias = "sft_repair")]
    SftRepair,
    Dpo,
    Grpo,
}

impl From<CliDistillFormat> for DistillExportFormat {
    fn from(v: CliDistillFormat) -> Self {
        match v {
            CliDistillFormat::SftDirect => DistillExportFormat::SftDirect,
            CliDistillFormat::SftRepair => DistillExportFormat::SftRepair,
            CliDistillFormat::Dpo => DistillExportFormat::Dpo,
            CliDistillFormat::Grpo => DistillExportFormat::Grpo,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliEnvelopeFormat {
    #[value(name = "hadron-rf", alias = "hadron_rf", alias = "json")]
    HadronRf,
    #[value(name = "fenced-files", alias = "fenced_files", alias = "fenced")]
    FencedFiles,
}

impl From<CliEnvelopeFormat> for EnvelopeFormat {
    fn from(v: CliEnvelopeFormat) -> Self {
        match v {
            CliEnvelopeFormat::HadronRf => EnvelopeFormat::HadronRfJson,
            CliEnvelopeFormat::FencedFiles => EnvelopeFormat::FencedFiles,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliPriorityFilter {
    All,
    #[value(name = "btsp-or-coulomb", alias = "btsp_or_coulomb")]
    BtspOrCoulomb,
}

impl From<CliPriorityFilter> for DistillPriorityFilter {
    fn from(v: CliPriorityFilter) -> Self {
        match v {
            CliPriorityFilter::All => DistillPriorityFilter::All,
            CliPriorityFilter::BtspOrCoulomb => DistillPriorityFilter::BtspOrCoulomb,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum DistillCommands {
    /// Export harvested RLVR trajectories into `sft-direct`, loss-masked `sft-repair`, same-prompt `dpo`, or `grpo` JSONL (`D25`)
    Export {
        /// Input harvest directory, `harvest.jsonl` file, `.hadron/runs`, or `hadron bench` output directory
        #[arg(long = "in")]
        in_dir: PathBuf,
        /// Output `.jsonl` dataset path
        #[arg(long = "out")]
        out_file: PathBuf,
        /// Target RLVR / distillation dataset schema
        #[arg(long, value_enum)]
        format: CliDistillFormat,
        /// Assistant completion & prompt envelope format (defaults to `[distill] default_envelope`)
        #[arg(long, value_enum)]
        envelope: Option<CliEnvelopeFormat>,
        /// Optional surprise / rescue trajectory filter
        #[arg(long, value_enum, default_value = "all")]
        priority_filter: CliPriorityFilter,
        /// Minimum `reward(chosen) - reward(rejected)` margin for `--format dpo` (defaults to `[distill] min_dpo_margin`)
        #[arg(long)]
        min_dpo_margin: Option<f32>,
        /// Emit pretty-printed JSON report to stdout
        #[arg(long)]
        json: bool,
    },
    /// Render stratified polyglot (`rs`/`ts`/`py`/`go`), diagnostic-niche, `S3*`, `BTSP ★`/`Coulomb ↯`, and `num_loops` statistics (`D25`)
    Stats {
        /// Input harvest directory, `harvest.jsonl` file, `.hadron/runs`, or `hadron bench` output directory
        #[arg(long = "in")]
        in_dir: PathBuf,
        /// Emit pretty-printed JSON instead of Markdown
        #[arg(long)]
        json: bool,
    },
    /// Headlessly score candidate completions against sealed `D3` `RolloutBundle`s across `Rust`/`TS`/`Python`/`Go` (`S49` / `D25`)
    Grade {
        /// Path to `<harvest_dir>/bundles/<bundle_id>` (or `bundle.json`) for single-shot evaluation
        #[arg(long)]
        bundle: Option<PathBuf>,
        /// Path to candidate completion file (or `-` to read completion from `stdin`) in single-shot mode
        #[arg(long)]
        completion: Option<PathBuf>,
        /// Run as a persistent high-throughput NDJSON `stdin -> stdout` rollout grader daemon (`GRPO` mode)
        #[arg(long)]
        stdio_worker: bool,
        /// Number of parallel isolated sandbox workers when `--stdio-worker` is active (`1..32`)
        #[arg(long, default_value_t = 1)]
        workers: usize,
        /// Expected completion envelope (`auto`, `hadron-rf`, or `fenced-files`)
        #[arg(long, value_enum, default_value = "auto")]
        envelope: CliGradeEnvelope,
        /// Optional recurrent-loop count `k` (`1..max_loops`) for single-shot compute-penalty scoring
        #[arg(long)]
        num_loops: Option<u32>,
        /// Optional recurrent-loop compute penalty override $\lambda_{\text{loop}}$ (defaults to `[distill] loop_penalty_weight`)
        #[arg(long)]
        loop_penalty: Option<f32>,
        /// Optional `request_id` echoed in single-shot JSON output
        #[arg(long)]
        request_id: Option<String>,
        /// Pretty-print single-shot JSON output (ignored in `--stdio-worker` NDJSON mode)
        #[arg(long)]
        pretty: bool,
    },
}

pub async fn cmd_distill(cfg: &HadronConfig, sub: DistillCommands) -> Result<()> {
    match sub {
        DistillCommands::Export {
            in_dir,
            out_file,
            format,
            envelope,
            priority_filter,
            min_dpo_margin,
            json,
        } => {
            let env_fmt = envelope
                .map(Into::into)
                .unwrap_or(cfg.distill.default_envelope);
            let margin = min_dpo_margin.unwrap_or(cfg.distill.min_dpo_margin);
            let report = export_distill_dataset(&DistillExportOptions {
                in_dir,
                out_file,
                format: format.into(),
                envelope: env_fmt,
                priority_filter: priority_filter.into(),
                min_dpo_margin: margin,
            })
            .context("failed exporting D25 distillation dataset")?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "{} Exported {} `{}` row(s) (envelope=`{}`, filter=`{}`, input_records={}, bundles={}) -> {}",
                    "⚛".cyan().bold(),
                    report.exported_rows,
                    report.format,
                    report.envelope,
                    report.priority_filter,
                    report.input_records,
                    report.discovered_bundles,
                    report.out_file.display()
                );
            }
            Ok(())
        }
        DistillCommands::Stats { in_dir, json } => {
            let stats = compute_distill_stats(&in_dir).with_context(|| {
                format!("failed computing distill stats from '{}'", in_dir.display())
            })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else {
                print!("{}", stats.to_markdown());
            }
            Ok(())
        }
        DistillCommands::Grade {
            bundle,
            completion,
            stdio_worker,
            workers,
            envelope,
            num_loops,
            loop_penalty,
            request_id,
            pretty,
        } => {
            if stdio_worker {
                if bundle.is_some() || completion.is_some() {
                    bail!(
                        "`--stdio-worker` reads NDJSON GradeRequest lines from stdin and cannot be combined with `--bundle` or `--completion`"
                    );
                }
                return run_grade_stdio_worker(
                    cfg,
                    GradeWorkerArgs {
                        workers,
                        envelope,
                        loop_penalty,
                    },
                )
                .await;
            }
            let Some(bundle) = bundle else {
                bail!(
                    "single-shot `hadron distill grade` requires `--bundle <dir>` (or pass `--stdio-worker` for NDJSON streaming mode)"
                );
            };
            let Some(completion) = completion else {
                bail!(
                    "single-shot `hadron distill grade` requires `--completion <path|->` (or pass `--stdio-worker` for NDJSON streaming mode)"
                );
            };
            run_grade_single_shot(
                cfg,
                GradeSingleShotArgs {
                    bundle,
                    completion,
                    envelope,
                    num_loops,
                    loop_penalty,
                    request_id,
                    pretty,
                },
            )
            .await
        }
    }
}
