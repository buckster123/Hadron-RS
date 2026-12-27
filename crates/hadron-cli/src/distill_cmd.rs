use anyhow::{Context, Result};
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
}

pub fn cmd_distill(cfg: &HadronConfig, sub: DistillCommands) -> Result<()> {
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
    }
}
