//! Deterministic multi-run fleet, locality offload, and isotope digest reducer (`FleetDigest`, `D22`).
//!
//! Stdio invariant (`D6`): pure data transformation with zero `stdout` writes and zero `unsafe`.

use crate::dossier::RunDossier;
use crate::topology::ElementTier;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Aggregated telemetry row for a normalized reaction topology bucket (`D22`).
///
/// Invariants:
/// - `reaction` is normalized by trimming whitespace on `dossier.reaction` and mapping `None`
///   or empty strings to `"default"`.
/// - `extraction_rate` is `extracted_runs / runs` (`0.0` when `runs == 0`).
/// - `extracted_mean_composite`, `extracted_mean_tokens`, and `extracted_mean_orbits` are
///   computed strictly across `dossier.extracted == true` runs so early aborted/unextracted
///   test shots (`0.000`) never artificially depress extracted quality metrics (`0` / `0.0`
///   when `extracted_runs == 0`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReactionDigestRow {
    pub reaction: String,
    pub runs: usize,
    pub extracted_runs: usize,
    #[serde(default)]
    pub extraction_rate: f64,
    pub mean_composite: f32,
    #[serde(default)]
    pub extracted_mean_composite: f32,
    #[serde(default)]
    pub extracted_mean_tokens: u64,
    #[serde(default)]
    pub extracted_mean_orbits: f32,
    pub total_tokens: u64,
    #[serde(default)]
    pub cloud_tokens: u64,
    #[serde(default)]
    pub local_tokens: u64,
    pub total_orbits: u32,
    pub coulomb_ignitions: u64,
}

/// Aggregated per-element nucleosynthesis cross-section counters across a fleet of runs.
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

/// Deterministic multi-run fleet, locality offload, and isotope digest folded from `&[RunDossier]` (`D22`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetDigest {
    pub total_runs: usize,
    pub extracted_runs: usize,
    #[serde(default)]
    pub extraction_rate: f64,
    pub total_tokens: u64,
    #[serde(default)]
    pub cloud_tokens: u64,
    #[serde(default)]
    pub local_tokens: u64,
    #[serde(default)]
    pub local_offload_pct: f64,
    #[serde(default)]
    pub unclassified_tokens: u64,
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
    extracted_composite_sum: f64,
    extracted_tokens_sum: u128,
    extracted_orbits_sum: u64,
    total_tokens: u64,
    cloud_tokens: u64,
    local_tokens: u64,
    total_orbits: u32,
    coulomb_ignitions: u64,
}

fn normalize_reaction(raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => "default".to_owned(),
    }
}

fn sanitize_f32(value: f32) -> f32 {
    if !value.is_finite() || value == 0.0 {
        0.0
    } else {
        value
    }
}

fn sanitize_f64(value: f64) -> f64 {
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
            let (d_cloud, d_local) =
                if dossier.cloud_tokens == 0 && dossier.local_tokens == 0 && tokens > 0 {
                    (tokens, 0)
                } else {
                    (dossier.cloud_tokens, dossier.local_tokens)
                };
            let orbits = dossier.total_orbits;
            let ignitions = dossier.coulomb_ignitions;
            let composite = f64::from(sanitize_f32(dossier.particles.mean_active_composite));

            digest.extracted_runs = digest.extracted_runs.saturating_add(extracted);
            digest.total_tokens = digest.total_tokens.saturating_add(tokens);
            digest.cloud_tokens = digest.cloud_tokens.saturating_add(d_cloud);
            digest.local_tokens = digest.local_tokens.saturating_add(d_local);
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
            if dossier.extracted {
                acc.extracted_composite_sum += composite;
                acc.extracted_tokens_sum =
                    acc.extracted_tokens_sum.saturating_add(u128::from(tokens));
                acc.extracted_orbits_sum =
                    acc.extracted_orbits_sum.saturating_add(u64::from(orbits));
            }
            acc.total_tokens = acc.total_tokens.saturating_add(tokens);
            acc.cloud_tokens = acc.cloud_tokens.saturating_add(d_cloud);
            acc.local_tokens = acc.local_tokens.saturating_add(d_local);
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

        digest.extraction_rate = if digest.total_runs == 0 {
            0.0
        } else {
            sanitize_f64(digest.extracted_runs as f64 / digest.total_runs as f64)
        };
        let locality_sum = u128::from(digest.cloud_tokens) + u128::from(digest.local_tokens);
        digest.local_offload_pct = if locality_sum == 0 {
            0.0
        } else {
            sanitize_f64((digest.local_tokens as f64 / locality_sum as f64) * 100.0)
        };

        let mut reactions: Vec<ReactionDigestRow> = reaction_map
            .into_iter()
            .map(|(reaction, acc)| {
                let extraction_rate = if acc.runs == 0 {
                    0.0
                } else {
                    sanitize_f64(acc.extracted_runs as f64 / acc.runs as f64)
                };
                let mean_composite = if acc.runs == 0 {
                    0.0
                } else {
                    sanitize_f32((acc.composite_sum / acc.runs as f64) as f32)
                };
                let (extracted_mean_composite, extracted_mean_tokens, extracted_mean_orbits) =
                    if acc.extracted_runs == 0 {
                        (0.0, 0, 0.0)
                    } else {
                        let ex_n = acc.extracted_runs as f64;
                        let ex_comp = sanitize_f32((acc.extracted_composite_sum / ex_n) as f32);
                        let ex_tok = (acc.extracted_tokens_sum / acc.extracted_runs as u128) as u64;
                        let ex_orb = sanitize_f32((acc.extracted_orbits_sum as f64 / ex_n) as f32);
                        (ex_comp, ex_tok, ex_orb)
                    };
                ReactionDigestRow {
                    reaction,
                    runs: acc.runs,
                    extracted_runs: acc.extracted_runs,
                    extraction_rate,
                    mean_composite,
                    extracted_mean_composite,
                    extracted_mean_tokens,
                    extracted_mean_orbits,
                    total_tokens: acc.total_tokens,
                    cloud_tokens: acc.cloud_tokens,
                    local_tokens: acc.local_tokens,
                    total_orbits: acc.total_orbits,
                    coulomb_ignitions: acc.coulomb_ignitions,
                }
            })
            .collect();

        reactions.sort_by(|a, b| {
            b.extracted_runs
                .cmp(&a.extracted_runs)
                .then_with(|| {
                    b.extracted_mean_composite
                        .total_cmp(&a.extracted_mean_composite)
                })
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

        let sum_isotope_tokens: u64 = isotopes
            .iter()
            .fold(0u64, |acc, r| acc.saturating_add(r.tokens));
        digest.unclassified_tokens = digest.total_tokens.saturating_sub(sum_isotope_tokens);

        digest.reactions = reactions;
        digest.isotopes = isotopes;
        digest
    }

    /// Serializes this digest as deterministic pretty-printed JSON.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Pure Markdown renderer (zero `stdout` writes) producing `# Hadron-RS Fleet Digest`,
    /// summary bullets (including `Extraction Rate` and `Cloud / Local` token offload),
    /// `## Reaction Breakdown` table, and `## Isotope Breakdown` table (reconciling any
    /// pre-`v0.6` `unclassified` legacy tokens).
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# Hadron-RS Fleet Digest");
        let _ = writeln!(out);
        let _ = writeln!(out, "- **Total Runs**: {}", self.total_runs);
        let _ = writeln!(
            out,
            "- **Extracted Runs**: {} ({:.1}%)",
            self.extracted_runs,
            sanitize_f64(self.extraction_rate) * 100.0
        );
        let _ = writeln!(out, "- **Total Tokens**: {}", self.total_tokens);
        let _ = writeln!(
            out,
            "- **Cloud / Local Tokens**: {} / {} ({:.1}% local offload)",
            self.cloud_tokens,
            self.local_tokens,
            sanitize_f64(self.local_offload_pct)
        );
        if self.unclassified_tokens > 0 {
            let _ = writeln!(
                out,
                "- **Unclassified Legacy Tokens**: {}",
                self.unclassified_tokens
            );
        }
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
            "| Reaction | Runs | Extracted | Extraction Rate | Extracted E_comp | Mean Tokens (Extr) | Mean Orbits (Extr) | Tokens | Orbits | Coulomb Ignitions |"
        );
        let _ = writeln!(
            out,
            "| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
        );
        for row in &self.reactions {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {:.1}% | {:.3} | {} | {:.2} | {} | {} | {} |",
                row.reaction,
                row.runs,
                row.extracted_runs,
                sanitize_f64(row.extraction_rate) * 100.0,
                sanitize_f32(row.extracted_mean_composite),
                row.extracted_mean_tokens,
                sanitize_f32(row.extracted_mean_orbits),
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
        if self.unclassified_tokens > 0 {
            let _ = writeln!(
                out,
                "| unclassified | 0 | 0 | {} | 0 | 0 |",
                self.unclassified_tokens
            );
        }
        out
    }
}

/// Convenience constructor delegating to [`FleetDigest::from_dossiers`].
pub fn build_fleet_digest(dossiers: &[RunDossier]) -> FleetDigest {
    FleetDigest::from_dossiers(dossiers)
}
