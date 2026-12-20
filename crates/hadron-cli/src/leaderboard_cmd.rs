use anyhow::{Context, Result};
use hadron_core::{HadronConfig, RunDossier, build_run_leaderboard, load_dossiers_from_runs_dir};
use std::collections::BTreeSet;
use std::path::PathBuf;
use uuid::Uuid;

/// Collect dossiers from `<workspace>/.hadron/runs` (when present) and `<cfg.data_dir>/runs`
/// (deduplicating by `run_id`, preferring workspace logs when both exist), build a deterministic
/// `RunLeaderboard` via `build_run_leaderboard`, apply `truncate_top(limit)`, and print
/// pretty-printed JSON (`as_json == true`) or Markdown.
pub fn cmd_leaderboard(
    cfg: &HadronConfig,
    workspace: Option<PathBuf>,
    limit: Option<usize>,
    as_json: bool,
) -> Result<()> {
    let mut dossiers = Vec::new();
    let mut seen_ids = BTreeSet::new();

    if let Some(ws) = workspace {
        let ws_runs = ws.join(".hadron").join("runs");
        let ws_dossiers = load_dossiers_from_runs_dir(&ws_runs).with_context(|| {
            format!("failed loading workspace runs from '{}'", ws_runs.display())
        })?;
        push_unique_dossiers(&mut dossiers, &mut seen_ids, ws_dossiers);
    }

    let data_runs = cfg.data_dir.join("runs");
    let data_dossiers = load_dossiers_from_runs_dir(&data_runs)
        .with_context(|| format!("failed loading runs from '{}'", data_runs.display()))?;
    push_unique_dossiers(&mut dossiers, &mut seen_ids, data_dossiers);

    let leaderboard = build_run_leaderboard(&dossiers).truncate_top(limit);
    if as_json {
        println!(
            "{}",
            leaderboard
                .to_json()
                .context("failed serializing run leaderboard to JSON")?
        );
    } else {
        print!("{}", leaderboard.to_markdown());
    }
    Ok(())
}

fn push_unique_dossiers(
    dest: &mut Vec<RunDossier>,
    seen_ids: &mut BTreeSet<Uuid>,
    incoming: Vec<RunDossier>,
) {
    for dossier in incoming {
        match dossier.run_id {
            Some(id) => {
                if seen_ids.insert(id) {
                    dest.push(dossier);
                }
            }
            None => dest.push(dossier),
        }
    }
}
