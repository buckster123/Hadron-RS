//! `S49` (`D25`) — Headless Polyglot RLVR Verifier & Persistent NDJSON Streaming Worker
//! (`hadron distill grade` / `hadron distill grade --stdio-worker`).
//!
//! Evaluates candidate `HadronRfJson` or `FencedFiles` student completions against sealed
//! `D3`-isolated `RolloutBundle`s across all 4 polyglot drivers (`Rust`, `TypeScript`, `Python`,
//! `Go`) under rootless Linux `Landlock` (`CompatLevel::BestEffort`, `PR #56` `ETC_SAFE_RO_ENTRIES`)
//! and `Sacred Stdio` (zero non-JSON bytes on `stdout`; all `tracing` strictly on `stderr`).

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use hadron_core::{
    BetrayalKind, EnvelopeFormat, GradeRequest, GradeResponse, HadronConfig, HadronError,
    LanguageKind, Polarity, RewardDisqualifier, RewardInput, RingKind, RolloutBundleManifest,
    SandboxPackageScope, SandboxPort, StructuredDiagnostic, compute_rlvr_reward,
};
use hadron_llm::parse_and_validate_rf_response_with_envelope;
use hadron_sandbox::LocalSandboxAdapter;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{Mutex, mpsc};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum CliGradeEnvelope {
    #[default]
    Auto,
    #[value(name = "hadron-rf", alias = "hadron_rf", alias = "json")]
    HadronRf,
    #[value(name = "fenced-files", alias = "fenced_files", alias = "fenced")]
    FencedFiles,
}

impl CliGradeEnvelope {
    pub fn parse_opt(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase().replace('-', "_");
        match norm.as_str() {
            "" | "auto" => Some(Self::Auto),
            "hadron_rf" | "hadron_rf_json" | "json" => Some(Self::HadronRf),
            "fenced_files" | "fenced" => Some(Self::FencedFiles),
            _ => None,
        }
    }

    fn preferred_format(self) -> EnvelopeFormat {
        match self {
            Self::Auto | Self::FencedFiles => EnvelopeFormat::FencedFiles,
            Self::HadronRf => EnvelopeFormat::HadronRfJson,
        }
    }

    fn accepts_detected(self, used: EnvelopeFormat) -> bool {
        match self {
            Self::Auto => true,
            Self::HadronRf => used == EnvelopeFormat::HadronRfJson,
            Self::FencedFiles => used == EnvelopeFormat::FencedFiles,
        }
    }
}

pub struct GradeSingleShotArgs {
    pub bundle: PathBuf,
    pub completion: PathBuf,
    pub envelope: CliGradeEnvelope,
    pub num_loops: Option<u32>,
    pub loop_penalty: Option<f32>,
    pub request_id: Option<String>,
    pub pretty: bool,
}

pub struct GradeWorkerArgs {
    pub workers: usize,
    pub envelope: CliGradeEnvelope,
    pub loop_penalty: Option<f32>,
}

/// RAII scratch root under `$TMPDIR/hadron-grade-<pid>-<uuid>` cleaned up automatically on drop.
struct TempGradeRoot {
    path: PathBuf,
}

impl TempGradeRoot {
    fn create(tag: &str) -> Result<Self> {
        let pid = std::process::id();
        let short = &Uuid::new_v4().simple().to_string()[..12];
        let path = std::env::temp_dir().join(format!("hadron-grade-{tag}-{pid}-{short}"));
        std::fs::create_dir_all(&path)
            .with_context(|| format!("failed creating scratch grade root '{}'", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for TempGradeRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct RolloutWorker {
    sandbox: LocalSandboxAdapter,
    ws_dir: PathBuf,
    target_dir: PathBuf,
    max_loops: u32,
    default_loop_penalty: f32,
}

impl RolloutWorker {
    fn new(worker_root: &Path, cfg: &HadronConfig) -> Result<Self> {
        let sandbox_data = worker_root.join("sandbox_data");
        let ws_dir = worker_root.join("ws");
        let target_dir = worker_root.join("target");
        std::fs::create_dir_all(&sandbox_data)?;
        std::fs::create_dir_all(&ws_dir)?;
        std::fs::create_dir_all(&target_dir)?;

        let sandbox =
            LocalSandboxAdapter::new(sandbox_data, cfg.sandbox.clone(), cfg.vsm.forbid_unsafe)
                .with_ts_any_policy(cfg.vsm.forbid_ts_any);

        Ok(Self {
            sandbox,
            ws_dir,
            target_dir,
            max_loops: cfg.distill.max_loops.max(1),
            default_loop_penalty: cfg.distill.loop_penalty_weight,
        })
    }

    async fn grade(
        &self,
        req: GradeRequest,
        default_envelope: CliGradeEnvelope,
        loop_penalty_override: Option<f32>,
    ) -> GradeResponse {
        let t0 = Instant::now();
        let loop_penalty = loop_penalty_override.unwrap_or(self.default_loop_penalty);
        let bundle_dir = resolve_bundle_dir(&req.bundle_path);
        let manifest_path = bundle_dir.join("bundle.json");

        let manifest: RolloutBundleManifest = match std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("failed reading '{}': {e}", manifest_path.display()))
            .and_then(|raw| {
                serde_json::from_str::<RolloutBundleManifest>(&raw)
                    .map_err(|e| format!("failed parsing '{}': {e}", manifest_path.display()))
            }) {
            Ok(m) => m,
            Err(err_msg) => {
                return disqualified_response(
                    req.request_id,
                    bundle_dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("unknown_bundle")
                        .to_string(),
                    LanguageKind::Rust,
                    None,
                    RewardDisqualifier::InvalidEnvelope,
                    t0.elapsed().as_millis() as u64,
                    err_msg,
                );
            }
        };

        let effective_env = match req.envelope.as_deref() {
            Some(raw) => match CliGradeEnvelope::parse_opt(raw) {
                Some(parsed_env) => parsed_env,
                None => {
                    return disqualified_response(
                        req.request_id,
                        manifest.bundle_id,
                        manifest.language,
                        None,
                        RewardDisqualifier::InvalidEnvelope,
                        t0.elapsed().as_millis() as u64,
                        format!(
                            "unsupported envelope mode '{raw}' (expected auto|hadron-rf|fenced-files)"
                        ),
                    );
                }
            },
            None => default_envelope,
        };

        let (parsed, used_fmt) = match parse_and_validate_rf_response_with_envelope(
            &req.completion,
            Some(&manifest.owned_paths),
            effective_env.preferred_format(),
            0,
        ) {
            Ok((resp, fmt)) => (resp, fmt),
            Err(e @ (HadronError::OwnershipViolation { .. } | HadronError::UnsafePath(_))) => {
                return disqualified_response(
                    req.request_id,
                    manifest.bundle_id,
                    manifest.language,
                    None,
                    RewardDisqualifier::OwnershipViolation,
                    t0.elapsed().as_millis() as u64,
                    e.to_string(),
                );
            }
            Err(e) => {
                return disqualified_response(
                    req.request_id,
                    manifest.bundle_id,
                    manifest.language,
                    None,
                    RewardDisqualifier::InvalidEnvelope,
                    t0.elapsed().as_millis() as u64,
                    e.to_string(),
                );
            }
        };

        if !effective_env.accepts_detected(used_fmt) {
            return disqualified_response(
                req.request_id,
                manifest.bundle_id,
                manifest.language,
                Some(used_fmt),
                RewardDisqualifier::InvalidEnvelope,
                t0.elapsed().as_millis() as u64,
                format!(
                    "completion used envelope `{}` when `{:?}` was explicitly required",
                    used_fmt.as_str(),
                    effective_env
                ),
            );
        }

        if parsed.files.is_empty() && parsed.delete_files.is_empty() && !parsed.contract_compliant {
            return disqualified_response(
                req.request_id,
                manifest.bundle_id,
                manifest.language,
                Some(used_fmt),
                RewardDisqualifier::InvalidEnvelope,
                t0.elapsed().as_millis() as u64,
                "completion envelope contained zero file mutations".to_string(),
            );
        }

        // 1. Hydrate clean starting `base_workspace` (zero Antimatter files) into `self.ws_dir`
        let base_ws = bundle_dir.join("base_workspace");
        if let Err(e) = reset_and_copy_tree(&base_ws, &self.ws_dir) {
            return disqualified_response(
                req.request_id,
                manifest.bundle_id,
                manifest.language,
                Some(used_fmt),
                RewardDisqualifier::InvalidEnvelope,
                t0.elapsed().as_millis() as u64,
                format!(
                    "failed hydrating base_workspace '{}': {e}",
                    base_ws.display()
                ),
            );
        }

        // 2. Apply `owned_paths`-guarded candidate mutations
        if let Err(e) = self
            .sandbox
            .apply_owned_mutations(
                &self.ws_dir,
                &manifest.owned_paths,
                &parsed.files,
                &parsed.delete_files,
            )
            .await
        {
            let disq = if matches!(
                e,
                HadronError::OwnershipViolation { .. } | HadronError::UnsafePath(_)
            ) {
                RewardDisqualifier::OwnershipViolation
            } else {
                RewardDisqualifier::InvalidEnvelope
            };
            return disqualified_response(
                req.request_id,
                manifest.bundle_id,
                manifest.language,
                Some(used_fmt),
                disq,
                t0.elapsed().as_millis() as u64,
                e.to_string(),
            );
        }

        let scope = SandboxPackageScope {
            target_package: manifest.package_name.clone(),
            crate_rel_dir: manifest.crate_rel_dir.clone(),
            language: manifest.language,
            target_kind: manifest.target_kind.clone(),
            is_brownfield: !manifest.head_files.is_empty(),
            is_multi_crate_workspace: !manifest.crate_rel_dir.as_os_str().is_empty(),
            head_files: manifest.head_files.clone(),
        };

        let mut audited_paths: Vec<PathBuf> = manifest.owned_paths.clone();
        let mut seen: BTreeSet<PathBuf> = audited_paths.iter().cloned().collect();
        for f in &parsed.files {
            if seen.insert(f.path.clone()) {
                audited_paths.push(f.path.clone());
            }
        }

        // 3. Run polyglot Collimator + pure-Rust S3* AST auditor on Matter files before Antimatter overlay
        let col = match self
            .sandbox
            .run_collimator_scoped(
                &self.ws_dir,
                &self.target_dir,
                &audited_paths,
                Polarity::Matter,
                0,
                &scope,
            )
            .await
        {
            Ok(c) => c,
            Err(e) => {
                return disqualified_response(
                    req.request_id,
                    manifest.bundle_id,
                    manifest.language,
                    Some(used_fmt),
                    RewardDisqualifier::InvalidEnvelope,
                    t0.elapsed().as_millis() as u64,
                    format!("collimator sandbox error: {e}"),
                );
            }
        };

        let mut betrayals: Vec<BetrayalKind> = Vec::new();
        for b in &col.ast_audit.betrayals {
            if !betrayals.contains(&b.kind) {
                betrayals.push(b.kind.clone());
            }
        }
        let mut diagnostics: Vec<StructuredDiagnostic> = col.diagnostics;

        // 4. If compiled cleanly with zero S3* betrayals, overlay sealed Antimatter tests and collide!
        let mut passed_tests = 0u32;
        let mut failed_tests = 0u32;
        if col.compiled && betrayals.is_empty() {
            let anti_overlay = bundle_dir.join("antimatter_overlay");
            if anti_overlay.is_dir()
                && let Err(e) = copy_tree_into(&anti_overlay, &self.ws_dir)
            {
                return disqualified_response(
                    req.request_id,
                    manifest.bundle_id,
                    manifest.language,
                    Some(used_fmt),
                    RewardDisqualifier::InvalidEnvelope,
                    t0.elapsed().as_millis() as u64,
                    format!("failed applying antimatter_overlay: {e}"),
                );
            }
            match self
                .sandbox
                .run_detector_scoped(&self.ws_dir, &self.target_dir, RingKind::Sps, &scope)
                .await
            {
                Ok(det) => {
                    passed_tests = det.passed_tests;
                    failed_tests = if !det.passed && det.failed_tests == 0 {
                        1
                    } else {
                        det.failed_tests
                    };
                    diagnostics.extend(det.diagnostics);
                }
                Err(e) => {
                    failed_tests = 1;
                    tracing::warn!("detector execution error during distill grade: {e}");
                }
            }
        }

        let vector = compute_rlvr_reward(&RewardInput {
            envelope_valid: true,
            ownership_valid: true,
            betrayals: betrayals.clone(),
            compiled: col.compiled,
            error_count: col.error_count,
            warning_count: col.warning_count,
            stub_fns: col.ast_audit.stub_fn_count,
            total_fns: col.ast_audit.total_fn_count,
            passed_tests,
            failed_tests,
            orbits_used: 1,
            num_loops: req.num_loops,
            max_loops: self.max_loops,
            loop_penalty_weight: loop_penalty,
        });

        GradeResponse {
            request_id: req.request_id,
            bundle_id: manifest.bundle_id,
            language: manifest.language,
            envelope_used: Some(used_fmt),
            reward: vector.raw_reward,
            net_reward: vector.net_reward,
            vector,
            compiled: col.compiled,
            passed_tests,
            failed_tests,
            warnings: col.warning_count,
            stub_fns: col.ast_audit.stub_fn_count,
            total_fns: col.ast_audit.total_fn_count,
            betrayals,
            diagnostics,
            elapsed_ms: t0.elapsed().as_millis() as u64,
            error: None,
        }
    }
}

fn disqualified_response(
    request_id: Option<serde_json::Value>,
    bundle_id: String,
    language: LanguageKind,
    envelope_used: Option<EnvelopeFormat>,
    disqualifier: RewardDisqualifier,
    elapsed_ms: u64,
    error: String,
) -> GradeResponse {
    let (envelope_valid, ownership_valid) = match disqualifier {
        RewardDisqualifier::OwnershipViolation => (true, false),
        _ => (false, true),
    };
    let vector = compute_rlvr_reward(&RewardInput {
        envelope_valid,
        ownership_valid,
        ..Default::default()
    });
    GradeResponse {
        request_id,
        bundle_id,
        language,
        envelope_used,
        reward: vector.raw_reward,
        net_reward: vector.net_reward,
        vector,
        compiled: false,
        passed_tests: 0,
        failed_tests: 0,
        warnings: 0,
        stub_fns: 0,
        total_fns: 0,
        betrayals: Vec::new(),
        diagnostics: Vec::new(),
        elapsed_ms,
        error: Some(error),
    }
}

fn resolve_bundle_dir(raw: &Path) -> PathBuf {
    let expanded = hadron_core::config::expand_tilde(raw);
    if expanded.file_name().and_then(|s| s.to_str()) == Some("bundle.json")
        && let Some(parent) = expanded.parent()
    {
        return parent.to_path_buf();
    }
    expanded
}

fn reset_and_copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !src.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("directory '{}' does not exist", src.display()),
        ));
    }
    if dst.exists() {
        std::fs::remove_dir_all(dst)?;
    }
    std::fs::create_dir_all(dst)?;
    copy_tree_into(src, dst)
}

fn copy_tree_into(src: &Path, dst: &Path) -> std::io::Result<()> {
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
            if dst_p.exists() || dst_p.symlink_metadata().is_ok() {
                let _ = std::fs::remove_file(&dst_p).or_else(|_| std::fs::remove_dir_all(&dst_p));
            }
            #[cfg(unix)]
            {
                let link_target = std::fs::canonicalize(&src_p)
                    .or_else(|_| std::fs::read_link(&src_p))
                    .unwrap_or_else(|_| src_p.clone());
                std::os::unix::fs::symlink(link_target, &dst_p)?;
            }
            #[cfg(not(unix))]
            if ft.is_dir() {
                copy_tree_into(&src_p, &dst_p)?;
            }
        } else if ft.is_dir() {
            copy_tree_into(&src_p, &dst_p)?;
        } else if ft.is_file() {
            std::fs::copy(&src_p, &dst_p)?;
        }
    }
    Ok(())
}

/// Executes a single-shot rollout evaluation (`hadron distill grade --bundle <dir> --completion <path|->`)
/// and writes a single JSON `GradeResponse` object to `stdout`.
pub async fn run_grade_single_shot(cfg: &HadronConfig, args: GradeSingleShotArgs) -> Result<()> {
    let bundle_dir = resolve_bundle_dir(&args.bundle);
    let manifest_path = bundle_dir.join("bundle.json");
    if !manifest_path.is_file() {
        bail!(
            "RolloutBundle manifest not found at '{}'",
            manifest_path.display()
        );
    }

    let completion_text = if args.completion == Path::new("-") {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .context("failed reading candidate completion from stdin")?;
        buf
    } else {
        let comp_path = hadron_core::config::expand_tilde(&args.completion);
        std::fs::read_to_string(&comp_path).with_context(|| {
            format!(
                "failed reading candidate completion from '{}'",
                comp_path.display()
            )
        })?
    };

    let scratch = TempGradeRoot::create("oneshot")?;
    let worker = RolloutWorker::new(&scratch.path.join("worker_0"), cfg)?;
    let resp = worker
        .grade(
            GradeRequest {
                request_id: args.request_id.map(serde_json::Value::String),
                bundle_path: bundle_dir,
                completion: completion_text,
                envelope: None,
                num_loops: args.num_loops,
            },
            args.envelope,
            args.loop_penalty,
        )
        .await;

    let out = if args.pretty {
        serde_json::to_string_pretty(&resp)?
    } else {
        serde_json::to_string(&resp)?
    };
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(out.as_bytes())?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

/// Executes a persistent high-throughput NDJSON streaming worker pool
/// (`hadron distill grade --stdio-worker [--workers 1..N]`).
///
/// Sacred Stdio invariant (`D6` / `D25`): every line written to `stdout` is strictly a single
/// compact JSON `GradeResponse` object terminated by `\n` and immediately flushed.
pub async fn run_grade_stdio_worker(cfg: &HadronConfig, args: GradeWorkerArgs) -> Result<()> {
    let worker_count = args.workers.clamp(1, 32);
    let scratch = TempGradeRoot::create("pool")?;

    let mut workers = Vec::with_capacity(worker_count);
    for idx in 0..worker_count {
        let worker_dir = scratch.path.join(format!("worker_{idx}"));
        workers.push(RolloutWorker::new(&worker_dir, cfg)?);
    }

    let (job_tx, job_rx) = mpsc::channel::<GradeRequest>(worker_count * 4);
    let shared_rx = Arc::new(Mutex::new(job_rx));
    let (out_tx, mut out_rx) = mpsc::channel::<String>(worker_count * 4);

    // Dedicated serialized stdout flusher (`Sacred Stdio`)
    let writer_handle = tokio::task::spawn_blocking(move || -> Result<()> {
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        while let Some(line) = out_rx.blocking_recv() {
            handle.write_all(line.as_bytes())?;
            handle.write_all(b"\n")?;
            handle.flush()?;
        }
        Ok(())
    });

    let default_envelope = args.envelope;
    let loop_penalty = args.loop_penalty;
    let mut worker_handles = Vec::with_capacity(worker_count);
    for worker in workers {
        let rx = Arc::clone(&shared_rx);
        let tx = out_tx.clone();
        worker_handles.push(tokio::spawn(async move {
            loop {
                let maybe_req = {
                    let mut guard = rx.lock().await;
                    guard.recv().await
                };
                let Some(req) = maybe_req else {
                    break;
                };
                let resp = worker.grade(req, default_envelope, loop_penalty).await;
                if let Ok(json_line) = serde_json::to_string(&resp)
                    && tx.send(json_line).await.is_err()
                {
                    break;
                }
            }
        }));
    }

    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    while let Some(line) = lines
        .next_line()
        .await
        .context("failed reading NDJSON line from stdin")?
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<GradeRequest>(trimmed) {
            Ok(req) => {
                if job_tx.send(req).await.is_err() {
                    break;
                }
            }
            Err(parse_err) => {
                let maybe_req_id = serde_json::from_str::<serde_json::Value>(trimmed)
                    .ok()
                    .and_then(|v| v.get("request_id").cloned());
                let err_resp = disqualified_response(
                    maybe_req_id,
                    "invalid_request".to_string(),
                    LanguageKind::Rust,
                    None,
                    RewardDisqualifier::InvalidEnvelope,
                    0,
                    format!("malformed GradeRequest NDJSON line: {parse_err}"),
                );
                if let Ok(json_line) = serde_json::to_string(&err_resp)
                    && out_tx.send(json_line).await.is_err()
                {
                    break;
                }
            }
        }
    }

    drop(job_tx);
    for h in worker_handles {
        let _ = h.await;
    }
    drop(out_tx);
    writer_handle
        .await
        .context("grade stdout writer task panicked")??;
    Ok(())
}
