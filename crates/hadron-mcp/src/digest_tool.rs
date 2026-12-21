use hadron_core::{RunDossier, build_fleet_digest, load_dossiers_from_runs_dir};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

fn workspace_runs_dir(args: &Value) -> Option<PathBuf> {
    args["workspace_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|ws| Path::new(ws).join(".hadron").join("runs"))
}

fn collect_deduplicated_dossiers(data_dir: &Path, args: &Value) -> Vec<RunDossier> {
    let mut seen = HashSet::new();
    let mut dossiers = Vec::new();

    if let Some(ws_runs) = workspace_runs_dir(args)
        && ws_runs.is_dir()
    {
        for dossier in load_dossiers_from_runs_dir(&ws_runs).unwrap_or_default() {
            if seen.insert(dossier.run_id) {
                dossiers.push(dossier);
            }
        }
    }

    let global_runs = data_dir.join("runs");
    if global_runs.is_dir() {
        for dossier in load_dossiers_from_runs_dir(&global_runs).unwrap_or_default() {
            if seen.insert(dossier.run_id) {
                dossiers.push(dossier);
            }
        }
    }

    dossiers.sort_by_key(|a| a.run_id);
    dossiers
}

/// Handles `hadron_status` when `args["digest"] == true`.
///
/// Collects `RunDossier` entries from optional `<workspace_path>/.hadron/runs` (when
/// `args["workspace_path"]` is provided and non-empty) and `<data_dir>/runs` using
/// `hadron_core::load_dossiers_from_runs_dir`, deduplicating by `run_id` (preferring
/// workspace flight logs when both exist). Builds `FleetDigest` via
/// `hadron_core::build_fleet_digest` and returns `crate::tool_ok` JSON containing
/// `total_runs`, `extracted_runs`, `total_tokens`, `total_orbits`, `reactions`,
/// `isotopes`, and `markdown`.
pub fn handle_digest_status(data_dir: &Path, id: &Value, args: &Value) -> Value {
    let dossiers = collect_deduplicated_dossiers(data_dir, args);
    let digest = build_fleet_digest(&dossiers);
    let markdown = digest.to_markdown();

    crate::tool_ok(
        id,
        json!({
            "total_runs": digest.total_runs,
            "extracted_runs": digest.extracted_runs,
            "extraction_rate": digest.extraction_rate,
            "total_tokens": digest.total_tokens,
            "cloud_tokens": digest.cloud_tokens,
            "local_tokens": digest.local_tokens,
            "local_offload_pct": digest.local_offload_pct,
            "unclassified_tokens": digest.unclassified_tokens,
            "total_orbits": digest.total_orbits,
            "reactions": digest.reactions,
            "isotopes": digest.isotopes,
            "markdown": markdown,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_runs_returns_zeroed_digest_payload() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let resp = handle_digest_status(tmp.path(), &json!(42), &json!({ "digest": true }));
        assert_eq!(resp["id"], json!(42));
        assert_eq!(resp["result"]["isError"], json!(false));

        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .expect("text content");
        let payload: Value = serde_json::from_str(text).expect("valid json payload");
        assert_eq!(payload["total_runs"], json!(0));
        assert_eq!(payload["extracted_runs"], json!(0));
        assert_eq!(payload["total_tokens"], json!(0));
        assert_eq!(payload["total_orbits"], json!(0));
        assert_eq!(payload["reactions"], json!([]));
        assert_eq!(payload["isotopes"], json!([]));
        assert!(
            payload["markdown"]
                .as_str()
                .expect("markdown string")
                .contains("# Hadron-RS Fleet Digest")
        );
    }

    #[test]
    fn ignores_empty_workspace_path() {
        assert!(workspace_runs_dir(&json!({ "workspace_path": "   " })).is_none());
        assert!(workspace_runs_dir(&json!({})).is_none());
        assert_eq!(
            workspace_runs_dir(&json!({ "workspace_path": " /tmp/ws " })),
            Some(Path::new("/tmp/ws").join(".hadron").join("runs"))
        );
    }
}
