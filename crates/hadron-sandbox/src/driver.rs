//! Polyglot `ToolchainDriver`, `LanguageAstAuditor`, and `hadron doctor` readiness probing (`D23`).
//!
//! Decouples compilation collimation, test collision detection, and pure-Rust `S3*` AST betrayal
//! auditing per [`LanguageKind`] while preserving 100% zero-C-linking default builds.

use crate::{
    ast_audit, collimator, discover_local_crate_dirs, invalidate_pkg_artifacts,
    path_in_audited_scope, runner, stamp_local_sources,
};
use async_trait::async_trait;
use hadron_core::config::SandboxConfig;
use hadron_core::{
    AstAuditReport, BetrayalFinding, CollimatorReport, DetectorReport, DiagnosticLevel,
    HadronError, HeadFileBaseline, LanguageDoctorRow, LanguageKind, Polarity, Result, RingKind,
    SandboxPackageScope, StructuredDiagnostic,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::process::Command;
use tokio::sync::Mutex;

/// Pure-Rust, zero-LLM `S3*` AST betrayal auditor, canonical AST hasher, and signature extractor (`D2` / `D23`).
pub trait LanguageAstAuditor: Send + Sync {
    fn language(&self) -> LanguageKind;

    fn expand_audited_paths(&self, worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf>;

    fn audit_paths(
        &self,
        worktree_dir: &Path,
        rel_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
    ) -> Result<AstAuditReport>;

    fn audit_ambient_preservation(
        &self,
        worktree_dir: &Path,
        audited_paths: &[PathBuf],
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
        is_brownfield: bool,
    ) -> Vec<BetrayalFinding>;

    fn extract_subcontract_stub(&self, src: &str, rel_path: &Path) -> Result<String>;

    fn verify_additive_monotonicity(
        &self,
        before_src: &str,
        after_src: &str,
        rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>>;
}

/// Per-language sandboxed compiler/linter Collimator & test-collision Detector (`D23`).
#[async_trait]
pub trait ToolchainDriver: Send + Sync {
    fn language(&self) -> LanguageKind;

    fn ast_auditor(&self) -> &dyn LanguageAstAuditor;

    async fn probe_doctor(&self, workspace_hint: Option<&Path>) -> LanguageDoctorRow;

    async fn verify_baseline_package(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<()>;

    async fn run_collimator(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        scope: &SandboxPackageScope,
    ) -> Result<CollimatorReport>;

    async fn run_detector(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        ring: RingKind,
        scope: &SandboxPackageScope,
    ) -> Result<DetectorReport>;
}

/// Pure-Rust `syn 2.0` `S3*` AST auditor (`LanguageKind::Rust`).
pub struct RustAstAuditor {
    pub forbid_unsafe: bool,
}

impl RustAstAuditor {
    pub fn new(forbid_unsafe: bool) -> Self {
        Self { forbid_unsafe }
    }
}

impl LanguageAstAuditor for RustAstAuditor {
    fn language(&self) -> LanguageKind {
        LanguageKind::Rust
    }

    fn expand_audited_paths(&self, worktree_dir: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
        ast_audit::expand_audited_rs_paths(worktree_dir, rel_paths)
    }

    fn audit_paths(
        &self,
        worktree_dir: &Path,
        rel_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
    ) -> Result<AstAuditReport> {
        ast_audit::audit_worktree_paths(
            worktree_dir,
            rel_paths,
            polarity,
            baseline_assertions,
            self.forbid_unsafe,
        )
    }

    fn audit_ambient_preservation(
        &self,
        worktree_dir: &Path,
        audited_paths: &[PathBuf],
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
        is_brownfield: bool,
    ) -> Vec<BetrayalFinding> {
        ast_audit::audit_ambient_preservation(
            worktree_dir,
            audited_paths,
            head_files,
            is_brownfield,
        )
    }

    fn extract_subcontract_stub(&self, src: &str, rel_path: &Path) -> Result<String> {
        ast_audit::extract_subcontract_stub(src, rel_path)
    }

    fn verify_additive_monotonicity(
        &self,
        before_src: &str,
        after_src: &str,
        rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>> {
        ast_audit::verify_additive_signature_preservation(before_src, after_src, rel_path)
    }
}

/// First-class Rust (`cargo check` + `clippy` + `cargo test` + `syn 2.0` `S3*` + `Landlock`) driver.
pub struct RustToolchainDriver {
    config: SandboxConfig,
    ast: RustAstAuditor,
    collimator_lock: Arc<Mutex<()>>,
    last_source_stamp: Arc<std::sync::Mutex<SystemTime>>,
}

impl RustToolchainDriver {
    pub fn new(
        config: SandboxConfig,
        forbid_unsafe: bool,
        collimator_lock: Arc<Mutex<()>>,
        last_source_stamp: Arc<std::sync::Mutex<SystemTime>>,
    ) -> Self {
        Self {
            config,
            ast: RustAstAuditor::new(forbid_unsafe),
            collimator_lock,
            last_source_stamp,
        }
    }

    pub fn prepare_shared_target_for_worktree(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        crate_rel_dir: &Path,
        target_package: Option<&str>,
    ) {
        let pkg_dir = if crate_rel_dir.as_os_str().is_empty() {
            worktree_dir.to_path_buf()
        } else {
            worktree_dir.join(crate_rel_dir)
        };
        let now_plus = SystemTime::now() + Duration::from_millis(25);
        let stamp = {
            let mut guard = self
                .last_source_stamp
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let next = now_plus.max(*guard + Duration::from_millis(5));
            *guard = next;
            next
        };
        let local_crate_dirs = discover_local_crate_dirs(worktree_dir);
        if local_crate_dirs.is_empty() {
            stamp_local_sources(&pkg_dir, stamp);
        } else {
            for dir in &local_crate_dirs {
                stamp_local_sources(dir, stamp);
            }
        }
        if crate_rel_dir.as_os_str().is_empty() && target_package.is_none() {
            if local_crate_dirs.is_empty() {
                invalidate_pkg_artifacts(&pkg_dir, shared_target_dir, None);
            } else {
                for dir in &local_crate_dirs {
                    invalidate_pkg_artifacts(dir, shared_target_dir, None);
                }
            }
        } else {
            invalidate_pkg_artifacts(&pkg_dir, shared_target_dir, target_package);
        }
    }

    pub fn proptest_cases_for_ring(&self, ring: RingKind) -> u32 {
        match ring {
            RingKind::Linac | RingKind::Ps => self.config.proptest_cases_ps,
            RingKind::Sps => self.config.proptest_cases_sps,
            RingKind::Lhc => self.config.proptest_cases_lhc,
        }
    }

    pub fn resolve_worktree_gitdir_ro(worktree_dir: &Path) -> Vec<PathBuf> {
        let dot_git = worktree_dir.join(".git");
        if dot_git.is_file()
            && let Ok(content) = std::fs::read_to_string(&dot_git)
            && let Some(gitdir) = content.trim().strip_prefix("gitdir:")
        {
            let p = PathBuf::from(gitdir.trim());
            if let Some(parent_git) = p.parent().and_then(|w| w.parent()) {
                return vec![parent_git.to_path_buf()];
            }
        }
        Vec::new()
    }
}

#[async_trait]
impl ToolchainDriver for RustToolchainDriver {
    fn language(&self) -> LanguageKind {
        LanguageKind::Rust
    }

    fn ast_auditor(&self) -> &dyn LanguageAstAuditor {
        &self.ast
    }

    async fn probe_doctor(&self, _workspace_hint: Option<&Path>) -> LanguageDoctorRow {
        probe_rust_doctor_row().await
    }

    async fn verify_baseline_package(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<()> {
        let _guard = self.collimator_lock.lock().await;
        self.prepare_shared_target_for_worktree(
            worktree_dir,
            shared_target_dir,
            &scope.crate_rel_dir,
            scope.target_package.as_deref(),
        );
        let extra_ro = Self::resolve_worktree_gitdir_ro(worktree_dir);
        let mut args = vec!["check".to_string(), "--message-format=json".to_string()];
        if let Some(pkg) = scope.target_package.as_deref().filter(|s| !s.is_empty()) {
            args.push("-p".to_string());
            args.push(pkg.to_string());
        }
        args.push("--tests".to_string());

        let spec = runner::SandboxCommandSpec {
            program: "cargo".to_string(),
            args,
            cwd: worktree_dir.to_path_buf(),
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro,
            extra_env: Vec::new(),
            proptest_cases: None,
            timeout: Duration::from_secs(self.config.collimator_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };
        let out = runner::run_sandboxed_command(&spec).await?;
        let (errors, _, diags) = collimator::parse_cargo_json_diagnostics(&out.stdout);
        if !out.exit_ok || errors > 0 || out.timed_out {
            let first_msg = diags
                .iter()
                .find(|d| d.level == DiagnosticLevel::Error)
                .map(|d| format!("{}:{} {}", d.file.display(), d.line, d.message))
                .unwrap_or_else(|| out.stderr.lines().take(5).collect::<Vec<_>>().join(" | "));
            return Err(HadronError::Sandbox(format!(
                "RFQ pre-injector aborted: baseline HEAD package '{}' failed `cargo check --tests`: {}",
                scope.target_package.as_deref().unwrap_or("<root>"),
                first_msg
            )));
        }
        Ok(())
    }

    async fn run_collimator(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        scope: &SandboxPackageScope,
    ) -> Result<CollimatorReport> {
        let _guard = self.collimator_lock.lock().await;
        self.prepare_shared_target_for_worktree(
            worktree_dir,
            shared_target_dir,
            &scope.crate_rel_dir,
            scope.target_package.as_deref(),
        );

        let include_tests = polarity == Polarity::Antimatter
            || audited_paths
                .iter()
                .any(|p| p.components().any(|c| c.as_os_str() == "tests"));
        let extra_ro = Self::resolve_worktree_gitdir_ro(worktree_dir);
        let mut check_args = vec!["check".to_string(), "--message-format=json".to_string()];
        if let Some(pkg) = scope.target_package.as_deref().filter(|s| !s.is_empty()) {
            check_args.push("-p".to_string());
            check_args.push(pkg.to_string());
        }
        if include_tests {
            check_args.push("--tests".to_string());
        }

        let check_spec = runner::SandboxCommandSpec {
            program: "cargo".to_string(),
            args: check_args,
            cwd: worktree_dir.to_path_buf(),
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro.clone(),
            extra_env: Vec::new(),
            proptest_cases: None,
            timeout: Duration::from_secs(self.config.collimator_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };

        let check_out = runner::run_sandboxed_command(&check_spec).await?;
        let (mut errors, raw_warnings, raw_diagnostics) =
            collimator::parse_cargo_json_diagnostics(&check_out.stdout);
        let mut diagnostics: Vec<StructuredDiagnostic> = raw_diagnostics
            .into_iter()
            .filter(|d| {
                d.level != DiagnosticLevel::Warning || path_in_audited_scope(&d.file, audited_paths)
            })
            .collect();
        let mut warnings = if audited_paths.is_empty() {
            raw_warnings
        } else {
            diagnostics
                .iter()
                .filter(|d| d.level == DiagnosticLevel::Warning)
                .count() as u32
        };

        if check_out.timed_out {
            errors += 1;
            diagnostics.push(StructuredDiagnostic {
                code: Some("COLLIMATOR_TIMEOUT".to_string()),
                level: DiagnosticLevel::Error,
                file: PathBuf::from("<workspace>"),
                line: 0,
                message: "cargo check exceeded collimator timeout".to_string(),
                rendered_span: String::new(),
            });
        } else if !check_out.exit_ok && errors == 0 {
            errors += 1;
            let stderr_msg = check_out.stderr.trim();
            diagnostics.push(StructuredDiagnostic {
                code: Some("CARGO_EXEC_ERR".to_string()),
                level: DiagnosticLevel::Error,
                file: PathBuf::from("Cargo.toml"),
                line: 0,
                message: if stderr_msg.is_empty() {
                    format!("cargo check exited non-zero ({:?})", check_out.exit_code)
                } else {
                    stderr_msg.lines().take(6).collect::<Vec<_>>().join(" | ")
                },
                rendered_span: String::new(),
            });
        }

        let compiled = check_out.exit_ok && errors == 0 && !check_out.timed_out;

        if compiled {
            let mut clippy_args = vec!["clippy".to_string(), "--message-format=json".to_string()];
            if let Some(pkg) = scope.target_package.as_deref().filter(|s| !s.is_empty()) {
                clippy_args.push("-p".to_string());
                clippy_args.push(pkg.to_string());
            }
            if include_tests {
                clippy_args.push("--all-targets".to_string());
            }
            let clippy_spec = runner::SandboxCommandSpec {
                program: "cargo".to_string(),
                args: clippy_args,
                cwd: worktree_dir.to_path_buf(),
                shared_target_dir: shared_target_dir.to_path_buf(),
                extra_readonly_paths: extra_ro,
                extra_env: Vec::new(),
                proptest_cases: None,
                timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                enable_landlock: self.config.enable_landlock,
            };
            if let Ok(clippy_out) = runner::run_sandboxed_command(&clippy_spec).await {
                let (_, _, clippy_diags) =
                    collimator::parse_cargo_json_diagnostics(&clippy_out.stdout);
                for d in clippy_diags {
                    if d.level == DiagnosticLevel::Warning
                        && path_in_audited_scope(&d.file, audited_paths)
                        && !diagnostics.contains(&d)
                    {
                        diagnostics.push(d);
                    }
                }
                warnings = diagnostics
                    .iter()
                    .filter(|d| d.level == DiagnosticLevel::Warning)
                    .count() as u32;
            }
        }

        let mut ast_audit = self
            .ast
            .audit_paths(worktree_dir, audited_paths, polarity, baseline_assertions)
            .unwrap_or_default();

        let ambient_betrayals = self.ast.audit_ambient_preservation(
            worktree_dir,
            audited_paths,
            &scope.head_files,
            scope.is_brownfield,
        );
        for ab in ambient_betrayals {
            if !ast_audit.betrayals.contains(&ab) {
                ast_audit.betrayals.push(ab);
            }
        }

        for b in &ast_audit.betrayals {
            diagnostics.push(StructuredDiagnostic {
                code: Some("S3_STAR_BETRAYAL".to_string()),
                level: DiagnosticLevel::BetrayalViolation,
                file: b.file.clone(),
                line: b.line,
                message: b.detail.clone(),
                rendered_span: String::new(),
            });
        }

        Ok(CollimatorReport {
            compiled,
            error_count: errors,
            warning_count: warnings,
            diagnostics,
            ast_audit,
        })
    }

    async fn run_detector(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        ring: RingKind,
        scope: &SandboxPackageScope,
    ) -> Result<DetectorReport> {
        let _guard = self.collimator_lock.lock().await;
        self.prepare_shared_target_for_worktree(
            worktree_dir,
            shared_target_dir,
            &scope.crate_rel_dir,
            scope.target_package.as_deref(),
        );
        let extra_ro = Self::resolve_worktree_gitdir_ro(worktree_dir);
        let mut args = vec!["test".to_string()];
        if let Some(pkg) = scope.target_package.as_deref().filter(|s| !s.is_empty()) {
            args.push("-p".to_string());
            args.push(pkg.to_string());
        }
        let test_spec = runner::SandboxCommandSpec {
            program: "cargo".to_string(),
            args,
            cwd: worktree_dir.to_path_buf(),
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro,
            extra_env: Vec::new(),
            proptest_cases: Some(self.proptest_cases_for_ring(ring)),
            timeout: Duration::from_secs(self.config.detector_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };

        let out = runner::run_sandboxed_command(&test_spec).await?;
        if out.timed_out {
            return Ok(DetectorReport {
                passed: false,
                total_tests: 0,
                passed_tests: 0,
                failed_tests: 1,
                timed_out: true,
                diagnostics: vec![StructuredDiagnostic {
                    code: Some("DETECTOR_TIMEOUT".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: PathBuf::from("tests"),
                    line: 0,
                    message: "cargo test timed out and was killed by sandbox SIGKILL".to_string(),
                    rendered_span: String::new(),
                }],
            });
        }

        Ok(collimator::parse_cargo_test_output(
            out.exit_ok,
            &out.stdout,
            &out.stderr,
        ))
    }
}

async fn probe_version_line(prog: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(prog).args(args).output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        let err_text = String::from_utf8_lossy(&out.stderr);
        let err_line = err_text.lines().next().unwrap_or("").trim();
        (!err_line.is_empty()).then(|| err_line.to_string())
    } else {
        Some(line.to_string())
    }
}

async fn probe_path_or_local(
    local_candidate: Option<PathBuf>,
    prog_name: &str,
    args: &[&str],
) -> Option<String> {
    if let Some(local) = local_candidate
        && local.is_file()
        && let Some(ver) = probe_version_line(&local, args).await
    {
        return Some(format!("{ver} (workspace)"));
    }
    probe_version_line(Path::new(prog_name), args).await
}

fn node_supports_native_ts(ver: &str) -> bool {
    // Node `v22.18+` and `v23.6+` strip erasable TypeScript types natively with zero CLI flags.
    let trimmed = ver.trim().trim_start_matches('v');
    let mut parts = trimmed.split('.');
    let Some(major) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let minor = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    (major == 22 && minor >= 18) || (major == 23 && minor >= 6) || major >= 24
}

async fn probe_rust_doctor_row() -> LanguageDoctorRow {
    let rustc = probe_version_line(Path::new("rustc"), &["--version"]).await;
    let clippy = probe_version_line(Path::new("cargo"), &["clippy", "--version"]).await;
    let runtime_ready = rustc.is_some() && clippy.is_some();
    let runtime_status = match (rustc, clippy) {
        (Some(r), Some(c)) => format!("{r} | {c}"),
        (Some(r), None) => format!("{r} | clippy missing"),
        (None, _) => "rustc not found on PATH".to_string(),
    };
    LanguageDoctorRow {
        language: LanguageKind::Rust,
        ast_status: "syn 2.0 (pure Rust, active)".to_string(),
        ast_ready: true,
        runtime_status,
        runtime_ready,
    }
}

pub(crate) async fn probe_typescript_doctor_row(
    workspace_hint: Option<&Path>,
) -> LanguageDoctorRow {
    let node = probe_version_line(Path::new("node"), &["--version"]).await;
    let tsc = probe_path_or_local(
        workspace_hint.map(|w| w.join("node_modules/.bin/tsc")),
        "tsc",
        &["--version"],
    )
    .await;
    let vitest = probe_path_or_local(
        workspace_hint.map(|w| w.join("node_modules/.bin/vitest")),
        "vitest",
        &["--version"],
    )
    .await;

    let runtime_ready = node.is_some();
    let mut parts = Vec::new();
    if let Some(ref n) = node {
        if node_supports_native_ts(n) {
            parts.push(format!("node {n} (native .ts + node:test)"));
        } else {
            parts.push(format!("node {n}"));
        }
    } else {
        parts.push("node not found on PATH".to_string());
    }
    if let Some(t) = tsc {
        parts.push(t);
    }
    if let Some(v) = vitest {
        parts.push(format!("vitest {v}"));
    }

    LanguageDoctorRow {
        language: LanguageKind::TypeScript,
        ast_status: "oxc_parser 0.155 (pure Rust, active)".to_string(),
        ast_ready: true,
        runtime_status: parts.join(" | "),
        runtime_ready,
    }
}

pub(crate) async fn probe_python_doctor_row(workspace_hint: Option<&Path>) -> LanguageDoctorRow {
    let py = probe_path_or_local(
        workspace_hint.map(|w| w.join(".venv/bin/python")),
        "python3",
        &["--version"],
    )
    .await;
    let ruff = probe_path_or_local(
        workspace_hint.map(|w| w.join(".venv/bin/ruff")),
        "ruff",
        &["--version"],
    )
    .await;
    let pytest = probe_path_or_local(
        workspace_hint.map(|w| w.join(".venv/bin/pytest")),
        "pytest",
        &["--version"],
    )
    .await;
    let pyright = probe_path_or_local(
        workspace_hint.map(|w| w.join(".venv/bin/pyright")),
        "pyright",
        &["--version"],
    )
    .await;

    let runtime_ready = py.is_some() && ruff.is_some();
    let mut parts = Vec::new();
    match py {
        Some(p) => parts.push(format!("{p} (unittest + py_compile)")),
        None => parts.push("python3 not found on PATH".to_string()),
    }
    match ruff {
        Some(r) => parts.push(r),
        None => parts.push("ruff not found".to_string()),
    }
    if let Some(pt) = pytest {
        parts.push(pt);
    }
    if let Some(pr) = pyright {
        parts.push(pr);
    }

    LanguageDoctorRow {
        language: LanguageKind::Python,
        ast_status: "ruff_python_parser 0.0.20 (pure Rust, active)".to_string(),
        ast_ready: true,
        runtime_status: parts.join(" | "),
        runtime_ready,
    }
}

async fn probe_go_doctor_row() -> LanguageDoctorRow {
    let go = probe_version_line(Path::new("go"), &["version"]).await;
    let staticcheck = probe_version_line(Path::new("staticcheck"), &["--version"]).await;
    let golangci = probe_version_line(Path::new("golangci-lint"), &["--version"]).await;
    let mut parts = Vec::new();
    let runtime_ready = go.is_some();
    match go {
        Some(g) => parts.push(format!("{g} (go build + go vet + go test -json)")),
        None => parts.push("go not found on PATH".to_string()),
    }
    if let Some(sc) = staticcheck {
        parts.push(sc);
    }
    if let Some(gl) = golangci {
        parts.push(gl);
    }
    LanguageDoctorRow {
        language: LanguageKind::Go,
        ast_status: "go_ast (pure Rust Go 1.18+ generics, active)".to_string(),
        ast_ready: true,
        runtime_ready,
        runtime_status: parts.join(" | "),
    }
}

/// Probes per-language AST auditor & external runtime/compiler readiness (`hadron doctor`, `D23`).
pub async fn probe_polyglot_toolchains(workspace_hint: Option<&Path>) -> Vec<LanguageDoctorRow> {
    let (rs, ts, py, go, c_row) = tokio::join!(
        probe_rust_doctor_row(),
        probe_typescript_doctor_row(workspace_hint),
        probe_python_doctor_row(workspace_hint),
        probe_go_doctor_row(),
        crate::c_driver::probe_c_doctor_row(),
    );
    vec![rs, ts, py, go, c_row]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_native_ts_version_classifier_matches_v22_18_plus() {
        assert!(node_supports_native_ts("v22.22.2"));
        assert!(node_supports_native_ts("v22.18.0"));
        assert!(!node_supports_native_ts("v22.11.0"));
        assert!(!node_supports_native_ts("v20.18.1"));
        assert!(node_supports_native_ts("v24.0.0"));
    }

    #[tokio::test]
    async fn polyglot_doctor_matrix_reports_all_five_languages_honestly() {
        let rows = probe_polyglot_toolchains(None).await;
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].language, LanguageKind::Rust);
        assert!(rows[0].ast_ready);
        assert!(rows[0].runtime_ready);
        assert_eq!(rows[1].language, LanguageKind::TypeScript);
        assert!(rows[1].ast_ready);
        assert_eq!(rows[2].language, LanguageKind::Python);
        assert!(rows[2].ast_ready);
        assert_eq!(rows[3].language, LanguageKind::Go);
        assert!(rows[3].ast_ready);
        assert_eq!(rows[4].language, LanguageKind::C);
        assert!(rows[4].ast_ready);
    }
}
