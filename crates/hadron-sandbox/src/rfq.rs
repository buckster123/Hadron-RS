//! Deterministic zero-token `RFQ` Pre-Injector & Brownfield Workspace Indexer (`< 100 ms`, `D16`).
//!
//! Runs `cargo metadata --no-deps --format-version 1` with a sanitized environment to separate
//! `workspace_root` from `target_package`, builds a `syn` `RepoSkeleton` + per-file `HEAD` `S3*`
//! baseline, and selects top-4 BM25/symbol-ranked `focus_files` for `Linac` `SpecArchitect`.

use crate::ast_audit;
use crate::runner::{SandboxCommandSpec, run_sandboxed_command};
use hadron_core::{
    CrateTargetKind, HadronError, HeadFileBaseline, LanguageKind, RepoSkeleton, Result,
    WorkspaceDag, WorkspacePackageMeta,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_FOCUS_FILES: usize = 4;
const MAX_RENDERED_SKELETON_CHARS: usize = 10_000;

#[derive(Debug, Deserialize)]
struct CargoMetadata {
    workspace_root: String,
    #[serde(default)]
    workspace_members: Vec<String>,
    packages: Vec<CargoPackage>,
}

#[derive(Debug, Deserialize)]
struct CargoPackage {
    id: String,
    name: String,
    manifest_path: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    targets: Vec<CargoTarget>,
    #[serde(default)]
    dependencies: Vec<CargoDependency>,
}

#[derive(Debug, Deserialize)]
struct CargoTarget {
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: Vec<String>,
    src_path: String,
}

#[derive(Debug, Deserialize)]
struct CargoDependency {
    name: String,
    #[serde(default)]
    kind: Option<String>,
}

pub async fn index_workspace(
    workspace_path: &Path,
    task: &str,
    target_package: Option<&str>,
    focus_paths: &[PathBuf],
    shared_target_dir: &Path,
    enable_landlock: bool,
) -> Result<RepoSkeleton> {
    if !workspace_path.exists() {
        return Err(HadronError::Sandbox(format!(
            "workspace_path '{}' does not exist",
            workspace_path.display()
        )));
    }

    // Notice: for `cargo metadata --no-deps`, Landlock would restrict reads above `workspace_path`
    // if the caller passed a member subdirectory (`crates/hadron-tui`) whose parent `.git` and root
    // `Cargo.toml` sit one or two directories higher! Walk upward to locate the outermost Cargo
    // workspace root first so Landlock covers the true workspace root.
    let discovered_root = discover_outermost_repo_root(workspace_path);
    let non_rust_pkgs = discover_non_rust_packages(&discovered_root);
    let has_cargo = discovered_root.join("Cargo.toml").is_file();

    // 1. Explicit `--package <wanted>` targeting a TypeScript or Python package in a pure or mixed monorepo!
    if let Some(wanted) = target_package.map(str::trim).filter(|s| !s.is_empty()) {
        let wanted_norm = wanted.replace('_', "-");
        if let Some(pkg) = non_rust_pkgs.iter().find(|p| {
            let leaf = hadron_core::go_module_short_name(&p.name);
            let dir_leaf = p
                .crate_rel_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            p.name == wanted
                || p.name.replace('_', "-") == wanted_norm
                || leaf == wanted
                || leaf.replace('_', "-") == wanted_norm
                || (!dir_leaf.is_empty()
                    && (dir_leaf == wanted || dir_leaf.replace('_', "-") == wanted_norm))
        }) {
            let is_multi = has_cargo || non_rust_pkgs.len() > 1;
            return Ok(build_non_rust_skeleton_from_meta(
                &discovered_root,
                pkg,
                is_multi,
                task,
                focus_paths,
            ));
        }
    }

    // 2. Direct path inside a specific non-Rust sub-package directory, or pure non-Rust workspace without Cargo.toml!
    if !workspace_path.join("Cargo.toml").is_file() {
        let req_canon =
            std::fs::canonicalize(workspace_path).unwrap_or_else(|_| workspace_path.to_path_buf());
        for pkg in &non_rust_pkgs {
            let pkg_abs = if pkg.crate_rel_dir.as_os_str().is_empty() {
                discovered_root.clone()
            } else {
                discovered_root.join(&pkg.crate_rel_dir)
            };
            let pkg_canon = std::fs::canonicalize(&pkg_abs).unwrap_or(pkg_abs);
            if req_canon == pkg_canon && (!has_cargo || !pkg.crate_rel_dir.as_os_str().is_empty()) {
                let is_multi = has_cargo || non_rust_pkgs.len() > 1;
                return Ok(build_non_rust_skeleton_from_meta(
                    &discovered_root,
                    pkg,
                    is_multi,
                    task,
                    focus_paths,
                ));
            }
        }
        if !has_cargo && let Some(first_pkg) = non_rust_pkgs.first() {
            let is_multi = non_rust_pkgs.len() > 1;
            return Ok(build_non_rust_skeleton_from_meta(
                &discovered_root,
                first_pkg,
                is_multi,
                task,
                focus_paths,
            ));
        }
    }

    let spec = SandboxCommandSpec {
        program: "cargo".to_string(),
        args: vec![
            "metadata".to_string(),
            "--no-deps".to_string(),
            "--format-version".to_string(),
            "1".to_string(),
        ],
        cwd: discovered_root.clone(),
        shared_target_dir: shared_target_dir.to_path_buf(),
        extra_readonly_paths: Vec::new(),
        extra_env: Vec::new(),
        proptest_cases: None,
        timeout: Duration::from_secs(20),
        enable_landlock,
    };

    let meta_opt = match run_sandboxed_command(&spec).await {
        Ok(out) if out.exit_ok => serde_json::from_str::<CargoMetadata>(&out.stdout).ok(),
        _ => None,
    };

    let Some(meta) = meta_opt else {
        return build_fallback_single_crate_skeleton(
            &discovered_root,
            task,
            target_package,
            focus_paths,
        );
    };

    let ws_root = PathBuf::from(&meta.workspace_root);
    let member_set: HashSet<&str> = meta.workspace_members.iter().map(String::as_str).collect();
    let member_pkgs: Vec<&CargoPackage> = if member_set.is_empty() {
        meta.packages.iter().collect()
    } else {
        meta.packages
            .iter()
            .filter(|p| member_set.contains(p.id.as_str()))
            .collect()
    };

    if member_pkgs.is_empty() {
        return build_fallback_single_crate_skeleton(&ws_root, task, target_package, focus_paths);
    }

    let is_multi_crate_workspace = member_pkgs.len() + non_rust_pkgs.len() > 1;
    let selected_pkg = select_target_package(&member_pkgs, workspace_path, task, target_package)?;

    let manifest_abs = PathBuf::from(&selected_pkg.manifest_path);
    let crate_abs_dir = manifest_abs
        .parent()
        .unwrap_or(ws_root.as_path())
        .to_path_buf();
    let crate_rel_dir = crate_abs_dir
        .strip_prefix(&ws_root)
        .unwrap_or_else(|_| Path::new(""))
        .to_path_buf();
    let manifest_rel_path = manifest_abs
        .strip_prefix(&ws_root)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| {
            if crate_rel_dir.as_os_str().is_empty() {
                PathBuf::from("Cargo.toml")
            } else {
                crate_rel_dir.join("Cargo.toml")
            }
        });

    let entry_rel_path = resolve_entry_rel_path(selected_pkg, &ws_root, &crate_rel_dir);
    let target_kind = classify_target_kind(selected_pkg);

    let mut skel = RepoSkeleton {
        workspace_root: ws_root.clone(),
        target_package: selected_pkg.name.clone(),
        crate_rel_dir,
        language: LanguageKind::Rust,
        target_kind,
        is_brownfield: false,
        is_multi_crate_workspace,
        entry_rel_path,
        manifest_rel_path,
        head_files: BTreeMap::new(),
        focus_files: Vec::new(),
        rendered_summary: String::new(),
    };

    populate_skeleton_from_disk(&mut skel, task, focus_paths);
    Ok(skel)
}

/// Discovers the full workspace member dependency DAG (`D19` & `D23` Polyglot), unifying
/// Cargo (`Cargo.toml`), TypeScript (`package.json` / `tsconfig.json`), and Python (`pyproject.toml`)
/// packages in pure or mixed-language monorepos.
pub async fn index_workspace_dag(
    workspace_path: &Path,
    shared_target_dir: &Path,
    enable_landlock: bool,
) -> Result<WorkspaceDag> {
    if !workspace_path.exists() {
        return Err(HadronError::Sandbox(format!(
            "workspace_path '{}' does not exist",
            workspace_path.display()
        )));
    }
    let discovered_root = discover_outermost_repo_root(workspace_path);
    let non_rust_pkgs = discover_non_rust_packages(&discovered_root);
    if !discovered_root.join("Cargo.toml").is_file() {
        return Ok(WorkspaceDag {
            workspace_root: discovered_root,
            packages: non_rust_pkgs,
        });
    }
    let spec = SandboxCommandSpec {
        program: "cargo".to_string(),
        args: vec![
            "metadata".to_string(),
            "--no-deps".to_string(),
            "--format-version".to_string(),
            "1".to_string(),
        ],
        cwd: discovered_root.clone(),
        shared_target_dir: shared_target_dir.to_path_buf(),
        extra_readonly_paths: Vec::new(),
        extra_env: Vec::new(),
        proptest_cases: None,
        timeout: Duration::from_secs(20),
        enable_landlock,
    };

    let out = run_sandboxed_command(&spec).await?;
    if !out.exit_ok {
        return Err(HadronError::Sandbox(format!(
            "`cargo metadata --no-deps` failed in '{}': {}",
            discovered_root.display(),
            out.stderr.trim()
        )));
    }
    let meta: CargoMetadata = serde_json::from_str(&out.stdout)
        .map_err(|e| HadronError::Sandbox(format!("failed parsing `cargo metadata` JSON: {e}")))?;

    let ws_root = PathBuf::from(&meta.workspace_root);
    let member_set: HashSet<&str> = meta.workspace_members.iter().map(String::as_str).collect();
    let member_pkgs: Vec<&CargoPackage> = if member_set.is_empty() {
        meta.packages.iter().collect()
    } else {
        meta.packages
            .iter()
            .filter(|p| member_set.contains(p.id.as_str()))
            .collect()
    };

    let member_names: BTreeSet<String> = member_pkgs.iter().map(|p| p.name.clone()).collect();
    let mut packages = Vec::with_capacity(member_pkgs.len());
    for pkg in member_pkgs {
        let manifest_abs = PathBuf::from(&pkg.manifest_path);
        let crate_abs_dir = manifest_abs
            .parent()
            .unwrap_or(ws_root.as_path())
            .to_path_buf();
        let crate_rel_dir = crate_abs_dir
            .strip_prefix(&ws_root)
            .unwrap_or_else(|_| Path::new(""))
            .to_path_buf();
        let manifest_rel_path = manifest_abs
            .strip_prefix(&ws_root)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| {
                if crate_rel_dir.as_os_str().is_empty() {
                    PathBuf::from("Cargo.toml")
                } else {
                    crate_rel_dir.join("Cargo.toml")
                }
            });
        let entry_rel_path = resolve_entry_rel_path(pkg, &ws_root, &crate_rel_dir);
        let target_kind = classify_target_kind(pkg);

        let mut workspace_deps: Vec<String> = pkg
            .dependencies
            .iter()
            .filter(|d| d.kind.as_deref() != Some("dev"))
            .filter(|d| member_names.contains(&d.name) && d.name != pkg.name)
            .map(|d| d.name.clone())
            .collect();
        workspace_deps.sort();
        workspace_deps.dedup();

        let (exported_symbols, module_stems, crate_doc, entry_signature_stub) =
            harvest_package_bm25_signals(&ws_root, &crate_rel_dir, &entry_rel_path);

        packages.push(WorkspacePackageMeta {
            name: pkg.name.clone(),
            language: LanguageKind::Rust,
            manifest_rel_path,
            crate_rel_dir,
            entry_rel_path,
            target_kind,
            description: pkg.description.clone(),
            workspace_deps,
            exported_symbols,
            module_stems,
            crate_doc,
            entry_signature_stub,
        });
    }
    for nr in discover_non_rust_packages(&ws_root) {
        if !packages
            .iter()
            .any(|p| p.manifest_rel_path == nr.manifest_rel_path || p.name == nr.name)
        {
            packages.push(nr);
        }
    }
    packages.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(WorkspaceDag {
        workspace_root: ws_root,
        packages,
    })
}

fn harvest_package_bm25_signals(
    ws_root: &Path,
    crate_rel_dir: &Path,
    entry_rel_path: &Path,
) -> (Vec<String>, Vec<String>, Option<String>, Option<String>) {
    let src_rel_dir = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("src")
    } else {
        crate_rel_dir.join("src")
    };

    let mut rs_files = Vec::new();
    collect_rs_files_recursive(ws_root, &src_rel_dir, &mut rs_files);
    if !rs_files.contains(&entry_rel_path.to_path_buf()) && ws_root.join(entry_rel_path).is_file() {
        rs_files.push(entry_rel_path.to_path_buf());
    }
    rs_files.sort();
    rs_files.dedup();

    let mut exported_symbols = Vec::new();
    let mut module_stems = Vec::new();
    let mut crate_doc = None;
    let mut entry_signature_stub = None;

    for rel in &rs_files {
        if let Some(stem) = rel.file_stem().and_then(|s| s.to_str())
            && !matches!(stem, "lib" | "main" | "mod")
        {
            module_stems.push(stem.to_string());
        }
        let full = ws_root.join(rel);
        let Ok(src) = std::fs::read_to_string(&full) else {
            continue;
        };
        if rel == entry_rel_path {
            let doc_lines: Vec<&str> = src
                .lines()
                .map(str::trim)
                .filter_map(|line| line.strip_prefix("//!"))
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .take(24)
                .collect();
            if !doc_lines.is_empty() {
                crate_doc = Some(doc_lines.join(" "));
            }
        }
        let is_entry = rel == entry_rel_path;
        if let Some((pub_symbols, mod_declarations, stub_opt)) =
            ast_audit::extract_fast_package_file_signals(&src, rel, is_entry)
        {
            if is_entry {
                entry_signature_stub = stub_opt;
            }
            for m in mod_declarations {
                module_stems.push(m);
            }
            for sym in pub_symbols {
                let ident = sym.split_whitespace().last().unwrap_or(&sym);
                if ident != "placeholder" {
                    exported_symbols.push(ident.to_string());
                }
            }
        }
    }

    exported_symbols.sort();
    exported_symbols.dedup();
    module_stems.sort();
    module_stems.dedup();

    (
        exported_symbols,
        module_stems,
        crate_doc,
        entry_signature_stub,
    )
}

fn discover_outermost_repo_root(start: &Path) -> PathBuf {
    let canon = std::fs::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
    let mut cur = if canon.is_file() {
        canon.parent().unwrap_or(&canon).to_path_buf()
    } else {
        canon.clone()
    };
    let mut outermost_manifest_dir = cur.clone();

    loop {
        let has_manifest = cur.join("Cargo.toml").is_file()
            || cur.join("package.json").is_file()
            || cur.join("tsconfig.json").is_file()
            || cur.join("pyproject.toml").is_file()
            || cur.join("pnpm-workspace.yaml").is_file();
        if has_manifest {
            outermost_manifest_dir = cur.clone();
        }
        if cur.join(".git").exists() {
            if has_manifest || cur.join("crates").is_dir() || cur.join("packages").is_dir() {
                return cur;
            }
            return outermost_manifest_dir;
        }
        if let Ok(txt) = std::fs::read_to_string(cur.join("Cargo.toml"))
            && txt.contains("[workspace]")
            && cur.parent().is_none_or(|p| !p.join(".git").exists())
        {
            return cur;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent.to_path_buf();
    }
    outermost_manifest_dir
}

fn select_target_package<'a>(
    member_pkgs: &[&'a CargoPackage],
    requested_path: &Path,
    task: &str,
    explicit_pkg: Option<&str>,
) -> Result<&'a CargoPackage> {
    if let Some(wanted) = explicit_pkg.map(str::trim).filter(|s| !s.is_empty()) {
        let wanted_norm = wanted.replace('_', "-");
        if let Some(found) = member_pkgs
            .iter()
            .copied()
            .find(|p| p.name == wanted || p.name.replace('_', "-") == wanted_norm)
        {
            return Ok(found);
        }
        let available: Vec<&str> = member_pkgs.iter().map(|p| p.name.as_str()).collect();
        return Err(HadronError::Config(format!(
            "target package '{wanted}' not found in workspace; available packages: [{}]",
            available.join(", ")
        )));
    }

    if member_pkgs.len() == 1 {
        return Ok(member_pkgs[0]);
    }

    // Check if `requested_path` points inside a specific member crate directory!
    let req_canon =
        std::fs::canonicalize(requested_path).unwrap_or_else(|_| requested_path.to_path_buf());
    for pkg in member_pkgs {
        if let Some(pkg_dir) = Path::new(&pkg.manifest_path).parent() {
            let pkg_canon =
                std::fs::canonicalize(pkg_dir).unwrap_or_else(|_| pkg_dir.to_path_buf());
            if req_canon == pkg_canon || req_canon.starts_with(&pkg_canon) {
                // Only match when pkg_dir is a strict subdirectory of workspace_root (not root crate itself)
                if pkg_dir.join("Cargo.toml").is_file() && req_canon == pkg_canon {
                    return Ok(pkg);
                }
            }
        }
    }

    // Check if the task explicitly names one of the workspace packages (longest name wins).
    let task_lower = task.to_lowercase();
    let mut prompt_matches: Vec<&CargoPackage> = member_pkgs
        .iter()
        .copied()
        .filter(|p| {
            let hy = p.name.to_lowercase();
            let un = hy.replace('-', "_");
            task_lower.contains(&hy) || task_lower.contains(&un)
        })
        .collect();
    prompt_matches.sort_by(|a, b| {
        b.name
            .len()
            .cmp(&a.name.len())
            .then_with(|| has_lib_target(b).cmp(&has_lib_target(a)))
    });
    if let Some(best) = prompt_matches.first() {
        return Ok(best);
    }

    // Default to primary `*-core` library crate, or first library crate in workspace.
    if let Some(core_pkg) = member_pkgs
        .iter()
        .copied()
        .find(|p| p.name.ends_with("-core") && has_lib_target(p))
    {
        return Ok(core_pkg);
    }
    if let Some(lib_pkg) = member_pkgs.iter().copied().find(|p| has_lib_target(p)) {
        return Ok(lib_pkg);
    }
    Ok(member_pkgs[0])
}

fn has_lib_target(pkg: &CargoPackage) -> bool {
    pkg.targets.iter().any(|t| {
        t.kind
            .iter()
            .any(|k| k == "lib" || k == "rlib" || k == "proc-macro")
    })
}

fn classify_target_kind(pkg: &CargoPackage) -> CrateTargetKind {
    let mut bin_names: Vec<String> = pkg
        .targets
        .iter()
        .filter(|t| t.kind.iter().any(|k| k == "bin"))
        .map(|t| {
            if t.name.trim().is_empty() {
                pkg.name.clone()
            } else {
                t.name.clone()
            }
        })
        .collect();
    bin_names.sort();
    bin_names.dedup();

    if has_lib_target(pkg) {
        CrateTargetKind::Lib { bin_names }
    } else if !bin_names.is_empty() {
        CrateTargetKind::BinOnly { bin_names }
    } else {
        CrateTargetKind::Lib {
            bin_names: Vec::new(),
        }
    }
}

fn resolve_entry_rel_path(pkg: &CargoPackage, ws_root: &Path, crate_rel_dir: &Path) -> PathBuf {
    for t in &pkg.targets {
        if t.kind
            .iter()
            .any(|k| k == "lib" || k == "rlib" || k == "proc-macro")
            && let Ok(rel) = Path::new(&t.src_path).strip_prefix(ws_root)
        {
            return rel.to_path_buf();
        }
    }
    for t in &pkg.targets {
        if t.kind.iter().any(|k| k == "bin")
            && let Ok(rel) = Path::new(&t.src_path).strip_prefix(ws_root)
        {
            return rel.to_path_buf();
        }
    }
    let default_lib = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("src/lib.rs")
    } else {
        crate_rel_dir.join("src/lib.rs")
    };
    if ws_root.join(&default_lib).is_file() {
        return default_lib;
    }
    let default_main = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("src/main.rs")
    } else {
        crate_rel_dir.join("src/main.rs")
    };
    if ws_root.join(&default_main).is_file() {
        return default_main;
    }
    default_lib
}

fn build_fallback_single_crate_skeleton(
    ws_root: &Path,
    task: &str,
    target_package: Option<&str>,
    focus_paths: &[PathBuf],
) -> Result<RepoSkeleton> {
    let pkg_name = target_package
        .map(str::to_string)
        .or_else(|| {
            std::fs::read_to_string(ws_root.join("Cargo.toml"))
                .ok()
                .and_then(|m| crate::extract_cargo_pkg_name(&m))
        })
        .unwrap_or_default();

    let has_lib = ws_root.join("src/lib.rs").is_file();
    let has_main = ws_root.join("src/main.rs").is_file();
    let (entry_rel_path, target_kind) = if !has_lib && has_main {
        (
            PathBuf::from("src/main.rs"),
            CrateTargetKind::BinOnly {
                bin_names: vec![if pkg_name.is_empty() {
                    "app".to_string()
                } else {
                    pkg_name.clone()
                }],
            },
        )
    } else {
        (PathBuf::from("src/lib.rs"), CrateTargetKind::default())
    };

    let mut skel = RepoSkeleton {
        workspace_root: ws_root.to_path_buf(),
        target_package: pkg_name,
        crate_rel_dir: PathBuf::new(),
        language: LanguageKind::Rust,
        target_kind,
        is_brownfield: false,
        is_multi_crate_workspace: false,
        entry_rel_path,
        manifest_rel_path: PathBuf::from("Cargo.toml"),
        head_files: BTreeMap::new(),
        focus_files: Vec::new(),
        rendered_summary: String::new(),
    };
    populate_skeleton_from_disk(&mut skel, task, focus_paths);
    Ok(skel)
}

fn build_non_rust_skeleton_from_meta(
    ws_root: &Path,
    meta: &WorkspacePackageMeta,
    is_multi_crate_workspace: bool,
    task: &str,
    focus_paths: &[PathBuf],
) -> RepoSkeleton {
    let mut skel = RepoSkeleton {
        workspace_root: ws_root.to_path_buf(),
        target_package: meta.name.clone(),
        crate_rel_dir: meta.crate_rel_dir.clone(),
        language: meta.language,
        target_kind: meta.target_kind.clone(),
        is_brownfield: false,
        is_multi_crate_workspace,
        entry_rel_path: meta.entry_rel_path.clone(),
        manifest_rel_path: meta.manifest_rel_path.clone(),
        head_files: BTreeMap::new(),
        focus_files: Vec::new(),
        rendered_summary: String::new(),
    };
    populate_skeleton_from_disk(&mut skel, task, focus_paths);
    skel
}

/// Discovers all TypeScript (`package.json` / `tsconfig.json`) and Python (`pyproject.toml`)
/// packages inside `ws_root` (at root, 1-level subdirs, and 2-level `packages/*`/`apps/*`/`services/*`
/// containers), wiring intra-language workspace dependencies and BM25F signals (`D19.1` / `D23`).
pub(crate) fn discover_non_rust_packages(ws_root: &Path) -> Vec<WorkspacePackageMeta> {
    let mut candidate_dirs: Vec<PathBuf> = vec![PathBuf::new()];
    if let Ok(entries) = std::fs::read_dir(ws_root) {
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|e| {
                let fname = e.file_name();
                let s = fname.to_string_lossy();
                if matches!(
                    s.as_ref(),
                    ".git"
                        | ".hadron"
                        | "target"
                        | "node_modules"
                        | ".venv"
                        | "venv"
                        | "dist"
                        | "build"
                        | "__pycache__"
                        | "tests"
                        | "src"
                        | "docs"
                        | "benchmarks"
                        | "config"
                        | "deploy"
                        | "scripts"
                ) {
                    return None;
                }
                e.file_type().ok().filter(|ft| ft.is_dir())?;
                Some(PathBuf::from(fname))
            })
            .collect();
        subdirs.sort();
        for rel in subdirs {
            let name_str = rel.to_string_lossy().into_owned();
            candidate_dirs.push(rel.clone());
            if matches!(
                name_str.as_str(),
                "packages"
                    | "apps"
                    | "services"
                    | "python"
                    | "web"
                    | "clients"
                    | "workers"
                    | "cmd"
                    | "pkg"
                    | "internal"
                    | "go"
                    | "modules"
            ) && let Ok(nested) = std::fs::read_dir(ws_root.join(&rel))
            {
                let mut nested_dirs: Vec<PathBuf> = nested
                    .flatten()
                    .filter_map(|ne| {
                        let nfname = ne.file_name();
                        let ns = nfname.to_string_lossy();
                        if ns.starts_with('.') || ns == "node_modules" {
                            return None;
                        }
                        ne.file_type().ok().filter(|ft| ft.is_dir())?;
                        Some(rel.join(nfname))
                    })
                    .collect();
                nested_dirs.sort();
                candidate_dirs.extend(nested_dirs);
            }
        }
    }

    // Also harvest explicit `use (...)` directories from `go.work` at `ws_root` (`D23.1`).
    for use_rel in parse_go_work_use_dirs(ws_root) {
        if !candidate_dirs.contains(&use_rel) {
            candidate_dirs.push(use_rel);
        }
    }

    let mut raw_pkgs: Vec<(WorkspacePackageMeta, Vec<String>)> = Vec::new();
    for rel_dir in candidate_dirs {
        let abs_dir = if rel_dir.as_os_str().is_empty() {
            ws_root.to_path_buf()
        } else {
            ws_root.join(&rel_dir)
        };
        if let Some((ts_meta, ts_deps)) = try_build_ts_package_meta(ws_root, &rel_dir, &abs_dir) {
            raw_pkgs.push((ts_meta, ts_deps));
        }
        if let Some((py_meta, py_deps)) = try_build_py_package_meta(ws_root, &rel_dir, &abs_dir) {
            raw_pkgs.push((py_meta, py_deps));
        }
        if let Some((go_meta, go_deps)) = try_build_go_package_meta(ws_root, &rel_dir, &abs_dir) {
            raw_pkgs.push((go_meta, go_deps));
        }
        if let Some((c_meta, c_deps)) = try_build_c_package_meta(ws_root, &rel_dir, &abs_dir) {
            raw_pkgs.push((c_meta, c_deps));
        }
    }

    let known_names: BTreeMap<String, String> = raw_pkgs
        .iter()
        .flat_map(|(m, _)| {
            let leaf = hadron_core::go_module_short_name(&m.name).to_string();
            [
                (m.name.clone(), m.name.clone()),
                (m.name.replace('_', "-"), m.name.clone()),
                (leaf.clone(), m.name.clone()),
                (leaf.replace('_', "-"), m.name.clone()),
            ]
        })
        .collect();

    let mut out = Vec::with_capacity(raw_pkgs.len());
    for (mut meta, declared_deps) in raw_pkgs {
        let mut ws_deps = Vec::new();
        for dep in declared_deps {
            let norm = dep.replace('_', "-");
            if let Some(canon) = known_names.get(&dep).or_else(|| known_names.get(&norm))
                && canon != &meta.name
            {
                ws_deps.push(canon.clone());
            }
        }
        ws_deps.sort();
        ws_deps.dedup();
        meta.workspace_deps = ws_deps;
        out.push(meta);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn try_build_ts_package_meta(
    ws_root: &Path,
    crate_rel_dir: &Path,
    abs_dir: &Path,
) -> Option<(WorkspacePackageMeta, Vec<String>)> {
    let has_pkg_json = abs_dir.join("package.json").is_file();
    let has_tsconfig = abs_dir.join("tsconfig.json").is_file();
    if !has_pkg_json && !has_tsconfig {
        return None;
    }

    let pkg_json = std::fs::read_to_string(abs_dir.join("package.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());

    let src_rel_dir = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("src")
    } else {
        crate_rel_dir.join("src")
    };
    let mut ts_files = Vec::new();
    collect_ext_files_recursive(ws_root, &src_rel_dir, &["ts", "tsx", "mts"], &mut ts_files);
    ts_files.sort();
    ts_files.dedup();

    // Skip root `package.json` if it is purely a monorepo `"workspaces"` aggregator with zero `src/*.ts`!
    let has_workspaces_field = pkg_json
        .as_ref()
        .is_some_and(|v| !v["workspaces"].is_null());
    if has_workspaces_field && ts_files.is_empty() {
        return None;
    }
    // Also skip root `package.json` if a root `Cargo.toml` exists and root has no `.ts` files and no `tsconfig.json`.
    if crate_rel_dir.as_os_str().is_empty()
        && ws_root.join("Cargo.toml").is_file()
        && ts_files.is_empty()
        && !has_tsconfig
    {
        return None;
    }

    let fallback_name = crate_rel_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("ts-package");
    let name = pkg_json
        .as_ref()
        .and_then(|v| v["name"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_string();
    let description = pkg_json
        .as_ref()
        .and_then(|v| v["description"].as_str())
        .map(str::to_string);

    let mut declared_deps = Vec::new();
    if let Some(deps_obj) = pkg_json
        .as_ref()
        .and_then(|v| v["dependencies"].as_object())
    {
        for k in deps_obj.keys() {
            declared_deps.push(k.clone());
        }
    }

    let entry_file =
        if abs_dir.join("src/index.ts").is_file() || !abs_dir.join("src/main.ts").is_file() {
            "src/index.ts"
        } else {
            "src/main.ts"
        };
    let entry_rel_path = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from(entry_file)
    } else {
        crate_rel_dir.join(entry_file)
    };
    let manifest_fname = if has_pkg_json {
        "package.json"
    } else {
        "tsconfig.json"
    };
    let manifest_rel_path = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from(manifest_fname)
    } else {
        crate_rel_dir.join(manifest_fname)
    };

    let mut exported_symbols = Vec::new();
    let mut module_stems = Vec::new();
    let mut crate_doc = None;
    let mut entry_signature_stub = None;

    for rel in &ts_files {
        if let Some(stem) = rel.file_stem().and_then(|s| s.to_str())
            && !matches!(stem, "index" | "main")
        {
            module_stems.push(stem.to_string());
        }
        let Ok(src) = std::fs::read_to_string(ws_root.join(rel)) else {
            continue;
        };
        let base = crate::ts_driver::extract_ts_head_baseline(&src, rel);
        if *rel == entry_rel_path {
            entry_signature_stub = Some(base.signature_stub.clone());
            let doc_lines: Vec<&str> = src
                .lines()
                .take(20)
                .map(str::trim)
                .filter(|l| l.starts_with("//") || l.starts_with("/*") || l.starts_with('*'))
                .map(|l| {
                    l.trim_start_matches(['/', '*', ' '])
                        .trim_end_matches("*/")
                        .trim()
                })
                .filter(|l| !l.is_empty())
                .collect();
            if !doc_lines.is_empty() {
                crate_doc = Some(doc_lines.join(" "));
            }
        }
        for sym in base.pub_symbols {
            let ident = sym.split_whitespace().last().unwrap_or(&sym);
            if ident != "placeholder" {
                exported_symbols.push(ident.to_string());
            }
        }
    }
    exported_symbols.sort();
    exported_symbols.dedup();
    module_stems.sort();
    module_stems.dedup();

    Some((
        WorkspacePackageMeta {
            name,
            language: LanguageKind::TypeScript,
            manifest_rel_path,
            crate_rel_dir: crate_rel_dir.to_path_buf(),
            entry_rel_path,
            target_kind: CrateTargetKind::default(),
            description,
            workspace_deps: Vec::new(),
            exported_symbols,
            module_stems,
            crate_doc,
            entry_signature_stub,
        },
        declared_deps,
    ))
}

fn try_build_py_package_meta(
    ws_root: &Path,
    crate_rel_dir: &Path,
    abs_dir: &Path,
) -> Option<(WorkspacePackageMeta, Vec<String>)> {
    let pyproject_path = abs_dir.join("pyproject.toml");
    if !pyproject_path.is_file() {
        return None;
    }
    let raw_toml = std::fs::read_to_string(&pyproject_path).ok()?;
    let parsed: toml::Value = toml::from_str(&raw_toml).ok()?;
    let project_tbl = parsed.get("project").and_then(toml::Value::as_table);

    let src_rel_dir = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("src")
    } else {
        crate_rel_dir.join("src")
    };
    let mut py_files = Vec::new();
    collect_ext_files_recursive(ws_root, &src_rel_dir, &["py", "pyi"], &mut py_files);
    py_files.sort();
    py_files.dedup();

    // Skip pure `uv` workspace root aggregators lacking `[project]` and lacking `src/**/*.py`.
    if project_tbl.is_none() && py_files.is_empty() {
        return None;
    }

    let fallback_name = crate_rel_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("py-package");
    let name = project_tbl
        .and_then(|t| t.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_string();
    let description = project_tbl
        .and_then(|t| t.get("description"))
        .and_then(toml::Value::as_str)
        .map(str::to_string);

    let mut declared_deps = Vec::new();
    if let Some(deps_arr) = project_tbl
        .and_then(|t| t.get("dependencies"))
        .and_then(toml::Value::as_array)
    {
        for item in deps_arr {
            if let Some(spec) = item.as_str() {
                let pkg_part = spec
                    .split(['>', '<', '=', '!', '~', '[', ';', ' '])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !pkg_part.is_empty() {
                    declared_deps.push(pkg_part.to_string());
                }
            }
        }
    }

    let pkg_snake = name.replace('-', "_");
    let entry_in_pkg = if abs_dir
        .join("src")
        .join(&pkg_snake)
        .join("__init__.py")
        .is_file()
    {
        PathBuf::from("src").join(&pkg_snake).join("__init__.py")
    } else if let Some(existing_sub_init) = discover_single_src_subpackage_init(abs_dir) {
        existing_sub_init
    } else if abs_dir.join("src/__init__.py").is_file() {
        PathBuf::from("src/__init__.py")
    } else {
        PathBuf::from("src").join(&pkg_snake).join("__init__.py")
    };
    let entry_rel_path = if crate_rel_dir.as_os_str().is_empty() {
        entry_in_pkg
    } else {
        crate_rel_dir.join(entry_in_pkg)
    };
    let manifest_rel_path = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("pyproject.toml")
    } else {
        crate_rel_dir.join("pyproject.toml")
    };

    let mut exported_symbols = Vec::new();
    let mut module_stems = Vec::new();
    let mut crate_doc = None;
    let mut entry_signature_stub = None;

    for rel in &py_files {
        if let Some(stem) = rel.file_stem().and_then(|s| s.to_str())
            && stem != "__init__"
        {
            module_stems.push(stem.to_string());
        }
        let Ok(src) = std::fs::read_to_string(ws_root.join(rel)) else {
            continue;
        };
        let base = crate::py_driver::extract_py_head_baseline(&src, rel);
        if *rel == entry_rel_path {
            entry_signature_stub = Some(base.signature_stub.clone());
            if let Some(doc) = extract_leading_py_docstring(&src) {
                crate_doc = Some(doc);
            }
        }
        for sym in base.pub_symbols {
            let ident = sym
                .strip_prefix("__all__:")
                .or_else(|| sym.split_whitespace().last())
                .unwrap_or(&sym);
            if ident != "placeholder" {
                exported_symbols.push(ident.to_string());
            }
        }
    }
    exported_symbols.sort();
    exported_symbols.dedup();
    module_stems.sort();
    module_stems.dedup();

    Some((
        WorkspacePackageMeta {
            name,
            language: LanguageKind::Python,
            manifest_rel_path,
            crate_rel_dir: crate_rel_dir.to_path_buf(),
            entry_rel_path,
            target_kind: CrateTargetKind::default(),
            description,
            workspace_deps: Vec::new(),
            exported_symbols,
            module_stems,
            crate_doc,
            entry_signature_stub,
        },
        declared_deps,
    ))
}

fn discover_single_src_subpackage_init(abs_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(abs_dir.join("src")).ok()?;
    let mut found = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() && p.join("__init__.py").is_file() {
            found.push(PathBuf::from("src").join(e.file_name()).join("__init__.py"));
        }
    }
    found.sort();
    (found.len() == 1).then(|| found.remove(0))
}

fn extract_leading_py_docstring(src: &str) -> Option<String> {
    let trimmed = src.trim_start();
    for quote in ["\"\"\"", "'''"] {
        if let Some(after) = trimmed.strip_prefix(quote)
            && let Some(end) = after.find(quote)
        {
            let doc = after[..end]
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !doc.is_empty() {
                return Some(doc);
            }
        }
    }
    None
}

fn parse_go_work_use_dirs(ws_root: &Path) -> Vec<PathBuf> {
    let Ok(raw) = std::fs::read_to_string(ws_root.join("go.work")) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    let mut in_use_block = false;
    for line in raw.lines() {
        let clean = line.split("//").next().unwrap_or("").trim();
        if clean.is_empty() {
            continue;
        }
        if clean.starts_with("use (") || clean == "use(" {
            in_use_block = true;
            continue;
        }
        if in_use_block && clean == ")" {
            in_use_block = false;
            continue;
        }
        let dir_tok = if in_use_block {
            Some(clean)
        } else {
            clean.strip_prefix("use ").map(str::trim)
        };
        if let Some(tok) = dir_tok {
            let unquoted = tok.trim_matches('"').trim_start_matches("./").trim();
            if unquoted.is_empty() || unquoted == "." {
                dirs.push(PathBuf::new());
            } else {
                let rel = PathBuf::from(unquoted);
                if ws_root.join(&rel).is_dir() {
                    dirs.push(rel);
                }
            }
        }
    }
    dirs
}

fn try_build_go_package_meta(
    ws_root: &Path,
    crate_rel_dir: &Path,
    abs_dir: &Path,
) -> Option<(WorkspacePackageMeta, Vec<String>)> {
    let go_mod_path = abs_dir.join("go.mod");
    if !go_mod_path.is_file() {
        return None;
    }
    let raw_mod = std::fs::read_to_string(&go_mod_path).ok()?;
    let mut module_path: Option<String> = None;
    let mut declared_deps = Vec::new();
    let mut in_require_block = false;

    for line in raw_mod.lines() {
        let clean = line.split("//").next().unwrap_or("").trim();
        if clean.is_empty() {
            continue;
        }
        if let Some(rest) = clean.strip_prefix("module ") {
            let m = rest.trim().trim_matches('"');
            if !m.is_empty() {
                module_path = Some(m.to_string());
            }
            continue;
        }
        if clean.starts_with("require (") || clean == "require(" {
            in_require_block = true;
            continue;
        }
        if in_require_block && clean == ")" {
            in_require_block = false;
            continue;
        }
        let req_line = if in_require_block {
            Some(clean)
        } else {
            clean.strip_prefix("require ").map(str::trim)
        };
        if let Some(rline) = req_line
            && let Some(dep_mod) = rline.split_whitespace().next()
        {
            declared_deps.push(dep_mod.trim_matches('"').to_string());
        }
    }

    let fallback_name = crate_rel_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("go-module");
    let name = module_path.unwrap_or_else(|| fallback_name.to_string());
    let short_leaf = hadron_core::go_module_short_name(&name).replace('-', "_");

    let mut dir_go_files: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(abs_dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file()
                && p.extension().and_then(|x| x.to_str()) == Some("go")
                && !LanguageKind::is_go_test_path(&p)
            {
                let rel = if crate_rel_dir.as_os_str().is_empty() {
                    PathBuf::from(e.file_name())
                } else {
                    crate_rel_dir.join(e.file_name())
                };
                dir_go_files.push(rel);
            }
        }
    }
    dir_go_files.sort();

    let contract_cand = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("contract.go")
    } else {
        crate_rel_dir.join("contract.go")
    };
    let leaf_cand = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from(format!("{short_leaf}.go"))
    } else {
        crate_rel_dir.join(format!("{short_leaf}.go"))
    };
    let entry_rel_path = if dir_go_files.contains(&contract_cand) {
        contract_cand
    } else if dir_go_files.contains(&leaf_cand) {
        leaf_cand
    } else if let Some(non_main) = dir_go_files
        .iter()
        .find(|p| p.file_name().and_then(|n| n.to_str()) != Some("main.go"))
    {
        non_main.clone()
    } else if let Some(first) = dir_go_files.first() {
        first.clone()
    } else {
        contract_cand
    };

    let manifest_rel_path = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("go.mod")
    } else {
        crate_rel_dir.join("go.mod")
    };

    let mut all_go_files = Vec::new();
    collect_ext_files_recursive(ws_root, crate_rel_dir, &["go"], &mut all_go_files);
    all_go_files.sort();
    all_go_files.dedup();

    let mut exported_symbols = Vec::new();
    let mut module_stems = Vec::new();
    let mut crate_doc = None;
    let mut entry_signature_stub = None;

    for rel in &all_go_files {
        if LanguageKind::is_go_test_path(rel) {
            continue;
        }
        if let Some(stem) = rel.file_stem().and_then(|s| s.to_str())
            && !matches!(stem, "contract" | "doc" | "main")
        {
            module_stems.push(stem.to_string());
        }
        let Ok(src) = std::fs::read_to_string(ws_root.join(rel)) else {
            continue;
        };
        let base = crate::go_ast::extract_go_head_baseline(&src, rel);
        if *rel == entry_rel_path {
            entry_signature_stub = Some(base.signature_stub.clone());
            let doc_lines: Vec<&str> = src
                .lines()
                .take(15)
                .map(str::trim)
                .filter(|l| l.starts_with("//"))
                .map(|l| l.trim_start_matches('/').trim())
                .filter(|l| !l.is_empty())
                .collect();
            if !doc_lines.is_empty() {
                crate_doc = Some(doc_lines.join(" "));
            }
        }
        for sym in base.pub_symbols {
            let ident = sym.split_whitespace().last().unwrap_or(&sym);
            exported_symbols.push(ident.to_string());
        }
    }
    exported_symbols.sort();
    exported_symbols.dedup();
    module_stems.sort();
    module_stems.dedup();

    Some((
        WorkspacePackageMeta {
            name,
            language: LanguageKind::Go,
            manifest_rel_path,
            crate_rel_dir: crate_rel_dir.to_path_buf(),
            entry_rel_path,
            target_kind: CrateTargetKind::default(),
            description: crate_doc.clone(),
            workspace_deps: Vec::new(),
            exported_symbols,
            module_stems,
            crate_doc,
            entry_signature_stub,
        },
        declared_deps,
    ))
}

fn try_build_c_package_meta(
    ws_root: &Path,
    crate_rel_dir: &Path,
    abs_dir: &Path,
) -> Option<(WorkspacePackageMeta, Vec<String>)> {
    if abs_dir.join("Cargo.toml").is_file()
        || abs_dir.join("package.json").is_file()
        || abs_dir.join("tsconfig.json").is_file()
        || abs_dir.join("pyproject.toml").is_file()
        || abs_dir.join("go.mod").is_file()
    {
        return None;
    }

    let has_cmake = abs_dir.join("CMakeLists.txt").is_file();
    let has_makefile = abs_dir.join("Makefile").is_file();
    let inc_rel_dir = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("include")
    } else {
        crate_rel_dir.join("include")
    };
    let src_rel_dir = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("src")
    } else {
        crate_rel_dir.join("src")
    };

    let mut c_headers = Vec::new();
    collect_ext_files_recursive(ws_root, &inc_rel_dir, &["h"], &mut c_headers);
    c_headers.sort();
    c_headers.dedup();

    let mut c_sources = Vec::new();
    collect_ext_files_recursive(ws_root, &src_rel_dir, &["c", "h"], &mut c_sources);
    c_sources.sort();
    c_sources.dedup();

    if !has_cmake && !has_makefile && c_headers.is_empty() && c_sources.is_empty() {
        return None;
    }

    let fallback_name = crate_rel_dir
        .file_name()
        .and_then(|s| s.to_str())
        .or_else(|| ws_root.file_name().and_then(|s| s.to_str()))
        .unwrap_or("c-module")
        .to_string();

    let contract_cand = inc_rel_dir.join("contract.h");
    let entry_rel_path = if c_headers.contains(&contract_cand) {
        contract_cand
    } else if let Some(first_h) = c_headers.first() {
        first_h.clone()
    } else if let Some(src_h) = c_sources
        .iter()
        .find(|p| p.extension().and_then(|e| e.to_str()) == Some("h"))
    {
        src_h.clone()
    } else {
        contract_cand
    };

    let manifest_fname = if has_cmake {
        "CMakeLists.txt"
    } else {
        "Makefile"
    };
    let manifest_rel_path = if crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from(manifest_fname)
    } else {
        crate_rel_dir.join(manifest_fname)
    };

    let mut exported_symbols = Vec::new();
    let mut module_stems = Vec::new();
    let mut entry_signature_stub = None;

    for rel in c_headers.iter().chain(c_sources.iter()) {
        if let Some(stem) = rel.file_stem().and_then(|s| s.to_str())
            && !matches!(stem, "contract" | "main")
        {
            module_stems.push(stem.to_string());
        }
        let Ok(src) = std::fs::read_to_string(ws_root.join(rel)) else {
            continue;
        };
        let base = crate::c_ast::extract_c_head_baseline(&src, rel);
        if *rel == entry_rel_path {
            entry_signature_stub = Some(base.signature_stub.clone());
        }
        for sym in base.pub_symbols {
            let ident = sym.split_whitespace().last().unwrap_or(&sym);
            exported_symbols.push(ident.to_string());
        }
    }
    exported_symbols.sort();
    exported_symbols.dedup();
    module_stems.sort();
    module_stems.dedup();

    Some((
        WorkspacePackageMeta {
            name: fallback_name,
            language: LanguageKind::C,
            manifest_rel_path,
            crate_rel_dir: crate_rel_dir.to_path_buf(),
            entry_rel_path,
            target_kind: CrateTargetKind::default(),
            description: None,
            workspace_deps: Vec::new(),
            exported_symbols,
            module_stems,
            crate_doc: None,
            entry_signature_stub,
        },
        Vec::new(),
    ))
}

fn populate_skeleton_from_disk(skel: &mut RepoSkeleton, task: &str, focus_paths: &[PathBuf]) {
    let src_root = skel.src_root();
    let tests_root = skel.tests_root();

    if skel.language == LanguageKind::TypeScript {
        let mut ts_files = Vec::new();
        collect_ext_files_recursive(
            &skel.workspace_root,
            &src_root,
            &["ts", "tsx", "mts"],
            &mut ts_files,
        );
        collect_ext_files_recursive(
            &skel.workspace_root,
            &tests_root,
            &["ts", "tsx", "mts"],
            &mut ts_files,
        );
        ts_files.sort();
        ts_files.dedup();
        for rel in ts_files {
            let full = skel.workspace_root.join(&rel);
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let base = crate::ts_driver::extract_ts_head_baseline(&src, &rel);
            skel.head_files.insert(rel, base);
        }
    } else if skel.language == LanguageKind::Python {
        let mut py_files = Vec::new();
        collect_ext_files_recursive(
            &skel.workspace_root,
            &src_root,
            &["py", "pyi"],
            &mut py_files,
        );
        collect_ext_files_recursive(
            &skel.workspace_root,
            &tests_root,
            &["py", "pyi"],
            &mut py_files,
        );
        py_files.sort();
        py_files.dedup();
        for rel in py_files {
            let full = skel.workspace_root.join(&rel);
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let base = crate::py_driver::extract_py_head_baseline(&src, &rel);
            skel.head_files.insert(rel, base);
        }
    } else if skel.language == LanguageKind::Go {
        let mut go_files = Vec::new();
        collect_ext_files_recursive(
            &skel.workspace_root,
            &skel.crate_rel_dir,
            &["go"],
            &mut go_files,
        );
        go_files.sort();
        go_files.dedup();
        for rel in go_files {
            if let Some(parent) = rel.parent()
                && parent != skel.crate_rel_dir
                && skel.workspace_root.join(parent).join("go.mod").is_file()
            {
                continue;
            }
            let full = skel.workspace_root.join(&rel);
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let base = crate::go_ast::extract_go_head_baseline(&src, &rel);
            skel.head_files.insert(rel, base);
        }
    } else if skel.language == LanguageKind::C {
        let inc_root = if skel.crate_rel_dir.as_os_str().is_empty() {
            PathBuf::from("include")
        } else {
            skel.crate_rel_dir.join("include")
        };
        let mut c_files = Vec::new();
        collect_ext_files_recursive(&skel.workspace_root, &inc_root, &["h"], &mut c_files);
        collect_ext_files_recursive(&skel.workspace_root, &src_root, &["c", "h"], &mut c_files);
        collect_ext_files_recursive(&skel.workspace_root, &tests_root, &["c", "h"], &mut c_files);
        c_files.sort();
        c_files.dedup();
        for rel in c_files {
            let full = skel.workspace_root.join(&rel);
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            let base = crate::c_ast::extract_c_head_baseline(&src, &rel);
            skel.head_files.insert(rel, base);
        }
    } else {
        let mut rs_files = Vec::new();
        collect_rs_files_recursive(&skel.workspace_root, &src_root, &mut rs_files);
        collect_rs_files_recursive(&skel.workspace_root, &tests_root, &mut rs_files);
        rs_files.sort();
        rs_files.dedup();

        for rel in rs_files {
            let full = skel.workspace_root.join(&rel);
            let Ok(src) = std::fs::read_to_string(&full) else {
                continue;
            };
            if let Ok(base) = ast_audit::extract_head_file_baseline(&src, &rel) {
                skel.head_files.insert(rel, base);
            }
        }
    }

    let c_inc_root = if skel.crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("include")
    } else {
        skel.crate_rel_dir.join("include")
    };
    let is_src_head_file = |k: &Path| -> bool {
        if skel.language == LanguageKind::Go {
            (skel.crate_rel_dir.as_os_str().is_empty() || k.starts_with(&skel.crate_rel_dir))
                && k.extension().and_then(|e| e.to_str()) == Some("go")
                && !LanguageKind::is_go_test_path(k)
        } else if skel.language == LanguageKind::C {
            k.starts_with(&src_root) || k.starts_with(&c_inc_root)
        } else {
            k.starts_with(&src_root)
        }
    };
    let is_test_head_file = |k: &Path| -> bool {
        if skel.language == LanguageKind::Go {
            (skel.crate_rel_dir.as_os_str().is_empty() || k.starts_with(&skel.crate_rel_dir))
                && LanguageKind::is_go_test_path(k)
        } else {
            k.starts_with(&tests_root)
        }
    };

    let src_file_count = skel
        .head_files
        .keys()
        .filter(|k| is_src_head_file(k))
        .count();
    let test_file_count = skel
        .head_files
        .keys()
        .filter(|k| is_test_head_file(k))
        .count();
    let total_src_loc: usize = skel
        .head_files
        .iter()
        .filter(|(k, _)| is_src_head_file(k))
        .map(|(_, b)| b.loc)
        .sum();
    let non_placeholder_syms = skel
        .head_files
        .values()
        .flat_map(|b| &b.pub_symbols)
        .filter(|s| {
            !matches!(
                s.as_str(),
                "fn placeholder" | "export placeholder" | "def placeholder"
            )
        })
        .count();

    skel.is_brownfield = src_file_count >= 2
        || test_file_count >= 1
        || total_src_loc > 8
        || (skel.is_multi_crate_workspace && non_placeholder_syms >= 1);

    // Rank top-K (`<= 4`) existing `src/**/*.rs` focus files (excluding `entry_rel_path`, which
    // is already hydrated directly in `contract_files`).
    let mut chosen: Vec<PathBuf> = Vec::new();
    for hint in focus_paths {
        let norm = skel.normalize_crate_rel_path(hint);
        if norm != skel.entry_rel_path
            && skel.head_files.contains_key(&norm)
            && !chosen.contains(&norm)
            && chosen.len() < MAX_FOCUS_FILES
        {
            chosen.push(norm);
        }
    }

    if chosen.len() < MAX_FOCUS_FILES {
        let query_terms = tokenize_query_terms(task);
        let mut scored: Vec<(i64, PathBuf)> = skel
            .head_files
            .iter()
            .filter(|(rel, _)| {
                is_src_head_file(rel) && **rel != skel.entry_rel_path && !chosen.contains(*rel)
            })
            .map(|(rel, base)| (score_file_relevance(rel, base, &query_terms), rel.clone()))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (score, rel) in scored {
            if chosen.len() >= MAX_FOCUS_FILES {
                break;
            }
            if score > 0 || chosen.is_empty() {
                chosen.push(rel);
            }
        }
    }
    skel.focus_files = chosen;

    if skel.is_brownfield {
        skel.rendered_summary = render_skeleton_markdown(skel, total_src_loc);
    }
}

fn collect_rs_files_recursive(ws_root: &Path, rel_dir: &Path, out: &mut Vec<PathBuf>) {
    collect_ext_files_recursive(ws_root, rel_dir, &["rs"], out);
}

pub(crate) fn collect_ext_files_recursive(
    ws_root: &Path,
    rel_dir: &Path,
    exts: &[&str],
    out: &mut Vec<PathBuf>,
) {
    let abs = ws_root.join(rel_dir);
    let Ok(entries) = std::fs::read_dir(abs) else {
        return;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let name = fname.to_string_lossy();
        if matches!(
            name.as_ref(),
            "node_modules"
                | ".venv"
                | "venv"
                | "target"
                | ".git"
                | ".hadron"
                | "__pycache__"
                | ".pytest_cache"
                | ".ruff_cache"
                | "dist"
                | "build"
        ) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        let rel = rel_dir.join(&fname);
        if ft.is_dir() {
            collect_ext_files_recursive(ws_root, &rel, exts, out);
        } else if ft.is_file()
            && let Some(ext) = p.extension().and_then(|e| e.to_str())
            && exts.contains(&ext)
        {
            out.push(rel);
        }
    }
}

fn tokenize_query_terms(text: &str) -> Vec<String> {
    const STOPWORDS: &[&str] = &[
        "the",
        "and",
        "for",
        "with",
        "that",
        "this",
        "from",
        "into",
        "add",
        "implement",
        "build",
        "create",
        "module",
        "rust",
        "crate",
        "function",
        "struct",
        "trait",
        "test",
        "tests",
        "zero",
        "clean",
        "support",
        "using",
    ];
    let mut terms: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 3 && !STOPWORDS.contains(&w.as_str()))
        .collect();
    terms.sort();
    terms.dedup();
    terms
}

fn score_file_relevance(rel: &Path, base: &HeadFileBaseline, terms: &[String]) -> i64 {
    if terms.is_empty() {
        return base.pub_symbols.len() as i64;
    }
    let path_lower = rel.to_string_lossy().to_ascii_lowercase();
    let stem_lower = rel
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let syms_lower = base.pub_symbols.join(" ").to_ascii_lowercase();
    let stub_lower = base.signature_stub.to_ascii_lowercase();

    let mut score = 0i64;
    for t in terms {
        if stem_lower == *t {
            score += 40;
        } else if path_lower.contains(t) {
            score += 20;
        }
        if syms_lower.contains(t) {
            score += 12;
        }
        if stub_lower.contains(t) {
            score += 4;
        }
    }
    score
}

fn render_skeleton_markdown(skel: &RepoSkeleton, total_src_loc: usize) -> String {
    let mut out = String::new();
    let crate_dir_disp = if skel.crate_rel_dir.as_os_str().is_empty() {
        ".".to_string()
    } else {
        skel.crate_rel_dir.display().to_string()
    };
    out.push_str(&format!(
        "Target Package: `{}` (crate_dir: `{}`, multi_crate_workspace: `{}`, head_files: {}, src_loc: {})\n",
        skel.target_package,
        crate_dir_disp,
        skel.is_multi_crate_workspace,
        skel.head_files.len(),
        total_src_loc
    ));
    out.push_str(
        "Pre-existing `HEAD` files (AmbientReadOnly unless selected as DeltaContract / Focus):\n",
    );
    for (rel, base) in &skel.head_files {
        out.push_str(&format!(
            "- `{}` ({} LOC, {} fns, {} asserts)\n",
            rel.display(),
            base.loc,
            base.total_fn_count,
            base.assertion_count
        ));
    }
    let fence = match skel.language {
        LanguageKind::Rust => "rust",
        LanguageKind::TypeScript => "ts",
        LanguageKind::Python => "python",
        LanguageKind::Go => "go",
        LanguageKind::C => "c",
    };
    let c_inc_dir = if skel.crate_rel_dir.as_os_str().is_empty() {
        PathBuf::from("include")
    } else {
        skel.crate_rel_dir.join("include")
    };
    out.push_str("\nPublic / Crate Signatures (`HEAD` `RepoSkeleton`):\n");
    for (rel, base) in &skel.head_files {
        let is_src = if skel.language == LanguageKind::Go {
            rel.extension().and_then(|e| e.to_str()) == Some("go")
                && !LanguageKind::is_go_test_path(rel)
        } else if skel.language == LanguageKind::C {
            rel.starts_with(skel.src_root()) || rel.starts_with(&c_inc_dir)
        } else {
            rel.starts_with(skel.src_root())
        };
        if !is_src || base.signature_stub.trim().is_empty() {
            continue;
        }
        let block = format!(
            "### `{}`\n```{fence}\n{}\n```\n",
            rel.display(),
            base.signature_stub.trim()
        );
        if out.len() + block.len() > MAX_RENDERED_SKELETON_CHARS {
            out.push_str("// ... (additional signatures omitted to fit RF context budget)\n");
            break;
        }
        out.push_str(&block);
    }
    out
}
