use hadron_core::{BunchWorktrees, FileMutation, HadronError, Result};
use std::path::{Component, Path, PathBuf};
use tokio::process::Command;
use uuid::Uuid;

/// Validates that `candidate` is a normalized relative path inside `owned_paths` with zero `..` or `.git` segments.
pub fn validate_owned_path(candidate: &Path, owned_paths: &[PathBuf]) -> Result<PathBuf> {
    if candidate.is_absolute() {
        return Err(HadronError::UnsafePath(candidate.to_path_buf()));
    }
    let mut normalized = PathBuf::new();
    for comp in candidate.components() {
        match comp {
            Component::Normal(seg) => {
                if seg == ".git" {
                    return Err(HadronError::UnsafePath(candidate.to_path_buf()));
                }
                normalized.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(HadronError::UnsafePath(candidate.to_path_buf()));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(HadronError::UnsafePath(candidate.to_path_buf()));
    }

    let allowed = owned_paths.iter().any(|owned| {
        let owned_norm = normalize_rel(owned);
        normalized == owned_norm || normalized.starts_with(&owned_norm)
    });

    if !allowed {
        return Err(HadronError::OwnershipViolation {
            attempted: normalized,
            owned: owned_paths.to_vec(),
        });
    }
    Ok(normalized)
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

/// Writes `mutations` into `worktree_dir`, rejecting all mutations before touching disk if any path violates `owned_paths`.
pub fn apply_owned_mutations_sync(
    worktree_dir: &Path,
    owned_paths: &[PathBuf],
    mutations: &[FileMutation],
) -> Result<()> {
    let mut validated: Vec<(PathBuf, &str)> = Vec::with_capacity(mutations.len());
    for m in mutations {
        let rel = validate_owned_path(&m.path, owned_paths)?;
        validated.push((worktree_dir.join(rel), m.content.as_str()));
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
        apply_owned_mutations_sync(dir, &allowed, contract_files)?;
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
        let src = src_root.join(&norm);
        let dst = dst_root.join(&norm);
        if src.is_file() {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src, &dst)?;
        } else if src.is_dir() {
            copy_dir_recursive(&src, &dst)?;
        }
    }
    Ok(())
}

pub fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "target" || name == ".git" || name == ".hadron" {
            continue;
        }
        let ty = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        if ty.is_dir() {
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
    }

    // Physical beam blindness: hide integration `tests/` inside the `matter` worktree so
    // `Matter` only sees its own unit scope and `ContractParticle`.
    let matter_tests = matter_dir.join("tests");
    if matter_tests.exists() {
        let _ = std::fs::remove_dir_all(&matter_tests);
    }

    Ok(BunchWorktrees {
        bunch_id,
        matter_dir,
        antimatter_dir,
        collider_dir,
        shared_target_dir,
    })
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
        copy_dir_recursive(collider_dir, source_repo)?;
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
