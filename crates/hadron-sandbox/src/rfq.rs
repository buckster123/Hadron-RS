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
    let discovered_root = discover_outermost_cargo_root(workspace_path);
    if !discovered_root.join("Cargo.toml").is_file()
        && (workspace_path.join("package.json").is_file()
            || workspace_path.join("tsconfig.json").is_file())
    {
        return build_typescript_single_package_skeleton(
            workspace_path,
            task,
            target_package,
            focus_paths,
        );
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

    let is_multi_crate_workspace = member_pkgs.len() > 1;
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

/// Discovers the full Cargo workspace member dependency DAG (`cargo metadata --no-deps`, `D19`),
/// recording only normal & build dependencies between workspace members (excluding `dev-dependencies`).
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
    let discovered_root = discover_outermost_cargo_root(workspace_path);
    if !discovered_root.join("Cargo.toml").is_file()
        && (workspace_path.join("package.json").is_file()
            || workspace_path.join("tsconfig.json").is_file())
    {
        return Ok(build_typescript_workspace_dag(workspace_path));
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

fn discover_outermost_cargo_root(start: &Path) -> PathBuf {
    let canon = std::fs::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
    let mut cur = if canon.is_file() {
        canon.parent().unwrap_or(&canon).to_path_buf()
    } else {
        canon.clone()
    };
    let mut outermost_manifest_dir = cur.clone();

    loop {
        if cur.join("Cargo.toml").is_file() {
            outermost_manifest_dir = cur.clone();
            if let Ok(txt) = std::fs::read_to_string(cur.join("Cargo.toml"))
                && txt.contains("[workspace]")
            {
                return cur;
            }
        }
        if cur.join(".git").exists() {
            return outermost_manifest_dir;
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

fn build_typescript_single_package_skeleton(
    ws_root: &Path,
    task: &str,
    target_package: Option<&str>,
    focus_paths: &[PathBuf],
) -> Result<RepoSkeleton> {
    let pkg_json = std::fs::read_to_string(ws_root.join("package.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
    let pkg_name = target_package
        .map(str::to_string)
        .or_else(|| {
            pkg_json
                .as_ref()
                .and_then(|v| v["name"].as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "ts-app".to_string());
    let entry_rel_path =
        if ws_root.join("src/index.ts").is_file() || !ws_root.join("src/main.ts").is_file() {
            PathBuf::from("src/index.ts")
        } else {
            PathBuf::from("src/main.ts")
        };
    let mut skel = RepoSkeleton {
        workspace_root: ws_root.to_path_buf(),
        target_package: pkg_name,
        crate_rel_dir: PathBuf::new(),
        language: LanguageKind::TypeScript,
        target_kind: CrateTargetKind::default(),
        is_brownfield: false,
        is_multi_crate_workspace: false,
        entry_rel_path,
        manifest_rel_path: PathBuf::from("package.json"),
        head_files: BTreeMap::new(),
        focus_files: Vec::new(),
        rendered_summary: String::new(),
    };
    populate_skeleton_from_disk(&mut skel, task, focus_paths);
    Ok(skel)
}

fn build_typescript_workspace_dag(ws_root: &Path) -> WorkspaceDag {
    let pkg_json = std::fs::read_to_string(ws_root.join("package.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
    let name = pkg_json
        .as_ref()
        .and_then(|v| v["name"].as_str())
        .unwrap_or("ts-package")
        .to_string();
    let description = pkg_json
        .as_ref()
        .and_then(|v| v["description"].as_str())
        .map(str::to_string);
    let entry_rel_path = PathBuf::from("src/index.ts");
    let entry_stub = std::fs::read_to_string(ws_root.join(&entry_rel_path))
        .ok()
        .map(|s| crate::ts_driver::extract_ts_head_baseline(&s, &entry_rel_path).signature_stub);
    WorkspaceDag {
        workspace_root: ws_root.to_path_buf(),
        packages: vec![WorkspacePackageMeta {
            name,
            language: LanguageKind::TypeScript,
            manifest_rel_path: PathBuf::from("package.json"),
            crate_rel_dir: PathBuf::new(),
            entry_rel_path,
            target_kind: CrateTargetKind::default(),
            description,
            workspace_deps: Vec::new(),
            exported_symbols: Vec::new(),
            module_stems: Vec::new(),
            crate_doc: None,
            entry_signature_stub: entry_stub,
        }],
    }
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

    let src_file_count = skel
        .head_files
        .keys()
        .filter(|k| k.starts_with(&src_root))
        .count();
    let test_file_count = skel
        .head_files
        .keys()
        .filter(|k| k.starts_with(&tests_root))
        .count();
    let total_src_loc: usize = skel
        .head_files
        .iter()
        .filter(|(k, _)| k.starts_with(&src_root))
        .map(|(_, b)| b.loc)
        .sum();
    let non_placeholder_syms = skel
        .head_files
        .values()
        .flat_map(|b| &b.pub_symbols)
        .filter(|s| s.as_str() != "fn placeholder" && s.as_str() != "export placeholder")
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
                rel.starts_with(&src_root) && **rel != skel.entry_rel_path && !chosen.contains(*rel)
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
    };
    out.push_str("\nPublic / Crate Signatures (`HEAD` `RepoSkeleton`):\n");
    for (rel, base) in &skel.head_files {
        if !rel.starts_with(skel.src_root()) || base.signature_stub.trim().is_empty() {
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
