//! `D25` (`S48`) — Opt-In Trajectory Vault (`harvest.jsonl` + Sealed `D3` `RolloutBundle`s),
//! Dataset Exporter (`sft-direct`, `sft-repair`, `dpo`, `grpo`), & Stratified `DistillStats` Engine.
//!
//! Stdio invariant (`D6`): pure domain & filesystem module with zero `stdout` writes and zero `unsafe`.

use crate::config::HadronConfig;
use crate::distill::{
    DistillRecord, EnvelopeFormat, GOTCHA_REFLEX_SECTION_HEADER, PromptSnapshot, RewardInput,
    RolloutBundleManifest, compute_rlvr_reward, deterministic_prompt_hash, format_fenced_files,
    normalize_declarative_summary,
};
use crate::error::{HadronError, Result};
use crate::model::{
    DetectorReport, FileMutation, HeadFileBaseline, LanguageKind, StructuredDiagnostic,
};
use crate::wavefront::CrateTargetKind;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Request payload for materializing a self-contained `D3`-isolated GRPO [`RolloutBundleManifest`] (`D25`).
pub struct BundleMaterializeRequest<'a> {
    pub run_id: Uuid,
    pub bunch_id: Uuid,
    pub particle_id: Uuid,
    pub task_id: Option<String>,
    pub task_goal: &'a str,
    pub package_name: Option<String>,
    pub crate_rel_dir: &'a Path,
    pub module_name: &'a str,
    pub language: LanguageKind,
    pub target_kind: &'a CrateTargetKind,
    pub owned_paths: &'a [PathBuf],
    pub contract_paths: &'a [PathBuf],
    pub antimatter_paths: &'a [PathBuf],
    pub student_prompt: PromptSnapshot,
    pub baseline_assertions: usize,
    pub head_files: &'a BTreeMap<PathBuf, HeadFileBaseline>,
    /// Source worktree carrying neutral contract + `Antimatter` tests (`worktrees.antimatter_dir`).
    pub antimatter_worktree_dir: &'a Path,
    /// Pre-`Matter` `Linac` neutral contract & stub files (`rel_path -> content`) restored in `base_workspace/`.
    pub initial_contract_and_stub_files: &'a BTreeMap<PathBuf, String>,
}

/// Thread-safe opt-in trajectory & `RolloutBundle` vault (`<harvest_dir>/harvest.jsonl` + `bundles/`, `D25`).
#[derive(Clone)]
pub struct TrajectoryVault {
    harvest_dir: PathBuf,
    jsonl_path: PathBuf,
    export_bundles: bool,
    max_loops: u32,
    loop_penalty_weight: f32,
    task_id_override: Option<String>,
    write_lock: Arc<Mutex<()>>,
}

impl TrajectoryVault {
    /// Opens the opt-in [`TrajectoryVault`] ONLY when `cfg.distill.enabled == true`.
    /// When disabled (the default), returns `Ok(None)` with zero filesystem touches.
    pub fn open_if_enabled(
        cfg: &HadronConfig,
        run_id: Uuid,
        workspace_path: &Path,
    ) -> Result<Option<Self>> {
        if !cfg.distill.enabled {
            return Ok(None);
        }
        let harvest_dir = if let Some(explicit) = &cfg.distill.harvest_dir {
            explicit.clone()
        } else if workspace_path.is_dir() {
            let ws_hadron = workspace_path.join(".hadron");
            let _ = std::fs::create_dir_all(&ws_hadron);
            let gi = ws_hadron.join(".gitignore");
            if !gi.exists() {
                let _ = std::fs::write(&gi, "*\n");
            }
            ws_hadron
                .join("runs")
                .join(run_id.to_string())
                .join("harvest")
        } else {
            cfg.data_dir
                .join("runs")
                .join(run_id.to_string())
                .join("harvest")
        };

        std::fs::create_dir_all(&harvest_dir)?;
        let jsonl_path = harvest_dir.join("harvest.jsonl");
        let _ = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&jsonl_path)?;

        Ok(Some(Self {
            harvest_dir,
            jsonl_path,
            export_bundles: cfg.distill.export_bundles,
            max_loops: cfg.distill.max_loops,
            loop_penalty_weight: cfg.distill.loop_penalty_weight,
            task_id_override: cfg.distill.task_id_override.clone(),
            write_lock: Arc::new(Mutex::new(())),
        }))
    }

    pub fn harvest_dir(&self) -> &Path {
        &self.harvest_dir
    }

    pub fn jsonl_path(&self) -> &Path {
        &self.jsonl_path
    }

    pub fn export_bundles(&self) -> bool {
        self.export_bundles
    }

    pub fn max_loops(&self) -> u32 {
        self.max_loops
    }

    pub fn loop_penalty_weight(&self) -> f32 {
        self.loop_penalty_weight
    }

    pub fn task_id_override(&self) -> Option<&str> {
        self.task_id_override.as_deref()
    }

    /// Appends a single [`DistillRecord`] line to `<harvest_dir>/harvest.jsonl`.
    pub fn append_record(&self, rec: &DistillRecord) -> Result<()> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let line = serde_json::to_string(rec)
            .map_err(|e| HadronError::Config(format!("failed serializing DistillRecord: {e}")))?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.jsonl_path)?;
        f.write_all(line.as_bytes())?;
        f.write_all(b"\n")?;
        f.flush()?;
        Ok(())
    }

    /// Atomically updates existing [`DistillRecord`] rows for `run_id` in `harvest.jsonl`
    /// (used to back-patch `SPS` collision `DetectorReport` test counts onto Orbit-1 `PS` wins,
    /// attach `bundle_id`, and stamp `terminal_extracted` + `final_extracted_files` at `LHC`).
    pub fn update_records_for_run<F>(&self, run_id: Uuid, mut mutator: F) -> Result<()>
    where
        F: FnMut(&mut DistillRecord),
    {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.jsonl_path.is_file() {
            return Ok(());
        }
        let file = std::fs::File::open(&self.jsonl_path)?;
        let reader = BufReader::new(file);
        let mut out_lines: Vec<String> = Vec::new();
        for line_res in reader.lines() {
            let line = line_res?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(mut rec) = serde_json::from_str::<DistillRecord>(trimmed) {
                if rec.run_id == run_id {
                    mutator(&mut rec);
                    out_lines.push(serde_json::to_string(&rec).map_err(|e| {
                        HadronError::Config(format!("failed serializing DistillRecord: {e}"))
                    })?);
                } else {
                    out_lines.push(trimmed.to_string());
                }
            } else {
                out_lines.push(trimmed.to_string());
            }
        }
        let tmp_path = self.jsonl_path.with_extension("jsonl.tmp");
        {
            let mut f = std::fs::File::create(&tmp_path)?;
            for l in &out_lines {
                f.write_all(l.as_bytes())?;
                f.write_all(b"\n")?;
            }
            f.flush()?;
        }
        std::fs::rename(&tmp_path, &self.jsonl_path)?;
        Ok(())
    }

    /// Back-patches the most recent compiling `PS` record of each `particle_id` in `particle_ids`
    /// with 1st-pass `SPS` collision `DetectorReport` counts so single-orbit solves record their
    /// true `Detector`-verified [`RewardVector`] (`+1.00` on clean 1st-pass `SPS`).
    pub fn backpatch_first_pass_sps_detector(
        &self,
        run_id: Uuid,
        particle_ids: &BTreeSet<Uuid>,
        det: &DetectorReport,
        bundle_ids: &BTreeMap<Uuid, String>,
    ) -> Result<()> {
        let max_loops = self.max_loops;
        let loop_penalty_weight = self.loop_penalty_weight;
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.jsonl_path.is_file() {
            return Ok(());
        }
        let file = std::fs::File::open(&self.jsonl_path)?;
        let reader = BufReader::new(file);
        let mut records: Vec<DistillRecord> = Vec::new();
        for line_res in reader.lines() {
            let line = line_res?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(rec) = serde_json::from_str::<DistillRecord>(trimmed) {
                records.push(rec);
            }
        }

        // Find last compiling PS record index per particle in `run_id`
        let mut last_idx_by_particle: BTreeMap<Uuid, usize> = BTreeMap::new();
        for (idx, rec) in records.iter_mut().enumerate() {
            if rec.run_id == run_id {
                if let Some(bid) = bundle_ids.get(&rec.particle_id) {
                    rec.bundle_id = Some(bid.clone());
                }
                if particle_ids.contains(&rec.particle_id)
                    && rec.compiled
                    && rec.betrayals.is_empty()
                    && rec.total_tests == 0
                {
                    last_idx_by_particle.insert(rec.particle_id, idx);
                }
            }
        }

        for idx in last_idx_by_particle.into_values() {
            let rec = &mut records[idx];
            rec.passed_tests = det.passed_tests;
            rec.failed_tests = det.failed_tests;
            rec.total_tests = det.total_tests;
            rec.reward = compute_rlvr_reward(&RewardInput {
                envelope_valid: true,
                ownership_valid: true,
                betrayals: rec.betrayals.clone(),
                compiled: rec.compiled,
                error_count: rec.error_count,
                warning_count: rec.warning_count,
                stub_fns: rec.stub_fns,
                total_fns: rec.total_fns,
                passed_tests: rec.passed_tests,
                failed_tests: rec.failed_tests,
                orbits_used: rec.orbit.max(1),
                num_loops: rec.capture.active_num_loops,
                max_loops,
                loop_penalty_weight,
            });
        }

        let tmp_path = self.jsonl_path.with_extension("jsonl.tmp");
        {
            let mut f = std::fs::File::create(&tmp_path)?;
            for r in &records {
                let l = serde_json::to_string(r).map_err(|e| {
                    HadronError::Config(format!("failed serializing DistillRecord: {e}"))
                })?;
                f.write_all(l.as_bytes())?;
                f.write_all(b"\n")?;
            }
            f.flush()?;
        }
        std::fs::rename(&tmp_path, &self.jsonl_path)?;
        Ok(())
    }

    /// Materializes a sealed `D3`-separated GRPO `RolloutBundle` under `<harvest_dir>/bundles/<bundle_id>/`:
    /// - `bundle.json`: [`RolloutBundleManifest`] containing `D3`-blind `student_prompt`
    /// - `base_workspace/`: clean starting workspace with `antimatter_paths` physically removed and
    ///   pre-`Matter` `Linac` stubs restored
    /// - `antimatter_overlay/`: sealed `Antimatter` adversarial test files overlaid only by `hadron distill grade`
    pub fn materialize_rollout_bundle(&self, req: &BundleMaterializeRequest<'_>) -> Result<String> {
        let slug = sanitize_slug(req.module_name);
        let pid_short = &req.particle_id.simple().to_string()[..12];
        let bundle_id = format!("{slug}_{pid_short}");
        let bundle_dir = self.harvest_dir.join("bundles").join(&bundle_id);
        let base_ws = bundle_dir.join("base_workspace");
        let anti_overlay = bundle_dir.join("antimatter_overlay");

        if bundle_dir.exists() {
            let _ = std::fs::remove_dir_all(&bundle_dir);
        }
        std::fs::create_dir_all(&base_ws)?;
        std::fs::create_dir_all(&anti_overlay)?;

        // 1. Copy clean tree from `antimatter_worktree_dir` (which never had Matter source!)
        copy_clean_bundle_tree(req.antimatter_worktree_dir, &base_ws)?;

        // 2. Move every Antimatter test file out of `base_workspace/` into sealed `antimatter_overlay/` (`D3`!)
        let mut sealed_antimatter_bodies: Vec<String> = Vec::new();
        for rel in req.antimatter_paths {
            let src_in_anti = req.antimatter_worktree_dir.join(rel);
            if src_in_anti.is_file() {
                let dst_overlay = anti_overlay.join(rel);
                if let Some(parent) = dst_overlay.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&src_in_anti, &dst_overlay)?;
                if let Ok(text) = std::fs::read_to_string(&src_in_anti) {
                    sealed_antimatter_bodies.push(text);
                }
            }
            let in_base = base_ws.join(rel);
            if in_base.is_file() {
                let _ = std::fs::remove_file(&in_base);
            }
        }

        // 3. Restore pre-Matter `Linac` neutral contract & stub files into `base_workspace/`
        for (rel, content) in req.initial_contract_and_stub_files {
            let dst = base_ws.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dst, content)?;
        }

        // 4. Physical `D3` Verification Gate: assert `student_prompt` contains ZERO Antimatter test lines!
        for anti_body in &sealed_antimatter_bodies {
            if let Some(sig_line) = distinctive_antimatter_probe_line(anti_body)
                && (req.student_prompt.user.contains(sig_line)
                    || req.student_prompt.system.contains(sig_line))
            {
                let _ = std::fs::remove_dir_all(&bundle_dir);
                return Err(HadronError::Config(format!(
                    "D3 RolloutBundle violation on `{bundle_id}`: student_prompt leaked Antimatter test line `{sig_line}`"
                )));
            }
        }

        let manifest = RolloutBundleManifest {
            bundle_id: bundle_id.clone(),
            run_id: req.run_id,
            bunch_id: req.bunch_id,
            particle_id: req.particle_id,
            task_id: req
                .task_id
                .clone()
                .or_else(|| self.task_id_override.clone()),
            task_goal: req.task_goal.to_string(),
            package_name: req.package_name.clone(),
            crate_rel_dir: req.crate_rel_dir.to_path_buf(),
            module_name: req.module_name.to_string(),
            language: req.language,
            target_kind: req.target_kind.clone(),
            owned_paths: req.owned_paths.to_vec(),
            contract_paths: req.contract_paths.to_vec(),
            antimatter_paths: req.antimatter_paths.to_vec(),
            student_prompt: req.student_prompt.clone(),
            baseline_assertions: req.baseline_assertions,
            head_files: req.head_files.clone(),
            k_star: None,
            created_at: Utc::now(),
        };
        let manifest_json = serde_json::to_string_pretty(&manifest).map_err(|e| {
            HadronError::Config(format!("failed serializing RolloutBundleManifest: {e}"))
        })?;
        std::fs::write(bundle_dir.join("bundle.json"), manifest_json)?;
        Ok(bundle_id)
    }
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "module".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Picks a distinctive assertion or test-function signature line from an `Antimatter` test file
/// (`>= 24` chars, ignoring generic `use`/`import`/`package` headers) to verify `D3` prompt blindness.
pub fn distinctive_antimatter_probe_line(anti_body: &str) -> Option<&str> {
    for line in anti_body.lines() {
        let t = line.trim();
        if t.len() < 24 {
            continue;
        }
        if t.starts_with("//")
            || t.starts_with('#')
            || t.starts_with("use ")
            || t.starts_with("import ")
            || t.starts_with("from ")
            || t.starts_with("package ")
        {
            continue;
        }
        if t.contains("assert")
            || t.contains("fn test_")
            || t.contains("def test_")
            || t.contains("func Test")
            || t.contains("it(")
            || t.contains("test(")
            || t.contains("t.Errorf")
            || t.contains("t.Fatalf")
        {
            return Some(t);
        }
    }
    None
}

fn copy_clean_bundle_tree(src: &Path, dst: &Path) -> Result<()> {
    if !src.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some(".git" | ".hadron" | "target" | "__pycache__" | ".pytest_cache" | ".ruff_cache")
        ) {
            continue;
        }
        let ft = entry.file_type()?;
        let src_p = entry.path();
        let dst_p = dst.join(&name);
        if ft.is_symlink() || name == "node_modules" || name == ".venv" {
            #[cfg(unix)]
            {
                let link_target = std::fs::canonicalize(&src_p)
                    .or_else(|_| std::fs::read_link(&src_p))
                    .unwrap_or_else(|_| src_p.clone());
                let _ = std::os::unix::fs::symlink(link_target, &dst_p);
            }
            #[cfg(not(unix))]
            if ft.is_dir() {
                copy_clean_bundle_tree(&src_p, &dst_p)?;
            }
        } else if ft.is_dir() {
            copy_clean_bundle_tree(&src_p, &dst_p)?;
        } else if ft.is_file() {
            std::fs::copy(&src_p, &dst_p)?;
        }
    }
    Ok(())
}

/// Normalizes active compiler/linter/test diagnostics into sorted deduplicated `D24` `diag:<level>:<code>` tags.
pub fn normalize_diag_tags_for_harvest(
    language: LanguageKind,
    diagnostics: &[StructuredDiagnostic],
) -> Vec<String> {
    let mut set = BTreeSet::new();
    if !diagnostics.is_empty() {
        let niche = crate::immune::compute_polyglot_failure_niche(language, diagnostics, "diag");
        set.insert(niche.diag_tag);
    }
    for d in diagnostics.iter().take(5) {
        let lvl = crate::immune::diagnostic_level_slug(d.level);
        let code = crate::immune::normalize_diagnostic_code(d.level, d.code.as_deref());
        let final_code = if code.is_empty() {
            lvl.to_string()
        } else {
            code
        };
        set.insert(format!("diag:{lvl}:{final_code}"));
    }
    set.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Dataset Discovery, Export (`sft-direct`, `sft-repair`, `dpo`, `grpo`), & Stats
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DistillExportFormat {
    SftDirect,
    SftRepair,
    Dpo,
    Grpo,
}

impl DistillExportFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SftDirect => "sft-direct",
            Self::SftRepair => "sft-repair",
            Self::Dpo => "dpo",
            Self::Grpo => "grpo",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DistillPriorityFilter {
    #[default]
    All,
    BtspOrCoulomb,
}

impl DistillPriorityFilter {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::BtspOrCoulomb => "btsp-or-coulomb",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DistillExportOptions {
    pub in_dir: PathBuf,
    pub out_file: PathBuf,
    pub format: DistillExportFormat,
    pub envelope: EnvelopeFormat,
    pub priority_filter: DistillPriorityFilter,
    pub min_dpo_margin: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DistillExportReport {
    pub format: String,
    pub envelope: String,
    pub priority_filter: String,
    pub input_records: usize,
    pub discovered_bundles: usize,
    pub exported_rows: usize,
    pub out_file: PathBuf,
}

pub type DiscoveredBundle = (PathBuf, RolloutBundleManifest);
pub type LoadedHarvestCorpus = (Vec<DistillRecord>, Vec<DiscoveredBundle>);

/// Discovers and loads all [`DistillRecord`] rows and `(bundle_dir, RolloutBundleManifest)` pairs
/// recursively under `in_dir` (accepting a direct `<harvest_dir>`, a `harvest.jsonl` file path,
/// `.hadron/runs`, or a `hadron bench` output directory).
pub fn load_harvest_corpus(in_path: &Path) -> Result<LoadedHarvestCorpus> {
    if !in_path.exists() {
        return Err(HadronError::Config(format!(
            "harvest input path '{}' does not exist",
            in_path.display()
        )));
    }
    let mut jsonl_files = Vec::new();
    let mut bundle_files = Vec::new();
    if in_path.is_file() {
        if in_path.file_name().and_then(|n| n.to_str()) == Some("bundle.json") {
            bundle_files.push(in_path.to_path_buf());
        } else {
            jsonl_files.push(in_path.to_path_buf());
        }
    } else {
        collect_harvest_files_recursive(in_path, &mut jsonl_files, &mut bundle_files);
    }
    jsonl_files.sort();
    bundle_files.sort();

    let mut records = Vec::new();
    for jf in jsonl_files {
        let f = std::fs::File::open(&jf)?;
        let reader = BufReader::new(f);
        for line_res in reader.lines() {
            let line = line_res?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let rec: DistillRecord = serde_json::from_str(trimmed).map_err(|e| {
                HadronError::Config(format!(
                    "malformed DistillRecord in '{}': {e}",
                    jf.display()
                ))
            })?;
            records.push(rec);
        }
    }

    let mut bundles = Vec::new();
    for bf in bundle_files {
        let raw = std::fs::read_to_string(&bf)?;
        let manifest: RolloutBundleManifest = serde_json::from_str(&raw).map_err(|e| {
            HadronError::Config(format!(
                "malformed RolloutBundleManifest in '{}': {e}",
                bf.display()
            ))
        })?;
        let dir = bf.parent().unwrap_or(in_path).to_path_buf();
        bundles.push((dir, manifest));
    }
    Ok((records, bundles))
}

fn collect_harvest_files_recursive(
    dir: &Path,
    jsonl_out: &mut Vec<PathBuf>,
    bundle_out: &mut Vec<PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some(
                ".git"
                    | "target"
                    | "node_modules"
                    | ".venv"
                    | "base_workspace"
                    | "antimatter_overlay"
            )
        ) {
            continue;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_harvest_files_recursive(&path, jsonl_out, bundle_out);
        } else if ft.is_file() {
            match name.to_str() {
                Some("harvest.jsonl") => jsonl_out.push(path),
                Some("bundle.json") => bundle_out.push(path),
                _ => {}
            }
        }
    }
}

/// Adapts a recorded [`PromptSnapshot`] (`system`, `user`) so its output-format instructions match
/// `target_envelope` (`HadronRfJson` vs. `FencedFiles`) without altering any contract or owned-file bytes.
pub fn adapt_prompt_to_envelope(
    prompt: &PromptSnapshot,
    language: LanguageKind,
    target_envelope: EnvelopeFormat,
) -> (String, String) {
    let (ext, lang_name, fence) = match language {
        LanguageKind::Rust => ("rs", "Rust", "rust"),
        LanguageKind::TypeScript => ("ts", "TypeScript", "ts"),
        LanguageKind::Python => ("py", "Python", "python"),
        LanguageKind::Go => ("go", "Go", "go"),
        LanguageKind::C => ("c", "C", "c"),
    };
    match target_envelope {
        EnvelopeFormat::FencedFiles => {
            let sys = prompt
                .system
                .replace(
                    "Respond ONLY with a single valid JSON object.",
                    "Respond ONLY using the Required Fenced-Files Output Format (`### SUMMARY:` + `### FILE: <path>` blocks).",
                )
                .replace(
                    "Respond ONLY with a single JSON object.",
                    "Respond ONLY using the Required Fenced-Files Output Format (`### SUMMARY:` + `### FILE: <path>` blocks).",
                );
            let usr = if let Some(idx) = prompt.user.find("## Required JSON Output Schema") {
                let reflex_tail = extract_gotcha_reflex_tail(&prompt.user[idx..]);
                format!(
                    "{}## Required Fenced-Files Output Format (Zero JSON String Escaping — Obey Strictly!)\n\
                     Do NOT wrap your response in JSON. Emit headers and raw code blocks strictly in this exact format:\n\
                     ### SUMMARY: Brief 1-sentence technical summary of mutation\n\
                     ### CONTRACT_COMPLIANT: false\n\
                     ### FILE: relative/owned/path.{ext}\n\
                     ```{fence}\n\
                     // full valid {lang_name} file source (touch ONLY your Allowed Owned Mutation Scope!)\n\
                     ```\n{reflex_tail}",
                    &prompt.user[..idx]
                )
            } else {
                prompt.user.clone()
            };
            (sys, usr)
        }
        EnvelopeFormat::HadronRfJson => {
            let sys = prompt.system.replace(
                "Respond ONLY using the Required Fenced-Files Output Format (`### SUMMARY:` + `### FILE: <path>` blocks).",
                "Respond ONLY with a single JSON object.",
            );
            let usr = if let Some(idx) = prompt.user.find("## Required Fenced-Files Output Format")
            {
                let reflex_tail = extract_gotcha_reflex_tail(&prompt.user[idx..]);
                format!(
                    "{}## Required JSON Output Schema\n```json\n{{\n  \"summary\": \"Brief 1-sentence technical summary of mutation\",\n  \"applied_skill_id\": null,\n  \"contract_amendment_requested\": null,\n  \"contract_compliant\": false,\n  \"bunch_plan\": null,\n  \"delete_files\": [],\n  \"files\": [\n    {{ \"path\": \"relative/owned/path.{ext}\", \"content\": \"full valid {lang_name} file source\" }}\n  ]\n}}\n```\n{reflex_tail}",
                    &prompt.user[..idx]
                )
            } else {
                prompt.user.clone()
            };
            (sys, usr)
        }
    }
}

fn extract_gotcha_reflex_tail(suffix: &str) -> String {
    let Some(pos) = suffix.find(GOTCHA_REFLEX_SECTION_HEADER) else {
        return String::new();
    };
    format!("\n{}", suffix[pos..].trim_end().to_string() + "\n")
}

/// Renders structured file mutations into `target_envelope` (`HadronRfJson` or `FencedFiles`).
pub fn render_assistant_envelope(
    summary: &str,
    contract_compliant: bool,
    files: &[FileMutation],
    delete_files: &[PathBuf],
    target_envelope: EnvelopeFormat,
) -> String {
    match target_envelope {
        EnvelopeFormat::HadronRfJson => serde_json::to_string(&json!({
            "summary": summary,
            "contract_compliant": contract_compliant,
            "delete_files": delete_files,
            "files": files,
        }))
        .unwrap_or_default(),
        EnvelopeFormat::FencedFiles => {
            format_fenced_files(summary, contract_compliant, files, delete_files)
        }
    }
}

fn compute_k_star_map(records: &[DistillRecord]) -> BTreeMap<(String, String), u32> {
    let mut map: BTreeMap<(String, String), u32> = BTreeMap::new();
    for r in records {
        let is_clean_pass = r.terminal_extracted
            || (r.compiled
                && r.betrayals.is_empty()
                && r.stub_fns == 0
                && r.failed_tests == 0
                && r.passed_tests > 0);
        if !is_clean_pass {
            continue;
        }
        let Some(k) = r.capture.active_num_loops else {
            continue;
        };
        let task_key = r
            .task_id
            .clone()
            .unwrap_or_else(|| deterministic_prompt_hash("", &r.task_goal));
        let key = (task_key, r.module_name.clone());
        map.entry(key)
            .and_modify(|cur| *cur = (*cur).min(k))
            .or_insert(k);
    }
    map
}

fn trajectory_matches_priority(traj: &[&DistillRecord], filter: DistillPriorityFilter) -> bool {
    match filter {
        DistillPriorityFilter::All => true,
        DistillPriorityFilter::BtspOrCoulomb => traj.iter().any(|r| {
            r.btsp_plateau || r.coulomb_ignited || r.jepa_surprise_z.is_some_and(|z| z >= 2.0)
        }),
    }
}

/// Exports harvested trajectories into `sft-direct`, `sft-repair` (loss-masked), `dpo` (strict same-prompt),
/// or `grpo` (`RolloutBundle` manifest) JSONL (`D25` / `S48`).
pub fn export_distill_dataset(opts: &DistillExportOptions) -> Result<DistillExportReport> {
    let (records, bundles) = load_harvest_corpus(&opts.in_dir)?;
    let k_star_map = compute_k_star_map(&records);

    // Group ordered trajectories by `(run_id, particle_id)`
    let mut by_particle: BTreeMap<(Uuid, Uuid), Vec<&DistillRecord>> = BTreeMap::new();
    for rec in &records {
        by_particle
            .entry((rec.run_id, rec.particle_id))
            .or_default()
            .push(rec);
    }
    for traj in by_particle.values_mut() {
        traj.sort_by_key(|r| (r.ring as u8, r.orbit, r.timestamp));
    }

    let mut out_rows: Vec<Value> = Vec::new();

    match opts.format {
        DistillExportFormat::SftDirect => {
            for traj in by_particle.values() {
                if !trajectory_matches_priority(traj, opts.priority_filter) {
                    continue;
                }
                let Some(first) = traj.first() else {
                    continue;
                };
                let Some(winner) = traj.iter().rev().find(|r| {
                    r.terminal_extracted
                        || (r.compiled
                            && r.betrayals.is_empty()
                            && r.stub_fns == 0
                            && r.warning_count == 0
                            && r.failed_tests == 0
                            && r.passed_tests > 0)
                }) else {
                    continue;
                };
                let final_files = winner
                    .final_extracted_files
                    .as_deref()
                    .unwrap_or(&winner.capture.files);
                if final_files.is_empty() {
                    continue;
                }
                let clean_summary = normalize_declarative_summary(
                    &winner.capture.summary,
                    &first.module_name,
                    first.language,
                );
                let (sys, usr) =
                    adapt_prompt_to_envelope(&first.prompt, first.language, opts.envelope);
                let assistant_content = render_assistant_envelope(
                    &clean_summary,
                    false,
                    final_files,
                    &[],
                    opts.envelope,
                );
                let task_key = first
                    .task_id
                    .clone()
                    .unwrap_or_else(|| deterministic_prompt_hash("", &first.task_goal));
                let k_star = k_star_map
                    .get(&(task_key, first.module_name.clone()))
                    .copied()
                    .or(winner.capture.active_num_loops);

                out_rows.push(json!({
                    "messages": [
                        { "role": "system", "content": sys },
                        { "role": "user", "content": usr },
                        { "role": "assistant", "content": assistant_content }
                    ],
                    "metadata": {
                        "format": "sft_direct",
                        "run_id": first.run_id,
                        "particle_id": first.particle_id,
                        "bundle_id": winner.bundle_id.as_ref().or(first.bundle_id.as_ref()),
                        "task_id": first.task_id,
                        "package_name": first.package_name,
                        "module_name": first.module_name,
                        "language": first.language.as_str(),
                        "envelope": opts.envelope.as_str(),
                        "reward": winner.reward.raw_reward,
                        "k_star": k_star,
                        "btsp_plateau": traj.iter().any(|r| r.btsp_plateau),
                        "coulomb_rescued": traj.iter().any(|r| r.coulomb_ignited),
                        "think_circuit_broken": winner.think_circuit_broken || winner.capture.think_circuit_broken,
                        "gotcha_reflex_id": winner.gotcha_reflex_id.as_ref().or(winner.capture.gotcha_reflex_id.as_ref()),
                    }
                }));
            }
        }
        DistillExportFormat::SftRepair => {
            for traj in by_particle.values() {
                if traj.len() < 2 || !trajectory_matches_priority(traj, opts.priority_filter) {
                    continue;
                }
                let last = traj.last().unwrap();
                let terminal_ok = last.terminal_extracted
                    || (last.compiled
                        && last.betrayals.is_empty()
                        && last.stub_fns == 0
                        && last.failed_tests == 0);
                if !terminal_ok {
                    continue;
                }
                let first = traj[0];
                let (sys, usr0) =
                    adapt_prompt_to_envelope(&first.prompt, first.language, opts.envelope);
                let mut messages: Vec<Value> = vec![
                    json!({ "role": "system", "content": sys }),
                    json!({ "role": "user", "content": usr0 }),
                ];
                let mut has_masked_failure = false;
                let mut has_trained_win = false;

                for (idx, step) in traj.iter().enumerate() {
                    let is_last = idx + 1 == traj.len();
                    let next_improved = traj
                        .get(idx + 1)
                        .is_some_and(|nxt| nxt.reward.raw_reward > step.reward.raw_reward);
                    let step_is_clean = step.betrayals.is_empty()
                        && step.compiled
                        && step.stub_fns == 0
                        && (is_last || step.failed_tests == 0 && step.passed_tests > 0);
                    let loss_mask = if step_is_clean && !next_improved {
                        has_trained_win = true;
                        1
                    } else {
                        has_masked_failure = true;
                        0
                    };
                    let content =
                        if step.capture.files.is_empty() && !step.capture.contract_compliant {
                            step.capture.raw_completion.clone()
                        } else {
                            render_assistant_envelope(
                                &step.capture.summary,
                                step.capture.contract_compliant,
                                &step.capture.files,
                                &step.capture.delete_files,
                                opts.envelope,
                            )
                        };
                    messages.push(json!({
                        "role": "assistant",
                        "content": content,
                        "loss_mask": loss_mask,
                        "train": loss_mask == 1,
                        "reward": step.reward.raw_reward,
                        "think_circuit_broken": step.think_circuit_broken || step.capture.think_circuit_broken,
                        "gotcha_reflex_id": step.gotcha_reflex_id.as_ref().or(step.capture.gotcha_reflex_id.as_ref()),
                    }));

                    if !is_last {
                        let mut feedback = format!(
                            "Collimator/Detector Verification Feedback (Ring `{}`, Orbit `{}`): compiled={}, errors={}, warnings={}, passed_tests={}, failed_tests={}, betrayals={:?}, diag_codes={:?}. Repair `owned_files` cleanly with zero S3* betrayals.",
                            step.ring.as_str(),
                            step.orbit,
                            step.compiled,
                            step.error_count,
                            step.warning_count,
                            step.passed_tests,
                            step.failed_tests,
                            step.betrayals,
                            step.diag_codes,
                        );
                        if let Some(nxt) = traj.get(idx + 1) {
                            let reflex_tail = extract_gotcha_reflex_tail(&nxt.prompt.user);
                            if !reflex_tail.is_empty() {
                                feedback.push('\n');
                                feedback.push_str(reflex_tail.trim());
                            }
                        }
                        messages.push(json!({
                            "role": "user",
                            "content": feedback,
                        }));
                    }
                }

                if has_masked_failure && has_trained_win {
                    out_rows.push(json!({
                        "messages": messages,
                        "metadata": {
                            "format": "sft_repair",
                            "run_id": first.run_id,
                            "particle_id": first.particle_id,
                            "module_name": first.module_name,
                            "language": first.language.as_str(),
                            "envelope": opts.envelope.as_str(),
                            "turns": traj.len(),
                            "final_reward": last.reward.raw_reward,
                            "any_think_circuit_broken": traj.iter().any(|r| r.think_circuit_broken || r.capture.think_circuit_broken),
                            "gotcha_reflex_ids": traj.iter().filter_map(|r| r.gotcha_reflex_id.as_ref().or(r.capture.gotcha_reflex_id.as_ref())).collect::<Vec<_>>(),
                        }
                    }));
                }
            }
        }
        DistillExportFormat::Dpo => {
            let margin_floor = opts.min_dpo_margin.max(0.01);
            let mut emitted_keys: BTreeSet<(String, String, String)> = BTreeSet::new();

            // Source A: Exact same-`prompt_hash` multi-attempt / multi-cell rollouts (e.g. Hydrogen failure vs Carbon⚡ Coulomb rescue on identical diagnostic prompt, or multi-cell `hadron bench`!)
            let mut by_prompt_hash: BTreeMap<String, Vec<&DistillRecord>> = BTreeMap::new();
            for r in &records {
                by_prompt_hash
                    .entry(r.prompt.prompt_hash.clone())
                    .or_default()
                    .push(r);
            }
            for (phash, group) in &by_prompt_hash {
                if group.len() < 2 || !trajectory_matches_priority(group, opts.priority_filter) {
                    continue;
                }
                let Some(best) = group
                    .iter()
                    .filter(|r| {
                        r.reward.raw_reward > 0.0
                            && (!r.capture.files.is_empty() || r.capture.contract_compliant)
                    })
                    .max_by(|a, b| {
                        a.reward
                            .raw_reward
                            .partial_cmp(&b.reward.raw_reward)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                else {
                    continue;
                };
                for cand in group {
                    let margin = best.reward.raw_reward - cand.reward.raw_reward;
                    if margin < margin_floor || cand.record_id == best.record_id {
                        continue;
                    }
                    // Hard same-prompt invariant check (`D25`)
                    if cand.prompt.prompt_hash != best.prompt.prompt_hash
                        || cand.prompt.system != best.prompt.system
                        || cand.prompt.user != best.prompt.user
                    {
                        continue;
                    }
                    let (sys, usr) =
                        adapt_prompt_to_envelope(&best.prompt, best.language, opts.envelope);
                    let chosen_txt = render_assistant_envelope(
                        &best.capture.summary,
                        best.capture.contract_compliant,
                        &best.capture.files,
                        &best.capture.delete_files,
                        opts.envelope,
                    );
                    let rejected_txt =
                        if cand.capture.files.is_empty() && !cand.capture.contract_compliant {
                            cand.capture.raw_completion.clone()
                        } else {
                            render_assistant_envelope(
                                &cand.capture.summary,
                                cand.capture.contract_compliant,
                                &cand.capture.files,
                                &cand.capture.delete_files,
                                opts.envelope,
                            )
                        };
                    if chosen_txt == rejected_txt || rejected_txt.trim().is_empty() {
                        continue;
                    }
                    let dedup_key = (
                        phash.clone(),
                        deterministic_prompt_hash("", &chosen_txt),
                        deterministic_prompt_hash("", &rejected_txt),
                    );
                    if !emitted_keys.insert(dedup_key) {
                        continue;
                    }
                    out_rows.push(json!({
                        "prompt": [
                            { "role": "system", "content": sys },
                            { "role": "user", "content": usr }
                        ],
                        "chosen": [{ "role": "assistant", "content": chosen_txt }],
                        "rejected": [{ "role": "assistant", "content": rejected_txt }],
                        "metadata": {
                            "format": "dpo",
                            "pairing": "exact_prompt_snapshot",
                            "prompt_hash": phash,
                            "language": best.language.as_str(),
                            "envelope": opts.envelope.as_str(),
                            "chosen_reward": best.reward.raw_reward,
                            "rejected_reward": cand.reward.raw_reward,
                            "margin": margin,
                            "chosen_tier": best.element_tier.as_str(),
                            "rejected_tier": cand.element_tier.as_str(),
                            "chosen_think_circuit_broken": best.think_circuit_broken || best.capture.think_circuit_broken,
                            "rejected_think_circuit_broken": cand.think_circuit_broken || cand.capture.think_circuit_broken,
                            "gotcha_reflex_id": best.gotcha_reflex_id.as_ref().or(best.capture.gotcha_reflex_id.as_ref()),
                            "diag_codes": cand.diag_codes,
                        }
                    }));
                }
            }

            // Source B: Orbit-1 student prompt paired with (chosen = declarative-normalized final extracted files, rejected = Orbit-1 failed draft) when contract remained unchanged!
            for traj in by_particle.values() {
                if traj.len() < 2 || !trajectory_matches_priority(traj, opts.priority_filter) {
                    continue;
                }
                let first = traj[0];
                let last = *traj.last().unwrap();
                let terminal_ok = last.terminal_extracted
                    || (last.compiled
                        && last.betrayals.is_empty()
                        && last.stub_fns == 0
                        && last.failed_tests == 0
                        && last.passed_tests > 0);
                if !terminal_ok {
                    continue;
                }
                // Only valid on the Orbit-1 prompt if the neutral contract files did not mutate mid-run (`System 4`)!
                if first.prompt.contract_files != last.prompt.contract_files {
                    continue;
                }
                let chosen_reward = last.reward.raw_reward.max(0.85);
                let margin = chosen_reward - first.reward.raw_reward;
                if margin < margin_floor {
                    continue;
                }
                let final_files = last
                    .final_extracted_files
                    .as_deref()
                    .unwrap_or(&last.capture.files);
                if final_files.is_empty() {
                    continue;
                }
                let clean_summary = normalize_declarative_summary(
                    &last.capture.summary,
                    &first.module_name,
                    first.language,
                );
                let (sys, usr) =
                    adapt_prompt_to_envelope(&first.prompt, first.language, opts.envelope);
                let chosen_txt = render_assistant_envelope(
                    &clean_summary,
                    false,
                    final_files,
                    &[],
                    opts.envelope,
                );
                let rejected_txt =
                    if first.capture.files.is_empty() && !first.capture.contract_compliant {
                        first.capture.raw_completion.clone()
                    } else {
                        render_assistant_envelope(
                            &first.capture.summary,
                            first.capture.contract_compliant,
                            &first.capture.files,
                            &first.capture.delete_files,
                            opts.envelope,
                        )
                    };
                if chosen_txt == rejected_txt || rejected_txt.trim().is_empty() {
                    continue;
                }
                let dedup_key = (
                    first.prompt.prompt_hash.clone(),
                    deterministic_prompt_hash("", &chosen_txt),
                    deterministic_prompt_hash("", &rejected_txt),
                );
                if !emitted_keys.insert(dedup_key) {
                    continue;
                }
                out_rows.push(json!({
                    "prompt": [
                        { "role": "system", "content": sys },
                        { "role": "user", "content": usr }
                    ],
                    "chosen": [{ "role": "assistant", "content": chosen_txt }],
                    "rejected": [{ "role": "assistant", "content": rejected_txt }],
                    "metadata": {
                        "format": "dpo",
                        "pairing": "orbit1_vs_extracted_normalized",
                        "prompt_hash": first.prompt.prompt_hash,
                        "language": first.language.as_str(),
                        "envelope": opts.envelope.as_str(),
                        "chosen_reward": chosen_reward,
                        "rejected_reward": first.reward.raw_reward,
                        "margin": margin,
                        "chosen_tier": last.element_tier.as_str(),
                        "rejected_tier": first.element_tier.as_str(),
                        "diag_codes": first.diag_codes,
                    }
                }));
            }
        }
        DistillExportFormat::Grpo => {
            for (bundle_dir, manifest) in &bundles {
                if opts.priority_filter == DistillPriorityFilter::BtspOrCoulomb {
                    let matching_traj = by_particle.get(&(manifest.run_id, manifest.particle_id));
                    if !matching_traj
                        .is_some_and(|t| trajectory_matches_priority(t, opts.priority_filter))
                    {
                        continue;
                    }
                }
                let (sys, usr) = adapt_prompt_to_envelope(
                    &manifest.student_prompt,
                    manifest.language,
                    opts.envelope,
                );
                let task_key = manifest
                    .task_id
                    .clone()
                    .unwrap_or_else(|| deterministic_prompt_hash("", &manifest.task_goal));
                let k_star = manifest.k_star.or_else(|| {
                    k_star_map
                        .get(&(task_key, manifest.module_name.clone()))
                        .copied()
                });
                out_rows.push(json!({
                    "bundle_id": manifest.bundle_id,
                    "bundle_path": bundle_dir,
                    "run_id": manifest.run_id,
                    "particle_id": manifest.particle_id,
                    "task_id": manifest.task_id,
                    "package_name": manifest.package_name,
                    "module_name": manifest.module_name,
                    "language": manifest.language.as_str(),
                    "envelope": opts.envelope.as_str(),
                    "owned_paths": manifest.owned_paths,
                    "baseline_assertions": manifest.baseline_assertions,
                    "k_star": k_star,
                    "prompt": [
                        { "role": "system", "content": sys },
                        { "role": "user", "content": usr }
                    ]
                }));
            }
        }
    }

    if let Some(parent) = opts.out_file.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut out_f = std::fs::File::create(&opts.out_file)?;
    for row in &out_rows {
        let s = serde_json::to_string(row)
            .map_err(|e| HadronError::Config(format!("failed serializing exported row: {e}")))?;
        out_f.write_all(s.as_bytes())?;
        out_f.write_all(b"\n")?;
    }
    out_f.flush()?;

    Ok(DistillExportReport {
        format: opts.format.as_str().to_string(),
        envelope: opts.envelope.as_str().to_string(),
        priority_filter: opts.priority_filter.as_str().to_string(),
        input_records: records.len(),
        discovered_bundles: bundles.len(),
        exported_rows: out_rows.len(),
        out_file: opts.out_file.clone(),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LanguageDistillStats {
    pub language: String,
    pub records: usize,
    pub compiled_records: usize,
    pub compile_rate_pct: f64,
    pub mean_raw_reward: f32,
    pub extracted_particles: usize,
    pub bundles: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DistillStatsReport {
    pub total_records: usize,
    pub distinct_runs: usize,
    pub distinct_particles: usize,
    pub extracted_particles: usize,
    pub total_bundles: usize,
    pub btsp_records: usize,
    pub coulomb_records: usize,
    pub coulomb_rescue_wins: usize,
    pub by_language: Vec<LanguageDistillStats>,
    pub diagnostic_niches: BTreeMap<String, usize>,
    pub betrayals: BTreeMap<String, usize>,
    pub num_loops_distribution: BTreeMap<String, usize>,
    pub effort_distribution: BTreeMap<String, usize>,
    pub k_star_distribution: BTreeMap<String, usize>,
}

impl DistillStatsReport {
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "# Hadron-RS Polyglot RLVR Trajectory Vault Stats (`D25`)\n"
        );
        let _ = writeln!(
            out,
            "- **Total Harvested Impulses**: `{}` across `{}` run(s) & `{}` particle(s)",
            self.total_records, self.distinct_runs, self.distinct_particles
        );
        let _ = writeln!(
            out,
            "- **Extracted Particles**: `{}` · **Sealed `D3` `RolloutBundle`s**: `{}`",
            self.extracted_particles, self.total_bundles
        );
        let _ = writeln!(
            out,
            "- **`BTSP ★` Flashbulb Impulses**: `{}` · **`Coulomb ↯` Rescues**: `{}` (`{}` compiled cleanly)\n",
            self.btsp_records, self.coulomb_records, self.coulomb_rescue_wins
        );

        let _ = writeln!(out, "## 1. Polyglot Stratification (`LanguageKind`)\n");
        let _ = writeln!(
            out,
            "| Language | Impulses | Compiled | Compile % | Mean Reward | Extracted Particles | GRPO Bundles |"
        );
        let _ = writeln!(out, "| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
        for row in &self.by_language {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {:.1}% | {:+.3} | {} | {} |",
                row.language,
                row.records,
                row.compiled_records,
                row.compile_rate_pct,
                row.mean_raw_reward,
                row.extracted_particles,
                row.bundles
            );
        }

        if !self.num_loops_distribution.is_empty() || !self.effort_distribution.is_empty() {
            let _ = writeln!(out, "\n## 2. Recurrent Spin & `k_star` Distribution\n");
            let _ = writeln!(
                out,
                "- **`num_loops`**: `{:?}`",
                self.num_loops_distribution
            );
            let _ = writeln!(
                out,
                "- **`reasoning_effort`**: `{:?}`",
                self.effort_distribution
            );
            if !self.k_star_distribution.is_empty() {
                let _ = writeln!(
                    out,
                    "- **`k_star` (min clean loops)**: `{:?}`",
                    self.k_star_distribution
                );
            }
        }

        if !self.diagnostic_niches.is_empty() {
            let _ = writeln!(out, "\n## 3. Top Diagnostic Niches (`D24`)\n");
            for (code, cnt) in &self.diagnostic_niches {
                let _ = writeln!(out, "- `{code}`: `{cnt}`");
            }
        }

        if !self.betrayals.is_empty() {
            let _ = writeln!(out, "\n## 4. `S3*` Betrayal Intercepts (`R = -1.00`)\n");
            for (kind, cnt) in &self.betrayals {
                let _ = writeln!(out, "- `{kind}`: `{cnt}`");
            }
        }
        out
    }
}

/// Computes stratified [`DistillStatsReport`] across all discovered `harvest.jsonl` & `RolloutBundle`s under `in_dir`.
pub fn compute_distill_stats(in_dir: &Path) -> Result<DistillStatsReport> {
    let (records, bundles) = load_harvest_corpus(in_dir)?;
    let k_star_map = compute_k_star_map(&records);

    let mut runs = BTreeSet::new();
    let mut particles = BTreeSet::new();
    let mut extracted_particles_set = BTreeSet::new();
    let mut extracted_by_lang: BTreeMap<LanguageKind, BTreeSet<(Uuid, Uuid)>> = BTreeMap::new();
    let mut bundles_by_lang: BTreeMap<LanguageKind, usize> = BTreeMap::new();
    for (_, b) in &bundles {
        *bundles_by_lang.entry(b.language).or_insert(0) += 1;
    }

    let mut rec_by_lang: BTreeMap<LanguageKind, (usize, usize, f64)> = BTreeMap::new();
    let mut diag_niches: BTreeMap<String, usize> = BTreeMap::new();
    let mut betrayals_map: BTreeMap<String, usize> = BTreeMap::new();
    let mut loops_dist: BTreeMap<String, usize> = BTreeMap::new();
    let mut effort_dist: BTreeMap<String, usize> = BTreeMap::new();
    let mut btsp_records = 0usize;
    let mut coulomb_records = 0usize;
    let mut coulomb_rescue_wins = 0usize;

    for r in &records {
        runs.insert(r.run_id);
        particles.insert((r.run_id, r.particle_id));
        if r.terminal_extracted {
            extracted_particles_set.insert((r.run_id, r.particle_id));
            extracted_by_lang
                .entry(r.language)
                .or_default()
                .insert((r.run_id, r.particle_id));
        }
        let slot = rec_by_lang.entry(r.language).or_insert((0, 0, 0.0));
        slot.0 += 1;
        if r.compiled {
            slot.1 += 1;
        }
        slot.2 += f64::from(r.reward.raw_reward);

        if r.btsp_plateau {
            btsp_records += 1;
        }
        if r.coulomb_ignited {
            coulomb_records += 1;
            if r.compiled && r.betrayals.is_empty() {
                coulomb_rescue_wins += 1;
            }
        }
        for code in &r.diag_codes {
            *diag_niches.entry(code.clone()).or_insert(0) += 1;
        }
        for b in &r.betrayals {
            *betrayals_map.entry(format!("{b:?}")).or_insert(0) += 1;
        }
        if let Some(k) = r.capture.active_num_loops {
            *loops_dist.entry(format!("k={k}")).or_insert(0) += 1;
        }
        if let Some(eff) = &r.capture.active_reasoning_effort {
            *effort_dist.entry(eff.clone()).or_insert(0) += 1;
        }
    }

    let mut k_star_dist: BTreeMap<String, usize> = BTreeMap::new();
    for k in k_star_map.values() {
        *k_star_dist.entry(format!("k*={k}")).or_insert(0) += 1;
    }

    let mut by_language = Vec::new();
    for lang in [
        LanguageKind::Rust,
        LanguageKind::TypeScript,
        LanguageKind::Python,
        LanguageKind::Go,
        LanguageKind::C,
    ] {
        let (cnt, comp, sum_r) = rec_by_lang.get(&lang).copied().unwrap_or((0, 0, 0.0));
        let b_cnt = bundles_by_lang.get(&lang).copied().unwrap_or(0);
        if cnt == 0 && b_cnt == 0 {
            continue;
        }
        by_language.push(LanguageDistillStats {
            language: lang.as_str().to_string(),
            records: cnt,
            compiled_records: comp,
            compile_rate_pct: if cnt > 0 {
                (comp as f64 / cnt as f64) * 100.0
            } else {
                0.0
            },
            mean_raw_reward: if cnt > 0 {
                (sum_r / cnt as f64) as f32
            } else {
                0.0
            },
            extracted_particles: extracted_by_lang.get(&lang).map_or(0, BTreeSet::len),
            bundles: b_cnt,
        });
    }

    Ok(DistillStatsReport {
        total_records: records.len(),
        distinct_runs: runs.len(),
        distinct_particles: particles.len(),
        extracted_particles: extracted_particles_set.len(),
        total_bundles: bundles.len(),
        btsp_records,
        coulomb_records,
        coulomb_rescue_wins,
        by_language,
        diagnostic_niches: diag_niches,
        betrayals: betrayals_map,
        num_loops_distribution: loops_dist,
        effort_distribution: effort_dist,
        k_star_distribution: k_star_dist,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EndpointLocality, ModelRole};
    use crate::distill::{ImpulseCapture, RewardVector};
    use crate::model::{BetrayalKind, Polarity, RingKind};
    use crate::topology::ElementTier;

    #[allow(clippy::too_many_arguments)]
    fn sample_record(
        run_id: Uuid,
        particle_id: Uuid,
        orbit: u32,
        prompt: PromptSnapshot,
        summary: &str,
        file_body: &str,
        compiled: bool,
        passed_tests: u32,
        failed_tests: u32,
        betrayals: Vec<BetrayalKind>,
        num_loops: Option<u32>,
        coulomb: bool,
        btsp: bool,
        terminal: bool,
    ) -> DistillRecord {
        let files = vec![FileMutation {
            path: PathBuf::from("src/guard.rs"),
            content: file_body.to_string(),
        }];
        let reward: RewardVector = compute_rlvr_reward(&RewardInput {
            envelope_valid: true,
            ownership_valid: true,
            betrayals: betrayals.clone(),
            compiled,
            error_count: u32::from(!compiled),
            warning_count: 0,
            stub_fns: 0,
            total_fns: 2,
            passed_tests,
            failed_tests,
            orbits_used: orbit,
            num_loops,
            max_loops: 4,
            loop_penalty_weight: 0.0,
        });
        DistillRecord {
            record_id: Uuid::new_v4(),
            run_id,
            bunch_id: Uuid::new_v4(),
            particle_id,
            bundle_id: Some("guard_123456".into()),
            task_id: Some("replay-task".into()),
            task_goal: "Build replay guard".into(),
            package_name: Some("wire".into()),
            module_name: "guard".into(),
            language: LanguageKind::Rust,
            ring: RingKind::Ps,
            orbit,
            role: ModelRole::MatterCoder,
            polarity: Polarity::Matter,
            element_tier: if coulomb {
                ElementTier::Carbon
            } else {
                ElementTier::Hydrogen
            },
            model_id: if coulomb {
                "gemini-4-carbon".into()
            } else {
                "dory2-loopdraft:4b".into()
            },
            pool_name: Some("local_npu".into()),
            locality: if coulomb {
                EndpointLocality::Cloud
            } else {
                EndpointLocality::Local
            },
            coulomb_ignited: coulomb,
            prompt,
            capture: ImpulseCapture {
                raw_completion: file_body.to_string(),
                thinking: Some("step-by-step trace".into()),
                reasoning_chars: 18,
                summary: summary.into(),
                files: files.clone(),
                delete_files: Vec::new(),
                contract_compliant: false,
                envelope_used: EnvelopeFormat::HadronRfJson,
                tokens_used: 200,
                active_num_loops: num_loops,
                active_reasoning_effort: Some("low".into()),
                think_circuit_broken: false,
                gotcha_reflex_id: None,
            },
            think_circuit_broken: false,
            gotcha_reflex_id: None,
            compiled,
            error_count: u32::from(!compiled),
            warning_count: 0,
            passed_tests,
            failed_tests,
            total_tests: passed_tests + failed_tests,
            stub_fns: 0,
            total_fns: 2,
            betrayals,
            diag_codes: if compiled {
                Vec::new()
            } else {
                vec!["diag:error:e0308".into()]
            },
            btsp_plateau: btsp,
            jepa_surprise_z: btsp.then_some(3.1),
            cerebellum_rpe: None,
            reward,
            terminal_extracted: terminal,
            final_extracted_files: terminal.then_some(files),
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn vault_is_strictly_noop_when_disabled_and_exports_loss_masked_repair_same_prompt_dpo_and_d3_bundles()
     {
        let tmp = tempfile::tempdir().unwrap();
        let default_cfg = HadronConfig::default();
        assert!(
            TrajectoryVault::open_if_enabled(&default_cfg, Uuid::new_v4(), tmp.path())
                .unwrap()
                .is_none(),
            "vault must return None with zero disk writes when [distill] enabled = false"
        );

        let mut cfg = HadronConfig::default();
        cfg.distill.enabled = true;
        cfg.distill.harvest_dir = Some(tmp.path().join("harvest"));

        let run_id = Uuid::new_v4();
        let pid = Uuid::new_v4();
        let vault = TrajectoryVault::open_if_enabled(&cfg, run_id, tmp.path())
            .unwrap()
            .expect("vault must open when enabled");

        let mut contracts = BTreeMap::new();
        contracts.insert(
            PathBuf::from("src/lib.rs"),
            "pub mod guard;\npub trait Guard { fn check(&self, seq: u64) -> bool; }\n".to_string(),
        );
        let p_orb1 = PromptSnapshot::new(
            "You are Hadron-RS MatterCoder. Respond ONLY with a single JSON object.".into(),
            "## Task Goal\nBuild replay guard\n## Required JSON Output Schema\n```json\n{}\n```"
                .into(),
            contracts.clone(),
            BTreeMap::new(),
        );
        let p_orb2 = PromptSnapshot::new(
            "You are Hadron-RS HealerAgent. Respond ONLY with a single JSON object.".into(),
            "## Task Goal\nBuild replay guard\n## Active Diagnostics\n- E0308\n## Required JSON Output Schema\n```json\n{}\n```"
                .into(),
            contracts.clone(),
            BTreeMap::new(),
        );

        // Orbit 1 fails compilation; Orbit 2 (`k=2`) repairs and extracts!
        let r1 = sample_record(
            run_id,
            pid,
            1,
            p_orb1.clone(),
            "Initial draft",
            "pub fn broken() -> u32 { \"wrong\" }",
            false,
            0,
            0,
            Vec::new(),
            Some(1),
            false,
            false,
            false,
        );
        let r2 = sample_record(
            run_id,
            pid,
            2,
            p_orb2,
            "Fixed E0308 type mismatch on line 1",
            "pub fn clean(seq: u64) -> bool { seq > 0 }",
            true,
            8,
            0,
            Vec::new(),
            Some(2),
            true,
            true,
            true,
        );
        vault.append_record(&r1).unwrap();
        vault.append_record(&r2).unwrap();

        // Materialize a real RolloutBundle and verify physical D3 separation!
        let fake_anti_wt = tmp.path().join("anti_wt");
        std::fs::create_dir_all(fake_anti_wt.join("src")).unwrap();
        std::fs::create_dir_all(fake_anti_wt.join("tests")).unwrap();
        std::fs::write(
            fake_anti_wt.join("src/lib.rs"),
            contracts.get(Path::new("src/lib.rs")).unwrap(),
        )
        .unwrap();
        std::fs::write(
            fake_anti_wt.join("tests/guard_adv.rs"),
            "#[test]\nfn test_secret_antimatter_boundary_vector() {\n    assert_eq!(2 + 2, 4, \"SECRET_ANTIMATTER_ASSERTION_MARKER\");\n}\n",
        )
        .unwrap();
        let mut init_stubs = contracts.clone();
        init_stubs.insert(
            PathBuf::from("src/guard.rs"),
            "pub fn clean(_seq: u64) -> bool { todo!() }\n".into(),
        );

        let bid = vault
            .materialize_rollout_bundle(&BundleMaterializeRequest {
                run_id,
                bunch_id: r1.bunch_id,
                particle_id: pid,
                task_id: Some("replay-task".into()),
                task_goal: "Build replay guard",
                package_name: Some("wire".into()),
                crate_rel_dir: Path::new(""),
                module_name: "guard",
                language: LanguageKind::Rust,
                target_kind: &CrateTargetKind::default(),
                owned_paths: &[PathBuf::from("src/guard.rs")],
                contract_paths: &[PathBuf::from("src/lib.rs")],
                antimatter_paths: &[PathBuf::from("tests/guard_adv.rs")],
                student_prompt: p_orb1,
                baseline_assertions: 1,
                head_files: &BTreeMap::new(),
                antimatter_worktree_dir: &fake_anti_wt,
                initial_contract_and_stub_files: &init_stubs,
            })
            .unwrap();
        let b_dir = vault.harvest_dir().join("bundles").join(&bid);
        assert!(
            !b_dir.join("base_workspace/tests/guard_adv.rs").exists(),
            "base_workspace must NEVER contain Antimatter test files (D3)!"
        );
        assert!(
            b_dir
                .join("antimatter_overlay/tests/guard_adv.rs")
                .is_file(),
            "antimatter_overlay must hold the sealed Antimatter test file"
        );

        // 1. Export `sft-direct` in `FencedFiles` envelope -> declarative summary + FencedFiles prompt/response!
        let sft_direct_out = tmp.path().join("sft_direct.jsonl");
        let rep_direct = export_distill_dataset(&DistillExportOptions {
            in_dir: vault.harvest_dir().to_path_buf(),
            out_file: sft_direct_out.clone(),
            format: DistillExportFormat::SftDirect,
            envelope: EnvelopeFormat::FencedFiles,
            priority_filter: DistillPriorityFilter::BtspOrCoulomb,
            min_dpo_margin: 0.25,
        })
        .unwrap();
        assert_eq!(rep_direct.exported_rows, 1);
        let direct_row: Value =
            serde_json::from_str(std::fs::read_to_string(&sft_direct_out).unwrap().trim()).unwrap();
        let assistant_msg = direct_row["messages"][2]["content"].as_str().unwrap();
        assert!(assistant_msg.contains("### FILE: src/guard.rs"));
        assert!(
            !assistant_msg.contains("Fixed E0308"),
            "sft-direct must normalize repair phrasing out of summary!"
        );
        assert_eq!(direct_row["metadata"]["k_star"], json!(2));

        // 2. Export `sft-repair` -> Turn 1 assistant MUST have `loss_mask == 0`, Turn 2 `loss_mask == 1`!
        let sft_repair_out = tmp.path().join("sft_repair.jsonl");
        let rep_repair = export_distill_dataset(&DistillExportOptions {
            in_dir: vault.harvest_dir().to_path_buf(),
            out_file: sft_repair_out.clone(),
            format: DistillExportFormat::SftRepair,
            envelope: EnvelopeFormat::FencedFiles,
            priority_filter: DistillPriorityFilter::All,
            min_dpo_margin: 0.25,
        })
        .unwrap();
        assert_eq!(rep_repair.exported_rows, 1);
        let repair_row: Value =
            serde_json::from_str(std::fs::read_to_string(&sft_repair_out).unwrap().trim()).unwrap();
        assert_eq!(repair_row["messages"][2]["loss_mask"], json!(0));
        assert_eq!(repair_row["messages"][2]["train"], json!(false));
        assert_eq!(repair_row["messages"][4]["loss_mask"], json!(1));
        assert_eq!(repair_row["messages"][4]["train"], json!(true));

        // 3. Export `dpo` -> exact same Orbit-1 prompt for both chosen & rejected!
        let dpo_out = tmp.path().join("dpo.jsonl");
        let rep_dpo = export_distill_dataset(&DistillExportOptions {
            in_dir: vault.harvest_dir().to_path_buf(),
            out_file: dpo_out.clone(),
            format: DistillExportFormat::Dpo,
            envelope: EnvelopeFormat::FencedFiles,
            priority_filter: DistillPriorityFilter::All,
            min_dpo_margin: 0.25,
        })
        .unwrap();
        assert_eq!(rep_dpo.exported_rows, 1);
        let dpo_row: Value =
            serde_json::from_str(std::fs::read_to_string(&dpo_out).unwrap().trim()).unwrap();
        assert!(dpo_row["metadata"]["margin"].as_f64().unwrap() >= 0.25);

        // 4. Export `grpo` -> bundle manifest with zero Antimatter leakage!
        let grpo_out = tmp.path().join("grpo.jsonl");
        let rep_grpo = export_distill_dataset(&DistillExportOptions {
            in_dir: vault.harvest_dir().to_path_buf(),
            out_file: grpo_out.clone(),
            format: DistillExportFormat::Grpo,
            envelope: EnvelopeFormat::FencedFiles,
            priority_filter: DistillPriorityFilter::All,
            min_dpo_margin: 0.25,
        })
        .unwrap();
        assert_eq!(rep_grpo.exported_rows, 1);
        let grpo_text = std::fs::read_to_string(&grpo_out).unwrap();
        assert!(!grpo_text.contains("SECRET_ANTIMATTER_ASSERTION_MARKER"));

        // 5. Stratified stats
        let stats = compute_distill_stats(vault.harvest_dir()).unwrap();
        assert_eq!(stats.total_records, 2);
        assert_eq!(stats.extracted_particles, 1);
        assert_eq!(stats.total_bundles, 1);
        assert_eq!(stats.btsp_records, 1);
        assert_eq!(stats.coulomb_records, 1);
        assert!(stats.to_markdown().contains("`rust`"));
    }

    #[test]
    fn adapt_prompt_and_sft_repair_preserve_post_hint_gotcha_reflex_and_circuit_breaker_provenance()
    {
        use crate::distill::append_gotcha_reflex_tail;

        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = HadronConfig::default();
        cfg.distill.enabled = true;
        cfg.distill.harvest_dir = Some(tmp.path().join("harvest_reflex"));
        let run_id = Uuid::new_v4();
        let pid = Uuid::new_v4();
        let vault = TrajectoryVault::open_if_enabled(&cfg, run_id, tmp.path())
            .unwrap()
            .unwrap();

        let base_user = "## Task Goal\nImplement byte framing\n\n## Required JSON Output Schema\n```json\n{\"files\":[]}\n```\n";
        let hinted_user = append_gotcha_reflex_tail(
            base_user,
            "proc_to_be_bytes_val",
            "[lang:rust] Iterate `seq.to_be_bytes()` by value (`for b in seq.to_be_bytes()`) in Rust 2024.",
        );
        let p_orb1 = PromptSnapshot::new(
            "You are Hadron-RS MatterCoder. Respond ONLY with a single JSON object.".into(),
            base_user.into(),
            BTreeMap::new(),
            BTreeMap::new(),
        );
        let p_orb2 = PromptSnapshot::new(
            "You are Hadron-RS MatterCoder. Respond ONLY with a single JSON object.".into(),
            hinted_user,
            BTreeMap::new(),
            BTreeMap::new(),
        );

        // Envelope adaptation (`HadronRfJson -> FencedFiles -> HadronRfJson`) MUST preserve trailing Gotcha Reflex!
        let (_, adapted_fenced) =
            adapt_prompt_to_envelope(&p_orb2, LanguageKind::Rust, EnvelopeFormat::FencedFiles);
        assert!(adapted_fenced.contains("## Required Fenced-Files Output Format"));
        assert!(adapted_fenced.contains("[PRE-FLIGHT GOTCHA REFLEX id=`proc_to_be_bytes_val`]"));
        let roundtrip_snap = PromptSnapshot::new(
            p_orb2.system.clone(),
            adapted_fenced,
            BTreeMap::new(),
            BTreeMap::new(),
        );
        let (_, adapted_json) = adapt_prompt_to_envelope(
            &roundtrip_snap,
            LanguageKind::Rust,
            EnvelopeFormat::HadronRfJson,
        );
        assert!(adapted_json.contains("## Required JSON Output Schema"));
        assert!(adapted_json.contains("[PRE-FLIGHT GOTCHA REFLEX id=`proc_to_be_bytes_val`]"));

        let rec1 = sample_record(
            run_id,
            pid,
            1,
            p_orb1,
            "Initial draft",
            "pub fn bad() { for &b in 1u64.to_be_bytes() {} }",
            false,
            0,
            0,
            vec![],
            Some(1),
            false,
            false,
            false,
        );
        let mut rec2 = sample_record(
            run_id,
            pid,
            2,
            p_orb2,
            "Fixed E0614 to_be_bytes iteration",
            "pub fn good() -> u64 { 1u64.to_be_bytes().into_iter().map(u64::from).sum() }",
            true,
            6,
            0,
            vec![],
            Some(2),
            false,
            false,
            true,
        );
        rec2.think_circuit_broken = true;
        rec2.capture.think_circuit_broken = true;
        rec2.gotcha_reflex_id = Some("proc_to_be_bytes_val".into());
        rec2.capture.gotcha_reflex_id = Some("proc_to_be_bytes_val".into());

        vault.append_record(&rec1).unwrap();
        vault.append_record(&rec2).unwrap();

        let repair_out = tmp.path().join("reflex_sft_repair.jsonl");
        let rep = export_distill_dataset(&DistillExportOptions {
            in_dir: vault.harvest_dir().to_path_buf(),
            out_file: repair_out.clone(),
            format: DistillExportFormat::SftRepair,
            envelope: EnvelopeFormat::FencedFiles,
            priority_filter: DistillPriorityFilter::All,
            min_dpo_margin: 0.25,
        })
        .unwrap();
        assert_eq!(rep.exported_rows, 1);
        let row: Value =
            serde_json::from_str(std::fs::read_to_string(&repair_out).unwrap().trim()).unwrap();
        // Feedback user message before Turn 2 must carry the Gotcha Reflex conditioning context!
        let feedback_user = row["messages"][3]["content"].as_str().unwrap();
        assert!(feedback_user.contains("[PRE-FLIGHT GOTCHA REFLEX id=`proc_to_be_bytes_val`]"));
        assert_eq!(row["messages"][4]["think_circuit_broken"], json!(true));
        assert_eq!(
            row["messages"][4]["gotcha_reflex_id"],
            json!("proc_to_be_bytes_val")
        );
        assert_eq!(row["metadata"]["any_think_circuit_broken"], json!(true));
    }
}
