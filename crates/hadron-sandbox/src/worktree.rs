use hadron_core::{
    BunchWorktrees, FileMutation, HadronError, Result, validate_particle_deletion_path,
    validate_particle_mutation_path,
};
use std::path::{Component, Path, PathBuf};
use tokio::process::Command;
use uuid::Uuid;

/// Validates that `candidate` is a normalized relative mutation path inside `owned_paths`
/// (including single-depth Stage-1 Cytokinesis subtrees while banning `mod.rs`).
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

    // Physical beam blindness: hide integration `tests/` inside the `matter` worktree (both at
    // root and inside `crates/*/tests` for multi-crate workspaces) so `Matter` only sees its own
    // unit scope and `ContractParticle`.
    let matter_tests = matter_dir.join("tests");
    if matter_tests.exists() {
        let _ = std::fs::remove_dir_all(&matter_tests);
    }
    if let Ok(crates_entries) = std::fs::read_dir(matter_dir.join("crates")) {
        for entry in crates_entries.flatten() {
            let member_tests = entry.path().join("tests");
            if member_tests.is_dir() {
                let _ = std::fs::remove_dir_all(member_tests);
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
        if rel.starts_with(".hadron") || rel.starts_with("target") || rel.starts_with(".git") {
            continue;
        }
        let src = collider_dir.join(rel);
        let dst = source_repo.join(rel);
        if src.is_file() {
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
