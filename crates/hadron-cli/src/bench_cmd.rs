use anyhow::{Context, Result};
use hadron_cerebro::build_memory_adapter;
use hadron_core::{BenchSuiteSpec, HadronConfig, execute_bench_suite, sanitize_bench_slug};
use hadron_llm::MultiProviderLlmClient;
use hadron_sandbox::LocalSandboxAdapter;
use owo_colors::OwoColorize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub async fn cmd_bench(
    base_cfg: &HadronConfig,
    suite_path: PathBuf,
    out_dir: Option<PathBuf>,
    dry_run: bool,
    json: bool,
) -> Result<()> {
    let spec = BenchSuiteSpec::from_toml_file(&suite_path)
        .with_context(|| format!("failed loading benchmark suite '{}'", suite_path.display()))?;

    let resolved_out_dir = out_dir.unwrap_or_else(|| {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        PathBuf::from(".hadron")
            .join("bench")
            .join(format!("{}-{stamp}", sanitize_bench_slug(&spec.suite_id)))
    });
    let scratch_base = Path::new("/tmp");

    if dry_run {
        let plan = spec
            .dry_run_plan(base_cfg, &resolved_out_dir, scratch_base)
            .context("benchmark suite dry-run validation failed")?;
        if json {
            println!("{}", serde_json::to_string_pretty(&plan)?);
        } else {
            print!("{}", plan.to_markdown());
        }
        return Ok(());
    }

    if !json {
        eprintln!(
            "{} suite=`{}` cells={} tasks={} out_dir={}",
            "⚛ Hadron-RS Benchmark Lab".cyan().bold(),
            spec.suite_id,
            spec.matrix.len(),
            spec.tasks.len(),
            resolved_out_dir.display()
        );
    }

    let report = execute_bench_suite(
        &spec,
        base_cfg,
        &resolved_out_dir,
        scratch_base,
        |trial_cfg| {
            let memory = build_memory_adapter(trial_cfg)
                .map_err(|e| hadron_core::HadronError::Memory(e.to_string()))?;
            let sandbox = Arc::new(
                LocalSandboxAdapter::new(
                    trial_cfg.data_dir.clone(),
                    trial_cfg.sandbox.clone(),
                    trial_cfg.vsm.forbid_unsafe,
                )
                .with_ts_any_policy(trial_cfg.vsm.forbid_ts_any),
            );
            let llm = Arc::new(MultiProviderLlmClient::new(trial_cfg.llm.clone())?);
            Ok((memory, sandbox, llm))
        },
    )
    .await
    .context("benchmark matrix execution failed")?;

    if json {
        println!("{}", report.to_json()?);
    } else {
        print!("{}", report.to_markdown());
    }
    Ok(())
}
