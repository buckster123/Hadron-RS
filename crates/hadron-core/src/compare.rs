//! Deterministic A/B [`RunDossier`] comparator (`D6` pure JSON & Markdown analytics).
//!
//! Compares a `baseline` (`A`) and `candidate` (`B`) [`RunDossier`] into a serializable
//! [`RunComparison`] capturing:
//! 1. Run-level metadata and signed deltas (`candidate - baseline`).
//! 2. Fixed-order per-ring deltas across `Linac`, `Ps`, `Sps`, and `Lhc`.
//! 3. Nucleosynthesis cross-section A/B shifts across the sorted union of active [`ElementTier`]s
//!    present in either `baseline.cross_sections` or `candidate.cross_sections`, ordered strictly
//!    by ascending atomic number `Z` (`1, 2, 6, 10, 18`).
//!
//! Invariants:
//! - Zero `stdout` or `stderr` writes (`D6`) and zero `unsafe`.
//! - Every signed delta is computed as `candidate - baseline` without integer overflow.
//! - `token_pct_change` is `None` iff `baseline.total_tokens == 0`; otherwise
//!   `Some(((candidate.total_tokens as f64 - baseline.total_tokens as f64) / baseline.total_tokens as f64) * 100.0)`.
//! - Non-finite `mean_active_composite` inputs (`NaN` / `±inf`) are sanitized to `0.0` before
//!   computing `mean_active_composite_delta` so all serialized `f32`/`f64` fields are finite.
//! - Within-run `token_share_pct` for each tier is `0.0` when that run's total elemental token sum
//!   across `cross_sections` is `0`, and `(tier_tokens as f64 / run_elem_token_sum as f64) * 100.0`
//!   otherwise.

use crate::dossier::{ElementCrossSection, RingMetrics, RunDossier};
use crate::model::RingKind;
use crate::topology::ElementTier;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use uuid::Uuid;

/// Baseline vs. candidate counters and signed deltas (`candidate - baseline`) for a single ring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingMetricsDelta {
    pub ring: RingKind,
    pub baseline_event_count: u64,
    pub candidate_event_count: u64,
    pub event_count_delta: i128,
    pub baseline_orbit_count: u32,
    pub candidate_orbit_count: u32,
    pub orbit_count_delta: i64,
    pub baseline_collimator_count: u64,
    pub candidate_collimator_count: u64,
    pub collimator_count_delta: i128,
    pub baseline_detector_count: u64,
    pub candidate_detector_count: u64,
    pub detector_count_delta: i128,
}

/// Fixed-order per-ring A/B comparison across `Linac`, `Ps`, `Sps`, and `Lhc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingComparisonBreakdown {
    pub linac: RingMetricsDelta,
    pub ps: RingMetricsDelta,
    pub sps: RingMetricsDelta,
    pub lhc: RingMetricsDelta,
}

impl RingComparisonBreakdown {
    /// Returns an immutable reference to the delta record for `ring`.
    pub fn get(&self, ring: RingKind) -> &RingMetricsDelta {
        match ring {
            RingKind::Linac => &self.linac,
            RingKind::Ps => &self.ps,
            RingKind::Sps => &self.sps,
            RingKind::Lhc => &self.lhc,
        }
    }

    /// Returns all four ring delta records in canonical accelerator order (`Linac`, `Ps`, `Sps`, `Lhc`).
    pub fn as_array(&self) -> [&RingMetricsDelta; 4] {
        [&self.linac, &self.ps, &self.sps, &self.lhc]
    }
}

/// Per-element nucleosynthesis cross-section A/B shift (`candidate - baseline`).
///
/// Ordered strictly by ascending atomic number `Z` across the union of [`ElementTier`]s
/// present in `baseline.cross_sections` or `candidate.cross_sections`. If a manually constructed
/// dossier contains multiple entries for the same `tier`, their counters are aggregated via
/// `saturating_add` before computing shares and signed deltas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementCrossSectionDelta {
    pub tier: ElementTier,
    pub symbol: String,
    pub atomic_number: u8,
    pub baseline_impulses: u64,
    pub candidate_impulses: u64,
    pub impulse_delta: i128,
    pub baseline_tokens: u64,
    pub candidate_tokens: u64,
    pub token_delta: i128,
    pub baseline_token_share_pct: f64,
    pub candidate_token_share_pct: f64,
    pub token_share_pct_delta: f64,
    pub baseline_coulomb_ignitions: u64,
    pub candidate_coulomb_ignitions: u64,
    pub coulomb_ignition_delta: i128,
    pub baseline_skills_minted: u64,
    pub candidate_skills_minted: u64,
    pub skills_minted_delta: i128,
}

/// Complete deterministic A/B comparison between a `baseline` and `candidate` [`RunDossier`].
///
/// Markdown rendering (`to_markdown`) produces a pure deterministic report containing:
/// - `# Hadron-RS Run Comparison`
/// - `## Run Metadata & Deltas` (run IDs, reactions, extraction flags, orbits, tokens & `%` change,
///   elapsed ms, Coulomb ignitions, and mean active composite with signed deltas)
/// - `## Ring Telemetry Deltas` (fixed-order table for `Linac`, `Ps`, `Sps`, `Lhc`)
/// - `## Nucleosynthesis Cross-Section Shifts` (ascending-`Z` table, or
///   `_No elemental RF impulses recorded._` when `cross_sections` is empty)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunComparison {
    pub baseline_run_id: Option<Uuid>,
    pub candidate_run_id: Option<Uuid>,
    pub baseline_reaction: Option<String>,
    pub candidate_reaction: Option<String>,
    pub baseline_extracted: bool,
    pub candidate_extracted: bool,
    pub baseline_orbits: u32,
    pub candidate_orbits: u32,
    pub orbit_delta: i64,
    pub baseline_tokens: u64,
    pub candidate_tokens: u64,
    pub token_delta: i128,
    pub token_pct_change: Option<f64>,
    pub baseline_elapsed_ms: u64,
    pub candidate_elapsed_ms: u64,
    pub elapsed_ms_delta: i128,
    pub baseline_coulomb_ignitions: u64,
    pub candidate_coulomb_ignitions: u64,
    pub coulomb_ignition_delta: i128,
    pub baseline_mean_active_composite: f32,
    pub candidate_mean_active_composite: f32,
    pub mean_active_composite_delta: f32,
    pub rings: RingComparisonBreakdown,
    pub cross_sections: Vec<ElementCrossSectionDelta>,
}

impl RunComparison {
    /// Deterministically computes an A/B [`RunComparison`] from `baseline` and `candidate`.
    pub fn from_dossiers(baseline: &RunDossier, candidate: &RunDossier) -> Self {
        let token_pct_change = if baseline.total_tokens == 0 {
            None
        } else {
            let base = baseline.total_tokens as f64;
            let cand = candidate.total_tokens as f64;
            Some(((cand - base) / base) * 100.0)
        };

        let baseline_mean_active_composite = sanitize_f32(baseline.particles.mean_active_composite);
        let candidate_mean_active_composite =
            sanitize_f32(candidate.particles.mean_active_composite);
        let mean_active_composite_delta =
            sanitize_f32(candidate_mean_active_composite - baseline_mean_active_composite);

        let rings = RingComparisonBreakdown {
            linac: ring_metrics_delta(
                RingKind::Linac,
                &baseline.rings.linac,
                &candidate.rings.linac,
            ),
            ps: ring_metrics_delta(RingKind::Ps, &baseline.rings.ps, &candidate.rings.ps),
            sps: ring_metrics_delta(RingKind::Sps, &baseline.rings.sps, &candidate.rings.sps),
            lhc: ring_metrics_delta(RingKind::Lhc, &baseline.rings.lhc, &candidate.rings.lhc),
        };

        let cross_sections =
            build_cross_section_deltas(&baseline.cross_sections, &candidate.cross_sections);

        Self {
            baseline_run_id: baseline.run_id,
            candidate_run_id: candidate.run_id,
            baseline_reaction: baseline.reaction.clone(),
            candidate_reaction: candidate.reaction.clone(),
            baseline_extracted: baseline.extracted,
            candidate_extracted: candidate.extracted,
            baseline_orbits: baseline.total_orbits,
            candidate_orbits: candidate.total_orbits,
            orbit_delta: signed_delta_u32(baseline.total_orbits, candidate.total_orbits),
            baseline_tokens: baseline.total_tokens,
            candidate_tokens: candidate.total_tokens,
            token_delta: signed_delta_u64(baseline.total_tokens, candidate.total_tokens),
            token_pct_change,
            baseline_elapsed_ms: baseline.elapsed_ms,
            candidate_elapsed_ms: candidate.elapsed_ms,
            elapsed_ms_delta: signed_delta_u64(baseline.elapsed_ms, candidate.elapsed_ms),
            baseline_coulomb_ignitions: baseline.coulomb_ignitions,
            candidate_coulomb_ignitions: candidate.coulomb_ignitions,
            coulomb_ignition_delta: signed_delta_u64(
                baseline.coulomb_ignitions,
                candidate.coulomb_ignitions,
            ),
            baseline_mean_active_composite,
            candidate_mean_active_composite,
            mean_active_composite_delta,
            rings,
            cross_sections,
        }
    }

    /// Serializes this comparison as deterministic pretty-printed JSON.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Renders a deterministic Markdown A/B report with zero `stdout` writes (`D6`).
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# Hadron-RS Run Comparison");
        let _ = writeln!(out);
        let _ = writeln!(out, "## Run Metadata & Deltas");
        let _ = writeln!(
            out,
            "| Metric | Baseline (A) | Candidate (B) | Delta (B - A) |"
        );
        let _ = writeln!(out, "| --- | --- | --- | --- |");
        let _ = writeln!(
            out,
            "| Run ID | {} | {} | — |",
            fmt_opt_uuid(self.baseline_run_id),
            fmt_opt_uuid(self.candidate_run_id),
        );
        let _ = writeln!(
            out,
            "| Reaction | {} | {} | — |",
            self.baseline_reaction.as_deref().unwrap_or("none"),
            self.candidate_reaction.as_deref().unwrap_or("none"),
        );
        let _ = writeln!(
            out,
            "| Extracted | {} | {} | — |",
            self.baseline_extracted, self.candidate_extracted,
        );
        let _ = writeln!(
            out,
            "| Orbits | {} | {} | {:+} |",
            self.baseline_orbits, self.candidate_orbits, self.orbit_delta,
        );
        let _ = writeln!(
            out,
            "| Total Tokens | {} | {} | {:+} ({}) |",
            self.baseline_tokens,
            self.candidate_tokens,
            self.token_delta,
            fmt_opt_pct(self.token_pct_change),
        );
        let _ = writeln!(
            out,
            "| Elapsed (ms) | {} | {} | {:+} |",
            self.baseline_elapsed_ms, self.candidate_elapsed_ms, self.elapsed_ms_delta,
        );
        let _ = writeln!(
            out,
            "| Coulomb Ignitions | {} | {} | {:+} |",
            self.baseline_coulomb_ignitions,
            self.candidate_coulomb_ignitions,
            self.coulomb_ignition_delta,
        );
        let _ = writeln!(
            out,
            "| Mean Active Composite | {:.4} | {:.4} | {:+.4} |",
            self.baseline_mean_active_composite,
            self.candidate_mean_active_composite,
            self.mean_active_composite_delta,
        );

        let _ = writeln!(out);
        let _ = writeln!(out, "## Ring Telemetry Deltas");
        let _ = writeln!(
            out,
            "| Ring | Events (A -> B, Δ) | Orbits (A -> B, Δ) | Collimators (A -> B, Δ) | Detectors (A -> B, Δ) |"
        );
        let _ = writeln!(out, "| --- | --- | --- | --- | --- |");
        for ring in self.rings.as_array() {
            let _ = writeln!(
                out,
                "| {} | {} -> {} ({:+}) | {} -> {} ({:+}) | {} -> {} ({:+}) | {} -> {} ({:+}) |",
                ring_label(ring.ring),
                ring.baseline_event_count,
                ring.candidate_event_count,
                ring.event_count_delta,
                ring.baseline_orbit_count,
                ring.candidate_orbit_count,
                ring.orbit_count_delta,
                ring.baseline_collimator_count,
                ring.candidate_collimator_count,
                ring.collimator_count_delta,
                ring.baseline_detector_count,
                ring.candidate_detector_count,
                ring.detector_count_delta,
            );
        }

        let _ = writeln!(out);
        let _ = writeln!(out, "## Nucleosynthesis Cross-Section Shifts");
        if self.cross_sections.is_empty() {
            let _ = writeln!(out, "_No elemental RF impulses recorded._");
        } else {
            let _ = writeln!(
                out,
                "| Z | Symbol | Impulses (A -> B, Δ) | Tokens (A -> B, Δ) | Token Share % (A -> B, Δ) | Coulomb (A -> B, Δ) | Skills (A -> B, Δ) |"
            );
            let _ = writeln!(out, "| --- | --- | --- | --- | --- | --- | --- |");
            for cs in &self.cross_sections {
                let _ = writeln!(
                    out,
                    "| {} | {} | {} -> {} ({:+}) | {} -> {} ({:+}) | {:.2}% -> {:.2}% ({:+.2}pp) | {} -> {} ({:+}) | {} -> {} ({:+}) |",
                    cs.atomic_number,
                    cs.symbol,
                    cs.baseline_impulses,
                    cs.candidate_impulses,
                    cs.impulse_delta,
                    cs.baseline_tokens,
                    cs.candidate_tokens,
                    cs.token_delta,
                    cs.baseline_token_share_pct,
                    cs.candidate_token_share_pct,
                    cs.token_share_pct_delta,
                    cs.baseline_coulomb_ignitions,
                    cs.candidate_coulomb_ignitions,
                    cs.coulomb_ignition_delta,
                    cs.baseline_skills_minted,
                    cs.candidate_skills_minted,
                    cs.skills_minted_delta,
                );
            }
        }

        out
    }
}

/// Convenience constructor delegating to [`RunComparison::from_dossiers`].
pub fn compare_run_dossiers(baseline: &RunDossier, candidate: &RunDossier) -> RunComparison {
    RunComparison::from_dossiers(baseline, candidate)
}

struct TierAccumulator {
    tier: ElementTier,
    symbol: String,
    atomic_number: u8,
    baseline_impulses: u64,
    candidate_impulses: u64,
    baseline_tokens: u64,
    candidate_tokens: u64,
    baseline_coulomb_ignitions: u64,
    candidate_coulomb_ignitions: u64,
    baseline_skills_minted: u64,
    candidate_skills_minted: u64,
}

fn accumulate_cross_sections(
    map: &mut BTreeMap<u8, TierAccumulator>,
    entries: &[ElementCrossSection],
    is_candidate: bool,
) {
    for entry in entries {
        let acc = map
            .entry(entry.atomic_number)
            .or_insert_with(|| TierAccumulator {
                tier: entry.tier,
                symbol: entry.symbol.clone(),
                atomic_number: entry.atomic_number,
                baseline_impulses: 0,
                candidate_impulses: 0,
                baseline_tokens: 0,
                candidate_tokens: 0,
                baseline_coulomb_ignitions: 0,
                candidate_coulomb_ignitions: 0,
                baseline_skills_minted: 0,
                candidate_skills_minted: 0,
            });
        if is_candidate {
            acc.candidate_impulses = acc.candidate_impulses.saturating_add(entry.impulses);
            acc.candidate_tokens = acc.candidate_tokens.saturating_add(entry.tokens);
            acc.candidate_coulomb_ignitions = acc
                .candidate_coulomb_ignitions
                .saturating_add(entry.coulomb_ignitions);
            acc.candidate_skills_minted = acc
                .candidate_skills_minted
                .saturating_add(entry.skills_minted);
        } else {
            acc.baseline_impulses = acc.baseline_impulses.saturating_add(entry.impulses);
            acc.baseline_tokens = acc.baseline_tokens.saturating_add(entry.tokens);
            acc.baseline_coulomb_ignitions = acc
                .baseline_coulomb_ignitions
                .saturating_add(entry.coulomb_ignitions);
            acc.baseline_skills_minted = acc
                .baseline_skills_minted
                .saturating_add(entry.skills_minted);
        }
    }
}

fn build_cross_section_deltas(
    baseline: &[ElementCrossSection],
    candidate: &[ElementCrossSection],
) -> Vec<ElementCrossSectionDelta> {
    let mut merged: BTreeMap<u8, TierAccumulator> = BTreeMap::new();
    accumulate_cross_sections(&mut merged, baseline, false);
    accumulate_cross_sections(&mut merged, candidate, true);

    let baseline_token_sum = merged.values().fold(0u128, |sum, acc| {
        sum.saturating_add(u128::from(acc.baseline_tokens))
    });
    let candidate_token_sum = merged.values().fold(0u128, |sum, acc| {
        sum.saturating_add(u128::from(acc.candidate_tokens))
    });

    merged
        .into_values()
        .map(|acc| {
            let baseline_token_share_pct = token_share_pct(acc.baseline_tokens, baseline_token_sum);
            let candidate_token_share_pct =
                token_share_pct(acc.candidate_tokens, candidate_token_sum);
            ElementCrossSectionDelta {
                tier: acc.tier,
                symbol: acc.symbol,
                atomic_number: acc.atomic_number,
                baseline_impulses: acc.baseline_impulses,
                candidate_impulses: acc.candidate_impulses,
                impulse_delta: signed_delta_u64(acc.baseline_impulses, acc.candidate_impulses),
                baseline_tokens: acc.baseline_tokens,
                candidate_tokens: acc.candidate_tokens,
                token_delta: signed_delta_u64(acc.baseline_tokens, acc.candidate_tokens),
                baseline_token_share_pct,
                candidate_token_share_pct,
                token_share_pct_delta: candidate_token_share_pct - baseline_token_share_pct,
                baseline_coulomb_ignitions: acc.baseline_coulomb_ignitions,
                candidate_coulomb_ignitions: acc.candidate_coulomb_ignitions,
                coulomb_ignition_delta: signed_delta_u64(
                    acc.baseline_coulomb_ignitions,
                    acc.candidate_coulomb_ignitions,
                ),
                baseline_skills_minted: acc.baseline_skills_minted,
                candidate_skills_minted: acc.candidate_skills_minted,
                skills_minted_delta: signed_delta_u64(
                    acc.baseline_skills_minted,
                    acc.candidate_skills_minted,
                ),
            }
        })
        .collect()
}

fn ring_metrics_delta(
    ring: RingKind,
    baseline: &RingMetrics,
    candidate: &RingMetrics,
) -> RingMetricsDelta {
    RingMetricsDelta {
        ring,
        baseline_event_count: baseline.event_count,
        candidate_event_count: candidate.event_count,
        event_count_delta: signed_delta_u64(baseline.event_count, candidate.event_count),
        baseline_orbit_count: baseline.orbit_count,
        candidate_orbit_count: candidate.orbit_count,
        orbit_count_delta: signed_delta_u32(baseline.orbit_count, candidate.orbit_count),
        baseline_collimator_count: baseline.collimator_count,
        candidate_collimator_count: candidate.collimator_count,
        collimator_count_delta: signed_delta_u64(
            baseline.collimator_count,
            candidate.collimator_count,
        ),
        baseline_detector_count: baseline.detector_count,
        candidate_detector_count: candidate.detector_count,
        detector_count_delta: signed_delta_u64(baseline.detector_count, candidate.detector_count),
    }
}

fn signed_delta_u32(baseline: u32, candidate: u32) -> i64 {
    i64::from(candidate) - i64::from(baseline)
}

fn signed_delta_u64(baseline: u64, candidate: u64) -> i128 {
    i128::from(candidate) - i128::from(baseline)
}

fn sanitize_f32(value: f32) -> f32 {
    if value.is_finite() {
        if value == 0.0 { 0.0 } else { value }
    } else {
        0.0
    }
}

fn token_share_pct(tokens: u64, total: u128) -> f64 {
    if total == 0 {
        0.0
    } else {
        (tokens as f64 / total as f64) * 100.0
    }
}

fn ring_label(ring: RingKind) -> &'static str {
    match ring {
        RingKind::Linac => "Linac",
        RingKind::Ps => "Ps",
        RingKind::Sps => "Sps",
        RingKind::Lhc => "Lhc",
    }
}

fn fmt_opt_uuid(id: Option<Uuid>) -> String {
    id.map_or_else(|| "none".to_string(), |u| u.to_string())
}

fn fmt_opt_pct(pct: Option<f64>) -> String {
    pct.map_or_else(|| "n/a".to_string(), |v| format!("{v:+.2}%"))
}
