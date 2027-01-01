//! Pure-Rust C11/C23 `CToolchainDriver` (`Wave 2A`, Zero `libclang` Linking).
//!
//! Pairs [`CAstAuditor`] (`crates/hadron-sandbox/src/c_ast.rs`) with `Landlock`-contained,
//! `Command::env_clear()`-sanitized `clang`/`gcc` `-std=c11 -Wall -Wextra -Werror` `PS` collimation
//! and `-O1 -g -ftrivial-auto-var-init=pattern -fsanitize=address,undefined -fno-sanitize-recover=all`
//! `SPS`/`LHC`/`distill grade` collision detection (`MSG-068` Guard 5 & `MSG-070` Guard 3).
//!
//! Linux `ASan` invariant: never set `RLIMIT_AS` (`ulimit -v`) on `ASan` test binaries (`ASan`
//! reserves `~16–20 TB` virtual shadow memory); bound wall-clock timeout and suppress core dumps via
//! `ASAN_OPTIONS=detect_leaks=1:halt_on_error=1:abort_on_error=0:disable_coredump=1`.

use crate::c_ast::{
    CAstAuditor, count_c_test_functions, expand_audited_c_paths, file_defines_c_main,
    is_c_test_path,
};
use crate::driver::{LanguageAstAuditor, RustToolchainDriver, ToolchainDriver};
use crate::{path_in_audited_scope, runner};
use async_trait::async_trait;
use hadron_core::config::SandboxConfig;
use hadron_core::{
    CollimatorReport, DetectorReport, DiagnosticLevel, HadronError, LanguageDoctorRow,
    LanguageKind, Polarity, Result, RingKind, SandboxPackageScope, StructuredDiagnostic,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Mutex;

#[derive(Debug, Clone)]
pub struct CCompilerSpec {
    pub program: String,
    pub version_line: String,
    pub supports_gcc_json_diag: bool,
    pub supports_auto_var_init: bool,
    pub supports_asan_ubsan: bool,
}

/// Probes `clang`, `gcc`, or `cc` once per process and checks `-fdiagnostics-format=json`,
/// `-ftrivial-auto-var-init=pattern`, and `-fsanitize=address,undefined` capability.
pub fn cached_c_compiler() -> &'static Option<CCompilerSpec> {
    static C_COMP: OnceLock<Option<CCompilerSpec>> = OnceLock::new();
    C_COMP.get_or_init(|| {
        for cand in ["clang", "gcc", "cc"] {
            let Ok(ver_out) = std::process::Command::new(cand).arg("--version").output() else {
                continue;
            };
            if !ver_out.status.success() {
                continue;
            }
            let version_line = String::from_utf8_lossy(&ver_out.stdout)
                .lines()
                .next()
                .unwrap_or(cand)
                .trim()
                .to_string();

            let tmp = tempfile::tempdir().ok()?;
            let probe_c = tmp.path().join("probe.c");
            let probe_bin = tmp.path().join("probe_bin");
            std::fs::write(&probe_c, "int main(void) { int x = 0; return x; }\n").ok()?;

            let check_flags = |flags: &[&str], link_out: Option<&Path>| -> bool {
                let mut cmd = std::process::Command::new(cand);
                cmd.arg("-std=c11").args(flags).arg(&probe_c);
                if let Some(bin) = link_out {
                    cmd.arg("-o").arg(bin);
                } else {
                    cmd.arg("-fsyntax-only");
                }
                cmd.output().is_ok_and(|o| o.status.success())
            };

            let is_clang = version_line.to_ascii_lowercase().contains("clang");
            let supports_gcc_json_diag =
                !is_clang && check_flags(&["-fdiagnostics-format=json"], None);
            let supports_auto_var_init = check_flags(&["-ftrivial-auto-var-init=pattern"], None);
            let supports_asan_ubsan = check_flags(
                &[
                    "-O1",
                    "-g",
                    "-fsanitize=address,undefined",
                    "-fno-sanitize-recover=all",
                ],
                Some(&probe_bin),
            );

            return Some(CCompilerSpec {
                program: cand.to_string(),
                version_line,
                supports_gcc_json_diag,
                supports_auto_var_init,
                supports_asan_ubsan,
            });
        }
        None
    })
}

pub(crate) async fn probe_c_doctor_row() -> LanguageDoctorRow {
    let comp = cached_c_compiler();
    let (runtime_ready, runtime_status) = match comp {
        Some(c) => {
            let san = if c.supports_asan_ubsan {
                "ASan+UBSan (-fno-sanitize-recover=all)"
            } else {
                "no ASan/UBSan runtime"
            };
            let poison = if c.supports_auto_var_init {
                " + 0xAA stack-init"
            } else {
                ""
            };
            (true, format!("{} | {san}{poison}", c.version_line))
        }
        None => (false, "clang/gcc not found on PATH".to_string()),
    };
    LanguageDoctorRow {
        language: LanguageKind::C,
        ast_status: "c_ast (pure Rust C11/C23 + line-splice S3*, active)".to_string(),
        ast_ready: true,
        runtime_status,
        runtime_ready,
    }
}

/// First-class C11 (`clang`/`gcc` + `ASan`/`UBSan` + pure-Rust `CAstAuditor` + `Landlock`) driver.
pub struct CToolchainDriver {
    config: SandboxConfig,
    ast: CAstAuditor,
    collimator_lock: Arc<Mutex<()>>,
}

impl CToolchainDriver {
    pub fn new(
        config: SandboxConfig,
        forbid_unsafe: bool,
        collimator_lock: Arc<Mutex<()>>,
    ) -> Self {
        let allow_asm = config.allow_inline_asm;
        Self {
            config,
            ast: CAstAuditor::new(forbid_unsafe, allow_asm),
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

    fn include_flags(pkg_dir: &Path) -> Vec<String> {
        let mut flags = Vec::new();
        for sub in ["include", "src", "."] {
            let p = pkg_dir.join(sub);
            if p.is_dir() {
                flags.push(format!("-I{}", p.display()));
            }
        }
        flags
    }

    fn strict_warning_flags(comp: &CCompilerSpec) -> Vec<String> {
        let mut flags = vec![
            "-std=c11".to_string(),
            "-O1".to_string(),
            "-Wall".to_string(),
            "-Wextra".to_string(),
            "-Werror".to_string(),
            "-Wshadow".to_string(),
            "-Wconversion".to_string(),
            "-fno-common".to_string(),
            "-Werror=implicit-function-declaration".to_string(),
            "-Werror=incompatible-pointer-types".to_string(),
            "-Werror=return-type".to_string(),
        ];
        if comp.supports_auto_var_init {
            flags.push("-ftrivial-auto-var-init=pattern".to_string());
        }
        flags
    }

    fn collect_c_files_under(base_worktree: &Path, dir: &Path, exts: &[&str]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        fn walk(base: &Path, cur: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(cur) else {
                return;
            };
            for e in entries.flatten() {
                if matches!(
                    e.file_name().to_str(),
                    Some(".git" | ".hadron" | "target" | "build" | "node_modules" | ".venv")
                ) {
                    continue;
                }
                let p = e.path();
                let Ok(ft) = e.file_type() else {
                    continue;
                };
                if ft.is_dir() {
                    walk(base, &p, exts, out);
                } else if ft.is_file()
                    && p.extension()
                        .and_then(|x| x.to_str())
                        .is_some_and(|x| exts.contains(&x))
                    && let Ok(rel) = p.strip_prefix(base)
                {
                    out.push(rel.to_path_buf());
                }
            }
        }
        if dir.is_dir() {
            walk(base_worktree, dir, exts, &mut out);
        }
        out.sort();
        out
    }
}

#[async_trait]
impl ToolchainDriver for CToolchainDriver {
    fn language(&self) -> LanguageKind {
        LanguageKind::C
    }

    fn ast_auditor(&self) -> &dyn LanguageAstAuditor {
        &self.ast
    }

    async fn probe_doctor(&self, _workspace_hint: Option<&Path>) -> LanguageDoctorRow {
        probe_c_doctor_row().await
    }

    async fn verify_baseline_package(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<()> {
        let col = self
            .run_collimator(
                worktree_dir,
                shared_target_dir,
                &[],
                Polarity::Matter,
                0,
                scope,
            )
            .await?;
        if !col.compiled {
            let msg = col
                .diagnostics
                .first()
                .map(|d| format!("{}:{} {}", d.file.display(), d.line, d.message))
                .unwrap_or_else(|| "C baseline compilation failed".to_string());
            return Err(HadronError::Sandbox(format!(
                "brownfield HEAD C baseline failed before RFQ injection: {msg}"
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
            let mut all = Vec::new();
            all.extend(Self::collect_c_files_under(
                worktree_dir,
                &pkg_dir.join("include"),
                &["h"],
            ));
            all.extend(Self::collect_c_files_under(
                worktree_dir,
                &pkg_dir.join("src"),
                &["c", "h"],
            ));
            if polarity == Polarity::Antimatter || scope.is_multi_crate_workspace {
                all.extend(Self::collect_c_files_under(
                    worktree_dir,
                    &pkg_dir.join("tests"),
                    &["c", "h"],
                ));
            }
            all
        } else {
            expand_audited_c_paths(worktree_dir, audited_paths)
        };

        let (mut ast_audit, mut diagnostics) = self.ast.audit_paths_with_baselines(
            worktree_dir,
            &effective_paths,
            polarity,
            baseline_assertions,
            &scope.head_files,
        )?;

        let Some(comp) = cached_c_compiler().as_ref() else {
            return Err(HadronError::Sandbox(
                "neither `clang` nor `gcc` is installed on PATH for LanguageKind::C".to_string(),
            ));
        };

        let has_syntax_err = diagnostics
            .iter()
            .any(|d| d.level == DiagnosticLevel::Error);

        if !has_syntax_err {
            // Determine `.c` translation units to compile (`-c`). If only `.h` headers were passed
            // (e.g. `Linac` contract header check), compile all `src/**/*.c` units (or syntax-check
            // standalone `.h` headers with `-x c-header -fsyntax-only` when no `.c` units exist yet).
            let include_tests = polarity == Polarity::Antimatter
                || effective_paths.iter().any(|p| is_c_test_path(p));
            let mut c_units: Vec<PathBuf> = if polarity == Polarity::Antimatter {
                effective_paths
                    .iter()
                    .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("c"))
                    .cloned()
                    .collect()
            } else {
                let mut units =
                    Self::collect_c_files_under(worktree_dir, &pkg_dir.join("src"), &["c"]);
                if include_tests {
                    units.extend(Self::collect_c_files_under(
                        worktree_dir,
                        &pkg_dir.join("tests"),
                        &["c"],
                    ));
                }
                for p in &effective_paths {
                    if p.extension().and_then(|e| e.to_str()) == Some("c") && !units.contains(p) {
                        units.push(p.clone());
                    }
                }
                units
            };
            c_units.sort();
            c_units.dedup();

            let extra_ro = RustToolchainDriver::resolve_worktree_gitdir_ro(worktree_dir);
            let obj_dir = shared_target_dir.join("c-objs");
            let _ = std::fs::create_dir_all(&obj_dir);

            if !c_units.is_empty() {
                for (idx, unit_rel) in c_units.iter().enumerate() {
                    let mut args = Self::strict_warning_flags(comp);
                    if comp.supports_gcc_json_diag {
                        args.push("-fdiagnostics-format=json".to_string());
                    } else {
                        args.push("-fno-color-diagnostics".to_string());
                    }
                    args.extend(Self::include_flags(&pkg_dir));
                    args.push("-c".to_string());
                    args.push(worktree_dir.join(unit_rel).display().to_string());
                    args.push("-o".to_string());
                    args.push(
                        obj_dir
                            .join(format!("col_{}_{idx}.o", std::process::id()))
                            .display()
                            .to_string(),
                    );

                    let spec = runner::SandboxCommandSpec {
                        program: comp.program.clone(),
                        args,
                        cwd: pkg_dir.clone(),
                        shared_target_dir: shared_target_dir.to_path_buf(),
                        extra_readonly_paths: extra_ro.clone(),
                        extra_env: Vec::new(),
                        proptest_cases: None,
                        timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                        enable_landlock: self.config.enable_landlock,
                    };
                    let out = runner::run_sandboxed_command(&spec).await?;
                    if out.timed_out {
                        diagnostics.push(StructuredDiagnostic {
                            code: Some("COLLIMATOR_TIMEOUT".to_string()),
                            level: DiagnosticLevel::Error,
                            file: unit_rel.clone(),
                            line: 1,
                            message: "C compiler exceeded collimator timeout".to_string(),
                            rendered_span: String::new(),
                        });
                    } else if !out.exit_ok {
                        let parsed = parse_c_compiler_diagnostics(
                            &out.stdout,
                            &out.stderr,
                            worktree_dir,
                            &pkg_dir,
                            unit_rel,
                        );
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
            } else {
                // Header-only syntax check (`-x c-header -fsyntax-only`)
                for h_rel in effective_paths
                    .iter()
                    .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("h"))
                {
                    let mut args = Self::strict_warning_flags(comp);
                    if comp.supports_gcc_json_diag {
                        args.push("-fdiagnostics-format=json".to_string());
                    }
                    args.extend(Self::include_flags(&pkg_dir));
                    args.push("-x".to_string());
                    args.push("c-header".to_string());
                    args.push("-fsyntax-only".to_string());
                    args.push(worktree_dir.join(h_rel).display().to_string());

                    let spec = runner::SandboxCommandSpec {
                        program: comp.program.clone(),
                        args,
                        cwd: pkg_dir.clone(),
                        shared_target_dir: shared_target_dir.to_path_buf(),
                        extra_readonly_paths: extra_ro.clone(),
                        extra_env: Vec::new(),
                        proptest_cases: None,
                        timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                        enable_landlock: self.config.enable_landlock,
                    };
                    let out = runner::run_sandboxed_command(&spec).await?;
                    if !out.exit_ok {
                        for d in parse_c_compiler_diagnostics(
                            &out.stdout,
                            &out.stderr,
                            worktree_dir,
                            &pkg_dir,
                            h_rel,
                        ) {
                            if !diagnostics.contains(&d) {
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
        let test_files = Self::collect_c_files_under(worktree_dir, &pkg_dir.join("tests"), &["c"]);
        if test_files.is_empty() {
            return Ok(DetectorReport {
                passed: false,
                total_tests: 0,
                passed_tests: 0,
                failed_tests: 1,
                timed_out: false,
                diagnostics: vec![StructuredDiagnostic {
                    code: Some("NO_C_TESTS".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: scope.crate_rel_dir.join("tests/adversarial_test.c"),
                    line: 1,
                    message: "no C test files (`tests/*.c`) found in package".to_string(),
                    rendered_span: String::new(),
                }],
            });
        }

        let Some(comp) = cached_c_compiler().as_ref() else {
            return Err(HadronError::Sandbox(
                "neither `clang` nor `gcc` is installed on PATH for LanguageKind::C".to_string(),
            ));
        };

        // Link all `src/**/*.c` files that do NOT define `main` into each `tests/*_test.c` executable.
        let lib_c_sources: Vec<PathBuf> =
            Self::collect_c_files_under(worktree_dir, &pkg_dir.join("src"), &["c"])
                .into_iter()
                .filter(|rel| {
                    std::fs::read_to_string(worktree_dir.join(rel))
                        .map(|s| !file_defines_c_main(&s))
                        .unwrap_or(true)
                })
                .collect();

        let extra_ro = RustToolchainDriver::resolve_worktree_gitdir_ro(worktree_dir);
        std::fs::create_dir_all(shared_target_dir)?;
        let bin_dir = tempfile::Builder::new()
            .prefix("hadron-c-det-")
            .tempdir_in(shared_target_dir)
            .map_err(|e| HadronError::Sandbox(format!("failed creating C test bin dir: {e}")))?;

        // Inject a tiny constructor forcing `_IONBF` unbuffered `stdout` on non-TTY sandbox pipes
        // so `[PASS]` lines emitted prior to an `ASan` / `UBSan` `_exit(1)` or `SIGABRT` are never
        // stranded inside glibc's 4 KB user-space `FILE *` buffer!
        let unbuf_shim = bin_dir.path().join("_hadron_unbuf.c");
        std::fs::write(
            &unbuf_shim,
            "#include <stdio.h>\n__attribute__((constructor)) static void hadron_unbuf_stdio(void) { setvbuf(stdout, NULL, _IONBF, 0); }\n",
        )?;

        let mut total_passed = 0u32;
        let mut total_failed = 0u32;
        let mut timed_out_any = false;
        let mut diagnostics = Vec::new();

        for (idx, test_rel) in test_files.iter().enumerate() {
            let test_abs = worktree_dir.join(test_rel);
            let test_src = std::fs::read_to_string(&test_abs).unwrap_or_default();
            let declared_test_fns = count_c_test_functions(&test_src).max(1) as u32;
            let bin_path = bin_dir.path().join(format!("ctest_{idx}"));

            let mut build_args = Self::strict_warning_flags(comp);
            build_args.push("-g".to_string());
            build_args.push("-fno-omit-frame-pointer".to_string());
            if comp.supports_asan_ubsan {
                build_args.push("-fsanitize=address,undefined".to_string());
                build_args.push("-fno-sanitize-recover=all".to_string());
            }
            build_args.extend(Self::include_flags(&pkg_dir));
            build_args.push(unbuf_shim.display().to_string());
            for src_rel in &lib_c_sources {
                build_args.push(worktree_dir.join(src_rel).display().to_string());
            }
            build_args.push(test_abs.display().to_string());
            build_args.push("-o".to_string());
            build_args.push(bin_path.display().to_string());
            build_args.push("-lm".to_string());
            build_args.push("-lpthread".to_string());

            let build_spec = runner::SandboxCommandSpec {
                program: comp.program.clone(),
                args: build_args,
                cwd: pkg_dir.clone(),
                shared_target_dir: shared_target_dir.to_path_buf(),
                extra_readonly_paths: extra_ro.clone(),
                extra_env: Vec::new(),
                proptest_cases: None,
                timeout: Duration::from_secs(self.config.collimator_timeout_secs),
                enable_landlock: self.config.enable_landlock,
            };
            let build_out = runner::run_sandboxed_command(&build_spec).await?;
            if !build_out.exit_ok || build_out.timed_out {
                total_failed += declared_test_fns;
                let combined = format!("{}\n{}", build_out.stdout, build_out.stderr);
                diagnostics.push(StructuredDiagnostic {
                    code: Some("C_LINK_FAIL".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: test_rel.clone(),
                    line: 1,
                    message: format!("failed linking C test binary `{}`", test_rel.display()),
                    rendered_span: combined.trim().to_string(),
                });
                continue;
            }

            // Execute compiled ASan+UBSan test binary (zero `RLIMIT_AS`, core dumps disabled — Guard 3 & 5).
            let run_spec = runner::SandboxCommandSpec {
                program: bin_path.display().to_string(),
                args: Vec::new(),
                cwd: pkg_dir.clone(),
                shared_target_dir: shared_target_dir.to_path_buf(),
                extra_readonly_paths: extra_ro.clone(),
                extra_env: vec![
                    (
                        "ASAN_OPTIONS".to_string(),
                        "detect_leaks=1:halt_on_error=1:abort_on_error=0:disable_coredump=1"
                            .to_string(),
                    ),
                    (
                        "UBSAN_OPTIONS".to_string(),
                        "halt_on_error=1:print_stacktrace=1".to_string(),
                    ),
                ],
                proptest_cases: None,
                timeout: Duration::from_secs(self.config.detector_timeout_secs),
                enable_landlock: self.config.enable_landlock,
            };
            let run_out = runner::run_sandboxed_command(&run_spec).await?;
            let combined = format!("{}\n{}", run_out.stdout, run_out.stderr);
            let pass_markers = combined
                .lines()
                .filter(|l| {
                    let t = l.trim();
                    t.starts_with("[PASS]") || t.starts_with("PASS:")
                })
                .count() as u32;

            if run_out.timed_out {
                timed_out_any = true;
                total_passed += pass_markers;
                total_failed += declared_test_fns.saturating_sub(pass_markers).max(1);
                diagnostics.push(StructuredDiagnostic {
                    code: Some("DETECTOR_TIMEOUT".to_string()),
                    level: DiagnosticLevel::TestFailure,
                    file: test_rel.clone(),
                    line: 1,
                    message: format!(
                        "C test binary `{}` timed out and was killed by SIGKILL",
                        test_rel.display()
                    ),
                    rendered_span: combined.trim().to_string(),
                });
            } else if run_out.exit_ok {
                total_passed += declared_test_fns.max(pass_markers).max(1);
            } else {
                total_passed += pass_markers;
                total_failed += declared_test_fns.saturating_sub(pass_markers).max(1);
                let (fault_file, fault_line, code, summary) =
                    extract_c_runtime_fault(&combined, worktree_dir, &pkg_dir, test_rel);
                diagnostics.push(StructuredDiagnostic {
                    code: Some(code),
                    level: DiagnosticLevel::TestFailure,
                    file: fault_file,
                    line: fault_line,
                    message: summary,
                    rendered_span: combined.trim().to_string(),
                });
            }
        }

        let total_tests = total_passed + total_failed;
        Ok(DetectorReport {
            passed: total_failed == 0 && !timed_out_any && total_tests > 0,
            total_tests,
            passed_tests: total_passed,
            failed_tests: total_failed,
            timed_out: timed_out_any,
            diagnostics,
        })
    }
}

/// Parses GCC `-fdiagnostics-format=json` OR standard Clang/GCC `file.c:line:col: error:` lines.
pub fn parse_c_compiler_diagnostics(
    stdout: &str,
    stderr: &str,
    worktree_dir: &Path,
    pkg_dir: &Path,
    fallback_file: &Path,
) -> Vec<StructuredDiagnostic> {
    let mut out = Vec::new();
    for stream in [stderr, stdout] {
        let trimmed = stream.trim();
        if trimmed.starts_with('[')
            && let Ok(arr) = serde_json::from_str::<Vec<Value>>(trimmed)
        {
            for item in &arr {
                collect_gcc_json_diag(item, worktree_dir, pkg_dir, fallback_file, &mut out);
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    let combined = format!("{stdout}\n{stderr}");
    for line in combined.lines() {
        let trimmed = line.trim();
        let (level, needle) = if trimmed.contains(": error:") || trimmed.contains(": fatal error:")
        {
            (
                DiagnosticLevel::Error,
                if trimmed.contains(": fatal error:") {
                    ": fatal error:"
                } else {
                    ": error:"
                },
            )
        } else if trimmed.contains(": warning:") {
            (DiagnosticLevel::Warning, ": warning:")
        } else {
            continue;
        };

        let Some((loc_part, msg_part)) = trimmed.split_once(needle) else {
            continue;
        };
        let (raw_file, line_num) =
            parse_c_file_line(loc_part).unwrap_or_else(|| (fallback_file.display().to_string(), 1));
        let clean_file = normalize_c_diag_path(&raw_file, worktree_dir, pkg_dir);
        let code = extract_bracket_flag(msg_part).unwrap_or_else(|| "C_COMPILE_ERR".to_string());
        out.push(StructuredDiagnostic {
            code: Some(code),
            level,
            file: clean_file,
            line: line_num,
            message: msg_part.trim().to_string(),
            rendered_span: trimmed.to_string(),
        });
    }

    if out.is_empty() && !combined.trim().is_empty() {
        out.push(StructuredDiagnostic {
            code: Some("C_COMPILE_ERR".to_string()),
            level: DiagnosticLevel::Error,
            file: fallback_file.to_path_buf(),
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
    }
    out
}

fn collect_gcc_json_diag(
    item: &Value,
    worktree_dir: &Path,
    pkg_dir: &Path,
    fallback_file: &Path,
    out: &mut Vec<StructuredDiagnostic>,
) {
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
    let level = match kind {
        "error" | "fatal error" | "sorry, unimplemented" => DiagnosticLevel::Error,
        "warning" => DiagnosticLevel::Warning,
        _ => return,
    };
    let msg = item
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("C compiler diagnostic")
        .to_string();
    let code = item
        .get("option")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| "C_COMPILE_ERR".to_string());
    let caret = item
        .get("locations")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|loc| loc.get("caret"));
    let file = caret
        .and_then(|c| c.get("file"))
        .and_then(Value::as_str)
        .map(|f| normalize_c_diag_path(f, worktree_dir, pkg_dir))
        .unwrap_or_else(|| fallback_file.to_path_buf());
    let line = caret
        .and_then(|c| c.get("line"))
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as u32;

    out.push(StructuredDiagnostic {
        code: Some(code),
        level,
        file,
        line,
        message: msg.clone(),
        rendered_span: msg,
    });
}

fn parse_c_file_line(loc_part: &str) -> Option<(String, u32)> {
    for ext in [".c:", ".h:"] {
        if let Some((fpart, rest)) = loc_part.split_once(ext) {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(ln) = digits.parse::<u32>() {
                let raw_f = format!(
                    "{}{}",
                    fpart.rsplit_once(' ').map_or(fpart, |(_, t)| t),
                    &ext[..2]
                );
                return Some((raw_f, ln.max(1)));
            }
        }
    }
    None
}

fn extract_bracket_flag(msg: &str) -> Option<String> {
    let lb = msg.rfind('[')?;
    let rb = msg[lb + 1..].find(']')?;
    let inner = msg[lb + 1..lb + 1 + rb].trim();
    inner.starts_with("-W").then(|| inner.to_string())
}

fn normalize_c_diag_path(raw_file: &str, worktree_dir: &Path, pkg_dir: &Path) -> PathBuf {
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

fn extract_c_runtime_fault(
    combined: &str,
    worktree_dir: &Path,
    pkg_dir: &Path,
    fallback_test: &Path,
) -> (PathBuf, u32, String, String) {
    let mut code = "C_TEST_FAIL".to_string();
    let mut summary = format!("C test `{}` failed", fallback_test.display());
    let mut loc: Option<(PathBuf, u32)> = None;

    for line in combined.lines() {
        let trimmed = line.trim();
        if trimmed.contains("runtime error:") {
            code = "C_UBSAN_ERR".to_string();
            summary = trimmed.to_string();
            if let Some((f, ln)) = parse_c_file_line(trimmed) {
                loc = Some((normalize_c_diag_path(&f, worktree_dir, pkg_dir), ln));
            }
        } else if trimmed.contains("ERROR: AddressSanitizer:")
            || trimmed.contains("ERROR: LeakSanitizer:")
        {
            code = if trimmed.contains("LeakSanitizer") {
                "C_LSAN_LEAK".to_string()
            } else {
                "C_ASAN_ERR".to_string()
            };
            summary = trimmed.to_string();
        } else if trimmed.contains("Assertion `") || trimmed.contains("Assertion failed") {
            code = "C_ASSERT_FAIL".to_string();
            summary = trimmed.to_string();
            if let Some((f, ln)) = parse_c_file_line(trimmed) {
                loc = Some((normalize_c_diag_path(&f, worktree_dir, pkg_dir), ln));
            }
        } else if loc.is_none()
            && (trimmed.contains(".c:") || trimmed.contains(".h:"))
            && !trimmed.contains("/sanitizer_")
            && let Some((f, ln)) = parse_c_file_line(trimmed)
        {
            loc = Some((normalize_c_diag_path(&f, worktree_dir, pkg_dir), ln));
        }
    }

    let (file, line) = loc.unwrap_or_else(|| (fallback_test.to_path_buf(), 1));
    (file, line, code, summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn c_toolchain_driver_catches_ubsan_overflow_asan_oob_and_passes_clean_c11() {
        if cached_c_compiler().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wt");
        let target = tmp.path().join("target");
        std::fs::create_dir_all(wt.join("include")).unwrap();
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::create_dir_all(wt.join("tests")).unwrap();

        std::fs::write(
            wt.join("include/clamp.h"),
            "#ifndef CLAMP_H\n#define CLAMP_H\n#include <stdint.h>\nint32_t add_clamped_i32(int32_t a, int32_t b);\n#endif\n",
        )
        .unwrap();
        std::fs::write(
            wt.join("tests/clamp_test.c"),
            "#include <assert.h>\n#include <limits.h>\n#include <stdio.h>\n#include \"clamp.h\"\n\
             void test_basic(void) { assert(add_clamped_i32(3, 4) == 7); printf(\"[PASS] test_basic\\n\"); }\n\
             void test_overflow(void) { assert(add_clamped_i32(INT32_MAX, 10) == INT32_MAX); printf(\"[PASS] test_overflow\\n\"); }\n\
             int main(void) { test_basic(); test_overflow(); return 0; }\n",
        )
        .unwrap();

        // 1. Signed overflow UB in C (`a + b` when `a = INT32_MAX`) must be caught deterministically by UBSan `-fno-sanitize-recover=all`!
        std::fs::write(
            wt.join("src/clamp.c"),
            "#include \"clamp.h\"\nint32_t add_clamped_i32(int32_t a, int32_t b) { return a + b; }\n",
        )
        .unwrap();

        let driver =
            CToolchainDriver::new(SandboxConfig::default(), true, Arc::new(Mutex::new(())));
        let scope = SandboxPackageScope {
            language: LanguageKind::C,
            ..Default::default()
        };

        let det_ub = driver
            .run_detector(&wt, &target, RingKind::Sps, &scope)
            .await
            .unwrap();
        assert!(!det_ub.passed, "UBSan must fail signed integer overflow");
        assert_eq!(
            det_ub.passed_tests, 1,
            "test_basic passed before overflow: {:?}",
            det_ub.diagnostics
        );
        assert_eq!(det_ub.failed_tests, 1);
        assert!(
            det_ub
                .diagnostics
                .iter()
                .any(|d| d.code.as_deref() == Some("C_UBSAN_ERR"))
        );

        // 2. Clean widen-to-int64 saturating implementation passes both Collimator (-Werror) and ASan+UBSan Detector!
        std::fs::write(
            wt.join("src/clamp.c"),
            "#include <limits.h>\n#include \"clamp.h\"\n\
             int32_t add_clamped_i32(int32_t a, int32_t b) {\n\
                 int64_t sum = (int64_t)a + (int64_t)b;\n\
                 if (sum > (int64_t)INT32_MAX) return INT32_MAX;\n\
                 if (sum < (int64_t)INT32_MIN) return INT32_MIN;\n\
                 return (int32_t)sum;\n\
             }\n",
        )
        .unwrap();

        let col_ok = driver
            .run_collimator(
                &wt,
                &target,
                &[PathBuf::from("src/clamp.c")],
                Polarity::Matter,
                0,
                &scope,
            )
            .await
            .unwrap();
        assert!(col_ok.compiled, "{:?}", col_ok.diagnostics);
        assert_eq!(col_ok.warning_count, 0);

        let det_ok = driver
            .run_detector(&wt, &target, RingKind::Lhc, &scope)
            .await
            .unwrap();
        assert!(det_ok.passed, "{:?}", det_ok.diagnostics);
        assert_eq!(det_ok.passed_tests, 2);
        assert_eq!(det_ok.failed_tests, 0);
    }
}
