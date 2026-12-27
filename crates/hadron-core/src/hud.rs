//! Pure deterministic Synchrotron HUD state reducer (`HudState`).
//!
//! Zero UI or terminal dependencies (`D1` / `D12`): folds [`FlightRecordEnvelope`] JSONL streams
//! identically for `crates/hadron-tui` (`ratatui`), `hadron_poll`, and future 3D GPU collider HUDs.

use crate::config::EndpointLocality;
use crate::flight::FlightRecordEnvelope;
use crate::model::{
    EnergyVector, HadronEvent, MorphogenState, Octant, ParticleStatus, Polarity, RingKind,
    RunStateSnapshot,
};
use crate::topology::ElementTier;
use crate::wavefront::CrateTargetKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::PathBuf;
use uuid::Uuid;

const MAX_FEED_ENTRIES: usize = 300;
const MAX_S3_SPARK_SAMPLES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudRunPhase {
    Waiting,
    Circulating,
    Extracted,
    BeamDumped,
}

impl HudRunPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "WAITING",
            Self::Circulating => "CIRCULATING",
            Self::Extracted => "EXTRACTED",
            Self::BeamDumped => "BEAM DUMPED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudFeedKind {
    Ring,
    RfCavity,
    Collimator,
    Detector,
    S3Homeostat,
    Cytokinesis,
    Cerebro,
    Quarantine,
    Alert,
}

impl HudFeedKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Ring => "RING",
            Self::RfCavity => "RF  ",
            Self::Collimator => "COLL",
            Self::Detector => "DET ",
            Self::S3Homeostat => "S3  ",
            Self::Cytokinesis => "CYTO",
            Self::Cerebro => "BRN ",
            Self::Quarantine => "HEAL",
            Self::Alert => "ALRT",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HudFeedEntry {
    pub seq: u64,
    pub timestamp: DateTime<Utc>,
    pub kind: HudFeedKind,
    pub ok: bool,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveBeamStation {
    pub particle_id: Uuid,
    pub module_name: String,
    pub polarity: Polarity,
    pub octant: Octant,
    pub orbit: u32,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudBunchAssignment {
    pub bunch_id: Uuid,
    pub package_name: String,
    pub target_kind: CrateTargetKind,
    pub wavefront_idx: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HudParticleRow {
    pub id: Uuid,
    #[serde(default)]
    pub bunch_id: Option<Uuid>,
    #[serde(default)]
    pub package_name: Option<String>,
    #[serde(default)]
    pub target_kind: Option<CrateTargetKind>,
    #[serde(default)]
    pub wavefront_idx: Option<usize>,
    pub module_name: String,
    pub polarity: Polarity,
    pub ring: RingKind,
    pub octant: Octant,
    pub station_badge: String,
    pub phase_locked: bool,
    pub quarantined: bool,
    pub extracted: bool,
    pub apoptosed: bool,
    #[serde(default)]
    pub fissioned: bool,
    pub orbit: u32,
    pub energy: EnergyVector,
    pub composite: f32,
    pub morphogens: MorphogenState,
    pub loc: usize,
    pub max_file_loc: usize,
    pub owned_paths: Vec<PathBuf>,
    pub cytokinesis_subtree: Option<String>,
    pub last_diagnostic: Option<String>,
    pub last_detail: Option<String>,
    #[serde(default)]
    pub element_tier: Option<ElementTier>,
    #[serde(default)]
    pub coulomb_active: bool,
    #[serde(default)]
    pub last_pool_name: Option<String>,
    #[serde(default)]
    pub last_locality: Option<EndpointLocality>,
}

/// Complete live synchrotron dashboard state folded deterministically from [`FlightRecordEnvelope`]s.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HudState {
    pub run_id: Option<Uuid>,
    pub task: String,
    pub workspace_path: Option<PathBuf>,
    #[serde(default)]
    pub reaction: Option<String>,
    #[serde(default)]
    pub coulomb_ignitions: u32,
    #[serde(default)]
    pub wavefronts: Vec<Vec<String>>,
    #[serde(default)]
    pub wavefront_edges: Vec<(String, String)>,
    #[serde(default)]
    pub wavefront_package_scores: BTreeMap<String, f32>,
    #[serde(default)]
    pub wavefront_planner_source: Option<String>,
    #[serde(default)]
    pub active_wavefront_idx: usize,
    #[serde(default)]
    pub total_wavefronts: usize,
    #[serde(default)]
    pub cross_crate_backtracks: u32,
    #[serde(default)]
    pub bunch_assignments: Vec<HudBunchAssignment>,
    pub current_ring: RingKind,
    pub target_ring: RingKind,
    pub phase: HudRunPhase,
    pub last_seq: u64,
    pub started_at: Option<DateTime<Utc>>,
    pub last_event_at: Option<DateTime<Utc>>,
    pub total_orbits: u32,
    pub total_tokens: u64,
    #[serde(default)]
    pub cloud_tokens: u64,
    #[serde(default)]
    pub local_tokens: u64,
    pub extracted_branch: Option<String>,

    // Cortical Layer-5 (`IT`/`PT`), BTSP, Procedural RPE & Micro-JEPA telemetry (`D24`)
    #[serde(default)]
    pub l5_it_tokens: usize,
    #[serde(default)]
    pub l5_pt_tokens: usize,
    #[serde(default)]
    pub l5_apical_active: bool,
    #[serde(default)]
    pub schemas_matched: usize,
    #[serde(default)]
    pub schemas_minted: u64,
    #[serde(default)]
    pub btsp_plateaus: u64,
    #[serde(default)]
    pub rpe_alerts: u64,
    #[serde(default)]
    pub peak_surprise_z: Option<f32>,
    #[serde(default)]
    pub jepa_steps: u64,
    #[serde(default)]
    pub cerebellum_steps: u64,
    #[serde(default)]
    pub jepa_maturity_gamma: f32,
    #[serde(default)]
    pub micro_dreams: u64,

    // Dual-beam live station indicators (ready for 2D TUI & 3D GPU ring angle mapping!)
    pub active_neutral: Option<ActiveBeamStation>,
    pub active_matter: Option<ActiveBeamStation>,
    pub active_antimatter: Option<ActiveBeamStation>,
    pub phase_locked_ids: HashSet<Uuid>,
    pub bunch_spread: f32,

    // Latest collision detector telemetry
    pub last_collision_passed: Option<bool>,
    pub collision_passed_tests: u32,
    pub collision_total_tests: u32,

    // Particle bunch table
    pub particles: Vec<HudParticleRow>,

    // VSM S3 Homeostat waveform & controls
    pub s3_wave: u32,
    pub s3_u: f32,
    pub s3_ema_failure: f32,
    pub s3_setpoint: f32,
    pub s3_permits: usize,
    pub s3_max_permits: usize,
    pub s3_diff_cap: usize,
    pub s3_green_waves: u32,
    /// EMA failure rate scaled to `0..=1000` for integer sparkline rendering.
    pub s3_ema_sparkline: Vec<u64>,

    // Detector, Collimator & CerebroCortex live feed
    pub feed: VecDeque<HudFeedEntry>,
}

impl Default for HudState {
    fn default() -> Self {
        Self::new()
    }
}

impl HudState {
    pub fn new() -> Self {
        Self {
            run_id: None,
            task: String::from("Waiting for beam injection..."),
            workspace_path: None,
            reaction: None,
            coulomb_ignitions: 0,
            wavefronts: Vec::new(),
            wavefront_edges: Vec::new(),
            wavefront_package_scores: BTreeMap::new(),
            wavefront_planner_source: None,
            active_wavefront_idx: 0,
            total_wavefronts: 0,
            cross_crate_backtracks: 0,
            bunch_assignments: Vec::new(),
            current_ring: RingKind::Linac,
            target_ring: RingKind::Lhc,
            phase: HudRunPhase::Waiting,
            last_seq: 0,
            started_at: None,
            last_event_at: None,
            total_orbits: 0,
            total_tokens: 0,
            cloud_tokens: 0,
            local_tokens: 0,
            extracted_branch: None,
            l5_it_tokens: 0,
            l5_pt_tokens: 0,
            l5_apical_active: false,
            schemas_matched: 0,
            schemas_minted: 0,
            btsp_plateaus: 0,
            rpe_alerts: 0,
            peak_surprise_z: None,
            jepa_steps: 0,
            cerebellum_steps: 0,
            jepa_maturity_gamma: 0.0,
            micro_dreams: 0,
            active_neutral: None,
            active_matter: None,
            active_antimatter: None,
            phase_locked_ids: HashSet::new(),
            bunch_spread: 0.0,
            last_collision_passed: None,
            collision_passed_tests: 0,
            collision_total_tests: 0,
            particles: Vec::new(),
            s3_wave: 0,
            s3_u: 0.0,
            s3_ema_failure: 0.15,
            s3_setpoint: 0.15,
            s3_permits: 4,
            s3_max_permits: 4,
            s3_diff_cap: 150,
            s3_green_waves: 0,
            s3_ema_sparkline: vec![150],
            feed: VecDeque::with_capacity(MAX_FEED_ENTRIES),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Reconstructs a [`HudState`] from a legacy or completed [`RunStateSnapshot`] (`state.json`)
    /// when an `events.jsonl` flight recording was not captured (e.g. pre-`v0.4` runs).
    pub fn from_snapshot(snap: &RunStateSnapshot) -> Self {
        let mut st = Self::new();
        st.run_id = Some(snap.run_id);
        st.task = snap.task.clone();
        st.workspace_path = Some(snap.workspace_path.clone());
        st.reaction = snap.reaction.clone();
        st.target_ring = snap.target_ring;
        st.current_ring = snap
            .bunches
            .first()
            .map(|b| b.current_ring)
            .unwrap_or(snap.target_ring);
        st.phase = match snap.status.as_str() {
            "extracted" => HudRunPhase::Extracted,
            "apoptosed" | "aborted" => HudRunPhase::BeamDumped,
            _ => HudRunPhase::Circulating,
        };
        st.started_at = snap.particles.first().map(|p| p.created_at);
        st.last_event_at = Some(snap.updated_at);
        st.total_tokens = snap.total_tokens_used;
        st.extracted_branch = snap.extracted_branch.clone();
        st.s3_u = snap.pid_output;
        st.s3_permits = snap.active_permits;
        st.s3_diff_cap = snap.current_diff_cap;
        if st.phase == HudRunPhase::Extracted
            && matches!(st.current_ring, RingKind::Sps | RingKind::Lhc)
        {
            st.last_collision_passed = Some(true);
        }

        let mut orbits_sum = 0u32;
        let mut chronological: Vec<(DateTime<Utc>, bool, String)> = Vec::new();
        for p in &snap.particles {
            orbits_sum = orbits_sum.saturating_add(p.orbit_count);
            let extracted = matches!(p.status, ParticleStatus::Extracted);
            let apoptosed = matches!(p.status, ParticleStatus::Apoptosed { .. });
            let fissioned = matches!(p.status, ParticleStatus::Fissioned { .. });
            let quarantined = matches!(p.status, ParticleStatus::Quarantined { .. });
            let phase_locked = matches!(p.status, ParticleStatus::PhaseLocked { .. });
            let badge = if fissioned {
                "FISS"
            } else if extracted {
                "EXTR"
            } else if apoptosed {
                "DUMP"
            } else if quarantined {
                "HEAL"
            } else if phase_locked {
                "LOCK"
            } else {
                "QUAD"
            };
            let subtree = if let ParticleStatus::Fissioned { children } = &p.status {
                Some(format!("Stage-2 -> {} children", children.len()))
            } else {
                p.cytokinesis_unlocked
                    .then(|| {
                        p.primary_cytokinesis_stem()
                            .map(|s| format!("src/{s}/*.rs"))
                    })
                    .flatten()
            };
            let last_summary = p.history.last().map(|h| h.summary.clone());
            let last_diag = p
                .active_diagnostics
                .first()
                .map(|d| format!("{}:{} {}", d.file.display(), d.line, d.message));

            let inferred_pkg = p.owned_paths.iter().find_map(|op| {
                let mut comps = op.components();
                if comps.next().map(|c| c.as_os_str()) == Some(std::ffi::OsStr::new("crates")) {
                    comps
                        .next()
                        .and_then(|c| c.as_os_str().to_str())
                        .map(str::to_string)
                } else {
                    None
                }
            });

            st.particles.push(HudParticleRow {
                id: p.id,
                bunch_id: Some(p.bunch_id),
                package_name: inferred_pkg,
                target_kind: None,
                wavefront_idx: None,
                module_name: p.module_name.clone(),
                polarity: p.polarity,
                ring: st.current_ring,
                octant: Octant::Quadrupole,
                station_badge: badge.to_string(),
                phase_locked,
                quarantined,
                extracted,
                apoptosed,
                fissioned,
                orbit: p.orbit_count,
                energy: p.energy,
                composite: p.energy.composite(st.current_ring),
                morphogens: p.morphogens,
                loc: p.max_single_file_loc,
                max_file_loc: p.max_single_file_loc,
                owned_paths: p.owned_paths.clone(),
                cytokinesis_subtree: subtree,
                last_diagnostic: last_diag,
                last_detail: last_summary.clone(),
                element_tier: p.current_element_tier,
                coulomb_active: false,
                last_pool_name: None,
                last_locality: None,
            });

            for h in &p.history {
                chronological.push((
                    h.timestamp,
                    h.compiler_errors == 0 && h.failed_tests == 0,
                    format!(
                        "[{} · {} · orb {}] `{}` -> {}",
                        h.ring.as_str(),
                        p.polarity.as_str(),
                        h.orbit,
                        p.module_name,
                        truncate_one_line(&h.summary, 96)
                    ),
                ));
            }
        }
        chronological.sort_by_key(|(ts, _, _)| *ts);
        let mut seq = 0u64;
        for (ts, ok, summary) in chronological {
            seq += 1;
            st.feed.push_back(HudFeedEntry {
                seq,
                timestamp: ts,
                kind: HudFeedKind::RfCavity,
                ok,
                summary,
            });
        }
        st.total_orbits = orbits_sum;
        st.last_seq = seq;
        st
    }

    pub fn is_multi_crate(&self) -> bool {
        self.wavefronts.len() > 1
            || self.wavefronts.first().is_some_and(|w| w.len() > 1)
            || self.distinct_packages().len() > 1
    }

    pub fn distinct_packages(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for wf in &self.wavefronts {
            for pkg in wf {
                if !out.contains(pkg) {
                    out.push(pkg.clone());
                }
            }
        }
        for a in &self.bunch_assignments {
            if !a.package_name.is_empty() && !out.contains(&a.package_name) {
                out.push(a.package_name.clone());
            }
        }
        for p in &self.particles {
            if let Some(pkg) = &p.package_name
                && !pkg.is_empty()
                && !out.contains(pkg)
            {
                out.push(pkg.clone());
            }
        }
        out
    }

    pub fn elapsed_secs(&self) -> u64 {
        match (self.started_at, self.last_event_at) {
            (Some(start), Some(end)) if self.phase != HudRunPhase::Circulating => {
                (end - start).num_seconds().max(0) as u64
            }
            (Some(start), _) => (Utc::now() - start).num_seconds().max(0) as u64,
            _ => 0,
        }
    }

    /// Deterministically folds a single [`FlightRecordEnvelope`] into this [`HudState`].
    pub fn apply_envelope(&mut self, env: &FlightRecordEnvelope) {
        if env.seq <= self.last_seq && self.run_id == Some(env.run_id) {
            return;
        }
        if self.run_id.is_some()
            && self.run_id != Some(env.run_id)
            && matches!(env.event, HadronEvent::RunStarted { .. })
        {
            self.reset();
        }

        self.run_id = Some(env.run_id);
        self.last_seq = env.seq;
        if self.started_at.is_none() {
            self.started_at = Some(env.timestamp);
        }
        self.last_event_at = Some(env.timestamp);

        match &env.event {
            HadronEvent::RunStarted {
                task,
                target_ring,
                workspace_path,
                reaction,
                ..
            } => {
                self.task = task.clone();
                self.target_ring = *target_ring;
                self.current_ring = RingKind::Linac;
                self.workspace_path = workspace_path.clone();
                self.reaction = reaction.clone();
                self.phase = HudRunPhase::Circulating;
                let rxn_badge = reaction
                    .as_deref()
                    .map(|r| format!(" [rxn:{r}]"))
                    .unwrap_or_default();
                self.push_feed(
                    env,
                    HudFeedKind::Ring,
                    true,
                    format!(
                        "Injected run{rxn_badge} -> target `{}` ({})",
                        target_ring.as_str().to_uppercase(),
                        truncate_one_line(task, 72)
                    ),
                );
            }
            HadronEvent::ParticleSpawned {
                bunch_id,
                particle_id,
                module_name,
                polarity,
                ring,
                owned_paths,
                initial_energy,
                initial_morphogens,
                initial_loc,
                ..
            } => {
                let assignment = self
                    .bunch_assignments
                    .iter()
                    .find(|a| a.bunch_id == *bunch_id)
                    .cloned();
                let row = self.ensure_particle(
                    *particle_id,
                    module_name,
                    *polarity,
                    *ring,
                    owned_paths.clone(),
                );
                row.bunch_id = Some(*bunch_id);
                if let Some(a) = assignment {
                    row.package_name = Some(a.package_name);
                    row.target_kind = Some(a.target_kind);
                    row.wavefront_idx = Some(a.wavefront_idx);
                }
                if let Some(e) = initial_energy {
                    row.energy = *e;
                    row.composite = e.composite(*ring);
                    if e.kinetic >= 1.0 && !row.extracted && !row.apoptosed && !row.fissioned {
                        row.octant = Octant::Quadrupole;
                        row.station_badge = "QUAD".to_string();
                    }
                }
                if let Some(m) = initial_morphogens {
                    row.morphogens = *m;
                }
                if let Some((max_loc, tot_loc)) = initial_loc {
                    row.max_file_loc = *max_loc;
                    row.loc = *tot_loc;
                }
            }
            HadronEvent::OctantEntered {
                particle_id,
                module_name,
                polarity,
                ring,
                octant,
                orbit,
                detail,
                ..
            } => {
                self.current_ring = *ring;
                let row = self.ensure_particle(*particle_id, module_name, *polarity, *ring, vec![]);
                row.ring = *ring;
                row.octant = *octant;
                row.orbit = *orbit;
                row.phase_locked = false;
                row.station_badge = octant.short_badge().to_string();
                row.last_detail = Some(detail.clone());
                if *octant == Octant::RfCavity
                    && let Some((inferred_tier, inferred_coulomb)) =
                        ElementTier::infer_from_rf_detail(detail)
                {
                    row.element_tier = Some(inferred_tier);
                    row.coulomb_active = inferred_coulomb;
                }

                let station = ActiveBeamStation {
                    particle_id: *particle_id,
                    module_name: module_name.clone(),
                    polarity: *polarity,
                    octant: *octant,
                    orbit: *orbit,
                    detail: detail.clone(),
                };
                match polarity {
                    Polarity::Neutral => self.active_neutral = Some(station),
                    Polarity::Matter => self.active_matter = Some(station),
                    Polarity::Antimatter => self.active_antimatter = Some(station),
                }

                if *octant == Octant::RfCavity {
                    self.push_feed(
                        env,
                        HudFeedKind::RfCavity,
                        true,
                        format!(
                            "[{} · {} · orb {}] `{}` -> {}",
                            ring.as_str(),
                            polarity.as_str(),
                            orbit,
                            module_name,
                            detail
                        ),
                    );
                }
            }
            HadronEvent::PhaseLockUpdated {
                ring,
                phase_locked_particles,
                energy_spread,
                ..
            } => {
                self.current_ring = *ring;
                self.bunch_spread = *energy_spread;
                self.phase_locked_ids = phase_locked_particles.iter().copied().collect();
                for p in &mut self.particles {
                    p.phase_locked = self.phase_locked_ids.contains(&p.id);
                    if p.phase_locked && !p.extracted && !p.apoptosed && !p.fissioned {
                        p.station_badge = "LOCK".to_string();
                    }
                }
                if !phase_locked_particles.is_empty() {
                    self.push_feed(
                        env,
                        HudFeedKind::Ring,
                        true,
                        format!(
                            "S2 Phase-Lock engaged on {} leading particle(s) (spread ΔE={:.2})",
                            phase_locked_particles.len(),
                            energy_spread
                        ),
                    );
                }
            }
            HadronEvent::CollimatorCompleted {
                particle_id,
                module_name,
                polarity,
                ring,
                compiled,
                error_count,
                warning_count,
                total_fn_count,
                stub_fn_count,
                assertion_count,
                loc,
                max_file_loc,
                betrayals,
                top_diagnostic,
                ..
            } => {
                if module_name.starts_with("collider::") {
                    // Retroactive `D15` backfill for `ORB == 0` Stage-2 children in pre-`v0.5` flight logs:
                    // a passing full-bunch `collider::sps` / `collider::lhc` collimation proves `K = 1.00`!
                    if *compiled && *error_count == 0 && *betrayals == 0 {
                        let collider_focus = (1.0 - 0.10 * (*warning_count as f32)).clamp(0.2, 1.0);
                        for p in &mut self.particles {
                            if p.polarity == Polarity::Matter
                                && !p.fissioned
                                && !p.apoptosed
                                && p.orbit == 0
                                && p.energy.kinetic == 0.0
                            {
                                p.energy.kinetic = 1.0;
                                p.energy.focus = p.energy.focus.max(collider_focus);
                                p.energy.coherence = p.energy.coherence.max(0.85);
                                p.composite = p.energy.composite(p.ring);
                            }
                        }
                    }
                } else if self.particles.iter().any(|p| p.id == *particle_id) {
                    let row =
                        self.ensure_particle(*particle_id, module_name, *polarity, *ring, vec![]);
                    row.loc = *loc;
                    row.max_file_loc = *max_file_loc;
                    row.octant = Octant::Collimator;
                    if let Some(d) = top_diagnostic {
                        row.last_diagnostic = Some(d.clone());
                    } else if *compiled && *betrayals == 0 {
                        row.last_diagnostic = None;
                    }
                }

                let diag_suffix = top_diagnostic
                    .as_deref()
                    .map(|d| format!(" — {}", truncate_one_line(d, 64)))
                    .unwrap_or_default();
                self.push_feed(
                    env,
                    HudFeedKind::Collimator,
                    *compiled && *betrayals == 0,
                    format!(
                        "`{}` ({}) {} err={} warn={} fns={}/{}stub asserts={} loc={} (max {}) betrayals={}{}",
                        module_name,
                        polarity.as_str(),
                        if *compiled { "PASS" } else { "FAIL" },
                        error_count,
                        warning_count,
                        total_fn_count,
                        stub_fn_count,
                        assertion_count,
                        loc,
                        max_file_loc,
                        betrayals,
                        diag_suffix
                    ),
                );
            }
            HadronEvent::DetectorCompleted {
                bunch_id,
                ring,
                passed,
                passed_tests,
                total_tests,
                failed_tests,
                timed_out,
                top_failure,
                ..
            } => {
                self.last_collision_passed = Some(*passed);
                self.collision_passed_tests = *passed_tests;
                self.collision_total_tests = *total_tests;

                if *passed {
                    let det_lum = if *total_tests == 0 {
                        1.0
                    } else {
                        (*passed_tests as f32 / *total_tests as f32).clamp(0.0, 1.0)
                    };
                    for p in &mut self.particles {
                        let matches_bunch =
                            bunch_id.is_none() || p.bunch_id.is_none() || p.bunch_id == *bunch_id;
                        if matches_bunch
                            && p.polarity != Polarity::Neutral
                            && !p.fissioned
                            && !p.apoptosed
                        {
                            p.energy.luminosity = p.energy.luminosity.max(det_lum);
                            p.composite = p.energy.composite(p.ring);
                        }
                    }
                }

                let fail_suffix = top_failure
                    .as_deref()
                    .map(|f| format!(" — {}", truncate_one_line(f, 72)))
                    .unwrap_or_default();
                self.push_feed(
                    env,
                    HudFeedKind::Detector,
                    *passed,
                    format!(
                        "[{}] Matter × Antimatter collision: {} ({}/{} passed, {} failed{}){}",
                        ring.as_str().to_uppercase(),
                        if *passed {
                            "ANNIHILATION CLEAN"
                        } else {
                            "COUNTEREXAMPLE CAUGHT"
                        },
                        passed_tests,
                        total_tests,
                        failed_tests,
                        if *timed_out { ", TIMEOUT" } else { "" },
                        fail_suffix
                    ),
                );
            }
            HadronEvent::CerebroActivity {
                op,
                scope_label,
                has_champion,
                detail,
                ..
            } => {
                let badge = match op.as_str() {
                    "btsp_plateau" => "[BTSP ★] ",
                    "immune_loss" => "[RPE !] ",
                    "bootstrap_l5" => "[L5 IT/PT] ",
                    "micro_dream" => "[JEPA ★] ",
                    "create_schema" => "[SCHEMA ★] ",
                    _ => "",
                };
                let crown = if *has_champion && badge.is_empty() {
                    " ★"
                } else {
                    ""
                };
                self.push_feed(
                    env,
                    HudFeedKind::Cerebro,
                    op != "immune_loss",
                    format!(
                        "{badge}[{op}{crown} · {scope_label}] {}",
                        truncate_one_line(detail, 76)
                    ),
                );
            }
            HadronEvent::CognitiveTelemetry {
                l5_it_tokens,
                l5_pt_tokens,
                schemas_matched,
                schemas_minted,
                apical_active,
                btsp_plateau,
                rpe_alert,
                jepa_surprise_z,
                jepa_steps,
                cerebellum_steps,
                maturity_gamma,
                btsp_total,
                rpe_total,
                micro_dream,
                ..
            } => {
                self.l5_it_tokens = self.l5_it_tokens.saturating_add(*l5_it_tokens);
                self.l5_pt_tokens = self.l5_pt_tokens.saturating_add(*l5_pt_tokens);
                self.schemas_matched = self.schemas_matched.saturating_add(*schemas_matched);
                self.schemas_minted = self.schemas_minted.saturating_add(*schemas_minted);
                if *apical_active {
                    self.l5_apical_active = true;
                }
                if *btsp_plateau {
                    self.btsp_plateaus = self.btsp_plateaus.saturating_add(1);
                }
                if *rpe_alert {
                    self.rpe_alerts = self.rpe_alerts.saturating_add(1);
                }
                if let Some(z) = jepa_surprise_z
                    && z.is_finite()
                {
                    self.peak_surprise_z = Some(self.peak_surprise_z.map_or(*z, |cur| cur.max(*z)));
                }
                if let Some(js) = jepa_steps {
                    self.jepa_steps = self.jepa_steps.max(*js);
                }
                if let Some(cs) = cerebellum_steps {
                    self.cerebellum_steps = self.cerebellum_steps.max(*cs);
                }
                if let Some(gamma) = maturity_gamma
                    && gamma.is_finite()
                {
                    self.jepa_maturity_gamma = self.jepa_maturity_gamma.max(*gamma);
                }
                if let Some(bt) = btsp_total {
                    self.btsp_plateaus = self.btsp_plateaus.max(*bt);
                }
                if let Some(rt) = rpe_total {
                    self.rpe_alerts = self.rpe_alerts.max(*rt);
                }
                if *micro_dream {
                    self.micro_dreams = self.micro_dreams.saturating_add(1);
                }
            }
            HadronEvent::RingTransition {
                bunch_id, from, to, ..
            } => {
                self.current_ring = *to;
                self.active_neutral = None;
                self.active_matter = None;
                self.active_antimatter = None;
                self.phase_locked_ids.clear();
                let pkg_prefix = self
                    .bunch_assignments
                    .iter()
                    .find(|a| a.bunch_id == *bunch_id)
                    .map(|a| format!("[{}] ", a.package_name))
                    .unwrap_or_default();
                for p in &mut self.particles {
                    let matches_bunch = p.bunch_id.is_none() || p.bunch_id == Some(*bunch_id);
                    if matches_bunch && p.polarity != Polarity::Neutral && !p.fissioned {
                        p.ring = *to;
                        p.phase_locked = false;
                        if !p.extracted && !p.apoptosed {
                            p.station_badge = if matches!(to, RingKind::Sps | RingKind::Lhc) {
                                "DET".to_string()
                            } else {
                                "WAIT".to_string()
                            };
                        }
                    }
                }
                self.push_feed(
                    env,
                    HudFeedKind::Ring,
                    true,
                    format!(
                        "{pkg_prefix}Ring transition: {} ──▶ {}",
                        from.as_str().to_uppercase(),
                        to.as_str().to_uppercase()
                    ),
                );
            }
            HadronEvent::OrbitCompleted {
                bunch_id,
                particle_id,
                module_name,
                polarity,
                ring,
                orbit,
                energy,
                composite,
                morphogens,
                ..
            } => {
                self.total_orbits = self.total_orbits.saturating_add(1);
                let assignment = self
                    .bunch_assignments
                    .iter()
                    .find(|a| a.bunch_id == *bunch_id)
                    .cloned();
                let row = self.ensure_particle(*particle_id, module_name, *polarity, *ring, vec![]);
                if row.bunch_id.is_none() {
                    row.bunch_id = Some(*bunch_id);
                }
                if row.package_name.is_none()
                    && let Some(a) = assignment
                {
                    row.package_name = Some(a.package_name);
                    row.target_kind = Some(a.target_kind);
                    row.wavefront_idx = Some(a.wavefront_idx);
                }
                row.ring = *ring;
                row.orbit = *orbit;
                row.octant = Octant::Quadrupole;
                row.quarantined = false;
                row.energy = *energy;
                row.composite = *composite;
                row.morphogens = *morphogens;
                row.station_badge = if energy.kinetic >= 1.0 {
                    row.coulomb_active = false;
                    "QUAD".to_string()
                } else {
                    "RETRY".to_string()
                };
            }
            HadronEvent::ParticleFission {
                parent_id,
                children,
                mass,
                unlocked_subtree,
                max_file_loc,
                ..
            } => {
                let mut mod_label = parent_id.to_string();
                let is_stage2 = !children.is_empty();
                if let Some(p) = self.particles.iter_mut().find(|p| p.id == *parent_id) {
                    mod_label = p.module_name.clone();
                    p.morphogens.mass = *mass;
                    if *max_file_loc > 0 {
                        p.max_file_loc = *max_file_loc;
                    }
                    if is_stage2 {
                        p.fissioned = true;
                        p.phase_locked = false;
                        p.station_badge = "FISS".to_string();
                        p.cytokinesis_subtree =
                            Some(format!("Stage-2 -> {} children", children.len()));
                    } else if let Some(sub) = unlocked_subtree {
                        p.cytokinesis_subtree = Some(sub.clone());
                        if let Some(dir_str) = sub.strip_suffix("/*.rs") {
                            let dir = PathBuf::from(dir_str);
                            if !p.owned_paths.contains(&dir) {
                                p.owned_paths.push(dir);
                            }
                        }
                    }
                }
                let msg = if is_stage2 {
                    format!(
                        "Stage-2 Inter-Particle Fission: `{mod_label}` spawned {} child particles (SubContract frozen)",
                        children.len()
                    )
                } else if let Some(sub) = unlocked_subtree {
                    format!(
                        "Stage-1 Cytokinesis unlocked `{sub}` on `{mod_label}` (mass={mass:.2}, max_loc={max_file_loc})"
                    )
                } else {
                    format!(
                        "Mitosis pressure on `{mod_label}` (mass={mass:.2}, max_loc={max_file_loc})"
                    )
                };
                self.push_feed(env, HudFeedKind::Cytokinesis, true, msg);
            }
            HadronEvent::S3HomeostatWave {
                wave,
                u_output,
                ema_failure,
                active_permits,
                diff_line_cap,
                consecutive_green_waves,
                ..
            } => {
                self.s3_wave = *wave;
                self.s3_u = *u_output;
                self.s3_ema_failure = *ema_failure;
                self.s3_permits = *active_permits;
                self.s3_max_permits = self.s3_max_permits.max(*active_permits);
                self.s3_diff_cap = *diff_line_cap;
                self.s3_green_waves = *consecutive_green_waves;

                let scaled = (ema_failure.clamp(0.0, 1.0) * 1000.0).round() as u64;
                if self.s3_ema_sparkline.len() >= MAX_S3_SPARK_SAMPLES {
                    self.s3_ema_sparkline.remove(0);
                }
                self.s3_ema_sparkline.push(scaled);

                // Refresh morphogens on particles whose mass may have quenched after cytokinesis
                self.push_feed(
                    env,
                    HudFeedKind::S3Homeostat,
                    *u_output <= 0.35,
                    format!(
                        "Wave {}: u={:+.3} ema_fail={:.3} permits={}/{} diff_cap={}L green_waves={}",
                        wave,
                        u_output,
                        ema_failure,
                        active_permits,
                        self.s3_max_permits,
                        diff_line_cap,
                        consecutive_green_waves
                    ),
                );
            }
            HadronEvent::ParticleQuarantined {
                particle_id,
                fingerprint,
                ..
            } => {
                let mut mod_label = particle_id.to_string();
                if let Some(p) = self.particles.iter_mut().find(|p| p.id == *particle_id) {
                    mod_label = p.module_name.clone();
                    p.quarantined = true;
                    p.station_badge = "HEAL".to_string();
                    p.last_diagnostic = Some(fingerprint.clone());
                }
                self.push_feed(
                    env,
                    HudFeedKind::Quarantine,
                    false,
                    format!("Quarantine engaged on `{mod_label}`: `{fingerprint}`"),
                );
            }
            HadronEvent::ParticleApoptosed {
                particle_id,
                ring,
                reason,
                ..
            } => {
                let mut mod_label = particle_id.to_string();
                if let Some(p) = self.particles.iter_mut().find(|p| p.id == *particle_id) {
                    mod_label = p.module_name.clone();
                    p.apoptosed = true;
                    p.station_badge = "DUMP".to_string();
                }
                self.push_feed(
                    env,
                    HudFeedKind::Alert,
                    false,
                    format!(
                        "P6 Beam Dump on `{mod_label}` @ {}: {:?}",
                        ring.as_str().to_uppercase(),
                        reason
                    ),
                );
            }
            HadronEvent::AlgedonicAlert {
                severity, message, ..
            } => {
                self.push_feed(
                    env,
                    HudFeedKind::Alert,
                    false,
                    format!(
                        "[ALGEDONIC {}] {}",
                        severity.to_uppercase(),
                        truncate_one_line(message, 80)
                    ),
                );
            }
            HadronEvent::ContractAmended {
                epoch,
                kind,
                mutated_symbols,
                summary,
                ..
            } => {
                let syms = if mutated_symbols.is_empty() {
                    String::new()
                } else {
                    format!(" symbols=[{}]", mutated_symbols.join(", "))
                };
                self.push_feed(
                    env,
                    HudFeedKind::Ring,
                    true,
                    format!(
                        "[S4 · epoch {epoch} · {kind}]{syms} {}",
                        truncate_one_line(summary, 76)
                    ),
                );
            }
            HadronEvent::CoulombBarrierIgnited {
                particle_id,
                module_name,
                polarity,
                ring,
                from_tier,
                to_tier,
                model_id,
                trigger,
                ..
            } => {
                self.coulomb_ignitions = self.coulomb_ignitions.saturating_add(1);
                let row = self.ensure_particle(*particle_id, module_name, *polarity, *ring, vec![]);
                row.element_tier = Some(*to_tier);
                row.coulomb_active = true;
                self.push_feed(
                    env,
                    HudFeedKind::Quarantine,
                    true,
                    format!(
                        "[COULOMB ⚡ · {}] `{module_name}` {} -> {} ({model_id}): {}",
                        ring.as_str().to_uppercase(),
                        from_tier.symbol(),
                        to_tier.symbol(),
                        truncate_one_line(trigger, 56)
                    ),
                );
            }
            HadronEvent::RfImpulseCompleted {
                particle_id,
                element_tier,
                coulomb_ignited,
                pool_name,
                locality,
                tokens_used,
                ..
            } => {
                let tok = u64::from(*tokens_used);
                self.total_tokens = self.total_tokens.saturating_add(tok);
                match locality.unwrap_or(EndpointLocality::Cloud) {
                    EndpointLocality::Local => {
                        self.local_tokens = self.local_tokens.saturating_add(tok);
                    }
                    EndpointLocality::Cloud => {
                        self.cloud_tokens = self.cloud_tokens.saturating_add(tok);
                    }
                }
                if let Some(pid) = particle_id
                    && let Some(row) = self.particles.iter_mut().find(|p| p.id == *pid)
                {
                    row.element_tier = Some(*element_tier);
                    row.coulomb_active = *coulomb_ignited;
                    row.last_pool_name = pool_name.clone();
                    row.last_locality = *locality;
                }
            }
            HadronEvent::SuperBunchPlanned {
                wavefronts,
                edges,
                package_scores,
                planner_source,
                ..
            } => {
                self.wavefronts = wavefronts.clone();
                self.wavefront_edges = edges.clone();
                self.wavefront_package_scores = package_scores.clone();
                self.wavefront_planner_source = planner_source.clone();
                self.total_wavefronts = wavefronts.len();
                let summary: Vec<String> = wavefronts
                    .iter()
                    .enumerate()
                    .map(|(i, pkgs)| {
                        let items: Vec<String> = pkgs
                            .iter()
                            .map(|p| match package_scores.get(p) {
                                Some(&sc) if sc > 0.0 => format!("{p}({sc:.1})"),
                                _ => p.clone(),
                            })
                            .collect();
                        format!("W{i}=[{}]", items.join(","))
                    })
                    .collect();
                let src_tag = planner_source
                    .as_deref()
                    .map(|s| format!(" [{s}]"))
                    .unwrap_or_default();
                self.push_feed(
                    env,
                    HudFeedKind::Ring,
                    true,
                    format!(
                        "Super-Bunch DAG planned{src_tag}: {}",
                        summary.join(" ══TT10══▶ ")
                    ),
                );
            }
            HadronEvent::WavefrontTransition {
                wavefront_idx,
                total_wavefronts,
                packages,
                ..
            } => {
                self.active_wavefront_idx = *wavefront_idx;
                self.total_wavefronts = *total_wavefronts;
                self.push_feed(
                    env,
                    HudFeedKind::Ring,
                    true,
                    format!(
                        "Wavefront [{}/{}]: [{}]",
                        wavefront_idx + 1,
                        total_wavefronts,
                        packages.join(" | ")
                    ),
                );
            }
            HadronEvent::BunchWavefrontAssigned {
                bunch_id,
                package_name,
                target_kind,
                wavefront_idx,
                total_wavefronts,
                ..
            } => {
                self.total_wavefronts = self.total_wavefronts.max(*total_wavefronts);
                if let Some(existing) = self
                    .bunch_assignments
                    .iter_mut()
                    .find(|a| a.bunch_id == *bunch_id)
                {
                    existing.package_name = package_name.clone();
                    existing.target_kind = target_kind.clone();
                    existing.wavefront_idx = *wavefront_idx;
                } else {
                    self.bunch_assignments.push(HudBunchAssignment {
                        bunch_id: *bunch_id,
                        package_name: package_name.clone(),
                        target_kind: target_kind.clone(),
                        wavefront_idx: *wavefront_idx,
                    });
                }
                for p in &mut self.particles {
                    if p.bunch_id == Some(*bunch_id) {
                        p.package_name = Some(package_name.clone());
                        p.target_kind = Some(target_kind.clone());
                        p.wavefront_idx = Some(*wavefront_idx);
                    }
                }
            }
            HadronEvent::CrossCrateBacktrack {
                from_package,
                upstream_package,
                summary,
                ..
            } => {
                self.cross_crate_backtracks = self.cross_crate_backtracks.saturating_add(1);
                self.push_feed(
                    env,
                    HudFeedKind::Ring,
                    true,
                    format!(
                        "[S4 CROSS-CRATE] `{from_package}` ──▶ `{upstream_package}`: {}",
                        truncate_one_line(summary, 68)
                    ),
                );
            }
            HadronEvent::RunCompleted {
                extracted,
                branch_or_patch,
                total_orbits,
                total_tokens,
                final_energy,
                final_particles,
                ..
            } => {
                self.phase = if *extracted {
                    HudRunPhase::Extracted
                } else {
                    HudRunPhase::BeamDumped
                };
                self.total_orbits = self.total_orbits.max(*total_orbits);
                self.total_tokens = self.total_tokens.max(*total_tokens);
                if self.cloud_tokens == 0 && self.local_tokens == 0 && self.total_tokens > 0 {
                    self.cloud_tokens = self.total_tokens;
                }
                self.extracted_branch = branch_or_patch.clone();
                self.active_neutral = None;
                self.active_matter = None;
                self.active_antimatter = None;

                let final_ring = self.current_ring;
                for fp in final_particles {
                    if let Some(p) = self
                        .particles
                        .iter_mut()
                        .find(|p| p.id == fp.particle_id && !p.fissioned)
                    {
                        p.energy = fp.energy;
                        p.composite = fp.composite;
                        p.morphogens = fp.morphogens;
                        if fp.max_file_loc > 0 {
                            p.max_file_loc = fp.max_file_loc;
                            p.loc = fp.loc.max(fp.max_file_loc);
                        }
                    }
                }

                let verified_coherence = final_energy.map(|e| e.coherence).unwrap_or(0.80);
                for p in &mut self.particles {
                    if p.fissioned {
                        continue;
                    }
                    if *extracted && !p.apoptosed {
                        p.extracted = true;
                        p.coulomb_active = false;
                        p.station_badge = "EXTR".to_string();
                        if final_particles.is_empty() && p.polarity != Polarity::Neutral {
                            if p.orbit == 0 && p.energy.kinetic == 0.0 {
                                p.energy.kinetic = 1.0;
                                p.energy.focus = p.energy.focus.max(1.0);
                            }
                            if matches!(final_ring, RingKind::Sps | RingKind::Lhc) {
                                p.energy.luminosity = p.energy.luminosity.max(1.0);
                                if p.energy.coherence == 0.0 {
                                    p.energy.coherence = verified_coherence;
                                }
                            }
                            p.composite = p.energy.composite(final_ring);
                        }
                    } else if !*extracted && !p.extracted {
                        p.apoptosed = true;
                        p.station_badge = "DUMP".to_string();
                    }
                }

                self.push_feed(
                    env,
                    HudFeedKind::Ring,
                    *extracted,
                    format!(
                        "Run finished: {} (orbits={}, tokens={}{})",
                        if *extracted {
                            "VERIFIED EXTRACTION"
                        } else {
                            "P6 BEAM DUMP"
                        },
                        total_orbits,
                        total_tokens,
                        branch_or_patch
                            .as_deref()
                            .map(|b| format!(", branch={b}"))
                            .unwrap_or_default()
                    ),
                );
            }
        }
    }

    fn ensure_particle(
        &mut self,
        id: Uuid,
        module_name: &str,
        polarity: Polarity,
        ring: RingKind,
        owned_paths: Vec<PathBuf>,
    ) -> &mut HudParticleRow {
        if let Some(idx) = self.particles.iter().position(|p| p.id == id) {
            if !owned_paths.is_empty() && self.particles[idx].owned_paths.is_empty() {
                self.particles[idx].owned_paths = owned_paths;
            }
            return &mut self.particles[idx];
        }
        self.particles.push(HudParticleRow {
            id,
            bunch_id: None,
            package_name: None,
            target_kind: None,
            wavefront_idx: None,
            module_name: module_name.to_string(),
            polarity,
            ring,
            octant: Octant::RfCavity,
            station_badge: "WAIT".to_string(),
            phase_locked: false,
            quarantined: false,
            extracted: false,
            apoptosed: false,
            fissioned: false,
            orbit: 0,
            energy: EnergyVector::default(),
            composite: 0.0,
            morphogens: MorphogenState::default(),
            loc: 0,
            max_file_loc: 0,
            owned_paths,
            cytokinesis_subtree: None,
            last_diagnostic: None,
            last_detail: None,
            element_tier: None,
            coulomb_active: false,
            last_pool_name: None,
            last_locality: None,
        });
        self.particles.last_mut().expect("just pushed")
    }

    fn push_feed(
        &mut self,
        env: &FlightRecordEnvelope,
        kind: HudFeedKind,
        ok: bool,
        summary: String,
    ) {
        if self.feed.len() >= MAX_FEED_ENTRIES {
            self.feed.pop_front();
        }
        self.feed.push_back(HudFeedEntry {
            seq: env.seq,
            timestamp: env.timestamp,
            kind,
            ok,
            summary,
        });
    }
}

fn truncate_one_line(s: &str, max_chars: usize) -> String {
    let single = s.lines().next().unwrap_or("").trim();
    if single.chars().count() <= max_chars {
        single.to_string()
    } else {
        let mut out: String = single.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_state_folds_dual_beam_lifecycle_cytokinesis_s3_sparkline_and_extraction() {
        let run_id = Uuid::new_v4();
        let bunch_id = Uuid::new_v4();
        let p_matter = Uuid::new_v4();
        let p_anti = Uuid::new_v4();
        let now = Utc::now();

        let events = vec![
            HadronEvent::RunStarted {
                run_id,
                task: "Build circuit_ledger".into(),
                target_ring: RingKind::Lhc,
                workspace_path: Some(PathBuf::from("/tmp/bench")),
                reaction: None,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: p_matter,
                module_name: "breaker".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/breaker.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: p_anti,
                module_name: "breaker".into(),
                polarity: Polarity::Antimatter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("tests/breaker_adversarial.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::RingTransition {
                run_id,
                bunch_id,
                from: RingKind::Linac,
                to: RingKind::Ps,
            },
            HadronEvent::OctantEntered {
                run_id,
                particle_id: p_matter,
                module_name: "breaker".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                octant: Octant::RfCavity,
                orbit: 1,
                detail: "role=MatterCoder model=gemini-helium diff_cap=150".into(),
            },
            HadronEvent::ParticleFission {
                run_id,
                parent_id: p_matter,
                children: vec![],
                mass: 0.92,
                unlocked_subtree: Some("src/breaker/*.rs".into()),
                max_file_loc: 330,
            },
            HadronEvent::S3HomeostatWave {
                run_id,
                ring: RingKind::Ps,
                wave: 1,
                u_output: -0.05,
                ema_failure: 0.08,
                active_permits: 3,
                diff_line_cap: 150,
                consecutive_green_waves: 1,
            },
            HadronEvent::DetectorCompleted {
                run_id,
                bunch_id: None,
                ring: RingKind::Lhc,
                passed: true,
                passed_tests: 16,
                total_tests: 16,
                failed_tests: 0,
                timed_out: false,
                top_failure: None,
            },
            HadronEvent::RunCompleted {
                run_id,
                extracted: true,
                branch_or_patch: Some(format!("hadron/{run_id}")),
                total_orbits: 8,
                total_tokens: 315_388,
                final_energy: None,
                final_particles: Vec::new(),
            },
        ];

        let mut hud = HudState::new();
        for (i, ev) in events.into_iter().enumerate() {
            hud.apply_envelope(&FlightRecordEnvelope {
                seq: (i + 1) as u64,
                timestamp: now,
                run_id,
                event: ev,
            });
        }

        assert_eq!(hud.phase, HudRunPhase::Extracted);
        assert_eq!(hud.total_orbits, 8);
        assert_eq!(hud.total_tokens, 315_388);
        assert_eq!(hud.particles.len(), 2);
        assert_eq!(
            hud.particles[0].cytokinesis_subtree.as_deref(),
            Some("src/breaker/*.rs")
        );
        assert_eq!(hud.s3_permits, 3);
        assert_eq!(hud.s3_ema_sparkline.last().copied(), Some(80));
        assert_eq!(hud.collision_passed_tests, 16);
        assert!(!hud.feed.is_empty());
    }

    #[test]
    fn d15_seeds_orb_zero_stage2_children_and_retroactively_backfills_legacy_v04_logs() {
        let run_id = Uuid::new_v4();
        let bunch_id = Uuid::new_v4();
        let parent_id = Uuid::new_v4();
        let child_seeded = Uuid::new_v4();
        let child_legacy = Uuid::new_v4();
        let contract_id = Uuid::new_v4();
        let now = Utc::now();

        // Simulate one v0.5 forward-seeded child AND one legacy v0.4 `ORB == 0` child (parsed from JSON without `initial_*`)!
        let legacy_spawn_json = serde_json::json!({
            "type": "particle_spawned",
            "run_id": run_id,
            "bunch_id": bunch_id,
            "particle_id": child_legacy,
            "module_name": "telemetry::ring",
            "polarity": "matter",
            "ring": "ps",
            "owned_paths": ["src/telemetry/ring.rs"]
        });
        let legacy_spawn: HadronEvent = serde_json::from_value(legacy_spawn_json).unwrap();

        let legacy_done_json = serde_json::json!({
            "type": "run_completed",
            "run_id": run_id,
            "extracted": true,
            "branch_or_patch": "hadron/test",
            "total_orbits": 5,
            "total_tokens": 120000
        });
        let legacy_done: HadronEvent = serde_json::from_value(legacy_done_json).unwrap();

        let events = vec![
            HadronEvent::RunStarted {
                run_id,
                task: "Test D15 ORB=0 seeding & backfill".into(),
                target_ring: RingKind::Lhc,
                workspace_path: None,
                reaction: None,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: parent_id,
                module_name: "telemetry".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/telemetry.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: child_seeded,
                module_name: "telemetry::auditor".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/telemetry/auditor.rs")],
                initial_energy: Some(EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 0.80,
                    coherence: 0.80,
                }),
                initial_morphogens: Some(MorphogenState {
                    churn: 0.0,
                    inflammation: 0.0,
                    mass: 0.54,
                    atp_pressure: 0.0,
                }),
                initial_loc: Some((92, 92)),
            },
            legacy_spawn,
            HadronEvent::ParticleFission {
                run_id,
                parent_id,
                children: vec![child_seeded, child_legacy],
                mass: 0.50,
                unlocked_subtree: Some("Stage-2 SubContract src/telemetry.rs".into()),
                max_file_loc: 92,
            },
            HadronEvent::RingTransition {
                run_id,
                bunch_id,
                from: RingKind::Ps,
                to: RingKind::Sps,
            },
            HadronEvent::CollimatorCompleted {
                run_id,
                particle_id: contract_id,
                module_name: "collider::sps".into(),
                polarity: Polarity::Neutral,
                ring: RingKind::Sps,
                compiled: true,
                error_count: 0,
                warning_count: 0,
                total_fn_count: 20,
                stub_fn_count: 0,
                assertion_count: 50,
                loc: 500,
                max_file_loc: 120,
                betrayals: 0,
                top_diagnostic: None,
            },
            HadronEvent::DetectorCompleted {
                run_id,
                bunch_id: Some(bunch_id),
                ring: RingKind::Sps,
                passed: true,
                passed_tests: 8,
                total_tests: 8,
                failed_tests: 0,
                timed_out: false,
                top_failure: None,
            },
            HadronEvent::RingTransition {
                run_id,
                bunch_id,
                from: RingKind::Sps,
                to: RingKind::Lhc,
            },
            legacy_done,
        ];

        let mut hud = HudState::new();
        for (i, ev) in events.into_iter().enumerate() {
            hud.apply_envelope(&FlightRecordEnvelope {
                seq: (i + 1) as u64,
                timestamp: now,
                run_id,
                event: ev,
            });
        }

        let seeded_row = hud.particles.iter().find(|p| p.id == child_seeded).unwrap();
        assert_eq!(seeded_row.orbit, 0);
        assert_eq!(seeded_row.loc, 92);
        assert_eq!(seeded_row.max_file_loc, 92);
        assert!((seeded_row.morphogens.mass - 0.54).abs() < 1e-4);
        assert_eq!(seeded_row.energy.kinetic, 1.0);
        assert_eq!(seeded_row.energy.luminosity, 1.0);
        assert!(seeded_row.composite >= 0.95);

        let legacy_row = hud.particles.iter().find(|p| p.id == child_legacy).unwrap();
        assert_eq!(legacy_row.orbit, 0);
        assert_eq!(legacy_row.energy.kinetic, 1.0);
        assert_eq!(legacy_row.energy.focus, 1.0);
        assert_eq!(legacy_row.energy.luminosity, 1.0);
        assert!(
            legacy_row.composite >= 0.95,
            "legacy v0.4 ORB=0 child must retroactively backfill to >=0.95, got {}",
            legacy_row.composite
        );
    }

    #[test]
    fn d18_hud_folds_reaction_element_badges_coulomb_ignition_and_relaxation() {
        let run_id = Uuid::new_v4();
        let bunch_id = Uuid::new_v4();
        let p_matter = Uuid::new_v4();
        let now = Utc::now();

        let events = vec![
            HadronEvent::RunStarted {
                run_id,
                task: "Oxygen nucleosynthesis HUD check".into(),
                target_ring: RingKind::Lhc,
                workspace_path: None,
                reaction: Some("oxygen".into()),
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: p_matter,
                module_name: "adder".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/adder.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::CoulombBarrierIgnited {
                run_id,
                bunch_id,
                particle_id: p_matter,
                module_name: "adder".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                orbit: 3,
                from_tier: ElementTier::Helium,
                to_tier: ElementTier::Carbon,
                model_id: "gemini-4-carbon".into(),
                trigger: "2 consecutive PS failures on E0308".into(),
            },
            HadronEvent::RfImpulseCompleted {
                run_id,
                ring: RingKind::Ps,
                role: crate::config::ModelRole::Healer,
                particle_id: Some(p_matter),
                module_name: "adder".into(),
                polarity: Polarity::Matter,
                model_id: "gemini-4-carbon".into(),
                element_tier: ElementTier::Carbon,
                coulomb_ignited: true,
                pool_name: None,
                locality: None,
                active_num_loops: None,
                active_reasoning_effort: None,
                reasoning_chars: 0,
                tokens_used: 410,
            },
        ];

        let mut hud = HudState::new();
        for (i, ev) in events.into_iter().enumerate() {
            hud.apply_envelope(&FlightRecordEnvelope {
                seq: (i + 1) as u64,
                timestamp: now,
                run_id,
                event: ev,
            });
        }
        assert_eq!(hud.reaction.as_deref(), Some("oxygen"));
        assert_eq!(hud.coulomb_ignitions, 1);
        assert_eq!(hud.total_tokens, 410);
        assert_eq!(hud.particles[0].element_tier, Some(ElementTier::Carbon));
        assert!(hud.particles[0].coulomb_active);

        // Once OrbitCompleted achieves K == 1.0, `coulomb_active` relaxes immediately!
        hud.apply_envelope(&FlightRecordEnvelope {
            seq: 5,
            timestamp: now,
            run_id,
            event: HadronEvent::OrbitCompleted {
                run_id,
                bunch_id,
                particle_id: p_matter,
                module_name: "adder".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                orbit: 3,
                energy: EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 0.8,
                    coherence: 0.85,
                },
                composite: 0.94,
                morphogens: MorphogenState::default(),
            },
        });
        assert!(!hud.particles[0].coulomb_active);
    }

    #[test]
    fn d19_hud_folds_multi_bunch_wavefronts_isolates_ring_transitions_and_tracks_backtracks() {
        let run_id = Uuid::new_v4();
        let bunch_core = Uuid::new_v4();
        let bunch_cli = Uuid::new_v4();
        let p_core = Uuid::new_v4();
        let p_cli = Uuid::new_v4();
        let now = Utc::now();

        let events = vec![
            HadronEvent::RunStarted {
                run_id,
                task: "Multi-crate wavefront HUD check".into(),
                target_ring: RingKind::Lhc,
                workspace_path: None,
                reaction: Some("oxygen".into()),
            },
            HadronEvent::SuperBunchPlanned {
                run_id,
                wavefronts: vec![
                    vec!["hadron-core".into()],
                    vec!["hadron-cli".into(), "hadron-mcp".into()],
                ],
                edges: vec![
                    ("hadron-core".into(), "hadron-cli".into()),
                    ("hadron-core".into(), "hadron-mcp".into()),
                ],
                package_scores: BTreeMap::from([
                    ("hadron-core".into(), 6.4),
                    ("hadron-cli".into(), 14.2),
                    ("hadron-mcp".into(), 13.8),
                ]),
                planner_source: Some("rfq_bm25".into()),
            },
            HadronEvent::WavefrontTransition {
                run_id,
                wavefront_idx: 0,
                total_wavefronts: 2,
                packages: vec!["hadron-core".into()],
            },
            HadronEvent::BunchWavefrontAssigned {
                run_id,
                bunch_id: bunch_core,
                package_name: "hadron-core".into(),
                target_kind: CrateTargetKind::Lib {
                    bin_names: Vec::new(),
                },
                wavefront_idx: 0,
                total_wavefronts: 2,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: bunch_core,
                particle_id: p_core,
                module_name: "leaderboard".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("crates/hadron-core/src/leaderboard.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::RingTransition {
                run_id,
                bunch_id: bunch_core,
                from: RingKind::Ps,
                to: RingKind::Sps,
            },
            HadronEvent::WavefrontTransition {
                run_id,
                wavefront_idx: 1,
                total_wavefronts: 2,
                packages: vec!["hadron-cli".into(), "hadron-mcp".into()],
            },
            HadronEvent::BunchWavefrontAssigned {
                run_id,
                bunch_id: bunch_cli,
                package_name: "hadron-cli".into(),
                target_kind: CrateTargetKind::BinOnly {
                    bin_names: vec!["hadron".into()],
                },
                wavefront_idx: 1,
                total_wavefronts: 2,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id: bunch_cli,
                particle_id: p_cli,
                module_name: "leaderboard_cmd".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Linac,
                owned_paths: vec![PathBuf::from("crates/hadron-cli/src/leaderboard_cmd.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::RingTransition {
                run_id,
                bunch_id: bunch_cli,
                from: RingKind::Linac,
                to: RingKind::Ps,
            },
            HadronEvent::CrossCrateBacktrack {
                run_id,
                from_package: "hadron-cli".into(),
                upstream_package: "hadron-core".into(),
                added_symbols: vec!["format_row".into()],
                summary: "Added format_row helper".into(),
            },
        ];

        let mut hud = HudState::new();
        for (i, ev) in events.into_iter().enumerate() {
            hud.apply_envelope(&FlightRecordEnvelope {
                seq: (i + 1) as u64,
                timestamp: now,
                run_id,
                event: ev,
            });
        }

        assert!(hud.is_multi_crate());
        assert_eq!(hud.active_wavefront_idx, 1);
        assert_eq!(hud.total_wavefronts, 2);
        assert_eq!(hud.cross_crate_backtracks, 1);
        assert_eq!(
            hud.distinct_packages(),
            vec![
                "hadron-core".to_string(),
                "hadron-cli".to_string(),
                "hadron-mcp".to_string()
            ]
        );

        let core_row = hud.particles.iter().find(|p| p.id == p_core).unwrap();
        let cli_row = hud.particles.iter().find(|p| p.id == p_cli).unwrap();
        assert_eq!(core_row.package_name.as_deref(), Some("hadron-core"));
        assert_eq!(core_row.wavefront_idx, Some(0));
        assert_eq!(
            core_row.ring,
            RingKind::Sps,
            "Wavefront 0 `hadron-core` particle must stay in SPS when Wavefront 1 `hadron-cli` transitions Linac->Ps!"
        );
        assert_eq!(cli_row.package_name.as_deref(), Some("hadron-cli"));
        assert_eq!(cli_row.wavefront_idx, Some(1));
        assert_eq!(cli_row.ring, RingKind::Ps);
    }
}
