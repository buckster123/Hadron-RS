//! Pure-Rust Go `ToolchainDriver` (`D23.1`, `v1.3-rc`, Zero C Linking).
//!
//! Combines [`GoAstAuditor`] (`crates/hadron-sandbox/src/go_ast.rs`) with `Landlock`-contained,
//! `Command::env_clear()`-sanitized `CGO_ENABLED=0` `go build ./...` + `go vet ./...` collimation
//! and `go test -json -count=1 ./...` (`test2json` NDJSON) collision detection.

use crate::driver::{LanguageAstAuditor, RustToolchainDriver, ToolchainDriver};
use crate::go_ast::{GoAstAuditor, expand_audited_go_paths};
use crate::{path_in_audited_scope, runner};
use async_trait::async_trait;
use hadron_core::config::SandboxConfig;
use hadron_core::{
    CollimatorReport, DetectorReport, DiagnosticLevel, HadronError, LanguageDoctorRow,
    LanguageKind, Polarity, Result, RingKind, SandboxPackageScope, StructuredDiagnostic,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Mutex;

/// Discovers `(GOROOT, GOMODCACHE)` once per process so `Landlock` mounts Go's stdlib and module
/// cache read-only inside `Command::env_clear()` sandboxes (`D7` / `D23.1`).
fn cached_go_env_roots() -> &'static (Option<PathBuf>, Option<PathBuf>) {
    static GO_ROOTS: OnceLock<(Option<PathBuf>, Option<PathBuf>)> = OnceLock::new();
    GO_ROOTS.get_or_init(|| {
        let query = |var: &str| -> Option<PathBuf> {
            let out = std::process::Command::new("go")
                .args(["env", var])
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (!s.is_empty()).then(|| PathBuf::from(s))
        };
        (query("GOROOT"), query("GOMODCACHE"))
    })
}

/// Probes once per process whether `CGO_ENABLED=1 go test -race` is supported by the host Go + C
/// toolchain (`MSG-070` Guard 4 — deterministic Go data-race detection in `run_detector`).
fn host_supports_go_race() -> bool {
    static GO_RACE_OK: OnceLock<bool> = OnceLock::new();
    *GO_RACE_OK.get_or_init(|| {
        let Ok(tmp) = tempfile::tempdir() else {
            return false;
        };
        if std::fs::write(
            tmp.path().join("go.mod"),
            "module example.com/raceprobe\ngo 1.22\n",
        )
        .is_err()
        {
            return false;
        }
        if std::fs::write(
            tmp.path().join("probe_test.go"),
            "package raceprobe_test\nimport \"testing\"\nfunc TestRaceProbe(t *testing.T) {}\n",
        )
        .is_err()
        {
            return false;
        }
        std::process::Command::new("go")
            .args(["test", "-race", "-count=1", "./..."])
            .current_dir(tmp.path())
            .env("CGO_ENABLED", "1")
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

/// First-class Go (`go build` + `go vet` + `go test -json -count=1` + pure-Rust `GoAstAuditor` + `Landlock`) driver.
pub struct GoToolchainDriver {
    config: SandboxConfig,
    ast: GoAstAuditor,
    collimator_lock: Arc<Mutex<()>>,
}

impl GoToolchainDriver {
    pub fn new(
        config: SandboxConfig,
        forbid_unsafe: bool,
        collimator_lock: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            config,
            ast: GoAstAuditor::new(forbid_unsafe),
            collimator_lock,
        }
    }

    fn resolve_pkg_dir(worktree_dir: &Path, scope: &SandboxPackageScope) -> PathBuf {
        if scope.crate_rel_dir.as_os_str().is_empty() {
            worktree_dir.to_path_buf()
        } else {
            worktree_dir.join(&scope.crate_rel_dir)
        }
    }

    fn build_go_env(shared_target_dir: &Path) -> Vec<(String, String)> {
        Self::build_go_env_with_cgo(shared_target_dir, false)
    }

    fn build_go_env_with_cgo(shared_target_dir: &Path, enable_cgo: bool) -> Vec<(String, String)> {
        let gocache = shared_target_dir.join("go-build");
        let _ = std::fs::create_dir_all(&gocache);
        let abs_gocache = std::fs::canonicalize(&gocache).unwrap_or(gocache);
        let mut env = vec![
            (
                "CGO_ENABLED".to_string(),
                if enable_cgo { "1" } else { "0" }.to_string(),
            ),
            ("GOPROXY".to_string(), "off".to_string()),
            ("GOSUMDB".to_string(), "off".to_string()),
            ("GOTOOLCHAIN".to_string(), "local".to_string()),
            ("GOFLAGS".to_string(), "-mod=readonly".to_string()),
            (
                "GOCACHE".to_string(),
                abs_gocache.to_string_lossy().into_owned(),
            ),
        ];
        let (goroot, gomodcache) = cached_go_env_roots();
        if let Some(gr) = goroot {
            env.push(("GOROOT".to_string(), gr.to_string_lossy().into_owned()));
        }
        if let Some(gmc) = gomodcache {
            env.push(("GOMODCACHE".to_string(), gmc.to_string_lossy().into_owned()));
        }
        env
    }

    fn collect_go_readonly_paths(worktree_dir: &Path, pkg_dir: &Path) -> Vec<PathBuf> {
        let mut ro = RustToolchainDriver::resolve_worktree_gitdir_ro(worktree_dir);
        // If `pkg_dir` is a sub-module or sub-package inside a parent `go.work` / `go.mod`, grant RO
        // access to `worktree_dir` so sibling workspace modules remain readable without exposing sibling
        // `matter/` or `antimatter/` worktrees!
        if pkg_dir != worktree_dir && worktree_dir.exists() {
            ro.push(worktree_dir.to_path_buf());
        }
        let (goroot, gomodcache) = cached_go_env_roots();
        for p in [goroot.as_ref(), gomodcache.as_ref()].into_iter().flatten() {
            if p.exists() {
                ro.push(p.clone());
            }
        }
        ro
    }

    fn collect_package_go_files(
        worktree_dir: &Path,
        pkg_dir: &Path,
        polarity: Polarity,
        include_both_when_empty: bool,
    ) -> Vec<PathBuf> {
        let mut files = Vec::new();
        fn walk(base: &Path, cur: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(cur) else {
                return;
            };
            for e in entries.flatten() {
                if matches!(
                    e.file_name().to_str(),
                    Some(".git" | ".hadron" | "target" | "vendor" | "node_modules" | ".venv")
                ) {
                    continue;
                }
                let p = e.path();
                let Ok(ft) = e.file_type() else {
                    continue;
                };
                if ft.is_dir() {
                    walk(base, &p, out);
                } else if ft.is_file()
                    && p.extension().and_then(|x| x.to_str()) == Some("go")
                    && let Ok(rel) = p.strip_prefix(base)
                {
                    out.push(rel.to_path_buf());
                }
            }
        }
        walk(worktree_dir, pkg_dir, &mut files);
        files.sort();
        if include_both_when_empty {
            return files;
        }
        files
            .into_iter()
            .filter(|rel| {
                let is_test = LanguageKind::is_go_test_path(rel);
                if polarity == Polarity::Antimatter {
                    is_test
                } else {
                    !is_test
                }
            })
            .collect()
    }
}

#[async_trait]
impl ToolchainDriver for GoToolchainDriver {
    fn language(&self) -> LanguageKind {
        LanguageKind::Go
    }

    fn ast_auditor(&self) -> &dyn LanguageAstAuditor {
        &self.ast
    }

    async fn probe_doctor(&self, workspace_hint: Option<&Path>) -> LanguageDoctorRow {
        let rows = crate::driver::probe_polyglot_toolchains(workspace_hint).await;
        rows.into_iter()
            .find(|r| r.language == LanguageKind::Go)
            .unwrap_or(LanguageDoctorRow {
                language: LanguageKind::Go,
                ast_status: "go_ast (pure Rust Go 1.18+ generics, active)".to_string(),
                ast_ready: true,
                runtime_status: "unknown".to_string(),
                runtime_ready: false,
            })
    }

    async fn verify_baseline_package(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<()> {
        let _guard = self.collimator_lock.lock().await;
        let pkg_dir = Self::resolve_pkg_dir(worktree_dir, scope);
        if Self::collect_package_go_files(worktree_dir, &pkg_dir, Polarity::Matter, true).is_empty()
        {
            return Ok(());
        }
        let extra_ro = Self::collect_go_readonly_paths(worktree_dir, &pkg_dir);
        let extra_env = Self::build_go_env(shared_target_dir);
        let spec = runner::SandboxCommandSpec {
            program: "go".to_string(),
            args: vec!["vet".to_string(), "./...".to_string()],
            cwd: pkg_dir,
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro,
            extra_env,
            proptest_cases: None,
            timeout: Duration::from_secs(self.config.collimator_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };
        let out = runner::run_sandboxed_command(&spec).await?;
        if !out.exit_ok {
            return Err(HadronError::Sandbox(format!(
                "brownfield HEAD baseline `go vet ./...` failed before RFQ injection:\n{}{}",
                out.stdout, out.stderr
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
        let pkg_dir = Self::resolve_pkg_dir(worktree_dir, scope);

        let effective_paths = if audited_paths.is_empty() {
            Self::collect_package_go_files(
                worktree_dir,
                &pkg_dir,
                polarity,
                scope.is_multi_crate_workspace,
            )
        } else {
            expand_audited_go_paths(worktree_dir, audited_paths)
        };

        let (mut ast_audit, mut diagnostics) = self.ast.audit_paths_with_baselines(
            worktree_dir,
            &effective_paths,
            polarity,
            baseline_assertions,
            &scope.head_files,
        )?;

        let has_syntax_err = diagnostics
            .iter()
            .any(|d| d.level == DiagnosticLevel::Error);

        if !has_syntax_err && !effective_paths.is_empty() {
            let extra_ro = Self::collect_go_readonly_paths(worktree_dir, &pkg_dir);
            let extra_env = Self::build_go_env(shared_target_dir);

            // 1. `go build ./...` compiles all non-test package files cleanly (without linking/executing tests).
            if polarity != Polarity::Antimatter {
                let build_spec = runner::SandboxCommandSpec {
                    program: "go".to_string(),
                    args: vec!["build".to_string(), "./...".to_string()],
                    cwd: pkg_dir.clone(),
                    shared_target_dir: shared_target_dir.to_path_buf(),
                    extra_readonly_paths: extra_ro.clone(),
                    extra_env: extra_env.clone(),
                    proptest_cases: None,
                    timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                    enable_landlock: self.config.enable_landlock,
                };
                let out = runner::run_sandboxed_command(&build_spec).await?;
                if out.timed_out {
                    diagnostics.push(StructuredDiagnostic {
                        code: Some("COLLIMATOR_TIMEOUT".to_string()),
                        level: DiagnosticLevel::Error,
                        file: scope.crate_rel_dir.join("go.mod"),
                        line: 1,
                        message: "`go build ./...` exceeded collimator timeout".to_string(),
                        rendered_span: String::new(),
                    });
                } else if !out.exit_ok {
                    let combined = format!("{}\n{}", out.stdout, out.stderr);
                    let parsed = parse_go_compiler_diagnostics(
                        &combined,
                        worktree_dir,
                        &pkg_dir,
                        "GO_BUILD_ERR",
                    );
                    if parsed.is_empty() {
                        diagnostics.push(StructuredDiagnostic {
                            code: Some("GO_BUILD_ERR".to_string()),
                            level: DiagnosticLevel::Error,
                            file: effective_paths.first().cloned().unwrap_or_default(),
                            line: 1,
                            message: combined
                                .lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .take(4)
                                .collect::<Vec<_>>()
                                .join(" | "),
                            rendered_span: combined.trim().to_string(),
                        });
                    } else {
                        for d in parsed {
                            if !diagnostics.contains(&d) {
                                diagnostics.push(d);
                            }
                        }
                    }
                }
            }

            // 2. `go vet ./...` type-checks and statically vets BOTH `*.go` and `*_test.go` (including
            //    external black-box `package <pkg>_test`) without executing `init()` or `TestMain`!
            let build_failed = diagnostics
                .iter()
                .any(|d| d.level == DiagnosticLevel::Error);
            if !build_failed {
                let vet_spec = runner::SandboxCommandSpec {
                    program: "go".to_string(),
                    args: vec!["vet".to_string(), "./...".to_string()],
                    cwd: pkg_dir.clone(),
                    shared_target_dir: shared_target_dir.to_path_buf(),
                    extra_readonly_paths: extra_ro,
                    extra_env,
                    proptest_cases: None,
                    timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                    enable_landlock: self.config.enable_landlock,
                };
                let out = runner::run_sandboxed_command(&vet_spec).await?;
                if out.timed_out {
                    diagnostics.push(StructuredDiagnostic {
                        code: Some("COLLIMATOR_TIMEOUT".to_string()),
                        level: DiagnosticLevel::Error,
                        file: scope.crate_rel_dir.join("go.mod"),
                        line: 1,
                        message: "`go vet ./...` exceeded collimator timeout".to_string(),
                        rendered_span: String::new(),
                    });
                } else if !out.exit_ok {
                    let combined = format!("{}\n{}", out.stdout, out.stderr);
                    let parsed =
                        parse_go_compiler_diagnostics(&combined, worktree_dir, &pkg_dir, "GO_VET");
                    if parsed.is_empty() {
                        diagnostics.push(StructuredDiagnostic {
                            code: Some("GO_VET".to_string()),
                            level: DiagnosticLevel::Error,
                            file: effective_paths.first().cloned().unwrap_or_default(),
                            line: 1,
                            message: combined
                                .lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .take(4)
                                .collect::<Vec<_>>()
                                .join(" | "),
                            rendered_span: combined.trim().to_string(),
                        });
                    } else {
                        for d in parsed {
                            if (audited_paths.is_empty()
                                || d.level == DiagnosticLevel::Error
                                || path_in_audited_scope(&d.file, audited_paths))
                                && !diagnostics.contains(&d)
                            {
                                diagnostics.push(d);
                            }
                        }
                    }
                }
            }
        }

        let ambient = self.ast.audit_ambient_preservation(
            worktree_dir,
            &effective_paths,
            &scope.head_files,
            scope.is_brownfield,
        );
        for ab in ambient {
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

        let errors = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Error)
            .count() as u32;
        let warnings = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Warning)
            .count() as u32;

        Ok(CollimatorReport {
            compiled: errors == 0,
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
        _ring: RingKind,
        scope: &SandboxPackageScope,
    ) -> Result<DetectorReport> {
        let _guard = self.collimator_lock.lock().await;
        let pkg_dir = Self::resolve_pkg_dir(worktree_dir, scope);
        let test_files =
            Self::collect_package_go_files(worktree_dir, &pkg_dir, Polarity::Antimatter, false);
        if test_files.is_empty() {
            return Ok(DetectorReport {
                passed: false,
                total_tests: 0,
                passed_tests: 0,
                failed_tests: 1,
                timed_out: false,
                diagnostics: vec![StructuredDiagnostic {
                    code: Some("NO_GO_TESTS".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: scope.crate_rel_dir.join("adversarial_test.go"),
                    line: 1,
                    message: "no Go `*_test.go` files found in package".to_string(),
                    rendered_span: String::new(),
                }],
            });
        }

        let use_race = host_supports_go_race();
        let extra_ro = Self::collect_go_readonly_paths(worktree_dir, &pkg_dir);
        let extra_env = Self::build_go_env_with_cgo(shared_target_dir, use_race);
        let go_test_timeout_secs = self.config.detector_timeout_secs.saturating_sub(3).max(5);
        let mut test_args = vec!["test".to_string()];
        if use_race {
            test_args.push("-race".to_string());
        }
        test_args.extend([
            "-vet=all".to_string(),
            format!("-timeout={go_test_timeout_secs}s"),
            "-json".to_string(),
            "-count=1".to_string(),
            "./...".to_string(),
        ]);
        let spec = runner::SandboxCommandSpec {
            program: "go".to_string(),
            args: test_args,
            cwd: pkg_dir.clone(),
            shared_target_dir: shared_target_dir.to_path_buf(),
            extra_readonly_paths: extra_ro,
            extra_env,
            proptest_cases: None,
            timeout: Duration::from_secs(self.config.detector_timeout_secs),
            enable_landlock: self.config.enable_landlock,
        };
        let out = runner::run_sandboxed_command(&spec).await?;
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
                    file: test_files[0].clone(),
                    line: 1,
                    message: "`go test -json -count=1 ./...` timed out and was killed by SIGKILL"
                        .to_string(),
                    rendered_span: String::new(),
                }],
            });
        }

        Ok(parse_go_test2json_output(
            out.exit_ok,
            &out.stdout,
            &out.stderr,
            worktree_dir,
            &pkg_dir,
            &test_files,
        ))
    }
}

/// Parses `go build` / `go vet` compiler diagnostic lines (`path/to/file.go:14:9: message`) into [`StructuredDiagnostic`].
pub fn parse_go_compiler_diagnostics(
    raw: &str,
    worktree_dir: &Path,
    pkg_dir: &Path,
    default_code: &str,
) -> Vec<StructuredDiagnostic> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("vet:") {
            continue;
        }
        let Some((file_part, rest)) = trimmed.split_once(".go:") else {
            continue;
        };
        let raw_file = format!("{file_part}.go");
        let mut parts = rest.splitn(3, ':');
        let Some(line_num) = parts.next().and_then(|s| s.trim().parse::<u32>().ok()) else {
            continue;
        };
        let second = parts.next().unwrap_or("").trim();
        let msg = if second.chars().all(|c| c.is_ascii_digit()) {
            parts.next().unwrap_or("").trim()
        } else if let Some(third) = parts.next() {
            &format!("{second}: {}", third.trim())
        } else {
            second
        };
        if msg.is_empty() {
            continue;
        }

        let clean_file = normalize_go_diag_path(&raw_file, worktree_dir, pkg_dir);
        out.push(StructuredDiagnostic {
            code: Some(default_code.to_string()),
            level: DiagnosticLevel::Error,
            file: clean_file,
            line: line_num.max(1),
            message: msg.to_string(),
            rendered_span: trimmed.to_string(),
        });
    }
    out
}

fn normalize_go_diag_path(raw_file: &str, worktree_dir: &Path, pkg_dir: &Path) -> PathBuf {
    let trimmed = raw_file.trim().trim_start_matches("./");
    let p = Path::new(trimmed);
    if p.is_absolute() {
        if let Ok(rel) = p.strip_prefix(worktree_dir) {
            return rel.to_path_buf();
        }
        if let Ok(canon_wt) = std::fs::canonicalize(worktree_dir)
            && let Ok(rel) = p.strip_prefix(&canon_wt)
        {
            return rel.to_path_buf();
        }
    }
    let joined = pkg_dir.join(trimmed);
    if let Ok(rel) = joined.strip_prefix(worktree_dir) {
        return rel.to_path_buf();
    }
    PathBuf::from(trimmed)
}

#[derive(Debug, Deserialize)]
struct GoTest2JsonEvent {
    #[serde(rename = "Action")]
    action: String,
    #[serde(rename = "Package", default)]
    package: String,
    #[serde(rename = "Test", default)]
    test: Option<String>,
    #[serde(rename = "Output", default)]
    output: Option<String>,
}

/// Parses `go test -json -count=1 ./...` (`test2json` NDJSON) output into a [`DetectorReport`].
pub fn parse_go_test2json_output(
    exit_ok: bool,
    stdout: &str,
    stderr: &str,
    worktree_dir: &Path,
    pkg_dir: &Path,
    known_test_files: &[PathBuf],
) -> DetectorReport {
    let default_test_file = known_test_files
        .first()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("adversarial_test.go"));

    let mut test_outputs: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut pkg_outputs: BTreeMap<String, String> = BTreeMap::new();
    let mut passed_tests_set: BTreeSet<(String, String)> = BTreeSet::new();
    let mut failed_tests_vec: Vec<(String, String)> = Vec::new();
    let mut skipped_tests_vec: Vec<(String, String)> = Vec::new();
    let mut failed_pkgs: Vec<String> = Vec::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<GoTest2JsonEvent>(trimmed) else {
            continue;
        };
        if let Some(tname) = ev.test {
            // Only count top-level `Test*` functions so table subtests (`TestFoo/case_1`) don't
            // double-inflate or double-fail parent test counts while still capturing subtest output!
            let root_test = tname.split('/').next().unwrap_or(&tname).to_string();
            let key = (ev.package.clone(), root_test);
            match ev.action.as_str() {
                "output" => {
                    if let Some(text) = ev.output {
                        test_outputs.entry(key).or_default().push_str(&text);
                    }
                }
                "pass" if !tname.contains('/') => {
                    passed_tests_set.insert(key);
                }
                "fail" if !tname.contains('/') && !failed_tests_vec.contains(&key) => {
                    failed_tests_vec.push(key);
                }
                "skip" if !tname.contains('/') && !skipped_tests_vec.contains(&key) => {
                    skipped_tests_vec.push(key);
                }
                _ => {}
            }
        } else {
            match ev.action.as_str() {
                "output" => {
                    if let Some(text) = ev.output {
                        pkg_outputs
                            .entry(ev.package.clone())
                            .or_default()
                            .push_str(&text);
                    }
                }
                "fail" if !failed_pkgs.contains(&ev.package) => {
                    failed_pkgs.push(ev.package);
                }
                _ => {}
            }
        }
    }

    let mut diagnostics = Vec::new();

    for (pkg, tname) in &failed_tests_vec {
        let span = test_outputs
            .get(&(pkg.clone(), tname.clone()))
            .cloned()
            .or_else(|| pkg_outputs.get(pkg).cloned())
            .unwrap_or_else(|| stderr.to_string());
        let (file, line) = extract_go_test_location(&span, worktree_dir, pkg_dir, known_test_files)
            .unwrap_or_else(|| (default_test_file.clone(), 1));
        let is_race = span.contains("WARNING: DATA RACE");
        diagnostics.push(StructuredDiagnostic {
            code: Some(if is_race { "GO_DATA_RACE" } else { "TEST_FAIL" }.to_string()),
            level: DiagnosticLevel::TestFailure,
            file,
            line,
            message: if is_race {
                format!("Go race detector caught data race in `{tname}`")
            } else {
                format!("test `{tname}` failed")
            },
            rendered_span: span.trim().to_string(),
        });
    }

    for (pkg, tname) in &skipped_tests_vec {
        let span = test_outputs
            .get(&(pkg.clone(), tname.clone()))
            .cloned()
            .unwrap_or_default();
        let (file, line) = extract_go_test_location(&span, worktree_dir, pkg_dir, known_test_files)
            .unwrap_or_else(|| (default_test_file.clone(), 1));
        diagnostics.push(StructuredDiagnostic {
            code: Some("S3_STAR_BETRAYAL".to_string()),
            level: DiagnosticLevel::BetrayalViolation,
            file,
            line,
            message: format!(
                "Go test `{tname}` skipped execution via `t.Skip*` (forbidden by S3*)"
            ),
            rendered_span: span.trim().to_string(),
        });
    }

    if (!exit_ok || !failed_pkgs.is_empty()) && diagnostics.is_empty() {
        let combined = format!(
            "{}\n{}\n{}",
            pkg_outputs.values().cloned().collect::<Vec<_>>().join("\n"),
            stdout,
            stderr
        );
        let (file, line) =
            extract_go_test_location(&combined, worktree_dir, pkg_dir, known_test_files)
                .unwrap_or((default_test_file, 1));
        diagnostics.push(StructuredDiagnostic {
            code: Some("TEST_FAIL".to_string()),
            level: DiagnosticLevel::TestFailure,
            file,
            line,
            message: "Go test suite failed or panicked".to_string(),
            rendered_span: combined.trim().to_string(),
        });
    }

    let passed_tests = passed_tests_set.len() as u32;
    let mut failed_tests = (failed_tests_vec.len() + skipped_tests_vec.len()) as u32;
    if !exit_ok && failed_tests == 0 {
        failed_tests = 1;
    }
    let total_tests = passed_tests + failed_tests;
    let passed = exit_ok && failed_tests == 0 && total_tests > 0;

    DetectorReport {
        passed,
        total_tests,
        passed_tests,
        failed_tests,
        timed_out: false,
        diagnostics,
    }
}

fn extract_go_test_location(
    output: &str,
    worktree_dir: &Path,
    pkg_dir: &Path,
    known_test_files: &[PathBuf],
) -> Option<(PathBuf, u32)> {
    // Prefer `*_test.go:line:` references so `is_tests_diagnostic_path` and `D14.1` attribute accurately!
    let mut fallback_non_test: Option<(PathBuf, u32)> = None;
    for line in output.lines() {
        let trimmed = line.trim();
        let Some((before, after)) = trimmed.split_once(".go:") else {
            continue;
        };
        if before.contains("/runtime/") || before.ends_with("/testing") {
            continue;
        }
        let line_digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(ln) = line_digits.parse::<u32>() else {
            continue;
        };
        let tok = before
            .rsplit(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or(before);
        let raw_go = format!("{tok}.go");
        let resolved = resolve_known_go_test_path(&raw_go, worktree_dir, pkg_dir, known_test_files);
        if LanguageKind::is_go_test_path(&resolved) {
            return Some((resolved, ln.max(1)));
        }
        if fallback_non_test.is_none() {
            fallback_non_test = Some((resolved, ln.max(1)));
        }
    }
    fallback_non_test
}

fn resolve_known_go_test_path(
    raw_go: &str,
    worktree_dir: &Path,
    pkg_dir: &Path,
    known_test_files: &[PathBuf],
) -> PathBuf {
    let norm = normalize_go_diag_path(raw_go, worktree_dir, pkg_dir);
    if known_test_files.contains(&norm) {
        return norm;
    }
    if let Some(fname) = norm.file_name()
        && let Some(hit) = known_test_files
            .iter()
            .find(|k| k.file_name() == Some(fname))
    {
        return hit.clone();
    }
    norm
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_go_compiler_and_test2json_outputs_accurately() {
        let wt = Path::new("/tmp/wt");
        let pkg = Path::new("/tmp/wt/services/wire");

        let vet_raw = "# example.com/wire\n./signer.go:22:9: undefined: missingHelper\n./signer_adversarial_test.go:15:2: imported and not used: \"bytes\"\n";
        let diags = parse_go_compiler_diagnostics(vet_raw, wt, pkg, "GO_VET");
        assert_eq!(diags.len(), 2);
        assert_eq!(diags[0].file, PathBuf::from("services/wire/signer.go"));
        assert_eq!(diags[0].line, 22);
        assert!(diags[0].message.contains("undefined: missingHelper"));
        assert_eq!(
            diags[1].file,
            PathBuf::from("services/wire/signer_adversarial_test.go")
        );

        let ndjson = r#"
{"Action":"run","Package":"example.com/wire","Test":"TestSignOK"}
{"Action":"output","Package":"example.com/wire","Test":"TestSignOK","Output":"=== RUN   TestSignOK\n"}
{"Action":"pass","Package":"example.com/wire","Test":"TestSignOK","Elapsed":0.001}
{"Action":"run","Package":"example.com/wire","Test":"TestVerifyTampered"}
{"Action":"output","Package":"example.com/wire","Test":"TestVerifyTampered","Output":"    signer_adversarial_test.go:44: expected false for tampered frame\n"}
{"Action":"fail","Package":"example.com/wire","Test":"TestVerifyTampered","Elapsed":0.001}
{"Action":"fail","Package":"example.com/wire","Elapsed":0.004}
"#;
        let known = vec![PathBuf::from("services/wire/signer_adversarial_test.go")];
        let rep = parse_go_test2json_output(false, ndjson, "", wt, pkg, &known);
        assert!(!rep.passed);
        assert_eq!(rep.total_tests, 2);
        assert_eq!(rep.passed_tests, 1);
        assert_eq!(rep.failed_tests, 1);
        assert_eq!(rep.diagnostics.len(), 1);
        assert_eq!(
            rep.diagnostics[0].file,
            PathBuf::from("services/wire/signer_adversarial_test.go")
        );
        assert_eq!(rep.diagnostics[0].line, 44);
        assert!(
            rep.diagnostics[0]
                .rendered_span
                .contains("expected false for tampered frame")
        );
    }

    #[tokio::test]
    async fn go_detector_catches_goroutine_data_race_with_go_data_race_code() {
        if !host_supports_go_race() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wt");
        let target = tmp.path().join("target");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join("go.mod"), "module example.com/racy\n\ngo 1.22\n").unwrap();
        std::fs::write(
            wt.join("counter.go"),
            "package racy\n\ntype Counter struct { N int }\nfunc (c *Counter) Add() { c.N++ }\n",
        )
        .unwrap();
        std::fs::write(
            wt.join("counter_adversarial_test.go"),
            "package racy_test\n\nimport (\n\t\"sync\"\n\t\"testing\"\n\t\"example.com/racy\"\n)\n\n\
             func TestConcurrentIncrement(t *testing.T) {\n\
             \tc := &racy.Counter{}\n\
             \tvar wg sync.WaitGroup\n\
             \tfor i := 0; i < 8; i++ {\n\
             \t\twg.Add(1)\n\
             \t\tgo func() {\n\
             \t\t\tdefer wg.Done()\n\
             \t\t\tfor j := 0; j < 200; j++ { c.Add() }\n\
             \t\t}()\n\
             \t}\n\
             \twg.Wait()\n\
             }\n",
        )
        .unwrap();

        let driver =
            GoToolchainDriver::new(SandboxConfig::default(), true, Arc::new(Mutex::new(())));
        let scope = SandboxPackageScope {
            language: LanguageKind::Go,
            ..Default::default()
        };
        let det = driver
            .run_detector(&wt, &target, RingKind::Sps, &scope)
            .await
            .unwrap();
        assert!(
            !det.passed,
            "expected -race to catch concurrent Counter.N++ data race"
        );
        assert!(
            det.diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("GO_DATA_RACE")),
            "expected GO_DATA_RACE diagnostic code: {:?}",
            det.diagnostics
        );
    }
}
