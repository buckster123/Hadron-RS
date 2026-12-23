//! Deterministic flight analytics and Markdown run dossier reducer.
//!
//! Folds slices of [`FlightRecordEnvelope`] (leveraging [`crate::hud::HudState`] and
//! [`crate::model::HadronEvent`]) into a serializable [`RunDossier`] with zero `stdout` writes
//! (`D6`), zero `unsafe`, and fully deterministic field ordering.

use crate::flight::FlightRecordEnvelope;
use crate::hud::{HudRunPhase, HudState};
use crate::model::{HadronEvent, Octant, RingKind};
use crate::topology::ElementTier;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use uuid::Uuid;

/// Deterministic event and orbit counters for a single accelerator ring.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingMetrics {
    /// Total flight envelopes attributed to this ring.
    pub event_count: u64,
    /// Total `HadronEvent::OrbitCompleted` events observed in this ring.
    pub orbit_count: u32,
    /// Total `HadronEvent::CollimatorCompleted` events observed in this ring.
    pub collimator_count: u64,
    /// Total `HadronEvent::DetectorCompleted` events observed in this ring.
    pub detector_count: u64,
}

/// Fixed-order per-ring telemetry breakdown across `Linac`, `Ps`, `Sps`, and `Lhc`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingBreakdown {
    pub linac: RingMetrics,
    pub ps: RingMetrics,
    pub sps: RingMetrics,
    pub lhc: RingMetrics,
}

impl RingBreakdown {
    /// Returns an immutable reference to the counters for `ring`.
    pub fn get(&self, ring: RingKind) -> &RingMetrics {
        match ring {
            RingKind::Linac => &self.linac,
            RingKind::Ps => &self.ps,
            RingKind::Sps => &self.sps,
            RingKind::Lhc => &self.lhc,
        }
    }

    /// Returns a mutable reference to the counters for `ring`.
    pub fn get_mut(&mut self, ring: RingKind) -> &mut RingMetrics {
        match ring {
            RingKind::Linac => &mut self.linac,
            RingKind::Ps => &mut self.ps,
            RingKind::Sps => &mut self.sps,
            RingKind::Lhc => &mut self.lhc,
        }
    }
}

/// Active vs. fissioned particle aggregation summary.
///
/// Invariant: particles with `fissioned == true` MUST be counted in `fissioned_parent_count`
/// and explicitly excluded from `active_particle_count`, `min_active_composite`,
/// `mean_active_composite`, and `total_active_loc`.
/// When `active_particle_count == 0`, both composite metrics are `0.0`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParticleSummary {
    pub active_particle_count: usize,
    pub fissioned_parent_count: usize,
    pub min_active_composite: f32,
    pub mean_active_composite: f32,
    pub total_active_loc: usize,
}

/// VSM System 3 homeostat telemetry across observed `S3HomeostatWave` envelopes.
///
/// When `waves_observed == 0`, min/max bounds are `None` and `peak_ema_failure` is `0.0`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct S3HomeostatSummary {
    pub waves_observed: u32,
    pub min_permits: Option<usize>,
    pub max_permits: Option<usize>,
    pub min_diff_cap: Option<usize>,
    pub max_diff_cap: Option<usize>,
    pub peak_ema_failure: f32,
}

/// Ordered record of a single `HadronEvent::ContractAmended` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractAmendmentEntry {
    pub seq: u64,
    pub timestamp: DateTime<Utc>,
    pub bunch_id: Uuid,
    pub epoch: u32,
    pub kind: String,
    pub mutated_symbols: Vec<String>,
    pub summary: String,
}

/// VSM System 4 contract amendment log summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractAmendmentSummary {
    pub amendment_count: usize,
    pub highest_epoch: u32,
    pub entries: Vec<ContractAmendmentEntry>,
}

/// CerebroCortex operation counters derived from `HadronEvent::CerebroActivity`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CerebroOpsSummary {
    pub skill_mints: u64,
    pub recalls: u64,
    pub remembers: u64,
    pub other_ops: u64,
    pub total_ops: u64,
}

/// Micro-JEPA, Cortical Layer-5 `IT`/`PT`, BTSP, & Procedural RPE summary (`D24`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CognitiveSubstrateSummary {
    pub l5_it_tokens: usize,
    pub l5_pt_tokens: usize,
    pub apical_active: bool,
    pub schemas_matched: usize,
    pub schemas_minted: u64,
    pub btsp_plateaus: u64,
    pub rpe_alerts: u64,
    pub peak_surprise_z: Option<f32>,
    pub jepa_steps: u64,
    pub cerebellum_steps: u64,
    pub maturity_gamma: f32,
    pub micro_dreams: u64,
}

impl CognitiveSubstrateSummary {
    pub fn has_activity(&self) -> bool {
        self.l5_it_tokens > 0
            || self.l5_pt_tokens > 0
            || self.apical_active
            || self.schemas_matched > 0
            || self.schemas_minted > 0
            || self.btsp_plateaus > 0
            || self.rpe_alerts > 0
            || self.peak_surprise_z.is_some()
            || self.jepa_steps > 0
            || self.cerebellum_steps > 0
            || self.maturity_gamma > 0.0
            || self.micro_dreams > 0
    }
}

/// Per-element nucleosynthesis cross-section counters (`D18`), sorted by ascending atomic number `Z`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElementCrossSection {
    pub tier: ElementTier,
    pub symbol: String,
    pub atomic_number: u8,
    pub impulses: u64,
    pub tokens: u64,
    pub coulomb_ignitions: u64,
    pub skills_minted: u64,
}

/// Per-package multi-bunch wavefront execution summary (`D19`), sorted by `(wavefront_idx, package_name)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageWavefrontEntry {
    pub wavefront_idx: usize,
    pub package_name: String,
    pub target_kind: String,
    pub orbits: u32,
    pub tests_passed: u32,
    pub backtracks: u32,
}

/// Complete deterministic flight analytics dossier folded from `&[FlightRecordEnvelope]`.
///
/// Invariants:
/// - `elapsed_ms` is the clamped non-negative millisecond difference between the earliest and
///   latest envelope timestamps observed in the stream (`0` for empty or single-envelope input).
/// - `final_ring` and `terminal_phase` match the folded [`HudState`].
/// - `extracted` is `true` iff `terminal_phase == HudRunPhase::Extracted`.
/// - `to_markdown(&self)` is pure and never writes to `stdout` (`D6`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunDossier {
    pub run_id: Option<Uuid>,
    pub task: String,
    #[serde(default)]
    pub reaction: Option<String>,
    pub terminal_phase: HudRunPhase,
    pub final_ring: RingKind,
    pub extracted: bool,
    pub total_orbits: u32,
    pub total_tokens: u64,
    #[serde(default)]
    pub cloud_tokens: u64,
    #[serde(default)]
    pub local_tokens: u64,
    #[serde(default)]
    pub local_offload_pct: f64,
    #[serde(default)]
    pub pool_tokens: BTreeMap<String, u64>,
    #[serde(default)]
    pub first_pass_sps_collision: Option<bool>,
    #[serde(default)]
    pub coulomb_ignitions: u64,
    #[serde(default)]
    pub cross_crate_backtracks: u64,
    pub elapsed_ms: u64,
    pub event_count: usize,
    pub rings: RingBreakdown,
    #[serde(default)]
    pub cross_sections: Vec<ElementCrossSection>,
    #[serde(default)]
    pub wavefronts: Vec<PackageWavefrontEntry>,
    #[serde(default)]
    pub wavefront_planner_source: Option<String>,
    #[serde(default)]
    pub wavefront_package_scores: BTreeMap<String, f32>,
    pub particles: ParticleSummary,
    pub s3_homeostat: S3HomeostatSummary,
    pub amendments: ContractAmendmentSummary,
    pub cerebro: CerebroOpsSummary,
    #[serde(default)]
    pub cognitive: CognitiveSubstrateSummary,
}

impl RunDossier {
    /// Deterministically folds a slice of [`FlightRecordEnvelope`] entries into a [`RunDossier`].
    pub fn from_envelopes(envelopes: &[FlightRecordEnvelope]) -> Self {
        if envelopes.is_empty() {
            return Self {
                run_id: None,
                task: String::new(),
                reaction: None,
                terminal_phase: HudRunPhase::Waiting,
                final_ring: RingKind::Linac,
                extracted: false,
                total_orbits: 0,
                total_tokens: 0,
                cloud_tokens: 0,
                local_tokens: 0,
                local_offload_pct: 0.0,
                pool_tokens: BTreeMap::new(),
                first_pass_sps_collision: None,
                coulomb_ignitions: 0,
                cross_crate_backtracks: 0,
                elapsed_ms: 0,
                event_count: 0,
                rings: RingBreakdown::default(),
                cross_sections: Vec::new(),
                wavefronts: Vec::new(),
                wavefront_planner_source: None,
                wavefront_package_scores: BTreeMap::new(),
                particles: ParticleSummary::default(),
                s3_homeostat: S3HomeostatSummary::default(),
                amendments: ContractAmendmentSummary::default(),
                cerebro: CerebroOpsSummary::default(),
                cognitive: CognitiveSubstrateSummary::default(),
            };
        }

        #[derive(Default, Clone, Copy)]
        struct TierAccum {
            impulses: u64,
            tokens: u64,
            coulomb_ignitions: u64,
            skills_minted: u64,
        }

        let mut hud = HudState::new();
        let mut rings = RingBreakdown::default();
        let mut s3 = S3HomeostatSummary::default();
        let mut amendments = ContractAmendmentSummary::default();
        let mut cerebro = CerebroOpsSummary::default();
        let mut tier_acc = [TierAccum::default(); 5];
        let mut legacy_rf_impulses = [0_u64; 5];
        let mut legacy_untagged_skills = [0_u64; 5];
        let mut saw_rf_completed = false;
        let mut last_rf_tier: Option<ElementTier> = None;
        let mut last_legacy_tier: Option<ElementTier> = None;
        let mut total_coulomb_ignitions = 0_u64;
        let mut cross_crate_backtracks = 0_u64;
        let mut bunch_to_pkg: HashMap<Uuid, String> = HashMap::new();
        let mut pkg_wavefronts: BTreeMap<String, PackageWavefrontEntry> = BTreeMap::new();
        let mut wf_planner_source: Option<String> = None;
        let mut wf_package_scores: BTreeMap<String, f32> = BTreeMap::new();
        let mut pool_tokens: BTreeMap<String, u64> = BTreeMap::new();
        let mut first_pass_sps_collision: Option<bool> = None;
        let mut min_ts: Option<DateTime<Utc>> = None;
        let mut max_ts: Option<DateTime<Utc>> = None;
        let mut saw_run_started = false;

        for env in envelopes {
            min_ts = Some(min_ts.map_or(env.timestamp, |cur| cur.min(env.timestamp)));
            max_ts = Some(max_ts.map_or(env.timestamp, |cur| cur.max(env.timestamp)));

            let ring_before = hud.current_ring;
            hud.apply_envelope(env);

            let attributed_ring = match &env.event {
                HadronEvent::RunStarted { .. } => {
                    saw_run_started = true;
                    RingKind::Linac
                }
                HadronEvent::ParticleSpawned { ring, .. }
                | HadronEvent::OctantEntered { ring, .. }
                | HadronEvent::PhaseLockUpdated { ring, .. }
                | HadronEvent::CollimatorCompleted { ring, .. }
                | HadronEvent::DetectorCompleted { ring, .. }
                | HadronEvent::OrbitCompleted { ring, .. }
                | HadronEvent::S3HomeostatWave { ring, .. }
                | HadronEvent::ParticleApoptosed { ring, .. }
                | HadronEvent::CoulombBarrierIgnited { ring, .. }
                | HadronEvent::RfImpulseCompleted { ring, .. } => *ring,
                HadronEvent::RingTransition { to, .. } => *to,
                HadronEvent::CerebroActivity { .. }
                | HadronEvent::CognitiveTelemetry { .. }
                | HadronEvent::ParticleFission { .. }
                | HadronEvent::ParticleQuarantined { .. }
                | HadronEvent::AlgedonicAlert { .. }
                | HadronEvent::ContractAmended { .. }
                | HadronEvent::SuperBunchPlanned { .. }
                | HadronEvent::WavefrontTransition { .. }
                | HadronEvent::BunchWavefrontAssigned { .. }
                | HadronEvent::CrossCrateBacktrack { .. }
                | HadronEvent::RunCompleted { .. } => ring_before,
            };

            let rm = rings.get_mut(attributed_ring);
            rm.event_count = rm.event_count.saturating_add(1);

            match &env.event {
                HadronEvent::SuperBunchPlanned {
                    wavefronts,
                    package_scores,
                    planner_source,
                    ..
                } => {
                    if planner_source.is_some() {
                        wf_planner_source = planner_source.clone();
                    }
                    if !package_scores.is_empty() {
                        wf_package_scores = package_scores.clone();
                    }
                    for (wf_idx, pkgs) in wavefronts.iter().enumerate() {
                        for pkg in pkgs {
                            pkg_wavefronts.entry(pkg.clone()).or_insert_with(|| {
                                PackageWavefrontEntry {
                                    wavefront_idx: wf_idx,
                                    package_name: pkg.clone(),
                                    target_kind: "lib".to_string(),
                                    orbits: 0,
                                    tests_passed: 0,
                                    backtracks: 0,
                                }
                            });
                        }
                    }
                }
                HadronEvent::BunchWavefrontAssigned {
                    bunch_id,
                    package_name,
                    target_kind,
                    wavefront_idx,
                    ..
                } => {
                    bunch_to_pkg.insert(*bunch_id, package_name.clone());
                    let entry = pkg_wavefronts
                        .entry(package_name.clone())
                        .or_insert_with(|| PackageWavefrontEntry {
                            wavefront_idx: *wavefront_idx,
                            package_name: package_name.clone(),
                            target_kind: target_kind.label().to_string(),
                            orbits: 0,
                            tests_passed: 0,
                            backtracks: 0,
                        });
                    entry.wavefront_idx = *wavefront_idx;
                    entry.target_kind = target_kind.label().to_string();
                }
                HadronEvent::CrossCrateBacktrack { from_package, .. } => {
                    cross_crate_backtracks = cross_crate_backtracks.saturating_add(1);
                    if let Some(entry) = pkg_wavefronts.get_mut(from_package) {
                        entry.backtracks = entry.backtracks.saturating_add(1);
                    }
                }
                HadronEvent::OrbitCompleted { bunch_id, .. } => {
                    rm.orbit_count = rm.orbit_count.saturating_add(1);
                    if let Some(pkg) = bunch_to_pkg.get(bunch_id)
                        && let Some(entry) = pkg_wavefronts.get_mut(pkg)
                    {
                        entry.orbits = entry.orbits.saturating_add(1);
                    }
                }
                HadronEvent::CollimatorCompleted { .. } => {
                    rm.collimator_count = rm.collimator_count.saturating_add(1);
                }
                HadronEvent::DetectorCompleted {
                    bunch_id,
                    ring,
                    passed,
                    passed_tests,
                    ..
                } => {
                    rm.detector_count = rm.detector_count.saturating_add(1);
                    if *ring == RingKind::Sps && first_pass_sps_collision.is_none() {
                        first_pass_sps_collision = Some(*passed);
                    }
                    if *passed
                        && let Some(bid) = bunch_id
                        && let Some(pkg) = bunch_to_pkg.get(bid)
                        && let Some(entry) = pkg_wavefronts.get_mut(pkg)
                    {
                        entry.tests_passed = entry.tests_passed.max(*passed_tests);
                    }
                }
                HadronEvent::S3HomeostatWave {
                    ema_failure,
                    active_permits,
                    diff_line_cap,
                    ..
                } => {
                    s3.waves_observed = s3.waves_observed.saturating_add(1);
                    update_bounds(&mut s3.min_permits, &mut s3.max_permits, *active_permits);
                    update_bounds(&mut s3.min_diff_cap, &mut s3.max_diff_cap, *diff_line_cap);
                    if ema_failure.is_finite() {
                        s3.peak_ema_failure = s3.peak_ema_failure.max(*ema_failure);
                    }
                }
                HadronEvent::ContractAmended {
                    bunch_id,
                    epoch,
                    kind,
                    mutated_symbols,
                    summary,
                    ..
                } => {
                    amendments.highest_epoch = amendments.highest_epoch.max(*epoch);
                    amendments.entries.push(ContractAmendmentEntry {
                        seq: env.seq,
                        timestamp: env.timestamp,
                        bunch_id: *bunch_id,
                        epoch: *epoch,
                        kind: kind.clone(),
                        mutated_symbols: mutated_symbols.clone(),
                        summary: summary.clone(),
                    });
                }
                HadronEvent::OctantEntered {
                    octant: Octant::RfCavity,
                    detail,
                    ..
                } => {
                    if let Some((inferred, _)) = ElementTier::infer_from_rf_detail(detail) {
                        legacy_rf_impulses[inferred.index()] =
                            legacy_rf_impulses[inferred.index()].saturating_add(1);
                        last_legacy_tier = Some(inferred);
                    }
                }
                HadronEvent::CoulombBarrierIgnited { to_tier, .. } => {
                    total_coulomb_ignitions = total_coulomb_ignitions.saturating_add(1);
                    let slot = &mut tier_acc[to_tier.index()];
                    slot.coulomb_ignitions = slot.coulomb_ignitions.saturating_add(1);
                }
                HadronEvent::RfImpulseCompleted {
                    element_tier,
                    pool_name,
                    tokens_used,
                    ..
                } => {
                    saw_rf_completed = true;
                    last_rf_tier = Some(*element_tier);
                    let tok = u64::from(*tokens_used);
                    let slot = &mut tier_acc[element_tier.index()];
                    slot.impulses = slot.impulses.saturating_add(1);
                    slot.tokens = slot.tokens.saturating_add(tok);
                    let pool_key = pool_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("default")
                        .to_string();
                    let p_slot = pool_tokens.entry(pool_key).or_insert(0);
                    *p_slot = p_slot.saturating_add(tok);
                }
                HadronEvent::CerebroActivity { op, detail, .. } => {
                    cerebro.total_ops = cerebro.total_ops.saturating_add(1);
                    let op_lc = op.to_ascii_lowercase();
                    let is_mint = op_lc.contains("store_skill") || op_lc.contains("mint");
                    let slot = if is_mint {
                        &mut cerebro.skill_mints
                    } else if op_lc.contains("recall") {
                        &mut cerebro.recalls
                    } else if op_lc.contains("remember")
                        || op_lc.contains("freeze_subcontract")
                        || op_lc.starts_with("s4_")
                    {
                        &mut cerebro.remembers
                    } else {
                        &mut cerebro.other_ops
                    };
                    *slot = slot.saturating_add(1);
                    if is_mint {
                        if let Some(tagged_tier) = ElementTier::parse_from_skill_detail(detail) {
                            let ts = &mut tier_acc[tagged_tier.index()];
                            ts.skills_minted = ts.skills_minted.saturating_add(1);
                        } else if let Some(fallback_tier) = last_rf_tier.or(last_legacy_tier) {
                            legacy_untagged_skills[fallback_tier.index()] =
                                legacy_untagged_skills[fallback_tier.index()].saturating_add(1);
                        }
                    }
                }
                _ => {}
            }
        }

        amendments.amendment_count = amendments.entries.len();
        let elapsed_ms = min_ts
            .zip(max_ts)
            .and_then(|(s, e)| u64::try_from((e - s).num_milliseconds()).ok())
            .unwrap_or(0);

        let mut particles = ParticleSummary::default();
        let mut active_comp_sum = 0.0_f64;
        let mut min_active_comp: Option<f32> = None;
        for row in &hud.particles {
            if row.fissioned {
                particles.fissioned_parent_count =
                    particles.fissioned_parent_count.saturating_add(1);
                continue;
            }
            particles.active_particle_count = particles.active_particle_count.saturating_add(1);
            particles.total_active_loc = particles.total_active_loc.saturating_add(row.loc);
            let comp = if row.composite.is_finite() {
                row.composite
            } else {
                0.0
            };
            active_comp_sum += f64::from(comp);
            min_active_comp = Some(min_active_comp.map_or(comp, |cur| cur.min(comp)));
        }
        if particles.active_particle_count > 0 {
            particles.min_active_composite = min_active_comp.unwrap_or(0.0);
            particles.mean_active_composite =
                (active_comp_sum / particles.active_particle_count as f64) as f32;
        }

        let ring_orbits = [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc]
            .into_iter()
            .fold(0_u32, |acc, r| acc.saturating_add(rings.get(r).orbit_count));

        if !saw_rf_completed {
            // Retroactive backfill for pre-`v0.6` flight logs (`Run f5a52abb`): attribute RF
            // impulses inferred from `OctantEntered(RfCavity, model=...)` and single-tier tokens.
            let active_legacy: Vec<ElementTier> = ElementTier::ALL
                .into_iter()
                .filter(|t| legacy_rf_impulses[t.index()] > 0)
                .collect();
            for &t in &active_legacy {
                tier_acc[t.index()].impulses = legacy_rf_impulses[t.index()];
                tier_acc[t.index()].skills_minted = tier_acc[t.index()]
                    .skills_minted
                    .saturating_add(legacy_untagged_skills[t.index()]);
            }
            if active_legacy.len() == 1 {
                tier_acc[active_legacy[0].index()].tokens = hud.total_tokens;
            }
        } else {
            for t in ElementTier::ALL {
                tier_acc[t.index()].skills_minted = tier_acc[t.index()]
                    .skills_minted
                    .saturating_add(legacy_untagged_skills[t.index()]);
            }
        }

        let cross_sections: Vec<ElementCrossSection> = ElementTier::ALL
            .into_iter()
            .filter_map(|tier| {
                let a = tier_acc[tier.index()];
                if a.impulses == 0
                    && a.tokens == 0
                    && a.coulomb_ignitions == 0
                    && a.skills_minted == 0
                {
                    None
                } else {
                    Some(ElementCrossSection {
                        tier,
                        symbol: tier.symbol().to_string(),
                        atomic_number: tier.atomic_number(),
                        impulses: a.impulses,
                        tokens: a.tokens,
                        coulomb_ignitions: a.coulomb_ignitions,
                        skills_minted: a.skills_minted,
                    })
                }
            })
            .collect();

        let mut wavefronts: Vec<PackageWavefrontEntry> = pkg_wavefronts.into_values().collect();
        wavefronts.sort_by(|a, b| {
            a.wavefront_idx
                .cmp(&b.wavefront_idx)
                .then_with(|| a.package_name.cmp(&b.package_name))
        });

        let mut cloud_tokens = hud.cloud_tokens;
        let local_tokens = hud.local_tokens;
        if cloud_tokens == 0 && local_tokens == 0 && hud.total_tokens > 0 {
            cloud_tokens = hud.total_tokens;
        }
        let loc_denom = u128::from(cloud_tokens) + u128::from(local_tokens);
        let local_offload_pct = if loc_denom > 0 {
            (local_tokens as f64 / loc_denom as f64) * 100.0
        } else {
            0.0
        };

        Self {
            run_id: hud.run_id.or_else(|| envelopes.first().map(|e| e.run_id)),
            task: if saw_run_started {
                hud.task
            } else {
                String::new()
            },
            reaction: hud.reaction,
            terminal_phase: hud.phase,
            final_ring: hud.current_ring,
            extracted: hud.phase == HudRunPhase::Extracted,
            total_orbits: hud.total_orbits.max(ring_orbits),
            total_tokens: hud.total_tokens,
            cloud_tokens,
            local_tokens,
            local_offload_pct,
            pool_tokens,
            first_pass_sps_collision,
            coulomb_ignitions: total_coulomb_ignitions,
            cross_crate_backtracks,
            elapsed_ms,
            event_count: envelopes.len(),
            rings,
            cross_sections,
            wavefronts,
            wavefront_planner_source: wf_planner_source,
            wavefront_package_scores: wf_package_scores,
            particles,
            s3_homeostat: s3,
            amendments,
            cerebro,
            cognitive: CognitiveSubstrateSummary {
                l5_it_tokens: hud.l5_it_tokens,
                l5_pt_tokens: hud.l5_pt_tokens,
                apical_active: hud.l5_apical_active,
                schemas_matched: hud.schemas_matched,
                schemas_minted: hud.schemas_minted,
                btsp_plateaus: hud.btsp_plateaus,
                rpe_alerts: hud.rpe_alerts,
                peak_surprise_z: hud.peak_surprise_z,
                jepa_steps: hud.jepa_steps,
                cerebellum_steps: hud.cerebellum_steps,
                maturity_gamma: hud.jepa_maturity_gamma,
                micro_dreams: hud.micro_dreams,
            },
        }
    }

    /// Serializes this dossier as deterministic pretty-printed JSON.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Renders a deterministic Markdown report covering run metadata, per-ring telemetry,
    /// active vs. fissioned particles, VSM S3 homeostat stats, S4 contract amendments,
    /// and CerebroCortex operation counts.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let run_id = self
            .run_id
            .map_or_else(|| "n/a".to_owned(), |id| id.to_string());
        let clean_task = self.task.replace(['\n', '\r'], " ");
        let _ = writeln!(out, "# Hadron-RS Run Dossier\n\n## Run Metadata");
        let _ = writeln!(out, "- **Run ID**: `{run_id}`");
        let _ = writeln!(out, "- **Task**: `{clean_task}`");
        if let Some(rxn) = &self.reaction {
            let clean_rxn = rxn.replace(['\n', '\r'], " ");
            let _ = writeln!(out, "- **Reaction Topology**: `{clean_rxn}`");
        }
        let _ = writeln!(
            out,
            "- **Terminal Phase**: `{}` (`{:?}`)",
            self.terminal_phase.label(),
            self.terminal_phase
        );
        let _ = writeln!(out, "- **Final Ring**: `{:?}`", self.final_ring);
        let _ = writeln!(out, "- **Extracted**: `{}`", self.extracted);
        let _ = writeln!(out, "- **Total Orbits**: `{}`", self.total_orbits);
        let _ = writeln!(out, "- **Total Tokens**: `{}`", self.total_tokens);
        if self.cloud_tokens > 0 || self.local_tokens > 0 {
            let _ = writeln!(
                out,
                "- **Cloud / Local Tokens**: `{} / {}` (`{:.1}%` local offload)",
                self.cloud_tokens, self.local_tokens, self.local_offload_pct
            );
        }
        let _ = writeln!(out, "- **Coulomb Ignitions**: `{}`", self.coulomb_ignitions);
        if !self.wavefronts.is_empty() || self.cross_crate_backtracks > 0 {
            let _ = writeln!(
                out,
                "- **Cross-Crate S4 Backtracks**: `{}`",
                self.cross_crate_backtracks
            );
        }
        let _ = writeln!(out, "- **Elapsed (ms)**: `{}`", self.elapsed_ms);
        let _ = writeln!(out, "- **Event Count**: `{}`\n", self.event_count);

        if !self.wavefronts.is_empty() {
            let _ = writeln!(out, "## Wavefront & Package Topology");
            if let Some(src) = &self.wavefront_planner_source {
                let _ = writeln!(out, "- **Wavefront Planner**: `{src}`");
            }
            if !self.wavefront_package_scores.is_empty() {
                let mut scored: Vec<(&String, &f32)> =
                    self.wavefront_package_scores.iter().collect();
                scored.sort_by(|a, b| b.1.total_cmp(a.1).then_with(|| a.0.cmp(b.0)));
                let rendered: Vec<String> = scored
                    .into_iter()
                    .filter(|(_, sc)| **sc > 0.0)
                    .map(|(pkg, sc)| format!("`{pkg}={sc:.2}`"))
                    .collect();
                if !rendered.is_empty() {
                    let _ = writeln!(out, "- **BM25 Selection Scores**: {}", rendered.join(", "));
                }
            }
            let _ = writeln!(
                out,
                "| Wavefront | Package | Target | Orbits | Tests Passed | Backtracks |"
            );
            let _ = writeln!(out, "| ---: | --- | --- | ---: | ---: | ---: |");
            for wf in &self.wavefronts {
                let clean_pkg = wf
                    .package_name
                    .replace(['\n', '\r'], " ")
                    .replace('|', "\\|");
                let clean_kind = wf
                    .target_kind
                    .replace(['\n', '\r'], " ")
                    .replace('|', "\\|");
                let _ = writeln!(
                    out,
                    "| {} | `{}` | `{}` | {} | {} | {} |",
                    wf.wavefront_idx,
                    clean_pkg,
                    clean_kind,
                    wf.orbits,
                    wf.tests_passed,
                    wf.backtracks
                );
            }
            let _ = writeln!(out);
        }

        let _ = writeln!(
            out,
            "## Ring Telemetry\n| Ring | Events | Orbits | Collimators | Detectors |"
        );
        let _ = writeln!(out, "| --- | ---: | ---: | ---: | ---: |");
        for ring in [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc] {
            let m = self.rings.get(ring);
            let _ = writeln!(
                out,
                "| {:?} | {} | {} | {} | {} |",
                ring, m.event_count, m.orbit_count, m.collimator_count, m.detector_count
            );
        }

        let _ = writeln!(out, "\n## Nucleosynthesis Cross-Sections");
        if self.cross_sections.is_empty() {
            let _ = writeln!(out, "_No elemental RF impulses recorded._");
        } else {
            let elem_token_sum: u128 = self
                .cross_sections
                .iter()
                .map(|cs| u128::from(cs.tokens))
                .sum();
            let _ = writeln!(
                out,
                "| Element | Z | Impulses | Tokens | Token Share | Coulomb Ignitions | Skills Minted |"
            );
            let _ = writeln!(out, "| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
            for cs in &self.cross_sections {
                let share = if elem_token_sum > 0 {
                    (cs.tokens as f64 / elem_token_sum as f64) * 100.0
                } else {
                    0.0
                };
                let _ = writeln!(
                    out,
                    "| {:?} (`{}`) | {} | {} | {} | {:.1}% | {} | {} |",
                    cs.tier,
                    cs.symbol,
                    cs.atomic_number,
                    cs.impulses,
                    cs.tokens,
                    share,
                    cs.coulomb_ignitions,
                    cs.skills_minted
                );
            }
        }

        let _ = writeln!(out, "\n## Particle Summary");
        let _ = writeln!(
            out,
            "- **Active Particles**: `{}`",
            self.particles.active_particle_count
        );
        let _ = writeln!(
            out,
            "- **Fissioned Parents**: `{}`",
            self.particles.fissioned_parent_count
        );
        let _ = writeln!(
            out,
            "- **Min Active Composite**: `{:.3}`",
            self.particles.min_active_composite
        );
        let _ = writeln!(
            out,
            "- **Mean Active Composite**: `{:.3}`",
            self.particles.mean_active_composite
        );
        let _ = writeln!(
            out,
            "- **Total Active LOC**: `{}`\n",
            self.particles.total_active_loc
        );

        let _ = writeln!(out, "## VSM S3 Homeostat");
        let _ = writeln!(
            out,
            "- **Waves Observed**: `{}`",
            self.s3_homeostat.waves_observed
        );
        let _ = writeln!(
            out,
            "- **Permits (min / max)**: `{} / {}`",
            fmt_opt(self.s3_homeostat.min_permits),
            fmt_opt(self.s3_homeostat.max_permits)
        );
        let _ = writeln!(
            out,
            "- **Diff Cap (min / max)**: `{} / {}`",
            fmt_opt(self.s3_homeostat.min_diff_cap),
            fmt_opt(self.s3_homeostat.max_diff_cap)
        );
        let _ = writeln!(
            out,
            "- **Peak EMA Failure**: `{:.3}`\n",
            self.s3_homeostat.peak_ema_failure
        );

        let _ = writeln!(out, "## VSM System 4 Contract Amendments");
        let _ = writeln!(
            out,
            "- **Amendment Count**: `{}`",
            self.amendments.amendment_count
        );
        let _ = writeln!(
            out,
            "- **Highest Epoch**: `{}`\n",
            self.amendments.highest_epoch
        );
        if self.amendments.entries.is_empty() {
            let _ = writeln!(out, "_No contract amendments recorded._\n");
        } else {
            let _ = writeln!(
                out,
                "| Seq | Timestamp | Bunch ID | Epoch | Kind | Mutated Symbols | Summary |"
            );
            let _ = writeln!(out, "| ---: | --- | --- | ---: | --- | --- | --- |");
            for e in &self.amendments.entries {
                let summary = e.summary.replace(['\n', '\r'], " ").replace('|', "\\|");
                let kind = e.kind.replace('|', "\\|");
                let _ = writeln!(
                    out,
                    "| {} | {} | `{}` | {} | {} | {} | {} |",
                    e.seq,
                    e.timestamp.to_rfc3339(),
                    e.bunch_id,
                    e.epoch,
                    kind,
                    e.mutated_symbols.join(", "),
                    summary
                );
            }
            let _ = writeln!(out);
        }

        if self.cognitive.has_activity() {
            let _ = writeln!(out, "## Cognitive Substrate (JEPA & Layer-5)");
            let _ = writeln!(
                out,
                "- **Layer-5 IT / PT Prompt Tokens**: `{} / {}` (`apical_active = {}`)",
                self.cognitive.l5_it_tokens,
                self.cognitive.l5_pt_tokens,
                self.cognitive.apical_active
            );
            let _ = writeln!(
                out,
                "- **Architectural Schemas (Matched / Minted)**: `{} / {}`",
                self.cognitive.schemas_matched, self.cognitive.schemas_minted
            );
            let z_suffix = self
                .cognitive
                .peak_surprise_z
                .map(|z| format!(" (peak `z = {z:.2}`)"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "- **BTSP One-Shot Plateaus (`★`)**: `{}`{z_suffix}",
                self.cognitive.btsp_plateaus
            );
            let _ = writeln!(
                out,
                "- **Procedural RPE Alerts (`!`)**: `{}`",
                self.cognitive.rpe_alerts
            );
            let _ = writeln!(
                out,
                "- **Micro-JEPA (`associative_v1` / `cerebellum_v1` steps)**: `{} / {}` (`γ_mat = {:.3}`)",
                self.cognitive.jepa_steps,
                self.cognitive.cerebellum_steps,
                self.cognitive.maturity_gamma
            );
            let _ = writeln!(
                out,
                "- **`$0` Micro-Dreams Executed**: `{}`\n",
                self.cognitive.micro_dreams
            );
        }

        let _ = writeln!(out, "## CerebroCortex Operations");
        let _ = writeln!(out, "- **Skill Mints**: `{}`", self.cerebro.skill_mints);
        let _ = writeln!(out, "- **Recalls**: `{}`", self.cerebro.recalls);
        let _ = writeln!(out, "- **Remembers**: `{}`", self.cerebro.remembers);
        let _ = writeln!(out, "- **Other Ops**: `{}`", self.cerebro.other_ops);
        let _ = writeln!(out, "- **Total Ops**: `{}`", self.cerebro.total_ops);
        out
    }
}

/// Convenience constructor delegating to [`RunDossier::from_envelopes`].
pub fn build_run_dossier(envelopes: &[FlightRecordEnvelope]) -> RunDossier {
    RunDossier::from_envelopes(envelopes)
}

fn update_bounds(min_s: &mut Option<usize>, max_s: &mut Option<usize>, v: usize) {
    *min_s = Some(min_s.map_or(v, |c| c.min(v)));
    *max_s = Some(max_s.map_or(v, |c| c.max(v)));
}

fn fmt_opt(v: Option<usize>) -> String {
    v.map_or_else(|| "n/a".to_owned(), |n| n.to_string())
}

#[cfg(test)]
mod v1_replay_compat_tests {
    use super::*;
    use crate::digest::build_fleet_digest;
    use crate::observatory::{CameraPose, project_hud_scene, render_scene_svg};

    #[test]
    fn v0_4_to_v1_0_jsonl_schema_evolution_replays_across_hud_dossier_digest_and_observatory() {
        // 1. Legacy v0.4 JSONL stream (no `reaction`, no ORB=0 `initial_energy`, no `RfImpulseCompleted`,
        //    no `final_particles` on `run_completed`) — proves backward-compatible serde defaults + backfill.
        let v04_raw = concat!(
            r#"{"seq":1,"timestamp":"2026-12-19T06:00:00Z","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","event":{"type":"run_started","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","task":"Legacy v0.4 Stage-2 fission run","target_ring":"lhc"}}"#,
            "\n",
            r#"{"seq":2,"timestamp":"2026-12-19T06:00:02Z","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","event":{"type":"particle_spawned","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","bunch_id":"11111111-1111-1111-1111-111111111111","particle_id":"22222222-2222-2222-2222-222222222222","module_name":"telemetry::ring","polarity":"matter","ring":"ps","owned_paths":["src/telemetry/ring.rs"]}}"#,
            "\n",
            r#"{"seq":3,"timestamp":"2026-12-19T06:00:10Z","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","event":{"type":"orbit_completed","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","bunch_id":"11111111-1111-1111-1111-111111111111","particle_id":"22222222-2222-2222-2222-222222222222","module_name":"telemetry::ring","polarity":"matter","ring":"ps","orbit":1,"energy":{"kinetic":1.0,"focus":1.0,"luminosity":0.8,"coherence":0.8},"composite":0.98,"morphogens":{"churn":0.0,"inflammation":0.0,"mass":0.35,"atp_pressure":0.0}}}"#,
            "\n",
            r#"{"seq":4,"timestamp":"2026-12-19T06:01:00Z","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","event":{"type":"ring_transition","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","bunch_id":"11111111-1111-1111-1111-111111111111","from":"sps","to":"lhc"}}"#,
            "\n",
            r#"{"seq":5,"timestamp":"2026-12-19T06:01:05Z","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","event":{"type":"run_completed","run_id":"0aeabf58-9d3f-4c4f-9c22-b330fea94c78","extracted":true,"branch_or_patch":"hadron/0aeabf58","total_orbits":13,"total_tokens":180000,"final_energy":{"kinetic":1.0,"focus":1.0,"luminosity":1.0,"coherence":0.99}}}"#
        );

        let v04_envs: Vec<FlightRecordEnvelope> = v04_raw
            .lines()
            .map(|l| serde_json::from_str(l).expect("legacy v0.4 JSONL must deserialize cleanly"))
            .collect();

        // 2. Modern v1.0 multi-crate + `cno_cycle` hybrid local/cloud JSONL stream (`D18`–`D22`, `D21.1`).
        let v10_raw = concat!(
            r#"{"seq":1,"timestamp":"2026-12-22T20:00:00Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"run_started","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","task":"v1.0 CNO hybrid run","target_ring":"lhc","reaction":"cno_cycle"}}"#,
            "\n",
            r#"{"seq":2,"timestamp":"2026-12-22T20:00:01Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"super_bunch_planned","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","wavefronts":[["hadron-core"],["hadron-cli"]],"edges":[["hadron-core","hadron-cli"]],"planner_source":"rfq_bm25","package_scores":{"hadron-core":108.5,"hadron-cli":52.0}}}"#,
            "\n",
            r#"{"seq":3,"timestamp":"2026-12-22T20:00:10Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"rf_impulse_completed","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","ring":"ps","role":"matter_coder","particle_id":"33333333-3333-3333-3333-333333333333","module_name":"codec","polarity":"matter","model_id":"gemma-4-31b-it","element_tier":"hydrogen","coulomb_ignited":false,"pool_name":"light_helium","locality":"local","tokens_used":68003}}"#,
            "\n",
            r#"{"seq":4,"timestamp":"2026-12-22T20:00:20Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"rf_impulse_completed","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","ring":"ps","role":"antimatter_falsifier","particle_id":"44444444-4444-4444-4444-444444444444","module_name":"codec","polarity":"antimatter","model_id":"gemini-helium","element_tier":"helium","coulomb_ignited":false,"pool_name":null,"locality":"cloud","tokens_used":149144}}"#,
            "\n",
            r#"{"seq":5,"timestamp":"2026-12-22T20:00:25Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"coulomb_barrier_ignited","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","bunch_id":"55555555-5555-5555-5555-555555555555","particle_id":"33333333-3333-3333-3333-333333333333","module_name":"codec","polarity":"matter","ring":"sps","orbit":3,"from_tier":"hydrogen","to_tier":"carbon","model_id":"gemini-4-carbon","trigger":"2 consecutive SPS failures on `TestFailure:TEST_FAIL:tests/codec_adversarial.rs`"}}"#,
            "\n",
            r#"{"seq":6,"timestamp":"2026-12-22T20:00:35Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"rf_impulse_completed","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","ring":"sps","role":"healer","particle_id":"33333333-3333-3333-3333-333333333333","module_name":"codec","polarity":"matter","model_id":"gemini-4-carbon","element_tier":"carbon","coulomb_ignited":true,"pool_name":null,"locality":"cloud","tokens_used":53373}}"#,
            "\n",
            r#"{"seq":7,"timestamp":"2026-12-22T20:00:40Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"ring_transition","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","bunch_id":"55555555-5555-5555-5555-555555555555","from":"sps","to":"lhc"}}"#,
            "\n",
            r#"{"seq":8,"timestamp":"2026-12-22T20:00:45Z","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","event":{"type":"run_completed","run_id":"c841ca8a-d601-4e45-9c2f-c3a3726532ce","extracted":true,"branch_or_patch":"hadron/c841ca8a","total_orbits":12,"total_tokens":270520,"final_energy":{"kinetic":1.0,"focus":1.0,"luminosity":1.0,"coherence":1.0}}}"#
        );

        let v10_envs: Vec<FlightRecordEnvelope> = v10_raw
            .lines()
            .map(|l| serde_json::from_str(l).expect("v1.0 CNO JSONL must deserialize cleanly"))
            .collect();

        for envs in [&v04_envs, &v10_envs] {
            let mut hud = HudState::new();
            for env in envs {
                hud.apply_envelope(env);
            }
            assert_eq!(hud.phase, HudRunPhase::Extracted);
            let scene = project_hud_scene(&hud, 5_000);
            let svg = render_scene_svg(&scene, &CameraPose::default());
            assert!(svg.starts_with("<svg") && svg.contains("</svg>"));
        }

        let d04 = RunDossier::from_envelopes(&v04_envs);
        let d10 = RunDossier::from_envelopes(&v10_envs);
        assert!(d04.extracted && d10.extracted);
        assert_eq!(d10.reaction.as_deref(), Some("cno_cycle"));
        assert_eq!(d10.local_tokens, 68_003);
        assert_eq!(d10.cloud_tokens, 202_517);

        let digest = build_fleet_digest(&[d04, d10]);
        assert_eq!(digest.total_runs, 2);
        assert_eq!(digest.extracted_runs, 2);
        // Legacy v0.4 `180,000` unclassified tokens + v1.0 `270,520` classified tokens reconcile to exact single token!
        assert_eq!(digest.total_tokens, 180_000 + 270_520);
        assert_eq!(digest.unclassified_tokens, 180_000);
        assert_eq!(digest.local_tokens, 68_003);

        // 3. v1.2 `D24` `CognitiveTelemetry` stream folds cleanly into `HudState` and `RunDossier`!
        let v12_raw = concat!(
            r#"{"seq":1,"timestamp":"2026-12-23T01:00:00Z","run_id":"99999999-8888-7777-6666-555555555555","event":{"type":"run_started","run_id":"99999999-8888-7777-6666-555555555555","task":"v1.2 D24 JEPA L5 run","target_ring":"lhc","reaction":"oxygen"}}"#,
            "\n",
            r#"{"seq":2,"timestamp":"2026-12-23T01:00:01Z","run_id":"99999999-8888-7777-6666-555555555555","event":{"type":"cognitive_telemetry","run_id":"99999999-8888-7777-6666-555555555555","l5_it_tokens":612,"l5_pt_tokens":94,"schemas_matched":1,"apical_active":true,"jepa_steps":6,"cerebellum_steps":3,"maturity_gamma":0.018,"btsp_plateau":true,"rpe_alert":true,"jepa_surprise_z":3.42,"schemas_minted":1,"micro_dream":true,"detail":"D24 snapshot"}}"#,
            "\n",
            r#"{"seq":3,"timestamp":"2026-12-23T01:00:10Z","run_id":"99999999-8888-7777-6666-555555555555","event":{"type":"run_completed","run_id":"99999999-8888-7777-6666-555555555555","extracted":true,"branch_or_patch":"hadron/99999999","total_orbits":4,"total_tokens":64000}}"#
        );
        let v12_envs: Vec<FlightRecordEnvelope> = v12_raw
            .lines()
            .map(|l| serde_json::from_str(l).expect("v1.2 D24 JSONL must deserialize cleanly"))
            .collect();
        let d12 = RunDossier::from_envelopes(&v12_envs);
        assert!(d12.cognitive.has_activity());
        assert_eq!(d12.cognitive.l5_it_tokens, 612);
        assert_eq!(d12.cognitive.l5_pt_tokens, 94);
        assert_eq!(d12.cognitive.btsp_plateaus, 1);
        assert_eq!(d12.cognitive.rpe_alerts, 1);
        assert_eq!(d12.cognitive.jepa_steps, 6);
        assert_eq!(d12.cognitive.micro_dreams, 1);
        let md12 = d12.to_markdown();
        assert!(md12.contains("## Cognitive Substrate (JEPA & Layer-5)"));
        assert!(md12.contains("`612 / 94`"));
        assert!(md12.contains("`γ_mat = 0.018`"));
    }
}
