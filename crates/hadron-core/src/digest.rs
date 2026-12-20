//! Deterministic multi-run fleet and isotope digest reducer (`FleetDigest`).
//!
//! Stdio invariant (`D6`): pure data transformation with zero `stdout` writes and zero `unsafe`.

use crate::dossier::RunDossier;
use crate::topology::ElementTier;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Aggregated telemetry row for a normalized reaction topology bucket.
///
/// Invariants:
/// - `reaction` is normalized by trimming whitespace on `dossier.reaction` and mapping `None`
///   or empty strings to `"default"`.
/// - Non-finite `dossier.particles.mean_active_composite` (`!v.is_finite()`) is sanitized to `0.0`;
///   `mean_composite` is the arithmetic mean of sanitized `mean_active_composite` across the bucket
///   (`0.0` when `runs == 0`, with `-0.0` normalized to `0.0`).
/// - Rows in [`FleetDigest::reactions`] are sorted by:
///   1. `extracted_runs` descending,
///   2. `runs` descending,
///   3. `mean_composite` descending (`f32::total_cmp`),
///   4. `reaction` ascending.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReactionDigestRow {
    pub reaction: String,
    pub runs: usize,
    pub extracted_runs: usize,
    pub mean_composite: f32,
    pub total_tokens: u64,
    pub total_orbits: u32,
    pub coulomb_ignitions: u64,
}

/// Aggregated per-element nucleosynthesis cross-section counters across a fleet of runs.
///
/// Invariants:
/// - Aggregated from `dossier.cross_sections` (`ElementCrossSection`) by `ElementTier`.
/// - Includes only tiers with `impulses > 0 || tokens > 0 || coulomb_ignitions > 0 || skills_minted > 0`.
/// - Sorted in [`FleetDigest::isotopes`] by ascending `atomic_number`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsotopeDigestRow {
    pub tier: ElementTier,
    pub symbol: String,
    pub atomic_number: u8,
    pub impulses: u64,
    pub tokens: u64,
    pub coulomb_ignitions: u64,
    pub skills_minted: u64,
}

/// Deterministic multi-run fleet and isotope digest folded from `&[RunDossier]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetDigest {
    pub total_runs: usize,
    pub extracted_runs: usize,
    pub total_tokens: u64,
    pub total_orbits: u32,
    pub total_coulomb_ignitions: u64,
    pub total_cross_crate_backtracks: u64,
    pub reactions: Vec<ReactionDigestRow>,
    pub isotopes: Vec<IsotopeDigestRow>,
}

#[derive(Default)]
struct ReactionAccum {
    runs: usize,
    extracted_runs: usize,
    composite_sum: f64,
    total_tokens: u64,
    total_orbits: u32,
    coulomb_ignitions: u64,
}

fn normalize_reaction(raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => "default".to_owned(),
    }
}

fn sanitize_composite(value: f32) -> f32 {
    if !value.is_finite() || value == 0.0 {
        0.0
    } else {
        value
    }
}

impl FleetDigest {
    /// Folds a slice of [`RunDossier`] records into a deterministic [`FleetDigest`].
    pub fn from_dossiers(dossiers: &[RunDossier]) -> Self {
        let mut digest = Self {
            total_runs: dossiers.len(),
            ..Self::default()
        };
        let mut reaction_map: BTreeMap<String, ReactionAccum> = BTreeMap::new();
        let mut isotope_map: BTreeMap<u8, IsotopeDigestRow> = BTreeMap::new();

        for dossier in dossiers {
            let extracted = usize::from(dossier.extracted);
            let tokens = dossier.total_tokens;
            let orbits = dossier.total_orbits;
            let ignitions = dossier.coulomb_ignitions;
            let composite = f64::from(sanitize_composite(dossier.particles.mean_active_composite));

            digest.extracted_runs = digest.extracted_runs.saturating_add(extracted);
            digest.total_tokens = digest.total_tokens.saturating_add(tokens);
            digest.total_orbits = digest.total_orbits.saturating_add(orbits);
            digest.total_coulomb_ignitions =
                digest.total_coulomb_ignitions.saturating_add(ignitions);
            digest.total_cross_crate_backtracks = digest
                .total_cross_crate_backtracks
                .saturating_add(dossier.cross_crate_backtracks);

            let key = normalize_reaction(dossier.reaction.as_deref());
            let acc = reaction_map.entry(key).or_default();
            acc.runs = acc.runs.saturating_add(1);
            acc.extracted_runs = acc.extracted_runs.saturating_add(extracted);
            acc.composite_sum += composite;
            acc.total_tokens = acc.total_tokens.saturating_add(tokens);
            acc.total_orbits = acc.total_orbits.saturating_add(orbits);
            acc.coulomb_ignitions = acc.coulomb_ignitions.saturating_add(ignitions);

            for section in &dossier.cross_sections {
                let row =
                    isotope_map
                        .entry(section.atomic_number)
                        .or_insert_with(|| IsotopeDigestRow {
                            tier: section.tier,
                            symbol: section.symbol.clone(),
                            atomic_number: section.atomic_number,
                            impulses: 0,
                            tokens: 0,
                            coulomb_ignitions: 0,
                            skills_minted: 0,
                        });
                row.impulses = row.impulses.saturating_add(section.impulses);
                row.tokens = row.tokens.saturating_add(section.tokens);
                row.coulomb_ignitions = row
                    .coulomb_ignitions
                    .saturating_add(section.coulomb_ignitions);
                row.skills_minted = row.skills_minted.saturating_add(section.skills_minted);
            }
        }

        let mut reactions: Vec<ReactionDigestRow> = reaction_map
            .into_iter()
            .map(|(reaction, acc)| {
                let mean_composite = if acc.runs == 0 {
                    0.0
                } else {
                    sanitize_composite((acc.composite_sum / acc.runs as f64) as f32)
                };
                ReactionDigestRow {
                    reaction,
                    runs: acc.runs,
                    extracted_runs: acc.extracted_runs,
                    mean_composite,
                    total_tokens: acc.total_tokens,
                    total_orbits: acc.total_orbits,
                    coulomb_ignitions: acc.coulomb_ignitions,
                }
            })
            .collect();

        reactions.sort_by(|a, b| {
            b.extracted_runs
                .cmp(&a.extracted_runs)
                .then_with(|| b.runs.cmp(&a.runs))
                .then_with(|| b.mean_composite.total_cmp(&a.mean_composite))
                .then_with(|| a.reaction.cmp(&b.reaction))
        });

        let isotopes: Vec<IsotopeDigestRow> = isotope_map
            .into_values()
            .filter(|row| {
                row.impulses > 0
                    || row.tokens > 0
                    || row.coulomb_ignitions > 0
                    || row.skills_minted > 0
            })
            .collect();

        digest.reactions = reactions;
        digest.isotopes = isotopes;
        digest
    }

    /// Serializes this digest as deterministic pretty-printed JSON.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Pure Markdown renderer (zero `stdout` writes) producing `# Hadron-RS Fleet Digest`,
    /// summary bullets, `## Reaction Breakdown` Markdown table
    /// `| Reaction | Runs | Extracted | Mean Composite | Tokens | Orbits | Coulomb Ignitions |`,
    /// and `## Isotope Breakdown` Markdown table
    /// `| Element | Z | Impulses | Tokens | Coulomb Ignitions | Skills Minted |`.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# Hadron-RS Fleet Digest");
        let _ = writeln!(out);
        let _ = writeln!(out, "- **Total Runs**: {}", self.total_runs);
        let _ = writeln!(out, "- **Extracted Runs**: {}", self.extracted_runs);
        let _ = writeln!(out, "- **Total Tokens**: {}", self.total_tokens);
        let _ = writeln!(out, "- **Total Orbits**: {}", self.total_orbits);
        let _ = writeln!(
            out,
            "- **Coulomb Ignitions**: {}",
            self.total_coulomb_ignitions
        );
        let _ = writeln!(
            out,
            "- **Cross-Crate Backtracks**: {}",
            self.total_cross_crate_backtracks
        );
        let _ = writeln!(out);
        let _ = writeln!(out, "## Reaction Breakdown");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Reaction | Runs | Extracted | Mean Composite | Tokens | Orbits | Coulomb Ignitions |"
        );
        let _ = writeln!(out, "| :--- | ---: | ---: | ---: | ---: | ---: | ---: |");
        for row in &self.reactions {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {:.3} | {} | {} | {} |",
                row.reaction,
                row.runs,
                row.extracted_runs,
                row.mean_composite,
                row.total_tokens,
                row.total_orbits,
                row.coulomb_ignitions
            );
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "## Isotope Breakdown");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Element | Z | Impulses | Tokens | Coulomb Ignitions | Skills Minted |"
        );
        let _ = writeln!(out, "| :--- | ---: | ---: | ---: | ---: | ---: |");
        for row in &self.isotopes {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} |",
                row.symbol,
                row.atomic_number,
                row.impulses,
                row.tokens,
                row.coulomb_ignitions,
                row.skills_minted
            );
        }
        out
    }
}

/// Convenience constructor delegating to [`FleetDigest::from_dossiers`].
pub fn build_fleet_digest(dossiers: &[RunDossier]) -> FleetDigest {
    FleetDigest::from_dossiers(dossiers)
}
