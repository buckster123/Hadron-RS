use anyhow::Result;
use hadron_core::{HadronConfig, RunDossier, build_fleet_digest, load_dossiers_from_runs_dir};
use std::path::{Path, PathBuf};

/// Collect dossiers from `<workspace>/.hadron/runs` (when present) and `<cfg.data_dir>/runs`
/// via `load_dossiers_from_runs_dir` (deduplicating by `run_id`, preferring workspace logs
/// when both exist), build a deterministic `FleetDigest` via `build_fleet_digest`, and print
/// pretty-printed JSON (`as_json == true`) or Markdown (`as_json == false`).
pub fn cmd_digest(cfg: &HadronConfig, workspace: Option<PathBuf>, as_json: bool) -> Result<()> {
    let mut dossiers = Vec::new();

    if let Some(ws) = workspace {
        collect_unique_dossiers(&ws.join(".hadron").join("runs"), &mut dossiers)?;
    }
    collect_unique_dossiers(&cfg.data_dir.join("runs"), &mut dossiers)?;

    let digest = build_fleet_digest(&dossiers);
    if as_json {
        println!("{}", digest.to_json()?);
    } else {
        print!("{}", digest.to_markdown());
    }
    Ok(())
}

fn collect_unique_dossiers(runs_dir: &Path, out: &mut Vec<RunDossier>) -> Result<()> {
    if !runs_dir.is_dir() {
        return Ok(());
    }
    for dossier in load_dossiers_from_runs_dir(runs_dir)? {
        if !out.iter().any(|existing| existing.run_id == dossier.run_id) {
            out.push(dossier);
        }
    }
    Ok(())
}
