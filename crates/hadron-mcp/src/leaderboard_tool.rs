use hadron_core::{RunDossier, build_run_leaderboard, load_dossiers_from_runs_dir};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use uuid::Uuid;

fn merge_unique_by_run_id(
    out: &mut Vec<RunDossier>,
    seen: &mut HashSet<Uuid>,
    dossiers: Vec<RunDossier>,
) {
    for dossier in dossiers {
        match dossier.run_id {
            Some(run_id) => {
                if seen.insert(run_id) {
                    out.push(dossier);
                }
            }
            None => out.push(dossier),
        }
    }
}

fn collect_dossiers(
    data_dir: &Path,
    workspace_path: Option<&Path>,
) -> std::io::Result<Vec<RunDossier>> {
    let mut dossiers = Vec::new();
    let mut seen_run_ids = HashSet::new();

    if let Some(ws_path) = workspace_path {
        let ws_runs = load_dossiers_from_runs_dir(&ws_path.join(".hadron").join("runs"))?;
        merge_unique_by_run_id(&mut dossiers, &mut seen_run_ids, ws_runs);
    }

    let data_runs = load_dossiers_from_runs_dir(&data_dir.join("runs"))?;
    merge_unique_by_run_id(&mut dossiers, &mut seen_run_ids, data_runs);

    Ok(dossiers)
}

/// Handles `hadron_status` when `args["leaderboard"] == true`.
///
/// Collects `RunDossier` entries from optional `<workspace_path>/.hadron/runs` (when
/// `args["workspace_path"]` is provided and non-empty) and `<data_dir>/runs` using
/// `hadron_core::load_dossiers_from_runs_dir`, deduplicating by `run_id` (preferring
/// workspace flight logs when both exist). Builds the deterministic `RunLeaderboard` via
/// `hadron_core::build_run_leaderboard`, applies optional `limit` (`args["limit"].as_u64()`)
/// via `RunLeaderboard::truncate_top`, and returns `crate::tool_ok` JSON containing
/// `total_runs`, `extracted_runs`, `rows`, and `markdown`.
pub fn handle_leaderboard_status(data_dir: &Path, id: &Value, args: &Value) -> Value {
    let workspace_path = args["workspace_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new);

    let dossiers = match collect_dossiers(data_dir, workspace_path) {
        Ok(d) => d,
        Err(e) => {
            return crate::tool_err(id, format!("failed to load run dossiers: {e}"));
        }
    };

    let limit = args["limit"].as_u64().and_then(|n| usize::try_from(n).ok());
    let leaderboard = build_run_leaderboard(&dossiers).truncate_top(limit);
    let markdown = leaderboard.to_markdown();

    crate::tool_ok(
        id,
        json!({
            "total_runs": leaderboard.total_runs,
            "extracted_runs": leaderboard.extracted_runs,
            "rows": leaderboard.rows,
            "markdown": markdown,
        }),
    )
}
