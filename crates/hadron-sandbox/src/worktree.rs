use hadron_core::{
    BunchWorktrees, FileMutation, HadronError, Result, validate_particle_deletion_path,
    validate_particle_mutation_path,
};
use std::path::{Component, Path, PathBuf};
use tokio::process::Command;
use uuid::Uuid;

/// Validates that `candidate` is a normalized relative mutation path inside `owned_paths`
/// (including single-depth shadow-free Stage-1 Cytokinesis subtrees).
pub fn validate_owned_path(candidate: &Path, owned_paths: &[PathBuf]) -> Result<PathBuf> {
    validate_particle_mutation_path(candidate, owned_paths)
}

/// Validates that `candidate` is an unlocked single-depth Stage-1 Cytokinesis child deletion path.
pub fn validate_owned_deletion(candidate: &Path, owned_paths: &[PathBuf]) -> Result<PathBuf> {
    validate_particle_deletion_path(candidate, owned_paths)
}

fn normalize_rel(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        if let Component::Normal(seg) = comp {
            out.push(seg);
        }
    }
    out
}

/// Atomically validates and applies `mutations` + `deletions` into `worktree_dir`, rejecting the
/// entire batch before touching disk if any path violates `owned_paths` or Stage-1 Cytokinesis rules.
pub fn apply_owned_mutations_sync(
    worktree_dir: &Path,
    owned_paths: &[PathBuf],
    mutations: &[FileMutation],
    deletions: &[PathBuf],
) -> Result<()> {
    let mut validated: Vec<(PathBuf, &str)> = Vec::with_capacity(mutations.len());
    for m in mutations {
        let rel = validate_owned_path(&m.path, owned_paths)?;
        validated.push((worktree_dir.join(rel), m.content.as_str()));
    }

    let mut validated_deletes: Vec<PathBuf> = Vec::with_capacity(deletions.len());
    for d in deletions {
        let rel = validate_owned_deletion(d, owned_paths)?;
        validated_deletes.push(worktree_dir.join(rel));
    }

    for del_target in validated_deletes {
        if del_target.is_file() {
            std::fs::remove_file(del_target)?;
        }
    }

    for (dest, content) in validated {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(dest, content)?;
    }
    Ok(())
}

/// Writes neutral contract files into all three bunch worktrees (`matter`, `antimatter`, `collider`).
pub fn seed_contract_files_sync(
    worktrees: &BunchWorktrees,
    contract_files: &[FileMutation],
) -> Result<()> {
    let allowed: Vec<PathBuf> = contract_files.iter().map(|f| f.path.clone()).collect();
    for dir in [
        &worktrees.matter_dir,
        &worktrees.antimatter_dir,
        &worktrees.collider_dir,
    ] {
        apply_owned_mutations_sync(dir, &allowed, contract_files, &[])?;
    }
    Ok(())
}

/// Copies `matter` owned files + `antimatter` owned files into `collider_dir` for SPS/LHC collisions.
pub fn sync_collider_sync(
    worktrees: &BunchWorktrees,
    matter_paths: &[PathBuf],
    antimatter_paths: &[PathBuf],
) -> Result<()> {
    copy_selected_paths(&worktrees.matter_dir, &worktrees.collider_dir, matter_paths)?;
    copy_selected_paths(
        &worktrees.antimatter_dir,
        &worktrees.collider_dir,
        antimatter_paths,
    )?;
    Ok(())
}

fn copy_selected_paths(src_root: &Path, dst_root: &Path, rel_paths: &[PathBuf]) -> Result<()> {
    for rel in rel_paths {
        let norm = normalize_rel(rel);
        // Handle Go flat same-directory Stage-1 cytokinesis sentinel `[<pkg_dir>/]<stem>_` (`D23.1`)
        if norm.extension().is_none()
            && let Some(prefix) = norm.file_name().and_then(|n| n.to_str())
            && prefix.ends_with('_')
            && prefix.len() > 1
        {
            let parent_rel = norm.parent().unwrap_or_else(|| Path::new(""));
            let src_dir = if parent_rel.as_os_str().is_empty() {
                src_root.to_path_buf()
            } else {
                src_root.join(parent_rel)
            };
            let dst_dir = if parent_rel.as_os_str().is_empty() {
                dst_root.to_path_buf()
            } else {
                dst_root.join(parent_rel)
            };
            if dst_dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dst_dir)
            {
                for e in entries.flatten() {
                    let cand_rel = if parent_rel.as_os_str().is_empty() {
                        PathBuf::from(e.file_name())
                    } else {
                        parent_rel.join(e.file_name())
                    };
                    if hadron_core::LanguageKind::Go
                        .is_valid_cytokinesis_child_path(&cand_rel, &norm)
                    {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
            if src_dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&src_dir)
            {
                std::fs::create_dir_all(&dst_dir)?;
                for e in entries.flatten() {
                    let cand_rel = if parent_rel.as_os_str().is_empty() {
                        PathBuf::from(e.file_name())
                    } else {
                        parent_rel.join(e.file_name())
                    };
                    if e.file_type().is_ok_and(|t| t.is_file())
                        && hadron_core::LanguageKind::Go
                            .is_valid_cytokinesis_child_path(&cand_rel, &norm)
                    {
                        std::fs::copy(e.path(), dst_root.join(&cand_rel))?;
                    }
                }
            }
            continue;
        }

        let src = src_root.join(&norm);
        let dst = dst_root.join(&norm);
        if src.is_file() {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src, &dst)?;
        } else if src.is_dir() {
            if dst.exists() {
                let _ = std::fs::remove_dir_all(&dst);
            }
            copy_dir_recursive(&src, &dst)?;
        } else if norm.extension().is_none() && dst.is_dir() {
            let _ = std::fs::remove_dir_all(&dst);
        }
    }
    Ok(())
}

pub fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "target"
            || name == ".git"
            || name == ".hadron"
            || name == "node_modules"
            || name == ".venv"
            || name == "__pycache__"
            || name == ".pytest_cache"
            || name == ".ruff_cache"
        {
            continue;
        }
        let ty = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        if ty.is_symlink() {
            #[cfg(unix)]
            {
                if let Ok(target) = std::fs::read_link(&src_path) {
                    let _ = std::os::unix::fs::symlink(target, &dst_path);
                }
            }
        } else if ty.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if ty.is_file() {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Prepares isolated `matter`, `antimatter`, and `collider` worktrees sharing one `target_cache`.
pub async fn create_bunch_worktrees(
    data_dir: &Path,
    source_repo: &Path,
    run_id: Uuid,
    bunch_id: Uuid,
) -> Result<BunchWorktrees> {
    let run_root = data_dir.join("runs").join(run_id.to_string());
    let wt_root = run_root.join("worktrees");
    let shared_target_dir = run_root.join("target_cache");
    std::fs::create_dir_all(&wt_root)?;
    std::fs::create_dir_all(&shared_target_dir)?;

    let matter_dir = wt_root.join(format!("bunch-{bunch_id}-matter"));
    let antimatter_dir = wt_root.join(format!("bunch-{bunch_id}-antimatter"));
    let collider_dir = wt_root.join(format!("bunch-{bunch_id}-collider"));

    let has_git_commit = has_valid_git_head(source_repo).await;

    for dir in [&matter_dir, &antimatter_dir, &collider_dir] {
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
        if has_git_commit {
            let out = Command::new("git")
                .args(["worktree", "add", "--detach"])
                .arg(dir)
                .current_dir(source_repo)
                .output()
                .await?;
            if !out.status.success() {
                return Err(HadronError::Sandbox(format!(
                    "git worktree add failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                )));
            }
        } else {
            copy_dir_recursive(source_repo, dir)?;
        }
        link_shared_polyglot_deps(source_repo, dir);
    }

    // Physical beam blindness (`D3`): hide integration `tests/` inside the `matter` worktree (at
    // root and inside `crates/*/tests` or `packages/*/tests` for multi-package workspaces) so
    // `Matter` only sees its own unit scope and `ContractParticle`.
    let matter_tests = matter_dir.join("tests");
    if matter_tests.exists() {
        let _ = std::fs::remove_dir_all(&matter_tests);
    }
    for container in ["crates", "packages"] {
        if let Ok(entries) = std::fs::read_dir(matter_dir.join(container)) {
            for entry in entries.flatten() {
                let member_tests = entry.path().join("tests");
                if member_tests.is_dir() {
                    let _ = std::fs::remove_dir_all(member_tests);
                }
            }
        }
    }

    Ok(BunchWorktrees {
        bunch_id,
        matter_dir,
        antimatter_dir,
        collider_dir,
        shared_target_dir,
    })
}

/// Creates zero-copy symlinks (`node_modules` and `.venv`) from `source_repo` into `worktree_dir`
/// (both at the workspace root and 1-level sub-packages such as `ui/` or `packages/*/`), avoiding
/// multi-hundred-MB dependency copies while keeping `<source_repo>/src` unmounted (`D3` / `D23`).
fn link_shared_polyglot_deps(source_repo: &Path, worktree_dir: &Path) {
    #[cfg(unix)]
    {
        let symlink_if_present = |src_base: &Path, dst_base: &Path| {
            for dep_dir in ["node_modules", ".venv"] {
                let src_dep = src_base.join(dep_dir);
                let dst_dep = dst_base.join(dep_dir);
                if src_dep.exists() && !dst_dep.exists() && dst_base.is_dir() {
                    let target = std::fs::canonicalize(&src_dep).unwrap_or(src_dep);
                    let _ = std::os::unix::fs::symlink(target, &dst_dep);
                }
            }
        };

        symlink_if_present(source_repo, worktree_dir);
        if let Ok(entries) = std::fs::read_dir(source_repo) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if matches!(
                    name.to_str(),
                    Some(".git" | ".hadron" | "target" | "node_modules" | ".venv")
                ) {
                    continue;
                }
                let p = entry.path();
                if p.is_dir() {
                    let dst_sub = worktree_dir.join(&name);
                    symlink_if_present(&p, &dst_sub);
                    if name == "packages"
                        && let Ok(pkgs) = std::fs::read_dir(&p)
                    {
                        for pkg in pkgs.flatten() {
                            if pkg.path().is_dir() {
                                symlink_if_present(&pkg.path(), &dst_sub.join(pkg.file_name()));
                            }
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (source_repo, worktree_dir);
    }
}

fn unlink_polyglot_dep_symlinks(worktree_dir: &Path) {
    let unlink_in = |base: &Path| {
        for dep in ["node_modules", ".venv"] {
            let p = base.join(dep);
            if p.is_symlink() {
                let _ = std::fs::remove_file(&p);
            }
        }
    };
    unlink_in(worktree_dir);
    if let Ok(entries) = std::fs::read_dir(worktree_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if matches!(
                name.to_str(),
                Some(".git" | ".hadron" | "target" | "node_modules" | ".venv")
            ) {
                continue;
            }
            let p = entry.path();
            if p.is_dir() && !p.is_symlink() {
                unlink_in(&p);
                if name == "packages"
                    && let Ok(pkgs) = std::fs::read_dir(&p)
                {
                    for pkg in pkgs.flatten() {
                        let pp = pkg.path();
                        if pp.is_dir() && !pp.is_symlink() {
                            unlink_in(&pp);
                        }
                    }
                }
            }
        }
    }
}

async fn has_valid_git_head(repo: &Path) -> bool {
    if !repo.join(".git").exists() {
        return false;
    }
    Command::new("git")
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(repo)
        .output()
        .await
        .is_ok_and(|o| o.status.success())
}

/// Extracts a unified diff (and optionally creates branch `hadron/<run_id>` or applies files to `source_repo`).
pub async fn extract_diff_or_branch(
    source_repo: &Path,
    collider_dir: &Path,
    run_id: Uuid,
    apply_to_source: bool,
) -> Result<String> {
    unlink_polyglot_dep_symlinks(collider_dir);
    let diff = if collider_dir.join(".git").exists() {
        let _ = Command::new("git")
            .args(["add", "-N", "."])
            .current_dir(collider_dir)
            .output()
            .await;
        let out = Command::new("git")
            .args(["diff", "HEAD"])
            .current_dir(collider_dir)
            .output()
            .await?;
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        format!("extracted verified workspace at {}", collider_dir.display())
    };

    if apply_to_source {
        if collider_dir.join(".git").exists() {
            apply_git_delta_only(collider_dir, source_repo).await?;
        } else {
            copy_dir_recursive(collider_dir, source_repo)?;
        }
    } else if has_valid_git_head(source_repo).await && collider_dir.join(".git").exists() {
        let branch_name = format!("hadron/{run_id}");
        let _ = Command::new("git")
            .args(["checkout", "-B", &branch_name])
            .current_dir(collider_dir)
            .output()
            .await;
        let _ = Command::new("git")
            .args(["add", "-A"])
            .current_dir(collider_dir)
            .output()
            .await;
        let _ = Command::new("git")
            .args([
                "-c",
                "user.name=Hadron-RS",
                "-c",
                "user.email=hadron@localhost",
                "commit",
                "-m",
                &format!("feat(hadron): verified extraction for run {run_id}"),
            ])
            .current_dir(collider_dir)
            .output()
            .await;
    }

    Ok(diff)
}

/// Copies ONLY modified/added files (and removes deleted slice files) reported by
/// `git status --porcelain -uall -z` inside `collider_dir` back into `source_repo`, leaving all
/// untouched files and sibling workspace crates undisturbed (`D16`).
async fn apply_git_delta_only(collider_dir: &Path, source_repo: &Path) -> Result<()> {
    let out = Command::new("git")
        .args(["status", "--porcelain", "-uall", "-z"])
        .current_dir(collider_dir)
        .output()
        .await?;
    if !out.status.success() {
        return copy_dir_recursive(collider_dir, source_repo);
    }

    for entry in out.stdout.split(|&b| b == 0) {
        if entry.len() < 4 {
            continue;
        }
        let status = &entry[..2];
        let rel_str = String::from_utf8_lossy(&entry[3..]);
        let rel = Path::new(rel_str.as_ref());
        if rel.starts_with(".hadron")
            || rel.starts_with("target")
            || rel.starts_with(".git")
            || rel.starts_with("node_modules")
            || rel.starts_with(".venv")
        {
            continue;
        }
        let src = collider_dir.join(rel);
        let dst = source_repo.join(rel);
        if src.is_file() && !src.is_symlink() {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src, &dst)?;
        } else if (status[0] == b'D' || status[1] == b'D') && dst.is_file() {
            let _ = std::fs::remove_file(&dst);
        }
    }
    Ok(())
}

pub async fn remove_bunch_worktrees(source_repo: &Path, worktrees: &BunchWorktrees) -> Result<()> {
    let has_git = source_repo.join(".git").exists();
    for dir in [
        &worktrees.matter_dir,
        &worktrees.antimatter_dir,
        &worktrees.collider_dir,
    ] {
        if has_git {
            let _ = Command::new("git")
                .args(["worktree", "remove", "--force"])
                .arg(dir)
                .current_dir(source_repo)
                .output()
                .await;
        }
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    Ok(())
}
