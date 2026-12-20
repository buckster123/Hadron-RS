//! Deterministic multi-run leaderboard reducer, JSON/Markdown renderer, and flight-log loader.
//!
//! Stdio invariant (`D6`): pure data transformation with zero `stdout` writes and zero `unsafe`.

use crate::dossier::{RunDossier, build_run_dossier};
use crate::flight::FlightTailReader;
use crate::model::RingKind;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use uuid::Uuid;

/// Single ranked entry in a [`RunLeaderboard`].
///
/// Invariants:
/// - `rank` is 1-indexed (`1..=rows.len()`) according to the deterministic total ranking order.
/// - `mean_active_composite` is sanitized to a finite `f32` (non-finite `NaN` / `±Inf` mapped to `0.0`,
///   `-0.0` normalized to `0.0`) so `PartialEq` reflexivity and JSON serialization always hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaderboardRow {
    pub rank: usize,
    pub run_id: Option<Uuid>,
    pub task: String,
    pub reaction: Option<String>,
    pub extracted: bool,
    pub final_ring: RingKind,
    pub mean_active_composite: f32,
    pub total_tokens: u64,
    pub total_orbits: u32,
    pub elapsed_ms: u64,
}

/// Deterministic multi-run leaderboard aggregated from [`RunDossier`] slices.
///
/// Ranking order (1-indexed `rank = 1..=N`):
/// 1. `extracted` descending (`true` before `false`),
/// 2. sanitized finite `mean_active_composite` descending (map non-finite `NaN`/`Inf` to `0.0`,
///    compare via `f32::total_cmp`),
/// 3. `total_tokens` ascending,
/// 4. `total_orbits` ascending,
/// 5. `elapsed_ms` ascending,
/// 6. `run_id` ascending (`Option<Uuid>`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunLeaderboard {
    pub total_runs: usize,
    pub extracted_runs: usize,
    pub rows: Vec<LeaderboardRow>,
}

impl RunLeaderboard {
    /// Builds a ranked [`RunLeaderboard`] from `dossiers`, reading `dossier.particles.mean_active_composite`.
    pub fn from_dossiers(dossiers: &[RunDossier]) -> Self {
        let total_runs = dossiers.len();
        let extracted_runs = dossiers.iter().filter(|d| d.extracted).count();
        let mut rows: Vec<LeaderboardRow> = dossiers
            .iter()
            .map(|dossier| LeaderboardRow {
                rank: 0,
                run_id: dossier.run_id,
                task: dossier.task.clone(),
                reaction: dossier.reaction.clone(),
                extracted: dossier.extracted,
                final_ring: dossier.final_ring,
                mean_active_composite: sanitize_composite(dossier.particles.mean_active_composite),
                total_tokens: dossier.total_tokens,
                total_orbits: dossier.total_orbits,
                elapsed_ms: dossier.elapsed_ms,
            })
            .collect();

        rows.sort_by(|a, b| {
            b.extracted
                .cmp(&a.extracted)
                .then_with(|| b.mean_active_composite.total_cmp(&a.mean_active_composite))
                .then_with(|| a.total_tokens.cmp(&b.total_tokens))
                .then_with(|| a.total_orbits.cmp(&b.total_orbits))
                .then_with(|| a.elapsed_ms.cmp(&b.elapsed_ms))
                .then_with(|| a.run_id.cmp(&b.run_id))
        });

        for (idx, row) in rows.iter_mut().enumerate() {
            row.rank = idx + 1;
        }

        Self {
            total_runs,
            extracted_runs,
            rows,
        }
    }

    /// Returns a cloned [`RunLeaderboard`] preserving `total_runs` and `extracted_runs` while
    /// keeping at most `limit` top-ranked `rows` (or all rows when `limit` is `None`).
    pub fn truncate_top(&self, limit: Option<usize>) -> Self {
        let rows = match limit {
            Some(max) => self.rows.iter().take(max).cloned().collect(),
            None => self.rows.clone(),
        };
        Self {
            total_runs: self.total_runs,
            extracted_runs: self.extracted_runs,
            rows,
        }
    }

    /// Serializes this leaderboard as deterministic pretty-printed JSON.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Pure Markdown renderer (zero `stdout` writes) producing `# Hadron-RS Run Leaderboard`,
    /// summary bullets (`Total Runs`, `Extracted Runs`), and the Markdown table
    /// `| Rank | Run ID | Reaction | Extracted | Ring | Mean Composite | Tokens | Orbits | Elapsed (ms) |`.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# Hadron-RS Run Leaderboard\n");
        let _ = writeln!(out, "- Total Runs: {}", self.total_runs);
        let _ = writeln!(out, "- Extracted Runs: {}\n", self.extracted_runs);
        let _ = writeln!(
            out,
            "| Rank | Run ID | Reaction | Extracted | Ring | Mean Composite | Tokens | Orbits | Elapsed (ms) |"
        );
        let _ = writeln!(
            out,
            "| ---: | :--- | :--- | :---: | :---: | ---: | ---: | ---: | ---: |"
        );
        for row in &self.rows {
            let run_id = row
                .run_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "-".to_string());
            let reaction = row
                .reaction
                .as_deref()
                .unwrap_or("-")
                .replace('|', "\\|")
                .replace(['\r', '\n'], " ");
            let extracted = if row.extracted { "yes" } else { "no" };
            let ring = format!("{:?}", row.final_ring).to_ascii_uppercase();
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {:.4} | {} | {} | {} |",
                row.rank,
                run_id,
                reaction,
                extracted,
                ring,
                sanitize_composite(row.mean_active_composite),
                row.total_tokens,
                row.total_orbits,
                row.elapsed_ms,
            );
        }
        out
    }
}

/// Convenience constructor delegating to [`RunLeaderboard::from_dossiers`].
pub fn build_run_leaderboard(dossiers: &[RunDossier]) -> RunLeaderboard {
    RunLeaderboard::from_dossiers(dossiers)
}

/// Loads [`RunDossier`]s from `<runs_dir>/<entry>/events.jsonl`.
///
/// - If `!runs_dir.exists()`, returns `Ok(Vec::new())`.
/// - Scans immediate child directories of `runs_dir` sorted deterministically by directory name.
/// - For each child directory containing an `events.jsonl` file, reads envelopes via
///   `FlightTailReader::new(events_path).poll_next_batch().map_err(std::io::Error::other)?`.
/// - Skips empty flight logs (`envelopes.is_empty()`) and folds non-empty logs via
///   [`crate::dossier::build_run_dossier`].
pub fn load_dossiers_from_runs_dir(runs_dir: &Path) -> std::io::Result<Vec<RunDossier>> {
    if !runs_dir.exists() {
        return Ok(Vec::new());
    }

    let mut child_dirs = Vec::new();
    for entry_result in fs::read_dir(runs_dir)? {
        let entry = entry_result?;
        let path = entry.path();
        if path.is_dir() {
            child_dirs.push((entry.file_name(), path));
        }
    }
    child_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut dossiers = Vec::new();
    for (_, dir_path) in child_dirs {
        let events_path = dir_path.join("events.jsonl");
        if !events_path.is_file() {
            continue;
        }
        let envelopes = FlightTailReader::new(events_path)
            .poll_next_batch()
            .map_err(std::io::Error::other)?;
        if envelopes.is_empty() {
            continue;
        }
        dossiers.push(build_run_dossier(&envelopes));
    }
    Ok(dossiers)
}

fn sanitize_composite(value: f32) -> f32 {
    if !value.is_finite() || value == 0.0 {
        0.0
    } else {
        value
    }
}
