//! Reproducible Multi-Cell Benchmark Matrix Lab (`D22`, `hadron bench`).
//!
//! Materializes isolated disposable scratch workspaces in `/tmp/hadron-bench-<suite_id>/<cell>_<task>_r<k>`
//! leaving source repositories 100% untouched, executes `OrganismCoordinator` across `(task × cell × repeat)`,
//! archives per-trial `events.jsonl` + `RunDossier` + `extracted.patch`, and emits consolidated
//! `BENCHMARK-REPORT.md`, `benchmark.json`, and `benchmark.csv` datasets.
//!
//! Stdio invariant (`D6`): pure domain & orchestration module with zero `stdout` writes and zero `unsafe`.

use crate::config::HadronConfig;
use crate::coordinator::{OrganismCoordinator, RunRequest};
use crate::dossier::RunDossier;
use crate::error::{HadronError, Result};
use crate::flight::{publish_external_latest_pointer, read_flight_events_since};
use crate::model::RingKind;
use crate::ports::{BroadcastEventBus, HADRON_DREAM_AGENT_ID, LlmPort, MemoryPort, SandboxPort};
use crate::topology::reachable_reaction_pools;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use uuid::Uuid;

fn default_target_ring() -> RingKind {
    RingKind::Lhc
}

fn default_repeats() -> usize {
    1
}

/// Top-level benchmark suite manifest (`<suite>.toml`, `D22`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchSuiteSpec {
    pub suite_id: String,
    #[serde(default)]
    pub description: String,
    pub tasks: Vec<BenchTaskSpec>,
    pub matrix: Vec<BenchMatrixCell>,
}

/// Single benchmark task specification inside [`BenchSuiteSpec::tasks`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchTaskSpec {
    pub id: String,
    pub prompt: String,
    /// Optional path to a local fixture directory or git repository (resolved relative to `<suite>.toml`
    /// parent directory when relative). When omitted, `hadron bench` bootstraps a clean minimal Rust 2024
    /// library crate (`Cargo.toml` + `src/lib.rs`) automatically.
    #[serde(default)]
    pub fixture_path: Option<PathBuf>,
    /// Optional git revision (`HEAD`, branch, tag, or commit SHA) checked out inside the disposable clone.
    #[serde(default)]
    pub git_ref: Option<String>,
    /// When bootstrapping a greenfield crate (`fixture_path == None`), include `proptest = "1.6"` in `[dev-dependencies]`.
    #[serde(default)]
    pub include_proptest: bool,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default)]
    pub dev_dependencies: BTreeMap<String, String>,
    #[serde(default)]
    pub packages: Vec<String>,
    /// Optional wavefront mode (`"auto"` enables `D19.1` BM25 `--wavefront auto`).
    #[serde(default)]
    pub wavefront: Option<String>,
    #[serde(default)]
    pub focus_paths: Vec<PathBuf>,
    #[serde(default = "default_target_ring")]
    pub target_ring: RingKind,
    #[serde(default)]
    pub mass_ceiling_loc: Option<usize>,
}

/// Single reaction / routing configuration cell inside [`BenchSuiteSpec::matrix`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchMatrixCell {
    pub label: String,
    pub reaction: String,
    /// Optional path to a `hadron.toml` override file (e.g. single-cloud vs. hybrid local+cloud pools),
    /// resolved relative to `<suite>.toml` parent directory when relative.
    #[serde(default)]
    pub config_override: Option<PathBuf>,
    #[serde(default)]
    pub allow_coulomb_escalation: Option<bool>,
    #[serde(default)]
    pub allow_tier_downshift: Option<bool>,
    #[serde(default = "default_repeats")]
    pub repeats: usize,
    /// When `true`, executes `tasks[0..N]` sequentially as an `Ep1 -> ... -> EpN` learning chain
    /// within each repeat `r`, sharing an isolated chain SQLite store (`<out_dir>/chains/<cell>_r<r>/cerebro`)
    /// and a single live `Arc<dyn MemoryPort>` (`TrajectoryBuffer` + `fastembed` kept warm in RAM, `D24`).
    #[serde(default)]
    pub episode_chain: bool,
    /// When `true` (with `episode_chain = true`), runs `$0` `trigger_dream_with_budget(Some("hadron:dream"), 0)`
    /// after each episode before launching the next episode (`D24`).
    #[serde(default)]
    pub dream_between_episodes: bool,
    /// Optional `CEREBRO_JEPA_MIN_STEPS` override for chain trials (defaults to `3` when `episode_chain == true`).
    #[serde(default)]
    pub jepa_min_steps: Option<u64>,
}

/// Concrete validated trial planned by [`BenchSuiteSpec::plan_trials`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedBenchTrial {
    pub trial_index: usize,
    pub trial_id: String,
    pub cell_label: String,
    pub reaction: String,
    pub task_id: String,
    pub repeat: usize,
    pub total_repeats: usize,
    pub scratch_workspace_dir: PathBuf,
    pub archive_dir: PathBuf,
    pub task: BenchTaskSpec,
    pub config: HadronConfig,
    pub reachable_pools: Vec<String>,
    #[serde(default)]
    pub chain_key: Option<String>,
    #[serde(default)]
    pub episode_index: Option<usize>,
    #[serde(default)]
    pub dream_after_episode: bool,
    #[serde(default)]
    pub cerebro_data_dir: Option<PathBuf>,
}

/// Dry-run validation & expansion summary (`hadron bench <suite.toml> --dry-run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchDryRunPlan {
    pub suite_id: String,
    pub description: String,
    pub out_dir: PathBuf,
    pub scratch_root: PathBuf,
    pub total_trials: usize,
    pub trials: Vec<BenchDryRunEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchDryRunEntry {
    pub trial_index: usize,
    pub trial_id: String,
    pub cell_label: String,
    pub reaction: String,
    pub task_id: String,
    pub repeat: usize,
    pub scratch_workspace_dir: PathBuf,
    pub reachable_pools: Vec<String>,
    #[serde(default)]
    pub chain_key: Option<String>,
    #[serde(default)]
    pub episode_index: Option<usize>,
    #[serde(default)]
    pub dream_after_episode: bool,
    #[serde(default)]
    pub cerebro_data_dir: Option<PathBuf>,
}

/// Recorded outcome of a single `(cell, task, repeat)` trial.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchTrialOutcome {
    pub trial_index: usize,
    pub trial_id: String,
    pub cell_label: String,
    pub reaction: String,
    pub task_id: String,
    pub repeat: usize,
    #[serde(default)]
    pub episode_index: Option<usize>,
    #[serde(default)]
    pub episode_chain: bool,
    pub run_id: Option<Uuid>,
    pub extracted: bool,
    pub final_ring: RingKind,
    pub total_orbits: u32,
    pub wall_ms: u64,
    pub total_tokens: u64,
    pub cloud_tokens: u64,
    pub local_tokens: u64,
    pub local_offload_pct: f64,
    pub first_pass_sps_collision: Option<bool>,
    pub coulomb_ignitions: u64,
    pub cross_crate_backtracks: u64,
    pub mean_active_composite: f32,
    #[serde(default)]
    pub jepa_steps: u64,
    #[serde(default)]
    pub cerebellum_steps: u64,
    #[serde(default)]
    pub maturity_gamma: f32,
    #[serde(default)]
    pub btsp_memories: u64,
    #[serde(default)]
    pub rpe_alerts: u64,
    #[serde(default)]
    pub topology_simplices: Vec<u64>,
    #[serde(default)]
    pub topology_3_cycles: u64,
    #[serde(default)]
    pub topology_unconed_cavities: u64,
    #[serde(default)]
    pub topology_euler_char: i64,
    pub archive_dir: PathBuf,
    pub error: Option<String>,
}

/// Aggregated statistics for one matrix cell across all tasks & repeats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchCellSummary {
    pub cell_label: String,
    pub reaction: String,
    pub trials: usize,
    pub extracted_trials: usize,
    pub extraction_rate: f64,
    pub mean_orbits: f32,
    pub extracted_mean_orbits: f32,
    pub mean_wall_ms: u64,
    pub mean_tokens: u64,
    pub extracted_mean_tokens: u64,
    pub total_tokens: u64,
    pub cloud_tokens: u64,
    pub local_tokens: u64,
    pub local_offload_pct: f64,
    pub first_pass_sps_rate: f64,
    pub total_coulomb_ignitions: u64,
    pub extracted_mean_composite: f32,
}

/// Complete consolidated report written to `BENCHMARK-REPORT.md`, `benchmark.json`, and `benchmark.csv`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchSuiteReport {
    pub suite_id: String,
    pub description: String,
    pub generated_at: DateTime<Utc>,
    pub out_dir: PathBuf,
    pub total_trials: usize,
    pub extracted_trials: usize,
    pub cells: Vec<BenchCellSummary>,
    pub trials: Vec<BenchTrialOutcome>,
}

/// Sanitizes an arbitrary identifier into a safe filesystem slug (`[A-Za-z0-9_-]`).
pub fn sanitize_bench_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if (ch.is_whitespace() || ch == '/' || ch == '.') && !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "bench".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Resolves a benchmark path (`--out-dir` or scratch base) to an absolute filesystem path so
/// sandboxed `cargo` / `Landlock` worktrees (`current_dir` in `/tmp`) never inherit relative `CARGO_TARGET_DIR` paths.
fn absolutize_bench_path(raw: &Path) -> PathBuf {
    let expanded = crate::config::expand_tilde(raw);
    if expanded.is_absolute() {
        expanded
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(expanded)
    } else {
        expanded
    }
}

impl BenchSuiteSpec {
    pub fn from_toml_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            HadronError::Config(format!(
                "failed reading bench suite '{}': {e}",
                path.display()
            ))
        })?;
        Self::from_toml_str(&raw, path.parent())
    }

    pub fn from_toml_str(raw: &str, base_dir: Option<&Path>) -> Result<Self> {
        let mut spec: Self = toml::from_str(raw)
            .map_err(|e| HadronError::Config(format!("invalid bench suite TOML: {e}")))?;

        if spec.suite_id.trim().is_empty() {
            return Err(HadronError::Config(
                "bench suite `suite_id` must not be empty".to_string(),
            ));
        }
        if spec.tasks.is_empty() {
            return Err(HadronError::Config(
                "bench suite must declare at least one `[[tasks]]` entry".to_string(),
            ));
        }
        if spec.matrix.is_empty() {
            return Err(HadronError::Config(
                "bench suite must declare at least one `[[matrix]]` cell".to_string(),
            ));
        }

        let mut task_ids = BTreeSet::new();
        for t in &mut spec.tasks {
            if t.id.trim().is_empty() {
                return Err(HadronError::Config(
                    "bench task `id` must not be empty".to_string(),
                ));
            }
            if !task_ids.insert(t.id.trim().to_string()) {
                return Err(HadronError::Config(format!(
                    "duplicate bench task id '{}'",
                    t.id
                )));
            }
            if t.prompt.trim().is_empty() {
                return Err(HadronError::Config(format!(
                    "bench task '{}' has an empty `prompt`",
                    t.id
                )));
            }
            if let Some(fp) = &t.fixture_path {
                let expanded = crate::config::expand_tilde(fp);
                let resolved = if expanded.is_relative()
                    && let Some(base) = base_dir
                {
                    base.join(expanded)
                } else {
                    expanded
                };
                if !resolved.exists() {
                    return Err(HadronError::Config(format!(
                        "bench task '{}' fixture_path '{}' does not exist",
                        t.id,
                        resolved.display()
                    )));
                }
                t.fixture_path = Some(resolved);
            }
        }

        let mut cell_labels = BTreeSet::new();
        for c in &mut spec.matrix {
            if c.label.trim().is_empty() {
                return Err(HadronError::Config(
                    "bench matrix cell `label` must not be empty".to_string(),
                ));
            }
            if !cell_labels.insert(c.label.trim().to_string()) {
                return Err(HadronError::Config(format!(
                    "duplicate bench matrix cell label '{}'",
                    c.label
                )));
            }
            if c.repeats == 0 {
                return Err(HadronError::Config(format!(
                    "bench matrix cell '{}' must have `repeats >= 1`",
                    c.label
                )));
            }
            if let Some(ov) = &c.config_override {
                let expanded = crate::config::expand_tilde(ov);
                let resolved = if expanded.is_relative()
                    && let Some(base) = base_dir
                {
                    base.join(expanded)
                } else {
                    expanded
                };
                if !resolved.is_file() {
                    return Err(HadronError::Config(format!(
                        "bench matrix cell '{}' config_override '{}' does not exist",
                        c.label,
                        resolved.display()
                    )));
                }
                c.config_override = Some(resolved);
            }
        }

        Ok(spec)
    }

    /// Expands and validates all `(matrix_cell × task × repeat)` trials without running any LLM calls.
    pub fn plan_trials(
        &self,
        base_cfg: &HadronConfig,
        out_dir: &Path,
        scratch_base: &Path,
    ) -> Result<(PathBuf, Vec<PlannedBenchTrial>)> {
        let abs_out_dir = absolutize_bench_path(out_dir);
        let abs_scratch_base = absolutize_bench_path(scratch_base);
        let suite_slug = sanitize_bench_slug(&self.suite_id);
        let scratch_root = abs_scratch_base.join(format!("hadron-bench-{suite_slug}"));
        // Keep `bench_data` (git worktrees + Cargo `target_cache`) inside `/tmp/hadron-bench-*`
        // so `--out-dir .hadron/bench/...` inside a parent Cargo workspace never causes Cargo
        // inside trial worktrees to walk up into the parent repo's `Cargo.toml`!
        let shared_bench_data_dir = scratch_root.join("bench_data");

        let mut planned = Vec::new();
        let mut trial_index = 0usize;

        for cell in &self.matrix {
            let mut cell_cfg = if let Some(ov_path) = &cell.config_override {
                let raw = std::fs::read_to_string(ov_path).map_err(|e| {
                    HadronError::Config(format!(
                        "failed reading config_override '{}': {e}",
                        ov_path.display()
                    ))
                })?;
                let mut loaded = HadronConfig::from_toml_str(&raw)?;
                loaded.apply_env_overrides();
                loaded
            } else {
                base_cfg.clone()
            };

            if let Some(allow_coulomb) = cell.allow_coulomb_escalation {
                cell_cfg.topology.allow_coulomb_escalation = allow_coulomb;
            }
            if let Some(allow_downshift) = cell.allow_tier_downshift {
                cell_cfg.llm.allow_tier_downshift = allow_downshift;
            }
            if base_cfg.distill.enabled {
                cell_cfg.distill.enabled = true;
                if cell_cfg.distill.harvest_dir.is_none() {
                    cell_cfg.distill.harvest_dir = Some(
                        base_cfg
                            .distill
                            .harvest_dir
                            .clone()
                            .unwrap_or_else(|| abs_out_dir.join("harvest")),
                    );
                }
            } else if cell_cfg.distill.enabled && cell_cfg.distill.harvest_dir.is_none() {
                cell_cfg.distill.harvest_dir = Some(abs_out_dir.join("harvest"));
            }

            let pools = reachable_reaction_pools(
                &cell_cfg.llm,
                &cell_cfg.topology,
                Some(cell.reaction.as_str()),
            )?;
            let pool_labels: Vec<String> = pools
                .into_iter()
                .map(|p| p.unwrap_or_else(|| "default".to_string()))
                .collect();

            if cell.episode_chain {
                for r in 1..=cell.repeats {
                    let chain_slug = format!("{}_r{}", sanitize_bench_slug(&cell.label), r);
                    let chain_cerebro_dir =
                        abs_out_dir.join("chains").join(&chain_slug).join("cerebro");
                    for (ep_zero, task) in self.tasks.iter().enumerate() {
                        trial_index += 1;
                        let ep_num = ep_zero + 1;
                        let trial_id = format!(
                            "{}_ep{}_{}_r{}",
                            sanitize_bench_slug(&cell.label),
                            ep_num,
                            sanitize_bench_slug(&task.id),
                            r
                        );
                        let scratch_workspace_dir = scratch_root.join(&trial_id);
                        let archive_dir = abs_out_dir.join("trials").join(&trial_id);

                        let mut trial_cfg = cell_cfg.clone();
                        trial_cfg.data_dir = shared_bench_data_dir.clone();
                        trial_cfg.cerebro.data_dir = Some(chain_cerebro_dir.clone());
                        trial_cfg.cerebro.jepa_min_steps = Some(cell.jepa_min_steps.unwrap_or(3));
                        trial_cfg.cerebro.auto_micro_dream = cell.dream_between_episodes;
                        if matches!(
                            trial_cfg.cerebro.mode,
                            crate::config::CerebroMode::Auto | crate::config::CerebroMode::Http
                        ) {
                            trial_cfg.cerebro.mode = crate::config::CerebroMode::McpStdio;
                        }
                        if let Some(ceil) = task.mass_ceiling_loc {
                            trial_cfg.morphogens.mass_ceiling_loc = ceil.max(120);
                        }
                        if trial_cfg.distill.enabled {
                            trial_cfg.distill.task_id_override = Some(task.id.clone());
                        }

                        planned.push(PlannedBenchTrial {
                            trial_index,
                            trial_id,
                            cell_label: cell.label.clone(),
                            reaction: cell.reaction.clone(),
                            task_id: task.id.clone(),
                            repeat: r,
                            total_repeats: cell.repeats,
                            scratch_workspace_dir,
                            archive_dir,
                            task: task.clone(),
                            config: trial_cfg,
                            reachable_pools: pool_labels.clone(),
                            chain_key: Some(chain_slug.clone()),
                            episode_index: Some(ep_num),
                            dream_after_episode: cell.dream_between_episodes,
                            cerebro_data_dir: Some(chain_cerebro_dir.clone()),
                        });
                    }
                }
            } else {
                for task in &self.tasks {
                    for r in 1..=cell.repeats {
                        trial_index += 1;
                        let trial_id = format!(
                            "{}_{}_r{}",
                            sanitize_bench_slug(&cell.label),
                            sanitize_bench_slug(&task.id),
                            r
                        );
                        let scratch_workspace_dir = scratch_root.join(&trial_id);
                        let archive_dir = abs_out_dir.join("trials").join(&trial_id);
                        let isolated_cerebro_dir = archive_dir.join("cerebro");

                        let mut trial_cfg = cell_cfg.clone();
                        // Share warmed `target_cache` across cells while giving each trial an isolated
                        // Cerebro SQLite directory (`McpStdio`) so minted repair skills never pollute
                        // the live `:8765` daemon or cross-contaminate A/B cells!
                        trial_cfg.data_dir = shared_bench_data_dir.clone();
                        trial_cfg.cerebro.data_dir = Some(isolated_cerebro_dir.clone());
                        trial_cfg.cerebro.auto_micro_dream = cell.dream_between_episodes;
                        if let Some(jm) = cell.jepa_min_steps {
                            trial_cfg.cerebro.jepa_min_steps = Some(jm);
                        }
                        if matches!(
                            trial_cfg.cerebro.mode,
                            crate::config::CerebroMode::Auto | crate::config::CerebroMode::Http
                        ) {
                            trial_cfg.cerebro.mode = crate::config::CerebroMode::McpStdio;
                        }
                        if let Some(ceil) = task.mass_ceiling_loc {
                            trial_cfg.morphogens.mass_ceiling_loc = ceil.max(120);
                        }
                        if trial_cfg.distill.enabled {
                            trial_cfg.distill.task_id_override = Some(task.id.clone());
                        }

                        planned.push(PlannedBenchTrial {
                            trial_index,
                            trial_id,
                            cell_label: cell.label.clone(),
                            reaction: cell.reaction.clone(),
                            task_id: task.id.clone(),
                            repeat: r,
                            total_repeats: cell.repeats,
                            scratch_workspace_dir,
                            archive_dir,
                            task: task.clone(),
                            config: trial_cfg,
                            reachable_pools: pool_labels.clone(),
                            chain_key: None,
                            episode_index: None,
                            dream_after_episode: false,
                            cerebro_data_dir: Some(isolated_cerebro_dir),
                        });
                    }
                }
            }
        }

        Ok((scratch_root, planned))
    }

    pub fn dry_run_plan(
        &self,
        base_cfg: &HadronConfig,
        out_dir: &Path,
        scratch_base: &Path,
    ) -> Result<BenchDryRunPlan> {
        let (scratch_root, planned) = self.plan_trials(base_cfg, out_dir, scratch_base)?;
        let entries = planned
            .into_iter()
            .map(|p| BenchDryRunEntry {
                trial_index: p.trial_index,
                trial_id: p.trial_id,
                cell_label: p.cell_label,
                reaction: p.reaction,
                task_id: p.task_id,
                repeat: p.repeat,
                scratch_workspace_dir: p.scratch_workspace_dir,
                reachable_pools: p.reachable_pools,
                chain_key: p.chain_key,
                episode_index: p.episode_index,
                dream_after_episode: p.dream_after_episode,
                cerebro_data_dir: p.cerebro_data_dir,
            })
            .collect::<Vec<_>>();
        Ok(BenchDryRunPlan {
            suite_id: self.suite_id.clone(),
            description: self.description.clone(),
            out_dir: out_dir.to_path_buf(),
            scratch_root,
            total_trials: entries.len(),
            trials: entries,
        })
    }
}

impl BenchDryRunPlan {
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "# Hadron-RS Benchmark Dry-Run Plan: `{}`",
            self.suite_id
        );
        if !self.description.trim().is_empty() {
            let _ = writeln!(out, "\n> {}", self.description.trim());
        }
        let _ = writeln!(out, "\n- **Total Planned Trials**: `{}`", self.total_trials);
        let _ = writeln!(out, "- **Output Directory**: `{}`", self.out_dir.display());
        let _ = writeln!(
            out,
            "- **Scratch Root**: `{}`\n",
            self.scratch_root.display()
        );
        let _ = writeln!(
            out,
            "| # | Trial ID | Cell | Reaction | Ep | Task | Repeat | Dream | Reachable Pools | Scratch Path | Cerebro Store |"
        );
        let _ = writeln!(
            out,
            "| ---: | --- | --- | --- | ---: | --- | ---: | :---: | --- | --- | --- |"
        );
        for t in &self.trials {
            let ep_label = t
                .episode_index
                .map(|e| e.to_string())
                .unwrap_or_else(|| "-".to_string());
            let cerebro_disp = t
                .cerebro_data_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "-".to_string());
            let _ = writeln!(
                out,
                "| {} | `{}` | `{}` | `{}` | {} | `{}` | {} | {} | `{}` | `{}` | `{}` |",
                t.trial_index,
                t.trial_id,
                t.cell_label,
                t.reaction,
                ep_label,
                t.task_id,
                t.repeat,
                if t.dream_after_episode { "$0" } else { "-" },
                t.reachable_pools.join(", "),
                t.scratch_workspace_dir.display(),
                cerebro_disp
            );
        }
        out
    }
}

/// Materializes a clean disposable git repository at `scratch_dir` from `task.fixture_path`
/// (+ optional `git_ref`) or bootstraps a greenfield Rust 2024 library crate, leaving the
/// original `fixture_path` 100% untouched (`D22`).
pub fn materialize_bench_scratch_workspace(task: &BenchTaskSpec, scratch_dir: &Path) -> Result<()> {
    if scratch_dir.exists() {
        std::fs::remove_dir_all(scratch_dir)?;
    }
    if let Some(parent) = scratch_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }

    if let Some(fixture) = &task.fixture_path {
        // Check whether `fixture` itself is a cloneable git repository root (`.git` dir/worktree file
        // or bare repo), NOT merely a fixture subdirectory tracked inside a parent repository!
        let is_git_repo_root = fixture.join(".git").exists()
            || Command::new("git")
                .arg("-C")
                .arg(fixture)
                .args(["rev-parse", "--is-bare-repository"])
                .output()
                .is_ok_and(|o| {
                    o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true"
                });

        if is_git_repo_root {
            let clone_status = Command::new("git")
                .args(["clone", "--quiet", "--no-hardlinks"])
                .arg(fixture)
                .arg(scratch_dir)
                .status()
                .map_err(|e| {
                    HadronError::Sandbox(format!("git clone bench fixture failed: {e}"))
                })?;
            if !clone_status.success() {
                return Err(HadronError::Sandbox(format!(
                    "git clone exited non-zero for fixture '{}'",
                    fixture.display()
                )));
            }
            if let Some(rev) = task
                .git_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let co_status = Command::new("git")
                    .arg("-C")
                    .arg(scratch_dir)
                    .args(["checkout", "--quiet", "--detach", rev])
                    .status()
                    .map_err(|e| {
                        HadronError::Sandbox(format!("git checkout '{rev}' failed: {e}"))
                    })?;
                if !co_status.success() {
                    return Err(HadronError::Sandbox(format!(
                        "git checkout --detach '{rev}' failed in bench scratch clone"
                    )));
                }
            }
            // Detach origin remote so nothing in scratch can push or touch source_repo!
            let _ = Command::new("git")
                .arg("-C")
                .arg(scratch_dir)
                .args(["remote", "remove", "origin"])
                .status();
            return Ok(());
        }

        copy_fixture_tree(fixture, scratch_dir)?;
        init_ephemeral_git_repo(scratch_dir)?;
        return Ok(());
    }

    // Greenfield Rust 2024 crate bootstrap
    std::fs::create_dir_all(scratch_dir.join("src"))?;
    let pkg_name = format!(
        "bench_{}",
        sanitize_bench_slug(&task.id)
            .to_ascii_lowercase()
            .replace('-', "_")
    );
    let mut manifest = format!(
        "[package]\nname = \"{pkg_name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\n"
    );
    for (dep, ver) in &task.dependencies {
        let _ = writeln!(manifest, "{dep} = \"{ver}\"");
    }
    let _ = writeln!(manifest, "\n[dev-dependencies]");
    if task.include_proptest && !task.dev_dependencies.contains_key("proptest") {
        let _ = writeln!(manifest, "proptest = \"1.6\"");
    }
    for (dep, ver) in &task.dev_dependencies {
        let _ = writeln!(manifest, "{dep} = \"{ver}\"");
    }
    std::fs::write(scratch_dir.join("Cargo.toml"), manifest)?;
    std::fs::write(
        scratch_dir.join("src/lib.rs"),
        "//! Hadron-RS benchmark baseline crate.\n",
    )?;
    init_ephemeral_git_repo(scratch_dir)?;
    Ok(())
}

fn copy_fixture_tree(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "target" || name == ".git" || name == ".hadron" {
            continue;
        }
        let ty = entry.file_type()?;
        let s = entry.path();
        let d = dst.join(&name);
        if ty.is_dir() {
            copy_fixture_tree(&s, &d)?;
        } else if ty.is_file() {
            std::fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

fn init_ephemeral_git_repo(dir: &Path) -> Result<()> {
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "bench@hadron.local"][..],
        &["config", "user.name", "HadronBench"][..],
        &["add", "-A"][..],
        &["commit", "-qm", "bench fixture baseline"][..],
    ] {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .map_err(|e| HadronError::Sandbox(format!("git {:?} failed: {e}", args)))?;
        if !status.success() {
            return Err(HadronError::Sandbox(format!(
                "git {:?} exited non-zero in '{}'",
                args,
                dir.display()
            )));
        }
    }
    Ok(())
}

pub type BenchAdapterPorts = (Arc<dyn MemoryPort>, Arc<dyn SandboxPort>, Arc<dyn LlmPort>);

/// Executes all trials in `spec`, archives `events.jsonl` + `RunDossier` + `extracted.patch`,
/// removes `/tmp/hadron-bench-<suite_id>/<trial>` working trees, and writes
/// `BENCHMARK-REPORT.md`, `benchmark.json`, and `benchmark.csv` into `out_dir` (`D22`).
pub async fn execute_bench_suite<F>(
    spec: &BenchSuiteSpec,
    base_cfg: &HadronConfig,
    out_dir: &Path,
    scratch_base: &Path,
    mut build_ports: F,
) -> Result<BenchSuiteReport>
where
    F: FnMut(&HadronConfig) -> Result<BenchAdapterPorts>,
{
    let abs_out_dir = absolutize_bench_path(out_dir);
    std::fs::create_dir_all(&abs_out_dir)?;
    let (scratch_root, planned_trials) = spec.plan_trials(base_cfg, &abs_out_dir, scratch_base)?;
    let mut outcomes = Vec::with_capacity(planned_trials.len());
    // Cache one live `(MemoryPort, SandboxPort, LlmPort)` per `(cell, repeat)` chain (`D24`)
    // so `McpStdioAdapter` keeps `TrajectoryBuffer` & `fastembed` live across `Ep1 -> ... -> EpN`!
    let mut chain_ports_cache: HashMap<String, BenchAdapterPorts> = HashMap::new();

    for trial in planned_trials {
        std::fs::create_dir_all(&trial.archive_dir)?;
        if let Some(cdir) = &trial.cerebro_data_dir {
            std::fs::create_dir_all(cdir)?;
        }
        materialize_bench_scratch_workspace(&trial.task, &trial.scratch_workspace_dir)?;

        let run_id = Uuid::new_v4();
        // Pre-create `events.jsonl` and publish live `latest.json` / `latest.jsonl` pointers into
        // `$HADRON_DATA_DIR/runs` and `<cwd>/.hadron/runs` so `hadron top` and `hadron viz` attach
        // and auto-follow live benchmark cells with zero extra flags!
        let live_run_dir = trial.config.data_dir.join("runs").join(run_id.to_string());
        let _ = std::fs::create_dir_all(&live_run_dir);
        let live_events_path = live_run_dir.join("events.jsonl");
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&live_events_path);
        publish_external_latest_pointer(
            &base_cfg.data_dir.join("runs"),
            run_id,
            &trial.scratch_workspace_dir,
            &live_events_path,
        );
        if let Ok(cwd) = std::env::current_dir()
            && cwd.join(".hadron").is_dir()
        {
            publish_external_latest_pointer(
                &cwd.join(".hadron").join("runs"),
                run_id,
                &trial.scratch_workspace_dir,
                &live_events_path,
            );
        }

        let started_wall = std::time::Instant::now();
        let (memory, sandbox, llm) = if let Some(ck) = &trial.chain_key {
            if let Some(cached) = chain_ports_cache.get(ck) {
                cached.clone()
            } else {
                let built = build_ports(&trial.config)?;
                chain_ports_cache.insert(ck.clone(), built.clone());
                built
            }
        } else {
            build_ports(&trial.config)?
        };
        let memory_for_stats = memory.clone();
        let bus = Arc::new(BroadcastEventBus::default());
        let coord = OrganismCoordinator::new(trial.config.clone(), memory, sandbox, llm, bus);

        let wavefront_auto = trial
            .task
            .wavefront
            .as_deref()
            .is_some_and(|w| w.trim().eq_ignore_ascii_case("auto"));
        let target_package =
            (trial.task.packages.len() == 1).then(|| trial.task.packages[0].clone());

        let run_res = coord
            .inject_and_run(RunRequest {
                run_id: Some(run_id),
                task: trial.task.prompt.clone(),
                workspace_path: trial.scratch_workspace_dir.clone(),
                target_ring: trial.task.target_ring,
                // Source repo is NEVER touched (`scratch_workspace_dir` is an isolated `/tmp` clone)
                apply_on_extract: false,
                target_package,
                target_packages: trial.task.packages.clone(),
                wavefront_auto,
                focus_paths: trial.task.focus_paths.clone(),
                reaction: Some(trial.reaction.clone()),
            })
            .await;
        let wall_ms = started_wall.elapsed().as_millis() as u64;
        let run_extracted = run_res.as_ref().is_ok_and(|r| r.extracted);
        if trial.dream_after_episode && !run_extracted {
            // When `run_extracted == true`, `finalize_run` already ran `$0` `auto_micro_dream` inside
            // the flight recording; run fallback `$0` dream on non-extracted chain episodes so BTSP/RPE
            // trauma still consolidates before `Ep k+1` (`D24`)!
            let _ = memory_for_stats
                .trigger_dream_with_budget(Some(HADRON_DREAM_AGENT_ID), 0)
                .await;
        }
        let cortex_snap = memory_for_stats.cortex_stats().await.unwrap_or_default();

        // Locate recorded `events.jsonl` from scratch workspace or bench_data
        let scratch_events = trial
            .scratch_workspace_dir
            .join(".hadron/runs")
            .join(run_id.to_string())
            .join("events.jsonl");
        let data_events = trial
            .config
            .data_dir
            .join("runs")
            .join(run_id.to_string())
            .join("events.jsonl");
        let src_events = if scratch_events.is_file() {
            Some(scratch_events)
        } else if data_events.is_file() {
            Some(data_events)
        } else {
            None
        };

        let dossier = if let Some(ev_path) = &src_events {
            let archived_events = trial.archive_dir.join("events.jsonl");
            let _ = std::fs::copy(ev_path, &archived_events);
            // Retarget observer `latest.{json,jsonl}` onto permanent `archived_events` before `/tmp` scratch teardown!
            publish_external_latest_pointer(
                &base_cfg.data_dir.join("runs"),
                run_id,
                &trial.archive_dir,
                &archived_events,
            );
            if let Ok(cwd) = std::env::current_dir()
                && cwd.join(".hadron").is_dir()
            {
                publish_external_latest_pointer(
                    &cwd.join(".hadron").join("runs"),
                    run_id,
                    &trial.archive_dir,
                    &archived_events,
                );
            }
            let envs = read_flight_events_since(&archived_events, 0).unwrap_or_default();
            let d = RunDossier::from_envelopes(&envs);
            if let Ok(dj) = d.to_json() {
                let _ = std::fs::write(trial.archive_dir.join("dossier.json"), dj);
            }
            let _ = std::fs::write(trial.archive_dir.join("dossier.md"), d.to_markdown());
            Some(d)
        } else {
            None
        };

        let outcome = match run_res {
            Ok(rep) => {
                if let Some(diff) = &rep.extracted_diff {
                    let _ = std::fs::write(trial.archive_dir.join("extracted.patch"), diff);
                }
                let (cloud_tok, local_tok, offload_pct, sps_first, coulomb, backtracks, mean_comp) =
                    if let Some(d) = &dossier {
                        (
                            d.cloud_tokens,
                            d.local_tokens,
                            d.local_offload_pct,
                            d.first_pass_sps_collision,
                            d.coulomb_ignitions,
                            d.cross_crate_backtracks,
                            d.particles.mean_active_composite,
                        )
                    } else {
                        (
                            rep.total_tokens_used,
                            0,
                            0.0,
                            None,
                            0,
                            0,
                            rep.final_composite,
                        )
                    };
                BenchTrialOutcome {
                    trial_index: trial.trial_index,
                    trial_id: trial.trial_id,
                    cell_label: trial.cell_label,
                    reaction: trial.reaction,
                    task_id: trial.task_id,
                    repeat: trial.repeat,
                    episode_index: trial.episode_index,
                    episode_chain: trial.chain_key.is_some(),
                    run_id: Some(rep.run_id),
                    extracted: rep.extracted,
                    final_ring: rep.final_ring,
                    total_orbits: rep.total_orbits,
                    wall_ms,
                    total_tokens: rep.total_tokens_used,
                    cloud_tokens: cloud_tok,
                    local_tokens: local_tok,
                    local_offload_pct: offload_pct,
                    first_pass_sps_collision: sps_first,
                    coulomb_ignitions: coulomb,
                    cross_crate_backtracks: backtracks,
                    mean_active_composite: mean_comp,
                    jepa_steps: cortex_snap
                        .associative_steps()
                        .max(dossier.as_ref().map_or(0, |d| d.cognitive.jepa_steps)),
                    cerebellum_steps: cortex_snap
                        .cerebellum_steps()
                        .max(dossier.as_ref().map_or(0, |d| d.cognitive.cerebellum_steps)),
                    maturity_gamma: cortex_snap
                        .maturity_gamma
                        .max(dossier.as_ref().map_or(0.0, |d| d.cognitive.maturity_gamma)),
                    btsp_memories: cortex_snap
                        .btsp_memories
                        .max(dossier.as_ref().map_or(0, |d| d.cognitive.btsp_plateaus)),
                    rpe_alerts: cortex_snap
                        .rpe_alerts
                        .max(dossier.as_ref().map_or(0, |d| d.cognitive.rpe_alerts)),
                    topology_simplices: cortex_snap.topology_simplices,
                    topology_3_cycles: cortex_snap.topology_3_cycles,
                    topology_unconed_cavities: cortex_snap.topology_unconed_cavities,
                    topology_euler_char: cortex_snap.topology_euler_char,
                    archive_dir: trial.archive_dir,
                    error: None,
                }
            }
            Err(err) => {
                let (orbits, tot_tok, cloud_tok, local_tok, offload_pct, sps_first, coulomb, bt) =
                    if let Some(d) = &dossier {
                        (
                            d.total_orbits,
                            d.total_tokens,
                            d.cloud_tokens,
                            d.local_tokens,
                            d.local_offload_pct,
                            d.first_pass_sps_collision,
                            d.coulomb_ignitions,
                            d.cross_crate_backtracks,
                        )
                    } else {
                        (0, 0, 0, 0, 0.0, None, 0, 0)
                    };
                BenchTrialOutcome {
                    trial_index: trial.trial_index,
                    trial_id: trial.trial_id,
                    cell_label: trial.cell_label,
                    reaction: trial.reaction,
                    task_id: trial.task_id,
                    repeat: trial.repeat,
                    episode_index: trial.episode_index,
                    episode_chain: trial.chain_key.is_some(),
                    run_id: Some(run_id),
                    extracted: false,
                    final_ring: RingKind::Linac,
                    total_orbits: orbits,
                    wall_ms,
                    total_tokens: tot_tok,
                    cloud_tokens: cloud_tok,
                    local_tokens: local_tok,
                    local_offload_pct: offload_pct,
                    first_pass_sps_collision: sps_first,
                    coulomb_ignitions: coulomb,
                    cross_crate_backtracks: bt,
                    mean_active_composite: 0.0,
                    jepa_steps: cortex_snap.associative_steps(),
                    cerebellum_steps: cortex_snap.cerebellum_steps(),
                    maturity_gamma: cortex_snap.maturity_gamma,
                    btsp_memories: cortex_snap.btsp_memories,
                    rpe_alerts: cortex_snap.rpe_alerts,
                    topology_simplices: cortex_snap.topology_simplices,
                    topology_3_cycles: cortex_snap.topology_3_cycles,
                    topology_unconed_cavities: cortex_snap.topology_unconed_cavities,
                    topology_euler_char: cortex_snap.topology_euler_char,
                    archive_dir: trial.archive_dir,
                    error: Some(err.to_string()),
                }
            }
        };

        let _ = std::fs::remove_dir_all(&trial.scratch_workspace_dir);
        outcomes.push(outcome);
    }

    let _ = std::fs::remove_dir_all(&scratch_root);

    let report = BenchSuiteReport::from_outcomes(
        spec.suite_id.clone(),
        spec.description.clone(),
        out_dir.to_path_buf(),
        &spec.matrix,
        outcomes,
    );

    if let Ok(json_str) = report.to_json() {
        std::fs::write(out_dir.join("benchmark.json"), json_str)?;
    }
    std::fs::write(out_dir.join("benchmark.csv"), report.to_csv())?;
    std::fs::write(out_dir.join("BENCHMARK-REPORT.md"), report.to_markdown())?;

    Ok(report)
}

impl BenchSuiteReport {
    pub fn from_outcomes(
        suite_id: String,
        description: String,
        out_dir: PathBuf,
        matrix: &[BenchMatrixCell],
        trials: Vec<BenchTrialOutcome>,
    ) -> Self {
        let total_trials = trials.len();
        let extracted_trials = trials.iter().filter(|t| t.extracted).count();

        let mut cells = Vec::with_capacity(matrix.len());
        for cell in matrix {
            let cell_trials: Vec<&BenchTrialOutcome> = trials
                .iter()
                .filter(|t| t.cell_label == cell.label)
                .collect();
            let n = cell_trials.len();
            let ex: Vec<&&BenchTrialOutcome> = cell_trials.iter().filter(|t| t.extracted).collect();
            let ex_n = ex.len();

            let extraction_rate = if n == 0 { 0.0 } else { ex_n as f64 / n as f64 };
            let total_orbits_sum: u64 = cell_trials.iter().map(|t| u64::from(t.total_orbits)).sum();
            let mean_orbits = if n == 0 {
                0.0
            } else {
                (total_orbits_sum as f64 / n as f64) as f32
            };
            let ex_orbits_sum: u64 = ex.iter().map(|t| u64::from(t.total_orbits)).sum();
            let extracted_mean_orbits = if ex_n == 0 {
                0.0
            } else {
                (ex_orbits_sum as f64 / ex_n as f64) as f32
            };

            let wall_sum: u128 = cell_trials.iter().map(|t| u128::from(t.wall_ms)).sum();
            let mean_wall_ms = if n == 0 {
                0
            } else {
                (wall_sum / n as u128) as u64
            };

            let total_tokens: u64 = cell_trials
                .iter()
                .fold(0u64, |a, t| a.saturating_add(t.total_tokens));
            let mean_tokens = if n == 0 { 0 } else { total_tokens / n as u64 };
            let ex_tokens_sum: u128 = ex.iter().map(|t| u128::from(t.total_tokens)).sum();
            let extracted_mean_tokens = if ex_n == 0 {
                0
            } else {
                (ex_tokens_sum / ex_n as u128) as u64
            };

            let cloud_tokens: u64 = cell_trials
                .iter()
                .fold(0u64, |a, t| a.saturating_add(t.cloud_tokens));
            let local_tokens: u64 = cell_trials
                .iter()
                .fold(0u64, |a, t| a.saturating_add(t.local_tokens));
            let loc_sum = u128::from(cloud_tokens) + u128::from(local_tokens);
            let local_offload_pct = if loc_sum == 0 {
                0.0
            } else {
                (local_tokens as f64 / loc_sum as f64) * 100.0
            };

            let sps_observed: Vec<bool> = cell_trials
                .iter()
                .filter_map(|t| t.first_pass_sps_collision)
                .collect();
            let first_pass_sps_rate = if sps_observed.is_empty() {
                0.0
            } else {
                sps_observed.iter().filter(|&&p| p).count() as f64 / sps_observed.len() as f64
            };

            let total_coulomb_ignitions: u64 = cell_trials
                .iter()
                .fold(0u64, |a, t| a.saturating_add(t.coulomb_ignitions));
            let ex_comp_sum: f64 = ex
                .iter()
                .map(|t| {
                    if t.mean_active_composite.is_finite() {
                        f64::from(t.mean_active_composite)
                    } else {
                        0.0
                    }
                })
                .sum();
            let extracted_mean_composite = if ex_n == 0 {
                0.0
            } else {
                (ex_comp_sum / ex_n as f64) as f32
            };

            cells.push(BenchCellSummary {
                cell_label: cell.label.clone(),
                reaction: cell.reaction.clone(),
                trials: n,
                extracted_trials: ex_n,
                extraction_rate,
                mean_orbits,
                extracted_mean_orbits,
                mean_wall_ms,
                mean_tokens,
                extracted_mean_tokens,
                total_tokens,
                cloud_tokens,
                local_tokens,
                local_offload_pct,
                first_pass_sps_rate,
                total_coulomb_ignitions,
                extracted_mean_composite,
            });
        }

        Self {
            suite_id,
            description,
            generated_at: Utc::now(),
            out_dir,
            total_trials,
            extracted_trials,
            cells,
            trials,
        }
    }

    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    pub fn to_csv(&self) -> String {
        let mut out = String::from(
            "trial_index,trial_id,cell_label,reaction,episode_index,episode_chain,task_id,repeat,run_id,extracted,final_ring,total_orbits,wall_ms,total_tokens,cloud_tokens,local_tokens,local_offload_pct,first_pass_sps_collision,coulomb_ignitions,cross_crate_backtracks,mean_active_composite,jepa_steps,cerebellum_steps,maturity_gamma,btsp_memories,rpe_alerts,error\n",
        );
        for t in &self.trials {
            let run_str = t.run_id.map(|u| u.to_string()).unwrap_or_default();
            let ep_str = t.episode_index.map(|e| e.to_string()).unwrap_or_default();
            let sps_str = match t.first_pass_sps_collision {
                Some(true) => "true",
                Some(false) => "false",
                None => "",
            };
            let err_str = t.error.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.2},{},{},{},{:.4},{},{},{:.4},{},{},{}",
                t.trial_index,
                csv_escape(&t.trial_id),
                csv_escape(&t.cell_label),
                csv_escape(&t.reaction),
                ep_str,
                t.episode_chain,
                csv_escape(&t.task_id),
                t.repeat,
                run_str,
                t.extracted,
                t.final_ring.as_str(),
                t.total_orbits,
                t.wall_ms,
                t.total_tokens,
                t.cloud_tokens,
                t.local_tokens,
                t.local_offload_pct,
                sps_str,
                t.coulomb_ignitions,
                t.cross_crate_backtracks,
                t.mean_active_composite,
                t.jepa_steps,
                t.cerebellum_steps,
                t.maturity_gamma,
                t.btsp_memories,
                t.rpe_alerts,
                csv_escape(err_str),
            );
        }
        out
    }

    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "# Hadron-RS Benchmark Matrix Report: `{}`",
            self.suite_id
        );
        if !self.description.trim().is_empty() {
            let _ = writeln!(out, "\n> {}", self.description.trim());
        }
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "- **Generated At**: `{}`",
            self.generated_at.to_rfc3339()
        );
        let _ = writeln!(
            out,
            "- **Extracted / Total Trials**: `{}/{}` (`{:.1}%`)",
            self.extracted_trials,
            self.total_trials,
            if self.total_trials == 0 {
                0.0
            } else {
                (self.extracted_trials as f64 / self.total_trials as f64) * 100.0
            }
        );
        let _ = writeln!(
            out,
            "- **Artifacts Directory**: `{}`\n",
            self.out_dir.display()
        );

        let _ = writeln!(out, "## Cell Summary Matrix\n");
        let _ = writeln!(
            out,
            "| Cell | Reaction | Extracted | Mean Orbits (Extr) | Mean Wall (s) | Mean Tokens (Extr) | Cloud / Local Tokens | Local Offload | 1st-Pass SPS | Coulomb Ignitions | Extracted E_comp |"
        );
        let _ = writeln!(
            out,
            "| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
        );
        for c in &self.cells {
            let _ = writeln!(
                out,
                "| `{}` | `{}` | {}/{} ({:.0}%) | {:.2} | {:.1}s | {} | {} / {} | {:.1}% | {:.0}% | {} | {:.3} |",
                c.cell_label.replace('|', "\\|"),
                c.reaction.replace('|', "\\|"),
                c.extracted_trials,
                c.trials,
                c.extraction_rate * 100.0,
                c.extracted_mean_orbits,
                c.mean_wall_ms as f64 / 1000.0,
                c.extracted_mean_tokens,
                c.cloud_tokens,
                c.local_tokens,
                c.local_offload_pct,
                c.first_pass_sps_rate * 100.0,
                c.total_coulomb_ignitions,
                c.extracted_mean_composite,
            );
        }

        let has_cognitive_lift = self.trials.iter().any(|t| {
            t.episode_chain
                || t.episode_index.is_some()
                || t.jepa_steps > 0
                || t.btsp_memories > 0
                || t.rpe_alerts > 0
        });
        if has_cognitive_lift {
            let _ = writeln!(
                out,
                "\n## Episode-1 -> Episode-N Cognitive Learning Lift (D24)\n"
            );
            let _ = writeln!(
                out,
                "| Cell | Mode | Rep | Ep # | Task | Extracted | Orbits | Wall (s) | Tokens | 1st-Pass SPS | BTSP ★ | RPE ! | JEPA (assoc/cereb) | γ_mat | Δ Orbits vs Ep1 | Δ Tokens vs Ep1 |"
            );
            let _ = writeln!(
                out,
                "| :--- | :--- | ---: | ---: | :--- | :---: | ---: | ---: | ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: |"
            );

            // Track Episode-1 baseline `(cell_label, repeat) -> (orbits, tokens)` for sequential lift deltas!
            let mut ep1_baselines: HashMap<(String, usize), (u32, u64)> = HashMap::new();
            for t in &self.trials {
                let key = (t.cell_label.clone(), t.repeat);
                ep1_baselines
                    .entry(key.clone())
                    .or_insert((t.total_orbits, t.total_tokens));
            }
            for t in &self.trials {
                let (base_orb, base_tok) = ep1_baselines
                    .get(&(t.cell_label.clone(), t.repeat))
                    .copied()
                    .unwrap_or((t.total_orbits, t.total_tokens));
                let delta_orb = i64::from(t.total_orbits) - i64::from(base_orb);
                let delta_tok_pct = if base_tok > 0 {
                    ((t.total_tokens as f64 - base_tok as f64) / base_tok as f64) * 100.0
                } else {
                    0.0
                };
                let mode = if t.episode_chain {
                    "warm-chain"
                } else {
                    "cold-iso"
                };
                let ep_disp = t
                    .episode_index
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "-".to_string());
                let sps_badge = match t.first_pass_sps_collision {
                    Some(true) => "pass",
                    Some(false) => "heal",
                    None => "n/a",
                };
                let _ = writeln!(
                    out,
                    "| `{}` | `{}` | {} | {} | `{}` | {} | {} | {:.1}s | {} | {} | {} | {} | {}/{} | {:.3} | {:+} | {:+.1}% |",
                    t.cell_label.replace('|', "\\|"),
                    mode,
                    t.repeat,
                    ep_disp,
                    t.task_id.replace('|', "\\|"),
                    if t.extracted { "yes" } else { "no" },
                    t.total_orbits,
                    t.wall_ms as f64 / 1000.0,
                    t.total_tokens,
                    sps_badge,
                    t.btsp_memories,
                    t.rpe_alerts,
                    t.jepa_steps,
                    t.cerebellum_steps,
                    t.maturity_gamma,
                    delta_orb,
                    delta_tok_pct,
                );
            }
        }

        let _ = writeln!(out, "\n## Per-Trial Ledger\n");
        let _ = writeln!(
            out,
            "| # | Cell | Task | Rep | Run ID | Extracted | Orbits | Wall (s) | Tokens (Cloud / Local) | 1st-Pass SPS | Coulomb | E_comp |"
        );
        let _ = writeln!(
            out,
            "| ---: | :--- | :--- | ---: | :--- | :---: | ---: | ---: | ---: | :---: | ---: | ---: |"
        );
        for t in &self.trials {
            let short_run = t
                .run_id
                .map(|u| {
                    let s = u.to_string();
                    s[..8].to_string()
                })
                .unwrap_or_else(|| "n/a".to_string());
            let sps_badge = match t.first_pass_sps_collision {
                Some(true) => "pass",
                Some(false) => "heal",
                None => "n/a",
            };
            let _ = writeln!(
                out,
                "| {} | `{}` | `{}` | {} | `{}` | {} | {} | {:.1}s | {} ({} / {}) | {} | {} | {:.3} |",
                t.trial_index,
                t.cell_label.replace('|', "\\|"),
                t.task_id.replace('|', "\\|"),
                t.repeat,
                short_run,
                if t.extracted { "yes" } else { "no" },
                t.total_orbits,
                t.wall_ms as f64 / 1000.0,
                t.total_tokens,
                t.cloud_tokens,
                t.local_tokens,
                sps_badge,
                t.coulomb_ignitions,
                t.mean_active_composite,
            );
        }

        out
    }
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AstAuditReport, BunchPlan, CollimatorReport, DetectorReport, FileMutation, PlannedModule,
        Polarity,
    };
    use crate::ports::{
        BunchWorktrees, CoherenceRequest, CoherenceVerdict, DreamReport, LandlockStatus,
        ModelDescriptor, RecallQuery, RecalledMemory, RememberRequest, RfImpulseResponse,
        RfPromptContext, StoreSkillRequest,
    };
    use async_trait::async_trait;

    struct MockBenchMemory;
    #[async_trait]
    impl MemoryPort for MockBenchMemory {
        async fn bootstrap_session(&self, _: &str, _: &str) -> Result<String> {
            Ok("ok".into())
        }
        async fn remember(&self, _: RememberRequest) -> Result<String> {
            Ok("m1".into())
        }
        async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledMemory>> {
            Ok(Vec::new())
        }
        async fn store_repair_skill(&self, _: StoreSkillRequest) -> Result<String> {
            Ok("s1".into())
        }
        async fn record_skill_outcome(&self, _: &str, _: bool) -> Result<()> {
            Ok(())
        }
        async fn ingest_reference_file(&self, _: &Path, _: Vec<String>) -> Result<usize> {
            Ok(0)
        }
        async fn trigger_dream(&self, _: Option<&str>) -> Result<DreamReport> {
            Ok(DreamReport::default())
        }
    }

    struct MockBenchSandbox;
    #[async_trait]
    impl SandboxPort for MockBenchSandbox {
        fn landlock_status(&self) -> LandlockStatus {
            LandlockStatus::DisabledByConfig
        }
        async fn prepare_bunch_worktrees(
            &self,
            source_repo: &Path,
            _run_id: Uuid,
            bunch_id: Uuid,
        ) -> Result<BunchWorktrees> {
            let root = source_repo.join(".hadron/mock_wt");
            let m = root.join("matter");
            let a = root.join("antimatter");
            let c = root.join("collider");
            let t = root.join("target");
            for d in [&m, &a, &c, &t] {
                std::fs::create_dir_all(d.join("src"))?;
                std::fs::create_dir_all(d.join("tests"))?;
            }
            Ok(BunchWorktrees {
                bunch_id,
                matter_dir: m,
                antimatter_dir: a,
                collider_dir: c,
                shared_target_dir: t,
            })
        }
        async fn apply_owned_mutations(
            &self,
            wt: &Path,
            _owned: &[PathBuf],
            mutations: &[FileMutation],
            _del: &[PathBuf],
        ) -> Result<()> {
            for f in mutations {
                let p = wt.join(&f.path);
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(p, &f.content)?;
            }
            Ok(())
        }
        async fn seed_contract_files(
            &self,
            wt: &BunchWorktrees,
            files: &[FileMutation],
        ) -> Result<()> {
            for d in [&wt.matter_dir, &wt.antimatter_dir, &wt.collider_dir] {
                self.apply_owned_mutations(d, &[], files, &[]).await?;
            }
            Ok(())
        }
        async fn sync_collider_worktree(
            &self,
            _wt: &BunchWorktrees,
            _m: &[PathBuf],
            _a: &[PathBuf],
        ) -> Result<()> {
            Ok(())
        }
        async fn run_collimator(
            &self,
            _wt: &Path,
            _target: &Path,
            _paths: &[PathBuf],
            _pol: Polarity,
            _base: usize,
        ) -> Result<CollimatorReport> {
            Ok(CollimatorReport {
                compiled: true,
                warning_count: 0,
                error_count: 0,
                diagnostics: Vec::new(),
                ast_audit: AstAuditReport {
                    loc: 24,
                    total_fn_count: 2,
                    stub_fn_count: 0,
                    assertion_count: 4,
                    canonical_ast_hash: 0x1234,
                    pub_api_hash: 0x5678,
                    ..Default::default()
                },
            })
        }
        async fn run_detector(
            &self,
            _wt: &Path,
            _target: &Path,
            _ring: RingKind,
        ) -> Result<DetectorReport> {
            Ok(DetectorReport {
                passed: true,
                total_tests: 4,
                passed_tests: 4,
                failed_tests: 0,
                ..Default::default()
            })
        }
        fn audit_paths(
            &self,
            _wt: &Path,
            _paths: &[PathBuf],
            _pol: Polarity,
            _base: usize,
        ) -> Result<AstAuditReport> {
            Ok(AstAuditReport::default())
        }
        async fn extract_verified_diff(
            &self,
            _src: &Path,
            _col: &Path,
            _run_id: Uuid,
            _apply: bool,
        ) -> Result<String> {
            Ok("--- a/src/lib.rs\n+++ b/src/lib.rs\n+// verified bench patch\n".into())
        }
        async fn cleanup_bunch_worktrees(&self, _src: &Path, _wt: &BunchWorktrees) -> Result<()> {
            Ok(())
        }
    }

    struct MockBenchLlm;
    #[async_trait]
    impl LlmPort for MockBenchLlm {
        async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
            Ok(vec![ModelDescriptor {
                id: "mock".into(),
                display_name: None,
                provider: crate::config::ProviderKind::OpenAiCompat,
                owned_by: Some("hadron-mock".into()),
            }])
        }
        async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
            match ctx.ring {
                RingKind::Linac => Ok(RfImpulseResponse {
                    summary: "bench contract".into(),
                    files: vec![
                        FileMutation {
                            path: PathBuf::from("src/lib.rs"),
                            content:
                                "pub mod algo;\npub fn compute(x: u32) -> u32 { algo::run(x) }"
                                    .into(),
                        },
                        FileMutation {
                            path: PathBuf::from("src/algo.rs"),
                            content: "pub fn run(x: u32) -> u32 { x + 1 }".into(),
                        },
                    ],
                    delete_files: Vec::new(),
                    bunch_plan: Some(BunchPlan {
                        goal_summary: "bench".into(),
                        contract_paths: vec![PathBuf::from("src/lib.rs")],
                        modules: vec![PlannedModule {
                            module_name: "algo".into(),
                            matter_paths: vec![PathBuf::from("src/algo.rs")],
                            antimatter_paths: vec![PathBuf::from("tests/algo_adv.rs")],
                            depends_on: Vec::new(),
                        }],
                    }),
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 150,
                }),
                _ => Ok(RfImpulseResponse {
                    summary: "bench impl".into(),
                    files: vec![FileMutation {
                        path: ctx
                            .allowed_owned_paths
                            .first()
                            .cloned()
                            .unwrap_or_else(|| PathBuf::from("src/algo.rs")),
                        content: "pub fn run(x: u32) -> u32 { x + 1 }".into(),
                    }],
                    delete_files: Vec::new(),
                    bunch_plan: None,
                    applied_skill_id: None,
                    contract_amendment_requested: None,
                    contract_compliant: false,
                    tokens_used: 200,
                }),
            }
        }
        async fn evaluate_coherence(&self, _req: &CoherenceRequest) -> Result<CoherenceVerdict> {
            Ok(CoherenceVerdict {
                coherence_score: 0.98,
                rationale: "ok".into(),
                tokens_used: 80,
            })
        }
    }

    #[tokio::test]
    async fn dry_run_and_execute_bench_suite_leave_source_fixture_untouched_and_emit_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let fixture_repo = tmp.path().join("source_fixture");
        std::fs::create_dir_all(fixture_repo.join("src")).unwrap();
        std::fs::write(
            fixture_repo.join("Cargo.toml"),
            "[package]\nname = \"fix\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        let orig_lib = "pub fn untouched_baseline() -> u32 { 42 }\n";
        std::fs::write(fixture_repo.join("src/lib.rs"), orig_lib).unwrap();
        init_ephemeral_git_repo(&fixture_repo).unwrap();

        let hybrid_cfg_path = tmp.path().join("hybrid_override.toml");
        std::fs::write(
            &hybrid_cfg_path,
            r#"
            [llm]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            default_model = "gemini-helium"

            [llm.pools.local_pool]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:8888/v1"
            locality = "local"
            max_concurrent = 2

            [topology.elements.helium]
            pool = "local_pool"
            model = "qwen3-coder-30b-a3b"
            "#,
        )
        .unwrap();

        let suite_toml = format!(
            r#"
            suite_id = "unit-matrix-v09"
            description = "Cloud vs Hybrid mock matrix verification"

            [[tasks]]
            id = "fixture-slice"
            prompt = "Add algo module"
            fixture_path = "{}"
            git_ref = "HEAD"

            [[matrix]]
            label = "cloud-triple-alpha"
            reaction = "triple_alpha"
            repeats = 1

            [[matrix]]
            label = "hybrid-oxygen"
            reaction = "oxygen"
            config_override = "{}"
            repeats = 1
            "#,
            fixture_repo.display(),
            hybrid_cfg_path.display()
        );
        let spec = BenchSuiteSpec::from_toml_str(&suite_toml, Some(tmp.path())).unwrap();
        let out_dir = tmp.path().join("bench_out");
        let scratch_base = tmp.path().join("scratch_tmp");
        let base_cfg = HadronConfig {
            llm: crate::config::LlmConfig {
                locality: Some(crate::config::EndpointLocality::Cloud),
                ..Default::default()
            },
            ..Default::default()
        };

        // 1. Dry-run expands 2 trials without running any LLM or touching disk
        let dry = spec
            .dry_run_plan(&base_cfg, &out_dir, &scratch_base)
            .unwrap();
        assert_eq!(dry.total_trials, 2);
        assert!(dry.to_markdown().contains("hybrid-oxygen"));
        assert!(
            dry.trials[1]
                .reachable_pools
                .contains(&"local_pool".to_string())
        );

        // 2. Full mock execution runs both cells, tracks Cloud vs Local offload, writes MD/JSON/CSV,
        //    cleans up scratch clones, and leaves `fixture_repo` 100% untouched!
        let report = execute_bench_suite(&spec, &base_cfg, &out_dir, &scratch_base, |_cfg| {
            Ok((
                Arc::new(MockBenchMemory),
                Arc::new(MockBenchSandbox),
                Arc::new(MockBenchLlm),
            ))
        })
        .await
        .unwrap();

        assert_eq!(report.total_trials, 2);
        assert_eq!(report.extracted_trials, 2);
        assert_eq!(report.cells[0].local_tokens, 0);
        assert!(report.cells[0].cloud_tokens > 0);
        assert!(
            report.cells[1].local_tokens > 0 && report.cells[1].cloud_tokens > 0,
            "hybrid-oxygen cell must record both local Helium tokens and cloud Carbon tokens!"
        );
        assert!(out_dir.join("BENCHMARK-REPORT.md").is_file());
        assert!(out_dir.join("benchmark.json").is_file());
        assert!(out_dir.join("benchmark.csv").is_file());
        assert!(!scratch_base.join("hadron-bench-unit-matrix-v09").exists());

        // Source fixture repository is completely untouched!
        assert_eq!(
            std::fs::read_to_string(fixture_repo.join("src/lib.rs")).unwrap(),
            orig_lib
        );
    }

    #[tokio::test]
    async fn episode_chain_reuses_persistent_memory_port_isolates_cold_cells_and_renders_lift_table()
     {
        use crate::ports::CortexStatsSnapshot;
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

        struct ChainCountingMemory {
            instance_id: usize,
            dreams: AtomicU64,
            episodes: AtomicU64,
        }
        #[async_trait]
        impl MemoryPort for ChainCountingMemory {
            async fn bootstrap_session(&self, _: &str, _: &str) -> Result<String> {
                Ok("## Skills\n- Warm chain skill\n".into())
            }
            async fn remember(&self, _: RememberRequest) -> Result<String> {
                Ok("m_chain".into())
            }
            async fn recall(&self, _: RecallQuery) -> Result<Vec<RecalledMemory>> {
                Ok(Vec::new())
            }
            async fn store_repair_skill(&self, _: StoreSkillRequest) -> Result<String> {
                Ok("s_chain".into())
            }
            async fn record_skill_outcome(&self, _: &str, _: bool) -> Result<()> {
                Ok(())
            }
            async fn ingest_reference_file(&self, _: &Path, _: Vec<String>) -> Result<usize> {
                Ok(0)
            }
            async fn episode_start(&self, _: &str, _: &str) -> Result<String> {
                self.episodes.fetch_add(1, Ordering::SeqCst);
                Ok("ep_chain".into())
            }
            async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
                assert_eq!(agent_id, Some(HADRON_DREAM_AGENT_ID));
                let n = self.dreams.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(DreamReport {
                    summary: format!("inst={} dream={n}", self.instance_id),
                    consolidated_count: 2,
                    jepa_steps: n * 3,
                    jepa_pairs_trained: 9,
                    jepa_loss: Some(1.2),
                    cerebellum_steps: n,
                })
            }
            async fn cortex_stats(&self) -> Result<CortexStatsSnapshot> {
                let d = self.dreams.load(Ordering::SeqCst);
                let eps = self.episodes.load(Ordering::SeqCst);
                Ok(CortexStatsSnapshot {
                    total_memories: eps * 9,
                    total_links: eps * 8,
                    procedure_outcomes: eps,
                    jepa_models: vec![
                        crate::ports::JepaModelSummary {
                            model_key: "associative_v1".into(),
                            step_count: d * 3,
                            ema_loss: 1.2,
                            ema_surprise: 0.3,
                            var_surprise: 0.1,
                        },
                        crate::ports::JepaModelSummary {
                            model_key: "cerebellum_v1".into(),
                            step_count: d,
                            ema_loss: 0.5,
                            ema_surprise: 0.0,
                            var_surprise: 0.0,
                        },
                    ],
                    maturity_gamma: (d as f32) * 0.012,
                    btsp_memories: eps,
                    rpe_alerts: 0,
                    nascent_spines: d,
                    mature_rem_spines: 0,
                    topology_simplices: vec![eps * 9, eps * 8, d],
                    topology_3_cycles: d,
                    topology_unconed_cavities: d,
                    topology_euler_char: (eps * 9) as i64 - (eps * 8) as i64,
                })
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let suite_toml = r#"
            suite_id = "unit-d24-chain"
            description = "Cold vs Warm episode_chain benchmark verification"

            [[tasks]]
            id = "ep1-alpha"
            prompt = "Build alpha"

            [[tasks]]
            id = "ep2-beta"
            prompt = "Build beta"

            [[matrix]]
            label = "cold-isolated"
            reaction = "triple_alpha"
            episode_chain = false
            repeats = 1

            [[matrix]]
            label = "warm-jepa-l5"
            reaction = "triple_alpha"
            episode_chain = true
            dream_between_episodes = true
            jepa_min_steps = 3
            repeats = 1
        "#;
        let spec = BenchSuiteSpec::from_toml_str(suite_toml, Some(tmp.path())).unwrap();
        let out_dir = tmp.path().join("chain_out");
        let scratch_base = tmp.path().join("chain_scratch");
        let mut base_cfg = HadronConfig::default();
        base_cfg.cerebro.auto_micro_dream = false;

        let dry = spec
            .dry_run_plan(&base_cfg, &out_dir, &scratch_base)
            .unwrap();
        assert_eq!(dry.total_trials, 4);
        assert_eq!(dry.trials[0].episode_index, None);
        assert_eq!(dry.trials[2].episode_index, Some(1));
        assert_eq!(dry.trials[3].episode_index, Some(2));
        assert_eq!(
            dry.trials[2].cerebro_data_dir,
            dry.trials[3].cerebro_data_dir
        );
        assert_ne!(
            dry.trials[0].cerebro_data_dir,
            dry.trials[1].cerebro_data_dir
        );

        let build_calls = Arc::new(AtomicUsize::new(0));
        let build_calls_ref = build_calls.clone();
        let report = execute_bench_suite(&spec, &base_cfg, &out_dir, &scratch_base, move |_cfg| {
            let inst = build_calls_ref.fetch_add(1, Ordering::SeqCst) + 1;
            Ok((
                Arc::new(ChainCountingMemory {
                    instance_id: inst,
                    dreams: AtomicU64::new(0),
                    episodes: AtomicU64::new(0),
                }),
                Arc::new(MockBenchSandbox),
                Arc::new(MockBenchLlm),
            ))
        })
        .await
        .unwrap();

        // 2 isolated cold trials + 1 shared persistent warm chain = 3 `build_ports` invocations!
        assert_eq!(
            build_calls.load(Ordering::SeqCst),
            3,
            "warm episode_chain must reuse one persistent MemoryPort across Ep1 -> Ep2!"
        );
        assert_eq!(report.trials[0].jepa_steps, 0);
        assert_eq!(report.trials[1].jepa_steps, 0);
        assert_eq!(report.trials[2].jepa_steps, 3);
        assert_eq!(report.trials[3].jepa_steps, 6);
        assert!(report.trials[3].maturity_gamma > report.trials[2].maturity_gamma);

        let md = report.to_markdown();
        assert!(md.contains("## Episode-1 -> Episode-N Cognitive Learning Lift (D24)"));
        assert!(md.contains("`warm-chain`"));
        assert!(md.contains("`cold-iso`"));
    }

    #[test]
    fn materialize_bench_scratch_workspace_copies_fixture_subdir_inside_parent_git_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let parent_repo = tmp.path().join("parent_repo");
        let nested_fixture = parent_repo.join("benchmarks/suite/fixtures/ts-demo");
        std::fs::create_dir_all(nested_fixture.join("src")).unwrap();
        std::fs::write(
            nested_fixture.join("src/index.ts"),
            "export const X = 1n;\n",
        )
        .unwrap();
        init_ephemeral_git_repo(&parent_repo).unwrap();

        let scratch_dir = tmp.path().join("scratch_trial");
        let task = BenchTaskSpec {
            id: "nested-ts".into(),
            prompt: "Add feature".into(),
            fixture_path: Some(nested_fixture.clone()),
            git_ref: None,
            target_ring: RingKind::Lhc,
            packages: Vec::new(),
            wavefront: None,
            focus_paths: Vec::new(),
            dependencies: Default::default(),
            dev_dependencies: Default::default(),
            include_proptest: false,
            mass_ceiling_loc: None,
        };
        materialize_bench_scratch_workspace(&task, &scratch_dir).unwrap();
        assert!(scratch_dir.join(".git").exists());
        assert!(scratch_dir.join("src/index.ts").is_file());
    }
}
