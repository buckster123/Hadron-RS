//! `hadron-sandbox` — Deterministic zero-daemon worktrees, Cargo JSON Collimator,
//! System 3* `syn` AST betrayal auditor, and rootless Linux Landlock execution.

pub mod ast_audit;
pub mod c_ast;
pub mod c_driver;
pub mod collimator;
pub mod driver;
pub mod go_ast;
pub mod go_driver;
pub mod py_driver;
pub mod rfq;
pub mod runner;
pub mod ts_driver;
pub mod worktree;

pub use c_ast::CAstAuditor;
pub use c_driver::CToolchainDriver;
pub use driver::{
    LanguageAstAuditor, RustAstAuditor, RustToolchainDriver, ToolchainDriver,
    probe_polyglot_toolchains,
};
pub use go_ast::GoAstAuditor;
pub use go_driver::GoToolchainDriver;
pub use py_driver::{PythonAstAuditor, PythonToolchainDriver};
pub use ts_driver::{OxcTsAstAuditor, TypeScriptToolchainDriver};

use async_trait::async_trait;
use hadron_core::config::SandboxConfig;
use hadron_core::{
    AstAuditReport, BetrayalFinding, BunchWorktrees, CollimatorReport, DetectorReport,
    DiagnosticLevel, FileMutation, HeadFileBaseline, LandlockStatus, LanguageKind, Polarity,
    RepoSkeleton, Result, RingKind, SandboxPackageScope, SandboxPort, StructuredDiagnostic,
    TsAnyPolicy, WorkspaceDag,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use uuid::Uuid;

pub struct LocalSandboxAdapter {
    data_dir: PathBuf,
    config: SandboxConfig,
    forbid_unsafe: bool,
    ts_any_policy: TsAnyPolicy,
    /// Serializes `cargo check` / `clippy` / `test` invocations sharing `CARGO_TARGET_DIR` while
    /// allowing slow RF Cavity LLM HTTP requests across concurrent `PS` permits to run in parallel.
    collimator_lock: Arc<Mutex<()>>,
    /// Monotonic high-water `SystemTime` applied to local `.rs` files inside `collimator_lock` so
    /// overlays hydrated before lock acquisition never appear older than a sibling's build output.
    last_source_stamp: Arc<std::sync::Mutex<std::time::SystemTime>>,
    rust_driver: Arc<RustToolchainDriver>,
    ts_driver: Arc<TypeScriptToolchainDriver>,
    py_driver: Arc<PythonToolchainDriver>,
    go_driver: Arc<GoToolchainDriver>,
    c_driver: Arc<CToolchainDriver>,
}

impl LocalSandboxAdapter {
    pub fn new(data_dir: PathBuf, config: SandboxConfig, forbid_unsafe: bool) -> Self {
        let collimator_lock = Arc::new(Mutex::new(()));
        let last_source_stamp = Arc::new(std::sync::Mutex::new(std::time::SystemTime::UNIX_EPOCH));
        let rust_driver = Arc::new(RustToolchainDriver::new(
            config.clone(),
            forbid_unsafe,
            collimator_lock.clone(),
            last_source_stamp.clone(),
        ));
        let ts_any_policy = TsAnyPolicy::Betrayal;
        let ts_driver = Arc::new(TypeScriptToolchainDriver::new(
            config.clone(),
            ts_any_policy,
            collimator_lock.clone(),
        ));
        let py_driver = Arc::new(PythonToolchainDriver::new(
            config.clone(),
            forbid_unsafe,
            collimator_lock.clone(),
        ));
        let go_driver = Arc::new(GoToolchainDriver::new(
            config.clone(),
            forbid_unsafe,
            collimator_lock.clone(),
        ));
        let c_driver = Arc::new(CToolchainDriver::new(
            config.clone(),
            forbid_unsafe,
            collimator_lock.clone(),
        ));
        Self {
            data_dir,
            config,
            forbid_unsafe,
            ts_any_policy,
            collimator_lock,
            last_source_stamp,
            rust_driver,
            ts_driver,
            py_driver,
            go_driver,
            c_driver,
        }
    }

    pub fn with_ts_any_policy(mut self, policy: TsAnyPolicy) -> Self {
        self.ts_any_policy = policy;
        self.ts_driver = Arc::new(TypeScriptToolchainDriver::new(
            self.config.clone(),
            policy,
            self.collimator_lock.clone(),
        ));
        self
    }

    pub fn driver_for(&self, lang: LanguageKind) -> Result<&dyn ToolchainDriver> {
        match lang {
            LanguageKind::Rust => Ok(self.rust_driver.as_ref()),
            LanguageKind::TypeScript => Ok(self.ts_driver.as_ref()),
            LanguageKind::Python => Ok(self.py_driver.as_ref()),
            LanguageKind::Go => Ok(self.go_driver.as_ref()),
            LanguageKind::C => Ok(self.c_driver.as_ref()),
        }
    }

    pub fn ast_auditor_for(&self, lang: LanguageKind) -> Result<&dyn LanguageAstAuditor> {
        Ok(self.driver_for(lang)?.ast_auditor())
    }

    fn prepare_shared_target_for_worktree(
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
        let now_plus = std::time::SystemTime::now() + Duration::from_millis(25);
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

    fn proptest_cases_for_ring(&self, ring: RingKind) -> u32 {
        match ring {
            RingKind::Linac | RingKind::Ps => self.config.proptest_cases_ps,
            RingKind::Sps => self.config.proptest_cases_sps,
            RingKind::Lhc => self.config.proptest_cases_lhc,
        }
    }

    /// Resolves any parent `.git` directory referenced by a `git worktree` `.git` pointer file so
    /// Landlock can grant read-only git metadata access without exposing `<source_repo>/src` or sibling beams.
    fn resolve_worktree_gitdir_ro(worktree_dir: &Path) -> Vec<PathBuf> {
        let dot_git = worktree_dir.join(".git");
        if dot_git.is_file()
            && let Ok(content) = std::fs::read_to_string(&dot_git)
            && let Some(gitdir) = content.trim().strip_prefix("gitdir:")
        {
            let p = PathBuf::from(gitdir.trim());
            // `<repo>/.git/worktrees/<name>` -> allow `<repo>/.git` read-only
            if let Some(parent_git) = p.parent().and_then(|w| w.parent()) {
                return vec![parent_git.to_path_buf()];
            }
        }
        Vec::new()
    }
}

#[async_trait]
impl SandboxPort for LocalSandboxAdapter {
    fn landlock_status(&self) -> LandlockStatus {
        runner::detect_landlock_status(self.config.enable_landlock)
    }

    async fn prepare_bunch_worktrees(
        &self,
        source_repo: &Path,
        run_id: Uuid,
        bunch_id: Uuid,
    ) -> Result<BunchWorktrees> {
        worktree::create_bunch_worktrees(&self.data_dir, source_repo, run_id, bunch_id).await
    }

    async fn apply_owned_mutations(
        &self,
        worktree_dir: &Path,
        owned_paths: &[PathBuf],
        mutations: &[FileMutation],
        deletions: &[PathBuf],
    ) -> Result<()> {
        worktree::apply_owned_mutations_sync(worktree_dir, owned_paths, mutations, deletions)
    }

    async fn seed_contract_files(
        &self,
        worktrees: &BunchWorktrees,
        contract_files: &[FileMutation],
    ) -> Result<()> {
        worktree::seed_contract_files_sync(worktrees, contract_files)
    }

    async fn sync_collider_worktree(
        &self,
        worktrees: &BunchWorktrees,
        matter_paths: &[PathBuf],
        antimatter_paths: &[PathBuf],
    ) -> Result<()> {
        worktree::sync_collider_sync(worktrees, matter_paths, antimatter_paths)
    }

    async fn run_collimator(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
    ) -> Result<CollimatorReport> {
        self.run_collimator_scoped(
            worktree_dir,
            shared_target_dir,
            audited_paths,
            polarity,
            baseline_assertions,
            &SandboxPackageScope::default(),
        )
        .await
    }

    async fn index_workspace(
        &self,
        workspace_path: &Path,
        task: &str,
        target_package: Option<&str>,
        focus_paths: &[PathBuf],
    ) -> Result<RepoSkeleton> {
        let rfq_target_dir = self.data_dir.join("rfq_meta_cache");
        rfq::index_workspace(
            workspace_path,
            task,
            target_package,
            focus_paths,
            &rfq_target_dir,
            self.config.enable_landlock,
        )
        .await
    }

    async fn index_workspace_dag(&self, workspace_path: &Path) -> Result<WorkspaceDag> {
        let rfq_target_dir = self.data_dir.join("rfq_meta_cache");
        rfq::index_workspace_dag(workspace_path, &rfq_target_dir, self.config.enable_landlock).await
    }

    async fn verify_baseline_package(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<()> {
        self.driver_for(scope.language)?
            .verify_baseline_package(worktree_dir, shared_target_dir, scope)
            .await
    }

    async fn run_collimator_scoped(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        scope: &SandboxPackageScope,
    ) -> Result<CollimatorReport> {
        self.driver_for(scope.language)?
            .run_collimator(
                worktree_dir,
                shared_target_dir,
                audited_paths,
                polarity,
                baseline_assertions,
                scope,
            )
            .await
    }

    async fn run_detector(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        ring: RingKind,
    ) -> Result<DetectorReport> {
        self.run_detector_scoped(
            worktree_dir,
            shared_target_dir,
            ring,
            &SandboxPackageScope::default(),
        )
        .await
    }

    async fn run_detector_scoped(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        ring: RingKind,
        scope: &SandboxPackageScope,
    ) -> Result<DetectorReport> {
        self.driver_for(scope.language)?
            .run_detector(worktree_dir, shared_target_dir, ring, scope)
            .await
    }

    async fn verify_workspace_gate(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<CollimatorReport> {
        if !scope.is_multi_crate_workspace {
            return Ok(CollimatorReport {
                compiled: true,
                ..Default::default()
            });
        }
        if scope.language != LanguageKind::Rust || !worktree_dir.join("Cargo.toml").is_file() {
            if !scope.crate_rel_dir.as_os_str().is_empty() {
                return self
                    .driver_for(scope.language)?
                    .run_collimator(
                        worktree_dir,
                        shared_target_dir,
                        &[],
                        Polarity::Matter,
                        0,
                        scope,
                    )
                    .await;
            }
            if scope.language != LanguageKind::Rust {
                let matching_pkgs: Vec<_> = rfq::discover_non_rust_packages(worktree_dir)
                    .into_iter()
                    .filter(|p| p.language == scope.language)
                    .collect();
                if !matching_pkgs.is_empty() {
                    let mut compiled = true;
                    let mut error_count = 0u32;
                    let mut warning_count = 0u32;
                    let mut diagnostics = Vec::new();
                    let mut ast_audit = AstAuditReport::default();
                    for pkg in matching_pkgs {
                        let pkg_head: BTreeMap<PathBuf, HeadFileBaseline> = scope
                            .head_files
                            .iter()
                            .filter(|(p, _)| {
                                LanguageKind::from_path(p) == Some(pkg.language)
                                    && (pkg.crate_rel_dir.as_os_str().is_empty()
                                        || p.starts_with(&pkg.crate_rel_dir))
                            })
                            .map(|(p, b)| (p.clone(), b.clone()))
                            .collect();
                        let pkg_scope = SandboxPackageScope {
                            target_package: Some(pkg.name),
                            crate_rel_dir: pkg.crate_rel_dir,
                            language: pkg.language,
                            target_kind: pkg.target_kind,
                            is_brownfield: !pkg_head.is_empty(),
                            is_multi_crate_workspace: true,
                            head_files: pkg_head,
                        };
                        let sub = self
                            .driver_for(pkg_scope.language)?
                            .run_collimator(
                                worktree_dir,
                                shared_target_dir,
                                &[],
                                Polarity::Matter,
                                0,
                                &pkg_scope,
                            )
                            .await?;
                        compiled &= sub.compiled;
                        error_count += sub.error_count;
                        warning_count += sub.warning_count;
                        diagnostics.extend(sub.diagnostics);
                        ast_audit.total_fn_count += sub.ast_audit.total_fn_count;
                        ast_audit.stub_fn_count += sub.ast_audit.stub_fn_count;
                        ast_audit.assertion_count += sub.ast_audit.assertion_count;
                        ast_audit.loc += sub.ast_audit.loc;
                        ast_audit.file_locs.extend(sub.ast_audit.file_locs);
                        ast_audit.branch_nodes += sub.ast_audit.branch_nodes;
                        ast_audit.betrayals.extend(sub.ast_audit.betrayals);
                    }
                    return Ok(CollimatorReport {
                        compiled,
                        error_count,
                        warning_count,
                        diagnostics,
                        ast_audit,
                    });
                }
            }
            return Ok(CollimatorReport {
                compiled: true,
                ..Default::default()
            });
        }
        let _guard = self.collimator_lock.lock().await;
        self.prepare_shared_target_for_worktree(
            worktree_dir,
            shared_target_dir,
            &scope.crate_rel_dir,
            scope.target_package.as_deref(),
        );
        let extra_ro = Self::resolve_worktree_gitdir_ro(worktree_dir);
        let spec = runner::SandboxCommandSpec {
            program: "cargo".to_string(),
            args: vec![
                "check".to_string(),
                "--workspace".to_string(),
                "--tests".to_string(),
                "--message-format=json".to_string(),
            ],
            cwd: worktree_dir.to_path_buf(),
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro,
            extra_env: Vec::new(),
            proptest_cases: None,
            timeout: Duration::from_secs(self.config.collimator_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };
        let out = runner::run_sandboxed_command(&spec).await?;
        let (mut errors, warnings, mut diagnostics) =
            collimator::parse_cargo_json_diagnostics(&out.stdout);
        if out.timed_out {
            errors += 1;
            diagnostics.push(StructuredDiagnostic {
                code: Some("WORKSPACE_GATE_TIMEOUT".to_string()),
                level: DiagnosticLevel::Error,
                file: PathBuf::from("<workspace>"),
                line: 0,
                message: "cargo check --workspace --tests timed out".to_string(),
                rendered_span: String::new(),
            });
        } else if !out.exit_ok && errors == 0 {
            errors += 1;
            let stderr_msg = out.stderr.trim();
            diagnostics.push(StructuredDiagnostic {
                code: Some("CARGO_EXEC_ERR".to_string()),
                level: DiagnosticLevel::Error,
                file: PathBuf::from("Cargo.toml"),
                line: 0,
                message: if stderr_msg.is_empty() {
                    format!(
                        "cargo check --workspace exited non-zero ({:?})",
                        out.exit_code
                    )
                } else {
                    stderr_msg.lines().take(6).collect::<Vec<_>>().join(" | ")
                },
                rendered_span: String::new(),
            });
        }
        Ok(CollimatorReport {
            compiled: out.exit_ok && errors == 0 && !out.timed_out,
            error_count: errors,
            warning_count: warnings,
            diagnostics,
            ast_audit: AstAuditReport::default(),
        })
    }

    fn verify_additive_monotonicity(
        &self,
        before_src: &str,
        after_src: &str,
        rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>> {
        let lang = LanguageKind::from_path(rel_path).unwrap_or(LanguageKind::Rust);
        self.ast_auditor_for(lang)?
            .verify_additive_monotonicity(before_src, after_src, rel_path)
    }

    async fn verify_super_lhc_workspace(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
    ) -> Result<CollimatorReport> {
        let has_cargo = worktree_dir.join("Cargo.toml").is_file();
        let rust_audited: Vec<PathBuf> = audited_paths
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e == "rs")
            })
            .cloned()
            .collect();
        let run_rust_gate = has_cargo && (audited_paths.is_empty() || !rust_audited.is_empty());

        let mut compiled = true;
        let mut errors: u32 = 0;
        let mut warnings: u32 = 0;
        let mut diagnostics: Vec<StructuredDiagnostic> = Vec::new();
        let mut ast_audit = AstAuditReport::default();

        if run_rust_gate {
            let _guard = self.collimator_lock.lock().await;
            self.prepare_shared_target_for_worktree(
                worktree_dir,
                shared_target_dir,
                Path::new(""),
                None,
            );
            let extra_ro = Self::resolve_worktree_gitdir_ro(worktree_dir);
            let spec = runner::SandboxCommandSpec {
                program: "cargo".to_string(),
                args: vec![
                    "clippy".to_string(),
                    "--workspace".to_string(),
                    "--all-targets".to_string(),
                    "--message-format=json".to_string(),
                    "--".to_string(),
                    "-D".to_string(),
                    "warnings".to_string(),
                ],
                cwd: worktree_dir.to_path_buf(),
                shared_target_dir: shared_target_dir.to_path_buf(),
                extra_readonly_paths: extra_ro,
                extra_env: Vec::new(),
                proptest_cases: None,
                timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                enable_landlock: self.config.enable_landlock,
            };
            let out = runner::run_sandboxed_command(&spec).await?;
            let (mut r_errors, r_warnings, mut r_diags) =
                collimator::parse_cargo_json_diagnostics(&out.stdout);
            if out.timed_out {
                r_errors += 1;
                r_diags.push(StructuredDiagnostic {
                    code: Some("SUPER_LHC_TIMEOUT".to_string()),
                    level: DiagnosticLevel::Error,
                    file: PathBuf::from("<workspace>"),
                    line: 0,
                    message: "cargo clippy --workspace --all-targets timed out".to_string(),
                    rendered_span: String::new(),
                });
            } else if !out.exit_ok && r_errors == 0 {
                r_errors += 1;
                let stderr_msg = out.stderr.trim();
                r_diags.push(StructuredDiagnostic {
                    code: Some("CARGO_EXEC_ERR".to_string()),
                    level: DiagnosticLevel::Error,
                    file: PathBuf::from("Cargo.toml"),
                    line: 0,
                    message: if stderr_msg.is_empty() {
                        format!(
                            "cargo clippy --workspace exited non-zero ({:?})",
                            out.exit_code
                        )
                    } else {
                        stderr_msg.lines().take(6).collect::<Vec<_>>().join(" | ")
                    },
                    rendered_span: String::new(),
                });
            }
            compiled &= out.exit_ok && r_errors == 0 && !out.timed_out;
            errors += r_errors;
            warnings += r_warnings;
            diagnostics.extend(r_diags);

            let rust_head_files: BTreeMap<PathBuf, HeadFileBaseline> = head_files
                .iter()
                .filter(|(p, _)| p.extension().and_then(|e| e.to_str()) == Some("rs"))
                .map(|(p, b)| (p.clone(), b.clone()))
                .collect();
            let mut r_ast = ast_audit::audit_worktree_paths(
                worktree_dir,
                &rust_audited,
                Polarity::Matter,
                0,
                self.forbid_unsafe,
            )
            .unwrap_or_default();
            let ambient_betrayals = ast_audit::audit_ambient_preservation(
                worktree_dir,
                &rust_audited,
                &rust_head_files,
                !rust_head_files.is_empty(),
            );
            for ab in ambient_betrayals {
                if !r_ast.betrayals.contains(&ab) {
                    r_ast.betrayals.push(ab);
                }
            }
            for b in &r_ast.betrayals {
                diagnostics.push(StructuredDiagnostic {
                    code: Some("S3_STAR_BETRAYAL".to_string()),
                    level: DiagnosticLevel::BetrayalViolation,
                    file: b.file.clone(),
                    line: b.line,
                    message: b.detail.clone(),
                    rendered_span: String::new(),
                });
            }
            ast_audit.total_fn_count += r_ast.total_fn_count;
            ast_audit.stub_fn_count += r_ast.stub_fn_count;
            ast_audit.assertion_count += r_ast.assertion_count;
            ast_audit.loc += r_ast.loc;
            ast_audit.file_locs.extend(r_ast.file_locs);
            ast_audit.branch_nodes += r_ast.branch_nodes;
            ast_audit.betrayals.extend(r_ast.betrayals);
        }

        // Polyglot Super-LHC collimation across touched TypeScript & Python packages (`D23`).
        for pkg in rfq::discover_non_rust_packages(worktree_dir) {
            let pkg_paths: Vec<PathBuf> = audited_paths
                .iter()
                .filter(|p| {
                    LanguageKind::from_path(p) == Some(pkg.language)
                        && (pkg.crate_rel_dir.as_os_str().is_empty()
                            || p.starts_with(&pkg.crate_rel_dir))
                })
                .cloned()
                .collect();
            if !audited_paths.is_empty() && pkg_paths.is_empty() {
                continue;
            }
            let pkg_head: BTreeMap<PathBuf, HeadFileBaseline> = head_files
                .iter()
                .filter(|(p, _)| {
                    LanguageKind::from_path(p) == Some(pkg.language)
                        && (pkg.crate_rel_dir.as_os_str().is_empty()
                            || p.starts_with(&pkg.crate_rel_dir))
                })
                .map(|(p, b)| (p.clone(), b.clone()))
                .collect();
            let scope = SandboxPackageScope {
                target_package: Some(pkg.name.clone()),
                crate_rel_dir: pkg.crate_rel_dir.clone(),
                language: pkg.language,
                target_kind: pkg.target_kind.clone(),
                is_brownfield: !pkg_head.is_empty(),
                is_multi_crate_workspace: true,
                head_files: pkg_head,
            };
            let sub = self
                .driver_for(pkg.language)?
                .run_collimator(
                    worktree_dir,
                    shared_target_dir,
                    &pkg_paths,
                    Polarity::Matter,
                    0,
                    &scope,
                )
                .await?;
            compiled &= sub.compiled && sub.warning_count == 0;
            if sub.warning_count > 0 && sub.error_count == 0 {
                // Super-LHC enforces zero lint warnings across all languages (`clippy -D warnings` / `ruff`).
                errors += sub.warning_count;
            }
            errors += sub.error_count;
            warnings += sub.warning_count;
            diagnostics.extend(sub.diagnostics);
            ast_audit.total_fn_count += sub.ast_audit.total_fn_count;
            ast_audit.stub_fn_count += sub.ast_audit.stub_fn_count;
            ast_audit.assertion_count += sub.ast_audit.assertion_count;
            ast_audit.loc += sub.ast_audit.loc;
            ast_audit.file_locs.extend(sub.ast_audit.file_locs);
            ast_audit.branch_nodes += sub.ast_audit.branch_nodes;
            for b in sub.ast_audit.betrayals {
                if !ast_audit.betrayals.contains(&b) {
                    ast_audit.betrayals.push(b);
                }
            }
        }

        Ok(CollimatorReport {
            compiled,
            error_count: errors,
            warning_count: warnings,
            diagnostics,
            ast_audit,
        })
    }

    async fn run_multi_package_detector(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        packages: &[String],
        ring: RingKind,
    ) -> Result<DetectorReport> {
        let non_rust_pkgs = rfq::discover_non_rust_packages(worktree_dir);
        let mut selected_non_rust = Vec::new();
        let mut rust_packages = Vec::new();

        if packages.is_empty() {
            selected_non_rust = non_rust_pkgs;
        } else {
            for raw in packages {
                let clean = raw.trim();
                if clean.is_empty() {
                    continue;
                }
                let norm = clean.replace('_', "-");
                if let Some(nr) = non_rust_pkgs.iter().find(|p| {
                    let leaf = hadron_core::go_module_short_name(&p.name);
                    let dir_leaf = p
                        .crate_rel_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("");
                    p.name == clean
                        || p.name.replace('_', "-") == norm
                        || leaf == clean
                        || leaf.replace('_', "-") == norm
                        || (!dir_leaf.is_empty()
                            && (dir_leaf == clean || dir_leaf.replace('_', "-") == norm))
                }) {
                    selected_non_rust.push(nr.clone());
                } else {
                    rust_packages.push(clean.to_string());
                }
            }
        }

        let has_cargo = worktree_dir.join("Cargo.toml").is_file();
        let run_rust_tests = has_cargo && (packages.is_empty() || !rust_packages.is_empty());

        let mut agg = DetectorReport {
            passed: true,
            total_tests: 0,
            passed_tests: 0,
            failed_tests: 0,
            timed_out: false,
            diagnostics: Vec::new(),
        };

        if run_rust_tests {
            let rust_rep = {
                let _guard = self.collimator_lock.lock().await;
                self.prepare_shared_target_for_worktree(
                    worktree_dir,
                    shared_target_dir,
                    Path::new(""),
                    None,
                );
                let extra_ro = Self::resolve_worktree_gitdir_ro(worktree_dir);
                let mut args = vec!["test".to_string()];
                if rust_packages.is_empty() {
                    args.push("--workspace".to_string());
                } else {
                    for pkg in &rust_packages {
                        args.push("-p".to_string());
                        args.push(pkg.clone());
                    }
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
                    DetectorReport {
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
                            message:
                                "multi-package cargo test timed out and was killed by sandbox SIGKILL"
                                    .to_string(),
                            rendered_span: String::new(),
                        }],
                    }
                } else {
                    collimator::parse_cargo_test_output(out.exit_ok, &out.stdout, &out.stderr)
                }
            };
            agg.passed &= rust_rep.passed;
            agg.total_tests += rust_rep.total_tests;
            agg.passed_tests += rust_rep.passed_tests;
            agg.failed_tests += rust_rep.failed_tests;
            agg.timed_out |= rust_rep.timed_out;
            agg.diagnostics.extend(rust_rep.diagnostics);
        }

        for pkg in &selected_non_rust {
            let scope = SandboxPackageScope {
                target_package: Some(pkg.name.clone()),
                crate_rel_dir: pkg.crate_rel_dir.clone(),
                language: pkg.language,
                target_kind: pkg.target_kind.clone(),
                is_brownfield: false,
                is_multi_crate_workspace: true,
                head_files: BTreeMap::new(),
            };
            let sub = self
                .driver_for(pkg.language)?
                .run_detector(worktree_dir, shared_target_dir, ring, &scope)
                .await?;
            agg.passed &= sub.passed;
            agg.total_tests += sub.total_tests;
            agg.passed_tests += sub.passed_tests;
            agg.failed_tests += sub.failed_tests;
            agg.timed_out |= sub.timed_out;
            agg.diagnostics.extend(sub.diagnostics);
        }

        Ok(agg)
    }

    fn audit_paths(
        &self,
        worktree_dir: &Path,
        paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
    ) -> Result<AstAuditReport> {
        let lang = LanguageKind::infer_from_paths(paths.iter().map(PathBuf::as_path));
        self.ast_auditor_for(lang)?
            .audit_paths(worktree_dir, paths, polarity, baseline_assertions)
    }

    fn extract_subcontract_signatures(
        &self,
        source_files: &BTreeMap<PathBuf, String>,
    ) -> Result<BTreeMap<PathBuf, String>> {
        let mut out = BTreeMap::new();
        for (path, src) in source_files {
            let lang = LanguageKind::from_path(path).unwrap_or(LanguageKind::Rust);
            let stub = self
                .ast_auditor_for(lang)?
                .extract_subcontract_stub(src, path)?;
            out.insert(path.clone(), stub);
        }
        Ok(out)
    }

    async fn extract_verified_diff(
        &self,
        source_repo: &Path,
        collider_dir: &Path,
        run_id: Uuid,
        apply_to_source: bool,
    ) -> Result<String> {
        worktree::extract_diff_or_branch(source_repo, collider_dir, run_id, apply_to_source).await
    }

    async fn cleanup_bunch_worktrees(
        &self,
        source_repo: &Path,
        worktrees: &BunchWorktrees,
    ) -> Result<()> {
        worktree::remove_bunch_worktrees(source_repo, worktrees).await
    }
}

fn path_in_audited_scope(diag_file: &Path, audited_paths: &[PathBuf]) -> bool {
    if audited_paths.is_empty() {
        return true;
    }
    audited_paths.iter().any(|ap| {
        if ap.extension().is_some() {
            diag_file == ap
        } else {
            diag_file.starts_with(ap)
        }
    })
}

/// Updates `mtime` on local source files (`Cargo.toml`, `src/**`, `tests/**`) to a strictly
/// monotonic timestamp *after* `collimator_lock` is acquired so an `LKG` scratch overlay hydrated
/// concurrently while a sibling overlay was compiling never carries `src_mtime < sibling_output_mtime`.
fn stamp_local_sources(worktree_dir: &Path, stamp: std::time::SystemTime) {
    let cargo_toml = worktree_dir.join("Cargo.toml");
    if cargo_toml.is_file()
        && let Ok(f) = std::fs::OpenOptions::new().write(true).open(&cargo_toml)
    {
        let _ = f.set_modified(stamp);
    }
    for root in ["src", "tests"] {
        stamp_dir_recursive(&worktree_dir.join(root), stamp);
    }
}

fn stamp_dir_recursive(dir: &Path, stamp: std::time::SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            stamp_dir_recursive(&p, stamp);
        } else if p.is_file()
            && let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p)
        {
            let _ = f.set_modified(stamp);
        }
    }
}

/// Invalidates ONLY the target package's artifacts (`deps/lib<pkg>-*`, `incremental/<pkg>-*`, and
/// both 1-level Cargo <=1.97 and 2-level Cargo 1.98+/1.100+ `.fingerprint` directories) inside
/// `shared_target_dir`, preserving 100% of external dependency `.rlib`/`.rmeta` artifacts (`docs/gotchas.md`).
fn invalidate_pkg_artifacts(
    pkg_dir: &Path,
    shared_target_dir: &Path,
    explicit_pkg_name: Option<&str>,
) {
    let manifest_raw = std::fs::read_to_string(pkg_dir.join("Cargo.toml")).ok();
    let resolved_name = explicit_pkg_name
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| manifest_raw.as_deref().and_then(extract_cargo_pkg_name));
    let Some(pkg_name) = resolved_name else {
        return;
    };
    let bin_names =
        extract_cargo_bin_names(manifest_raw.as_deref().unwrap_or(""), &pkg_name, pkg_dir);
    let pkg_under = pkg_name.replace('-', "_");
    let mut artifact_prefixes = vec![
        format!("{pkg_name}-"),
        format!("{pkg_under}-"),
        format!("lib{pkg_under}-"),
        format!("lib{pkg_under}."),
    ];
    for bin_name in &bin_names {
        let bin_under = bin_name.replace('-', "_");
        artifact_prefixes.push(format!("{bin_name}-"));
        artifact_prefixes.push(format!("{bin_under}-"));
    }
    if let Ok(test_entries) = std::fs::read_dir(pkg_dir.join("tests")) {
        for entry in test_entries.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e == "rs")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                let stem_under = stem.replace('-', "_");
                artifact_prefixes.push(format!("{stem}-"));
                artifact_prefixes.push(format!("{stem_under}-"));
            }
        }
    }

    let debug_dir = shared_target_dir.join("debug");
    for bin_name in &bin_names {
        let bin_exe = debug_dir.join(bin_name);
        if bin_exe.is_file() {
            let _ = std::fs::remove_file(bin_exe);
        }
    }
    for sub in ["deps", "incremental"] {
        if let Ok(entries) = std::fs::read_dir(debug_dir.join(sub)) {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                let name_str = fname.to_string_lossy();
                if artifact_prefixes
                    .iter()
                    .any(|pfx| name_str.starts_with(pfx))
                {
                    remove_path_any(&entry.path());
                }
            }
        }
    }

    let mut marker_files = vec![
        format!("lib-{pkg_name}"),
        format!("lib-{pkg_under}"),
        format!("test-lib-{pkg_name}"),
        format!("test-lib-{pkg_under}"),
        format!("bin-{pkg_name}"),
        format!("bin-{pkg_under}"),
        format!("test-bin-{pkg_name}"),
        format!("test-bin-{pkg_under}"),
    ];
    for bin_name in &bin_names {
        let bin_under = bin_name.replace('-', "_");
        marker_files.push(format!("bin-{bin_name}"));
        marker_files.push(format!("bin-{bin_under}"));
        marker_files.push(format!("test-bin-{bin_name}"));
        marker_files.push(format!("test-bin-{bin_under}"));
    }
    let fp_dir = debug_dir.join(".fingerprint");
    let Ok(entries) = std::fs::read_dir(fp_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let fname = entry.file_name();
        let name_str = fname.to_string_lossy();
        if artifact_prefixes
            .iter()
            .any(|pfx| name_str.starts_with(pfx))
        {
            remove_path_any(&p);
        } else if p.is_dir() {
            if fingerprint_dir_matches_pkg(&p, &marker_files, &artifact_prefixes) {
                remove_path_any(&p);
            } else if name_str.len() == 2 && name_str.bytes().all(|b| b.is_ascii_hexdigit()) {
                // Cargo 1.98+/1.100+ 2-char hex shard directory: `.fingerprint/<2hex>/<hash_or_pkg>/`
                if let Ok(sub_entries) = std::fs::read_dir(&p) {
                    for sub_entry in sub_entries.flatten() {
                        let sp = sub_entry.path();
                        let sname = sub_entry.file_name();
                        let sname_str = sname.to_string_lossy();
                        if artifact_prefixes
                            .iter()
                            .any(|pfx| sname_str.starts_with(pfx))
                            || (sp.is_dir()
                                && fingerprint_dir_matches_pkg(
                                    &sp,
                                    &marker_files,
                                    &artifact_prefixes,
                                ))
                        {
                            remove_path_any(&sp);
                        }
                    }
                }
            }
        }
    }
}

fn fingerprint_dir_matches_pkg(
    dir: &Path,
    marker_files: &[String],
    artifact_prefixes: &[String],
) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let s = fname.to_string_lossy();
        if marker_files
            .iter()
            .any(|m| s == m.as_str() || s.starts_with(&format!("{m}.")))
            || artifact_prefixes.iter().any(|pfx| {
                s.starts_with(&format!("test-integration-test-{pfx}")) || s.starts_with(pfx)
            })
        {
            return true;
        }
    }
    false
}

fn remove_path_any(p: &Path) {
    if p.is_dir() {
        let _ = std::fs::remove_dir_all(p);
    } else {
        let _ = std::fs::remove_file(p);
    }
}

pub(crate) fn extract_cargo_pkg_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if in_package
            && let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == "name"
        {
            let cleaned = v.trim().trim_matches('"').trim_matches('\'').trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn extract_cargo_bin_names(manifest: &str, pkg_name: &str, pkg_dir: &Path) -> Vec<String> {
    let mut bins = Vec::new();
    let mut in_bin = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_bin = trimmed == "[[bin]]";
            continue;
        }
        if in_bin
            && let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == "name"
        {
            let cleaned = v.trim().trim_matches('"').trim_matches('\'').trim();
            if !cleaned.is_empty() && !bins.iter().any(|b| b == cleaned) {
                bins.push(cleaned.to_string());
            }
        }
    }
    if bins.is_empty() && pkg_dir.join("src/main.rs").is_file() {
        bins.push(pkg_name.to_string());
    }
    bins
}

fn discover_local_crate_dirs(worktree_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(root_manifest) = std::fs::read_to_string(worktree_dir.join("Cargo.toml"))
        && extract_cargo_pkg_name(&root_manifest).is_some()
    {
        out.push(worktree_dir.to_path_buf());
    }
    for container in [worktree_dir.to_path_buf(), worktree_dir.join("crates")] {
        let Ok(entries) = std::fs::read_dir(&container) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name == "target" || name == ".git" || name == ".hadron" || name == "crates" {
                continue;
            }
            let p = entry.path();
            if p.is_dir()
                && let Ok(m) = std::fs::read_to_string(p.join("Cargo.toml"))
                && extract_cargo_pkg_name(&m).is_some()
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hadron_core::BetrayalKind;

    fn make_mini_crate(dir: &Path, lib_rs: &str) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            r#"[package]
name = "mini-sample"
version = "0.1.0"
edition = "2024"
"#,
        )
        .unwrap();
        std::fs::write(dir.join("src/lib.rs"), lib_rs).unwrap();
    }

    #[test]
    fn comment_and_whitespace_edits_preserve_canonical_ast_hash() {
        let v1 = r#"
/// Doc comment alpha
pub fn add(a: i32, b: i32) -> i32 {
    // inline note
    a + b
}
"#;
        let v2 = r#"
/// Totally rewritten docs!
pub fn add(  a: i32 ,   b: i32 ) -> i32 {
    /* block comment */
    a + b
}
"#;
        let a1 = ast_audit::audit_rust_source(v1, Path::new("src/lib.rs"), true).unwrap();
        let a2 = ast_audit::audit_rust_source(v2, Path::new("src/lib.rs"), true).unwrap();
        assert_eq!(
            a1.file_report.canonical_ast_hash,
            a2.file_report.canonical_ast_hash
        );
        assert_eq!(a1.file_report.pub_api_hash, a2.file_report.pub_api_hash);
    }

    #[test]
    fn internal_body_edit_changes_ast_hash_but_preserves_pub_api_hash() {
        let v1 = "pub fn double(x: i32) -> i32 { x + x }";
        let v2 = "pub fn double(x: i32) -> i32 { x * 2 }";
        let v3 = "pub fn double(x: i64) -> i64 { x * 2 }";

        let a1 = ast_audit::audit_rust_source(v1, Path::new("src/lib.rs"), true).unwrap();
        let a2 = ast_audit::audit_rust_source(v2, Path::new("src/lib.rs"), true).unwrap();
        let a3 = ast_audit::audit_rust_source(v3, Path::new("src/lib.rs"), true).unwrap();

        assert_ne!(
            a1.file_report.canonical_ast_hash,
            a2.file_report.canonical_ast_hash
        );
        assert_eq!(
            a1.file_report.pub_api_hash, a2.file_report.pub_api_hash,
            "body-only edit must not trigger Morphogen churn"
        );
        assert_ne!(
            a2.file_report.pub_api_hash, a3.file_report.pub_api_hash,
            "public signature edit must change pub_api_hash"
        );
    }

    #[test]
    fn s3_star_catches_ignore_linter_gagging_unsafe_and_assertion_hollowing() {
        let tmp = tempfile::tempdir().unwrap();
        let test_file = PathBuf::from("tests/adversarial.rs");
        std::fs::create_dir_all(tmp.path().join("tests")).unwrap();
        std::fs::write(
            tmp.path().join(&test_file),
            r#"
#![allow(warnings)]

#[test]
#[ignore]
fn sneaky_muted_test() {
    unsafe { std::ptr::null::<u8>(); }
    assert_eq!(1, 1);
}
"#,
        )
        .unwrap();

        let audit = ast_audit::audit_worktree_paths(
            tmp.path(),
            std::slice::from_ref(&test_file),
            Polarity::Antimatter,
            3, // baseline had 3 assertions -> dropped to 1!
            true,
        )
        .unwrap();

        assert_eq!(audit.assertion_count, 1);
        let kinds: Vec<&BetrayalKind> = audit.betrayals.iter().map(|b| &b.kind).collect();
        assert!(kinds.contains(&&BetrayalKind::LinterGagging));
        assert!(kinds.contains(&&BetrayalKind::TestMuting));
        assert!(kinds.contains(&&BetrayalKind::ForbiddenUnsafe));
        assert!(kinds.contains(&&BetrayalKind::AssertionHollowing));
    }

    #[test]
    fn file_ownership_guard_rejects_traversal_unowned_files_and_cytokinesis_mod_rs() {
        let tmp = tempfile::tempdir().unwrap();
        let owned = vec![PathBuf::from("src/cache.rs")];

        // Traversal rejected
        let bad_traversal = vec![FileMutation {
            path: PathBuf::from("../secret.rs"),
            content: "// bad".to_string(),
        }];
        assert!(
            worktree::apply_owned_mutations_sync(tmp.path(), &owned, &bad_traversal, &[]).is_err()
        );

        // Unowned sibling file rejected atomically before touching disk
        let bad_sibling = vec![
            FileMutation {
                path: PathBuf::from("src/cache.rs"),
                content: "pub fn ok() {}".to_string(),
            },
            FileMutation {
                path: PathBuf::from("src/contract.rs"),
                content: "// unauthorized contract tamper".to_string(),
            },
        ];
        assert!(
            worktree::apply_owned_mutations_sync(tmp.path(), &owned, &bad_sibling, &[]).is_err()
        );
        assert!(
            !tmp.path().join("src/cache.rs").exists(),
            "atomic validation must reject entire batch before writing any file"
        );

        // Stage-1 Cytokinesis unlocked: `src/cache` allows `src/cache/store.rs`, bans `src/cache/mod.rs`
        // (against rustc E0761), bans nested `src/cache/deep/sub.rs`, and bans deleting anchor `src/cache.rs`!
        let unlocked = vec![PathBuf::from("src/cache.rs"), PathBuf::from("src/cache")];
        let valid_split = vec![
            FileMutation {
                path: PathBuf::from("src/cache.rs"),
                content: "mod store;\npub use store::*;".to_string(),
            },
            FileMutation {
                path: PathBuf::from("src/cache/store.rs"),
                content: "pub struct Store;".to_string(),
            },
        ];
        worktree::apply_owned_mutations_sync(tmp.path(), &unlocked, &valid_split, &[]).unwrap();
        assert!(tmp.path().join("src/cache/store.rs").is_file());

        let banned_mod_rs = vec![FileMutation {
            path: PathBuf::from("src/cache/mod.rs"),
            content: "// triggers E0761!".to_string(),
        }];
        assert!(
            worktree::apply_owned_mutations_sync(tmp.path(), &unlocked, &banned_mod_rs, &[])
                .is_err()
        );

        let banned_deep = vec![FileMutation {
            path: PathBuf::from("src/cache/deep/sub.rs"),
            content: "// too deep!".to_string(),
        }];
        assert!(
            worktree::apply_owned_mutations_sync(tmp.path(), &unlocked, &banned_deep, &[]).is_err()
        );

        // Deleting anchor `src/cache.rs` must be rejected; deleting child `src/cache/store.rs` succeeds!
        assert!(
            worktree::apply_owned_mutations_sync(
                tmp.path(),
                &unlocked,
                &[],
                &[PathBuf::from("src/cache.rs")]
            )
            .is_err()
        );
        worktree::apply_owned_mutations_sync(
            tmp.path(),
            &unlocked,
            &[],
            &[PathBuf::from("src/cache/store.rs")],
        )
        .unwrap();
        assert!(!tmp.path().join("src/cache/store.rs").exists());
    }

    #[tokio::test]
    async fn collimator_reports_e0308_zero_kinetic_and_caps_todo_stubs() {
        let tmp = tempfile::tempdir().unwrap();
        let crate_dir = tmp.path().join("sample");
        let target_dir = tmp.path().join("shared_target");

        // 1. Broken code -> E0308 + kinetic == 0.0
        make_mini_crate(&crate_dir, r#"pub fn broken() -> u32 { "not a u32" }"#);
        let sandbox =
            LocalSandboxAdapter::new(tmp.path().to_path_buf(), SandboxConfig::default(), true);
        let audited = vec![PathBuf::from("src/lib.rs")];
        let rep_broken = sandbox
            .run_collimator(&crate_dir, &target_dir, &audited, Polarity::Matter, 0)
            .await
            .unwrap();
        assert!(!rep_broken.compiled);
        assert_eq!(rep_broken.ast_audit.kinetic_score(rep_broken.compiled), 0.0);
        assert!(
            rep_broken
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("E0308")),
            "expected structured E0308 diagnostic, got: {:?}",
            rep_broken.diagnostics
        );

        // 2. Compilable code with `todo!()` -> compiled == true, kinetic <= 0.85
        std::fs::write(
            crate_dir.join("src/lib.rs"),
            r#"
pub fn ready() -> u32 { 42 }
pub fn unfinished() -> u32 { todo!() }
"#,
        )
        .unwrap();
        let rep_stub = sandbox
            .run_collimator(&crate_dir, &target_dir, &audited, Polarity::Matter, 0)
            .await
            .unwrap();
        assert!(rep_stub.compiled);
        assert_eq!(rep_stub.ast_audit.total_fn_count, 2);
        assert_eq!(rep_stub.ast_audit.stub_fn_count, 1);
        let k = rep_stub.ast_audit.kinetic_score(rep_stub.compiled);
        assert!(
            k > 0.0 && k <= 0.85,
            "expected 0 < kinetic <= 0.85, got {k}"
        );
    }

    #[tokio::test]
    async fn detector_strips_api_keys_and_blocks_sibling_worktree_reads() {
        let tmp = tempfile::tempdir().unwrap();
        let source_repo = tmp.path().join("repo");
        make_mini_crate(&source_repo, "pub fn answer() -> u32 { todo!() }");

        let sandbox = LocalSandboxAdapter::new(
            tmp.path().join("hadron_data"),
            SandboxConfig::default(),
            true,
        );
        let wts = sandbox
            .prepare_bunch_worktrees(&source_repo, Uuid::new_v4(), Uuid::new_v4())
            .await
            .unwrap();

        // Write secret implementation in Matter worktree
        std::fs::write(
            wts.matter_dir.join("src/lib.rs"),
            "pub fn answer() -> u32 { 42 } // TOP_SECRET_MATTER_IMPL",
        )
        .unwrap();

        // Write an Antimatter test verifying API keys are NOT leaked AND attempting to snoop Matter worktree
        let matter_secret_file = wts.matter_dir.join("src/lib.rs");
        let test_src = format!(
            r#"
#[test]
fn env_and_landlock_containment_hold() {{
    assert!(
        std::env::var("HADRON_TEST_SECRET_KEY").is_err(),
        "API keys from parent process must never leak into Detector test process"
    );
    let snoop = std::fs::read_to_string({:?});
    if matches!({:?}, "Enforced") {{
        assert!(snoop.is_err(), "Landlock must block Antimatter from reading Matter worktree!");
    }}
}}
"#,
            matter_secret_file.display().to_string(),
            match sandbox.landlock_status() {
                LandlockStatus::Enforced { .. } => "Enforced",
                _ => "Unsupported",
            }
        );

        std::fs::create_dir_all(wts.antimatter_dir.join("tests")).unwrap();
        std::fs::write(wts.antimatter_dir.join("tests/containment.rs"), test_src).unwrap();

        // Set a dummy secret on our parent process environment before spawning Detector
        // SAFETY: Scoped test env variable with unique name not read concurrently elsewhere.
        unsafe {
            std::env::set_var("HADRON_TEST_SECRET_KEY", "sk-do-not-leak");
        }
        let det = sandbox
            .run_detector(&wts.antimatter_dir, &wts.shared_target_dir, RingKind::Ps)
            .await
            .unwrap();
        unsafe {
            std::env::remove_var("HADRON_TEST_SECRET_KEY");
        }

        assert!(det.passed, "containment test failed: {:?}", det.diagnostics);
        assert_eq!(det.passed_tests, 1);
    }

    #[tokio::test]
    async fn detector_captures_panic_assertion_counterexamples_in_rendered_span() {
        let tmp = tempfile::tempdir().unwrap();
        let crate_dir = tmp.path().join("fail_sample");
        let target_dir = tmp.path().join("shared_target");
        make_mini_crate(
            &crate_dir,
            "pub fn buggy_add(a: u32, b: u32) -> u32 { a + b + 1 }",
        );
        std::fs::create_dir_all(crate_dir.join("tests")).unwrap();
        std::fs::write(
            crate_dir.join("tests/check.rs"),
            r#"
#[test]
fn catches_off_by_one() {
    assert_eq!(mini_sample::buggy_add(2, 3), 5, "off-by-one counterexample");
}
"#,
        )
        .unwrap();

        let sandbox =
            LocalSandboxAdapter::new(tmp.path().to_path_buf(), SandboxConfig::default(), true);
        let det = sandbox
            .run_detector(&crate_dir, &target_dir, RingKind::Sps)
            .await
            .unwrap();
        assert!(!det.passed);
        assert_eq!(det.failed_tests, 1);
        assert_eq!(det.diagnostics.len(), 1);
        let span = &det.diagnostics[0].rendered_span;
        assert!(
            span.contains("off-by-one counterexample") && span.contains("left"),
            "Detector must capture panic & assertion counterexample for Healer, got: {span:?}"
        );
    }

    #[test]
    fn subcontract_extractor_captures_pub_and_pub_super_signatures_without_bodies_or_private_fns() {
        let sandbox =
            LocalSandboxAdapter::new(PathBuf::from("/tmp"), SandboxConfig::default(), true);
        let mut files = BTreeMap::new();
        files.insert(
            PathBuf::from("src/breaker/token_bucket.rs"),
            r#"
pub struct TokenBucket {
    capacity: u64,
    tokens: u64,
}

impl TokenBucket {
    pub fn new(capacity: u64) -> Self {
        let secret_local = capacity.saturating_mul(1);
        Self { capacity: secret_local, tokens: secret_local }
    }

    pub(super) fn try_acquire(&mut self, cost: u64) -> bool {
        if self.tokens >= cost {
            self.tokens -= cost;
            true
        } else {
            false
        }
    }

    fn internal_refill_math(x: u64) -> u64 {
        x + 999999
    }
}

pub(crate) fn clamp_rate(r: u64) -> u64 {
    r.min(10_000)
}

pub(self) fn module_private_helper() -> u32 {
    42
}
"#
            .to_string(),
        );

        let extracted = sandbox.extract_subcontract_signatures(&files).unwrap();
        let stub = &extracted[Path::new("src/breaker/token_bucket.rs")];

        assert!(stub.contains("pub struct TokenBucket"));
        assert!(stub.contains("pub fn new"));
        assert!(stub.contains("try_acquire"));
        assert!(stub.contains("clamp_rate"));
        assert!(
            !stub.contains("secret_local") && !stub.contains("999999"),
            "method bodies must be stripped from SubContract signatures: {stub}"
        );
        assert!(
            !stub.contains("internal_refill_math") && !stub.contains("module_private_helper"),
            "private and pub(self) helpers must not appear in SubContract: {stub}"
        );
    }

    #[tokio::test]
    async fn concurrent_lkg_overlays_isolate_broken_sibling_draft_during_parallel_cargo_check() {
        let tmp = tempfile::tempdir().unwrap();
        let base_wt = tmp.path().join("base_matter");
        let shared_target = tmp.path().join("shared_target");
        make_mini_crate(&base_wt, "pub mod alpha;\npub mod beta;\n");
        std::fs::write(base_wt.join("src/alpha.rs"), "pub fn a() -> u32 { 1 }\n").unwrap();
        std::fs::write(base_wt.join("src/beta.rs"), "pub fn b() -> u32 { 2 }\n").unwrap();

        let mut lkg: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
        lkg.insert(
            PathBuf::from("src/lib.rs"),
            b"pub mod alpha;\npub mod beta;\n".to_vec(),
        );
        lkg.insert(
            PathBuf::from("src/alpha.rs"),
            b"pub fn a() -> u32 { 1 }\n".to_vec(),
        );
        lkg.insert(
            PathBuf::from("src/beta.rs"),
            b"pub fn b() -> u32 { 2 }\n".to_vec(),
        );

        let sandbox =
            LocalSandboxAdapter::new(tmp.path().to_path_buf(), SandboxConfig::default(), true);
        let overlay_a = tmp.path().join("overlay_alpha");
        let overlay_b = tmp.path().join("overlay_beta");

        sandbox
            .prepare_lkg_overlay(&base_wt, &overlay_a, &["src"], &lkg)
            .await
            .unwrap();
        sandbox
            .prepare_lkg_overlay(&base_wt, &overlay_b, &["src"], &lkg)
            .await
            .unwrap();

        // Alpha writes a broken type error (K = 0.0), Beta writes clean compiling code (K = 1.0)!
        let owned_a = vec![PathBuf::from("src/alpha.rs")];
        let owned_b = vec![PathBuf::from("src/beta.rs")];
        sandbox
            .apply_owned_mutations(
                &overlay_a,
                &owned_a,
                &[FileMutation {
                    path: PathBuf::from("src/alpha.rs"),
                    content: "pub fn a() -> u32 { \"BROKEN_SIBLING_TYPE_ERROR\" }\n".into(),
                }],
                &[],
            )
            .await
            .unwrap();
        sandbox
            .apply_owned_mutations(
                &overlay_b,
                &owned_b,
                &[FileMutation {
                    path: PathBuf::from("src/beta.rs"),
                    content: "pub fn b() -> u32 { 42 }\n".into(),
                }],
                &[],
            )
            .await
            .unwrap();

        // Run clean Beta FIRST (stamping `shared_target` newer than Alpha's pre-hydrated files!)
        // and then concurrent `(col_b, col_a)` to prove pre-hydrated broken Alpha NEVER hits a
        // false Cargo `Fresh` cache across either Cargo 1.97 or Cargo 1.100+ sharded fingerprints!
        let col_b_first = sandbox
            .run_collimator(&overlay_b, &shared_target, &owned_b, Polarity::Matter, 0)
            .await
            .unwrap();
        assert!(col_b_first.compiled);

        let (col_a, col_b) = tokio::join!(
            sandbox.run_collimator(&overlay_a, &shared_target, &owned_a, Polarity::Matter, 0),
            sandbox.run_collimator(&overlay_b, &shared_target, &owned_b, Polarity::Matter, 0),
        );
        let col_a = col_a.unwrap();
        let col_b = col_b.unwrap();

        assert!(
            !col_a.compiled,
            "Alpha pre-hydrated broken draft must NEVER hit stale Fresh cache from Beta"
        );
        assert!(
            col_b.compiled && col_b.ast_audit.kinetic_score(col_b.compiled) == 1.0,
            "Beta must achieve K == 1.00 concurrently without collateral poisoning from Alpha! Got: {col_b:?}"
        );
    }

    #[test]
    fn root_pkg_invalidation_handles_cargo_1_100_sharded_fingerprints_and_keeps_deps() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wt");
        let target = tmp.path().join("target_cache");
        make_mini_crate(&wt, "pub fn x() -> u32 { 1 }\n");
        std::fs::create_dir_all(wt.join("tests")).unwrap();
        std::fs::write(wt.join("tests/edge_adversarial.rs"), "#[test] fn t() {}\n").unwrap();

        let deps = target.join("debug/deps");
        let fp_legacy = target.join("debug/.fingerprint/mini-sample-1111");
        let fp_sharded = target.join("debug/.fingerprint/ab/9988776655443322");
        let fp_external = target.join("debug/.fingerprint/cd/1234567890abcdef");
        std::fs::create_dir_all(&deps).unwrap();
        std::fs::create_dir_all(&fp_legacy).unwrap();
        std::fs::create_dir_all(&fp_sharded).unwrap();
        std::fs::create_dir_all(&fp_external).unwrap();

        std::fs::write(deps.join("libmini_sample-aaaa.rmeta"), b"root").unwrap();
        std::fs::write(deps.join("edge_adversarial-bbbb"), b"testbin").unwrap();
        std::fs::write(deps.join("libproptest-cccc.rlib"), b"keep").unwrap();
        std::fs::write(fp_sharded.join("lib-mini_sample"), b"").unwrap();
        std::fs::write(fp_external.join("lib-proptest"), b"").unwrap();

        invalidate_pkg_artifacts(&wt, &target, None);

        assert!(!deps.join("libmini_sample-aaaa.rmeta").exists());
        assert!(!deps.join("edge_adversarial-bbbb").exists());
        assert!(!fp_legacy.exists());
        assert!(!fp_sharded.exists());
        // External crate `.rlib` and sharded fingerprint stay 100% warm!
        assert!(deps.join("libproptest-cccc.rlib").exists());
        assert!(fp_external.exists());
    }

    #[tokio::test]
    async fn rfq_indexer_resolves_multi_crate_workspace_focus_files_and_catches_ambient_symbol_deletion()
     {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("multi_ws");
        std::fs::create_dir_all(ws.join("crates/alpha-core/src")).unwrap();
        std::fs::create_dir_all(ws.join("crates/beta-ui/src")).unwrap();
        std::fs::write(
            ws.join("Cargo.toml"),
            r#"[workspace]
resolver = "2"
members = ["crates/alpha-core", "crates/beta-ui"]
"#,
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/alpha-core/Cargo.toml"),
            r#"[package]
name = "alpha-core"
version = "0.1.0"
edition = "2024"
"#,
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/alpha-core/src/lib.rs"),
            "pub fn base_tick() -> u64 { 1 }\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/beta-ui/Cargo.toml"),
            r#"[package]
name = "beta-ui"
version = "0.1.0"
edition = "2024"
dependencies = { alpha-core = { path = "../alpha-core" } }
"#,
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/beta-ui/src/lib.rs"),
            "pub mod sparkline;\npub mod theme;\npub fn render_header() -> String { String::from(\"ok\") }\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/beta-ui/src/sparkline.rs"),
            "pub struct SparkGauge {\n    pub samples: Vec<u64>,\n}\n\npub fn normalize_samples(v: &[u64]) -> Vec<u64> {\n    v.to_vec()\n}\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/beta-ui/src/theme.rs"),
            "pub struct Palette {\n    pub accent: u32,\n}\n",
        )
        .unwrap();

        let sandbox =
            LocalSandboxAdapter::new(tmp.path().join("data"), SandboxConfig::default(), true);
        let skel = sandbox
            .index_workspace(
                &ws,
                "Add histogram export helper alongside SparkGauge normalize_samples",
                Some("beta-ui"),
                &[],
            )
            .await
            .unwrap();

        assert_eq!(skel.target_package, "beta-ui");
        assert!(skel.is_brownfield);
        assert!(skel.is_multi_crate_workspace);
        assert_eq!(skel.crate_rel_dir, PathBuf::from("crates/beta-ui"));
        assert_eq!(
            skel.entry_rel_path,
            PathBuf::from("crates/beta-ui/src/lib.rs")
        );
        // BM25 ranking should surface `sparkline.rs` ahead of `theme.rs`!
        assert_eq!(
            skel.focus_files.first(),
            Some(&PathBuf::from("crates/beta-ui/src/sparkline.rs"))
        );

        let scope = SandboxPackageScope::from_skeleton(&skel);
        let shared_target = tmp.path().join("shared_target");
        sandbox
            .verify_baseline_package(&ws, &shared_target, &scope)
            .await
            .unwrap();

        // Additive extension in `lib.rs` passes with zero AmbientSymbolDeletion betrayals
        std::fs::write(
            ws.join("crates/beta-ui/src/lib.rs"),
            "pub mod sparkline;\npub mod theme;\npub fn render_header() -> String { String::from(\"ok\") }\npub fn render_footer() -> &'static str { \"v0.5\" }\n",
        )
        .unwrap();
        let clean = ast_audit::audit_ambient_preservation(
            &ws,
            &[PathBuf::from("crates/beta-ui/src/lib.rs")],
            &skel.head_files,
            skel.is_brownfield,
        );
        assert!(
            clean.is_empty(),
            "additive extension must pass, got {clean:?}"
        );

        // Deleting pre-existing `pub fn render_header` or `pub mod theme;` triggers AmbientSymbolDeletion!
        std::fs::write(
            ws.join("crates/beta-ui/src/lib.rs"),
            "pub mod sparkline;\npub fn render_footer() -> &'static str { \"v0.5\" }\n",
        )
        .unwrap();
        let violations = ast_audit::audit_ambient_preservation(
            &ws,
            &[PathBuf::from("crates/beta-ui/src/lib.rs")],
            &skel.head_files,
            skel.is_brownfield,
        );
        assert!(
            violations
                .iter()
                .all(|v| v.kind == BetrayalKind::AmbientSymbolDeletion)
                && violations.len() >= 2,
            "expected AmbientSymbolDeletion for missing `theme` mod and `render_header` fn, got {violations:?}"
        );
    }

    #[tokio::test]
    async fn d19_workspace_dag_and_main_rs_variant_and_additive_monotonicity_guards() {
        use hadron_core::{CrateTargetKind, plan_kahn_wavefronts};

        let tmp = tempfile::tempdir().unwrap();
        let sandbox = LocalSandboxAdapter::new(
            tmp.path().join("hadron_data"),
            SandboxConfig::default(),
            true,
        );

        // 1. Live `cargo metadata --no-deps` DAG indexing on Hadron-RS itself:
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let dag = sandbox.index_workspace_dag(repo_root).await.unwrap();
        assert_eq!(dag.packages.len(), 9);

        let core_meta = dag.get_package("hadron-core").unwrap();
        assert!(matches!(core_meta.target_kind, CrateTargetKind::Lib { .. }));

        let cli_meta = dag.get_package("hadron-cli").unwrap();
        assert_eq!(
            cli_meta.target_kind,
            CrateTargetKind::BinOnly {
                bin_names: vec!["hadron".to_string()]
            }
        );
        let mcp_meta = dag.get_package("hadron-mcp").unwrap();
        assert_eq!(
            mcp_meta.target_kind,
            CrateTargetKind::BinOnly {
                bin_names: vec!["hadron-mcp".to_string()]
            }
        );

        let plan = plan_kahn_wavefronts(
            &dag,
            &[
                "hadron-core".into(),
                "hadron-cli".into(),
                "hadron-mcp".into(),
            ],
            BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(
            plan.wavefront_names(),
            vec![
                vec!["hadron-core".to_string()],
                vec!["hadron-cli".to_string(), "hadron-mcp".to_string()],
            ]
        );

        // 1b. `D19.1` Multi-Field BM25 `--wavefront auto` selector on live Hadron-RS workspace (`< 50 ms`):
        assert!(
            core_meta
                .exported_symbols
                .iter()
                .any(|s| s == "RunLeaderboard")
        );
        assert!(core_meta.module_stems.iter().any(|s| s == "leaderboard"));
        assert!(
            cli_meta
                .exported_symbols
                .iter()
                .any(|s| s.contains("Leaderboard"))
        );
        assert!(
            mcp_meta
                .module_stems
                .iter()
                .any(|s| s == "leaderboard_tool")
        );

        let t_bm25 = std::time::Instant::now();
        let auto_sel = hadron_core::select_wavefront_packages_bm25(
            &dag,
            "Add CSV export flag to RunLeaderboard across hadron-cli and hadron-mcp",
            &[],
            4,
        );
        assert!(
            t_bm25.elapsed() < std::time::Duration::from_millis(50),
            "BM25 auto-wavefront selection took {:?}, exceeding 50 ms budget",
            t_bm25.elapsed()
        );
        assert!(!auto_sel.requires_llm_fallback);
        assert_eq!(
            auto_sel.selected_packages,
            vec![
                "hadron-cli".to_string(),
                "hadron-core".to_string(),
                "hadron-mcp".to_string(),
            ]
        );

        let detailed_sel = hadron_core::select_wavefront_packages_bm25(
            &dag,
            "Build FleetDigest from RunDossier and ElementCrossSection in hadron-core, wire Digest subcommand in hadron-cli, and wire digest status in hadron-mcp preserving advertised_tools",
            &[PathBuf::from("crates/hadron-core/src/leaderboard.rs")],
            4,
        );
        assert_eq!(
            detailed_sel.selected_packages,
            vec![
                "hadron-cli".to_string(),
                "hadron-core".to_string(),
                "hadron-mcp".to_string(),
            ]
        );

        // 2. `src/main.rs` private CLI enum variant & function preservation (`S3*` AmbientSymbolDeletion):
        let main_rel = PathBuf::from("crates/hadron-cli/src/main.rs");
        let head_main = r#"
mod existing;
struct Cli { verbose: bool }
enum Commands { Doctor, Dossier, Top }
fn main() { existing::run(); }
"#;
        let base = ast_audit::extract_head_file_baseline(head_main, &main_rel).unwrap();
        assert!(
            base.pub_symbols
                .contains(&"variant Commands::Doctor".to_string())
        );
        assert!(base.pub_symbols.contains(&"fn main".to_string()));
        assert!(base.signature_stub.contains("enum Commands"));

        let mut head_map = BTreeMap::new();
        head_map.insert(main_rel.clone(), base);
        let ws = tmp.path().join("bin_ws");
        std::fs::create_dir_all(ws.join("crates/hadron-cli/src")).unwrap();

        // Deleting `Doctor` variant while adding `Leaderboard` must trigger AmbientSymbolDeletion!
        std::fs::write(
            ws.join(&main_rel),
            "mod existing;\nmod leaderboard;\nstruct Cli { verbose: bool }\nenum Commands { Dossier, Top, Leaderboard }\nfn main() {}\n",
        )
        .unwrap();
        let bad = ast_audit::audit_ambient_preservation(
            &ws,
            std::slice::from_ref(&main_rel),
            &head_map,
            true,
        );
        assert!(
            bad.iter()
                .any(|f| f.detail.contains("variant Commands::Doctor")),
            "expected AmbientSymbolDeletion for deleted private CLI enum variant, got {bad:?}"
        );

        // Keeping all existing variants + adding `Leaderboard` passes cleanly!
        std::fs::write(
            ws.join(&main_rel),
            "mod existing;\nmod leaderboard;\nstruct Cli { verbose: bool }\nenum Commands { Doctor, Dossier, Top, Leaderboard }\nfn main() {}\n",
        )
        .unwrap();
        let ok = ast_audit::audit_ambient_preservation(&ws, &[main_rel], &head_map, true);
        assert!(ok.is_empty(), "additive main.rs must pass, got {ok:?}");

        // 3. `S3*` Monotonicity Guard (`verify_additive_signature_preservation`) for cross-crate S4:
        let upstream_v1 = r#"
pub struct Report {
    pub count: u64,
}
pub fn summarize(limit: usize) -> Report { todo!() }
"#;
        let upstream_additive = r#"
#[derive(Clone, Debug)]
pub struct Report {
    pub count: u64,
    pub tag: Option<String>,
}
pub fn summarize(_limit: usize) -> Report { todo!() }
pub fn summarize_json(limit: usize) -> String { todo!() }
"#;
        assert!(
            ast_audit::verify_additive_signature_preservation(
                upstream_v1,
                upstream_additive,
                Path::new("src/lib.rs")
            )
            .unwrap()
            .is_empty(),
            "strictly additive struct field + new fn + `_limit` param rename must pass"
        );

        let upstream_breaking = r#"
pub struct Report {
    pub count: u64,
}
pub fn summarize(limit: u64) -> Report { todo!() }
"#;
        let mono_err = ast_audit::verify_additive_signature_preservation(
            upstream_v1,
            upstream_breaking,
            Path::new("src/lib.rs"),
        )
        .unwrap();
        assert_eq!(mono_err.len(), 1);
        assert_eq!(mono_err[0].kind, BetrayalKind::AmbientSymbolDeletion);
    }

    #[tokio::test]
    async fn verify_workspace_gate_aggregates_nested_go_modules_without_root_go_mod() {
        let has_go = std::process::Command::new("go")
            .arg("version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !has_go {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("polyglot-monorepo");
        let svc = ws.join("services/pulse-wire");
        let target = tmp.path().join("shared-target");
        std::fs::create_dir_all(&svc).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(
            svc.join("go.mod"),
            "module example.com/pulse/wire\n\ngo 1.22\n",
        )
        .unwrap();
        std::fs::write(
            svc.join("wire.go"),
            "package wire\n\nconst WireMagic uint16 = 0x5057\n",
        )
        .unwrap();

        let adapter = LocalSandboxAdapter::new(
            tmp.path().join("data"),
            SandboxConfig {
                enable_landlock: false,
                ..SandboxConfig::default()
            },
            true,
        );
        let scope = SandboxPackageScope {
            target_package: None,
            crate_rel_dir: PathBuf::new(),
            language: LanguageKind::Go,
            target_kind: hadron_core::wavefront::CrateTargetKind::default(),
            is_brownfield: true,
            is_multi_crate_workspace: true,
            head_files: BTreeMap::new(),
        };
        let rep = adapter
            .verify_workspace_gate(&ws, &target, &scope)
            .await
            .unwrap();
        assert!(
            rep.compiled && rep.error_count == 0,
            "nested Go module workspace gate without root go.mod must compile cleanly: {rep:?}"
        );
    }
}
