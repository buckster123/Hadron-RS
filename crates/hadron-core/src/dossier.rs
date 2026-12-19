//! Deterministic flight analytics and Markdown run dossier reducer.
//!
//! Folds slices of [`FlightRecordEnvelope`] (leveraging `crate::hud::HudState` and
//! `crate::model::HadronEvent`) into a serializable [`RunDossier`] with zero `stdout` writes
//! (`D6`), zero `unsafe`, and fully deterministic field ordering.

use crate::flight::FlightRecordEnvelope;
use crate::hud::HudRunPhase;
use crate::model::RingKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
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

/// Complete deterministic flight analytics dossier folded from `&[FlightRecordEnvelope]`.
///
/// Invariants:
/// - `elapsed_ms` is the clamped non-negative millisecond difference between the earliest and
///   latest envelope timestamps observed in the stream (`0` for empty or single-envelope input).
/// - `final_ring` and `terminal_phase` match the folded `HudState`.
/// - `extracted` is `true` iff `terminal_phase == HudRunPhase::Extracted`.
/// - `to_markdown(&self)` is pure and never writes to `stdout` (`D6`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunDossier {
    pub run_id: Option<Uuid>,
    pub task: String,
    pub terminal_phase: HudRunPhase,
    pub final_ring: RingKind,
    pub extracted: bool,
    pub total_orbits: u32,
    pub total_tokens: u64,
    pub elapsed_ms: u64,
    pub event_count: usize,
    pub rings: RingBreakdown,
    pub particles: ParticleSummary,
    pub s3_homeostat: S3HomeostatSummary,
    pub amendments: ContractAmendmentSummary,
    pub cerebro: CerebroOpsSummary,
}

#[derive(Default)]
struct ParticleRec {
    fissioned: bool,
    composite: f32,
    loc: usize,
}

struct FoldState {
    run_id: Option<Uuid>,
    task: String,
    terminal_phase: HudRunPhase,
    final_ring: RingKind,
    token_sum: u64,
    reported_tokens: u64,
    reported_orbits: u32,
    min_ts: Option<DateTime<Utc>>,
    max_ts: Option<DateTime<Utc>>,
    rings: RingBreakdown,
    particles: BTreeMap<String, ParticleRec>,
    s3: S3HomeostatSummary,
    amendments: ContractAmendmentSummary,
    cerebro: CerebroOpsSummary,
}

impl RunDossier {
    /// Deterministically folds a slice of [`FlightRecordEnvelope`] entries into a [`RunDossier`].
    pub fn from_envelopes(envelopes: &[FlightRecordEnvelope]) -> Self {
        let mut st = FoldState {
            run_id: None,
            task: String::new(),
            terminal_phase: default_phase(),
            final_ring: RingKind::Linac,
            token_sum: 0,
            reported_tokens: 0,
            reported_orbits: 0,
            min_ts: None,
            max_ts: None,
            rings: RingBreakdown::default(),
            particles: BTreeMap::new(),
            s3: S3HomeostatSummary::default(),
            amendments: ContractAmendmentSummary::default(),
            cerebro: CerebroOpsSummary::default(),
        };
        for (idx, envelope) in envelopes.iter().enumerate() {
            if let Ok(Value::Object(env)) = serde_json::to_value(envelope) {
                st.fold_envelope(idx as u64, &env);
            }
        }
        st.amendments.amendment_count = st.amendments.entries.len();
        let ring_orbits = [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc]
            .into_iter()
            .fold(0_u32, |acc, r| acc.saturating_add(st.rings.get(r).orbit_count));
        let elapsed_ms = st
            .min_ts
            .zip(st.max_ts)
            .and_then(|(s, e)| u64::try_from((e - s).num_milliseconds()).ok())
            .unwrap_or(0);
        Self {
            run_id: st.run_id,
            task: st.task,
            extracted: st.terminal_phase == HudRunPhase::Extracted,
            terminal_phase: st.terminal_phase,
            final_ring: st.final_ring,
            total_orbits: ring_orbits.max(st.reported_orbits),
            total_tokens: st.token_sum.max(st.reported_tokens),
            elapsed_ms,
            event_count: envelopes.len(),
            rings: st.rings,
            particles: summarize_particles(&st.particles),
            s3_homeostat: st.s3,
            amendments: st.amendments,
            cerebro: st.cerebro,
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
        let run_id = self.run_id.map_or_else(|| "n/a".to_owned(), |id| id.to_string());
        let _ = writeln!(out, "# Hadron-RS Run Dossier\n\n## Run Metadata");
        let _ = writeln!(out, "- **Run ID**: `{run_id}`");
        let _ = writeln!(out, "- **Task**: `{}`", self.task);
        let _ = writeln!(out, "- **Terminal Phase**: `{:?}`", self.terminal_phase);
        let _ = writeln!(out, "- **Final Ring**: `{:?}`", self.final_ring);
        let _ = writeln!(out, "- **Extracted**: `{}`", self.extracted);
        let _ = writeln!(out, "- **Total Orbits**: `{}`", self.total_orbits);
        let _ = writeln!(out, "- **Total Tokens**: `{}`", self.total_tokens);
        let _ = writeln!(out, "- **Elapsed (ms)**: `{}`", self.elapsed_ms);
        let _ = writeln!(out, "- **Event Count**: `{}`\n", self.event_count);
        let _ = writeln!(out, "## Ring Telemetry\n| Ring | Events | Orbits | Collimators | Detectors |");
        let _ = writeln!(out, "| --- | ---: | ---: | ---: | ---: |");
        for ring in [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc] {
            let m = self.rings.get(ring);
            let _ = writeln!(out, "| {:?} | {} | {} | {} | {} |", ring, m.event_count, m.orbit_count, m.collimator_count, m.detector_count);
        }
        let _ = writeln!(out, "\n## Particle Summary");
        let _ = writeln!(out, "- **Active Particles**: `{}`", self.particles.active_particle_count);
        let _ = writeln!(out, "- **Fissioned Parents**: `{}`", self.particles.fissioned_parent_count);
        let _ = writeln!(out, "- **Min Active Composite**: `{:.3}`", self.particles.min_active_composite);
        let _ = writeln!(out, "- **Mean Active Composite**: `{:.3}`", self.particles.mean_active_composite);
        let _ = writeln!(out, "- **Total Active LOC**: `{}`\n", self.particles.total_active_loc);
        let _ = writeln!(out, "## VSM S3 Homeostat");
        let _ = writeln!(out, "- **Waves Observed**: `{}`", self.s3_homeostat.waves_observed);
        let _ = writeln!(out, "- **Permits (min / max)**: `{} / {}`", fmt_opt(self.s3_homeostat.min_permits), fmt_opt(self.s3_homeostat.max_permits));
        let _ = writeln!(out, "- **Diff Cap (min / max)**: `{} / {}`", fmt_opt(self.s3_homeostat.min_diff_cap), fmt_opt(self.s3_homeostat.max_diff_cap));
        let _ = writeln!(out, "- **Peak EMA Failure**: `{:.3}`\n", self.s3_homeostat.peak_ema_failure);
        let _ = writeln!(out, "## VSM System 4 Contract Amendments");
        let _ = writeln!(out, "- **Amendment Count**: `{}`", self.amendments.amendment_count);
        let _ = writeln!(out, "- **Highest Epoch**: `{}`\n", self.amendments.highest_epoch);
        if self.amendments.entries.is_empty() {
            let _ = writeln!(out, "_No contract amendments recorded._\n");
        } else {
            let _ = writeln!(out, "| Seq | Timestamp | Bunch ID | Epoch | Kind | Mutated Symbols | Summary |");
            let _ = writeln!(out, "| ---: | --- | --- | ---: | --- | --- | --- |");
            for e in &self.amendments.entries {
                let summary = e.summary.replace(['\n', '\r'], " ").replace('|', "\\|");
                let _ = writeln!(out, "| {} | {} | `{}` | {} | {} | {} | {} |", e.seq, e.timestamp.to_rfc3339(), e.bunch_id, e.epoch, e.kind, e.mutated_symbols.join(", "), summary);
            }
            let _ = writeln!(out);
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

impl FoldState {
    fn fold_envelope(&mut self, fallback_seq: u64, env: &Map<String, Value>) {
        let seq = get_u64(env, &["seq"]).unwrap_or(fallback_seq);
        let ts = env.get("timestamp").and_then(|v| serde_json::from_value::<DateTime<Utc>>(v.clone()).ok());
        if let Some(t) = ts {
            self.min_ts = Some(self.min_ts.map_or(t, |cur| cur.min(t)));
            self.max_ts = Some(self.max_ts.map_or(t, |cur| cur.max(t)));
        }
        self.run_id = self.run_id.or_else(|| parse_uuid(env, &["run_id"]));
        let (variant, payload) = env.get("event").map_or(("", None), unwrap_event);
        self.final_ring = payload
            .and_then(|p| p.get("ring"))
            .and_then(parse_ring)
            .or_else(|| infer_ring(variant))
            .or_else(|| env.get("ring").and_then(parse_ring))
            .unwrap_or(self.final_ring);
        let rm = self.rings.get_mut(self.final_ring);
        rm.event_count = rm.event_count.saturating_add(1);
        if let Some(p) = payload {
            self.run_id = self.run_id.or_else(|| parse_uuid(p, &["run_id"]));
            if self.task.is_empty() {
                self.task = get_str(p, &["task"]).unwrap_or_default().to_owned();
            }
            if let Some(t) = get_u64(p, &["total_tokens"]) {
                self.reported_tokens = self.reported_tokens.max(t);
            }
            if let Some(d) = get_u64(p, &["tokens_used", "tokens", "delta_tokens"]) {
                self.token_sum = self.token_sum.saturating_add(d);
            }
            if let Some(o) = get_u32(p, &["total_orbits"]) {
                self.reported_orbits = self.reported_orbits.max(o);
            }
            if let Some(ph) = p.get("phase").or_else(|| p.get("status")).and_then(|v| serde_json::from_value(v.clone()).ok()) {
                self.terminal_phase = ph;
            }
            for item in p.get("particles").and_then(Value::as_array).into_iter().flatten() {
                if let Some(m) = item.as_object() {
                    update_particle(&mut self.particles, m);
                }
            }
            if let Some(m) = p.get("particle").and_then(Value::as_object) {
                update_particle(&mut self.particles, m);
            }
        }
        self.apply_variant(variant, payload, seq, ts);
    }

    fn apply_variant(&mut self, variant: &str, payload: Option<&Map<String, Value>>, seq: u64, ts: Option<DateTime<Utc>>) {
        let rm = self.rings.get_mut(self.final_ring);
        match variant {
            "RunStarted" => if let Some(p) = parse_phase_str("Running") { self.terminal_phase = p; },
            "RunCompleted" | "RunExtracted" => self.terminal_phase = HudRunPhase::Extracted,
            "RunDumped" | "RunFailed" | "RunAborted" => {
                if let Some(p) = ["Dumped", "Failed", "Aborted"].into_iter().find_map(parse_phase_str) {
                    self.terminal_phase = p;
                }
            }
            "OrbitCompleted" => {
                rm.orbit_count = rm.orbit_count.saturating_add(1);
                if let Some(p) = payload { update_particle(&mut self.particles, p); }
            }
            "CollimatorCompleted" => rm.collimator_count = rm.collimator_count.saturating_add(1),
            "DetectorCompleted" => rm.detector_count = rm.detector_count.saturating_add(1),
            "ParticleFissioned" => {
                if let Some(id) = payload.and_then(|p| get_str(p, &["parent_id", "particle_id", "id"])) {
                    self.particles.entry(id.to_owned()).or_default().fissioned = true;
                }
            }
            "ParticleUpdated" | "ParticleCompleted" | "ParticleScored" => {
                if let Some(p) = payload { update_particle(&mut self.particles, p); }
            }
            "S3HomeostatWave" => {
                self.s3.waves_observed = self.s3.waves_observed.saturating_add(1);
                if let Some(p) = payload {
                    if let Some(v) = get_usize(p, &["permits", "max_permits", "concurrency_permits", "worker_permits"]) {
                        update_bounds(&mut self.s3.min_permits, &mut self.s3.max_permits, v);
                    }
                    if let Some(v) = get_usize(p, &["diff_cap", "max_diff_cap", "diff_line_cap", "max_diff_lines"]) {
                        update_bounds(&mut self.s3.min_diff_cap, &mut self.s3.max_diff_cap, v);
                    }
                    if let Some(ema) = get_f32(p, &["ema_failure", "ema_failure_rate", "failure_ema"]).filter(|v| v.is_finite()) {
                        self.s3.peak_ema_failure = self.s3.peak_ema_failure.max(ema);
                    }
                }
            }
            "ContractAmended" => if let Some(p) = payload {
                let epoch = get_u32(p, &["epoch", "amendment_epoch"]).unwrap_or(0);
                self.amendments.highest_epoch = self.amendments.highest_epoch.max(epoch);
                let kind = p.get("kind").or_else(|| p.get("amendment_kind")).map_or_else(String::new, kind_string);
                let mutated_symbols = p.get("mutated_symbols").or_else(|| p.get("symbols")).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
                self.amendments.entries.push(ContractAmendmentEntry {
                    seq,
                    timestamp: ts.unwrap_or(DateTime::UNIX_EPOCH),
                    bunch_id: parse_uuid(p, &["bunch_id"]).unwrap_or_else(Uuid::nil),
                    epoch,
                    kind,
                    mutated_symbols,
                    summary: get_str(p, &["summary", "rationale", "reason"]).unwrap_or("").to_owned(),
                });
            },
            "CerebroActivity" => {
                self.cerebro.total_ops = self.cerebro.total_ops.saturating_add(1);
                let op = payload.and_then(|p| get_str(p, &["operation", "op", "action", "kind"])).unwrap_or("").to_ascii_lowercase();
                let slot = if op.contains("mint") || op.contains("store_skill") || op.contains("skill") {
                    &mut self.cerebro.skill_mints
                } else if op.contains("recall") {
                    &mut self.cerebro.recalls
                } else if op.contains("remember") || op.contains("store") {
                    &mut self.cerebro.remembers
                } else {
                    &mut self.cerebro.other_ops
                };
                *slot = slot.saturating_add(1);
            }
            _ => {}
        }
    }
}

fn summarize_particles(particles: &BTreeMap<String, ParticleRec>) -> ParticleSummary {
    let mut out = ParticleSummary::default();
    let (mut sum, mut min_c) = (0.0_f64, None::<f32>);
    for rec in particles.values() {
        if rec.fissioned {
            out.fissioned_parent_count = out.fissioned_parent_count.saturating_add(1);
            continue;
        }
        out.active_particle_count = out.active_particle_count.saturating_add(1);
        out.total_active_loc = out.total_active_loc.saturating_add(rec.loc);
        sum += f64::from(rec.composite);
        min_c = Some(min_c.map_or(rec.composite, |cur| cur.min(rec.composite)));
    }
    if out.active_particle_count > 0 {
        out.min_active_composite = min_c.unwrap_or(0.0);
        out.mean_active_composite = (sum / out.active_particle_count as f64) as f32;
    }
    out
}

fn update_particle(particles: &mut BTreeMap<String, ParticleRec>, map: &Map<String, Value>) {
    let Some(id) = get_str(map, &["particle_id", "id", "name", "module"]) else { return };
    let entry = particles.entry(id.to_owned()).or_default();
    if let Some(f) = ["fissioned", "is_fissioned"].iter().find_map(|k| map.get(*k).and_then(Value::as_bool)) {
        entry.fissioned |= f;
    }
    if let Some(c) = get_f32(map, &["composite", "composite_energy", "energy", "score"]).filter(|v| v.is_finite()) {
        entry.composite = c;
    }
    if let Some(loc) = get_usize(map, &["loc", "line_count", "lines", "total_loc"]) {
        entry.loc = loc;
    }
}

fn unwrap_event(value: &Value) -> (&str, Option<&Map<String, Value>>) {
    match value {
        Value::String(name) => (name.as_str(), None),
        Value::Object(map) => map.iter().next().map_or(("", None), |(k, v)| (k.as_str(), v.as_object())),
        _ => ("", None),
    }
}

fn update_bounds(min_s: &mut Option<usize>, max_s: &mut Option<usize>, v: usize) {
    *min_s = Some(min_s.map_or(v, |c| c.min(v)));
    *max_s = Some(max_s.map_or(v, |c| c.max(v)));
}

fn fmt_opt(v: Option<usize>) -> String { v.map_or_else(|| "n/a".to_owned(), |n| n.to_string()) }
fn get_str<'a>(m: &'a Map<String, Value>, ks: &[&str]) -> Option<&'a str> { ks.iter().find_map(|k| m.get(*k).and_then(Value::as_str)) }
fn get_u64(m: &Map<String, Value>, ks: &[&str]) -> Option<u64> { ks.iter().find_map(|k| m.get(*k).and_then(Value::as_u64)) }
fn get_u32(m: &Map<String, Value>, ks: &[&str]) -> Option<u32> { get_u64(m, ks).and_then(|v| u32::try_from(v).ok()) }
fn get_usize(m: &Map<String, Value>, ks: &[&str]) -> Option<usize> { get_u64(m, ks).and_then(|v| usize::try_from(v).ok()) }
fn get_f32(m: &Map<String, Value>, ks: &[&str]) -> Option<f32> { ks.iter().find_map(|k| m.get(*k).and_then(Value::as_f64).map(|v| v as f32)) }
fn parse_uuid(m: &Map<String, Value>, ks: &[&str]) -> Option<Uuid> { get_str(m, ks).and_then(|s| Uuid::parse_str(s).ok()) }
fn parse_phase_str(s: &str) -> Option<HudRunPhase> { serde_json::from_value(Value::String(s.to_owned())).ok() }

fn default_phase() -> HudRunPhase {
    [
        "Idle",
        "idle",
        "Initializing",
        "initializing",
        "Pending",
        "pending",
        "Waiting",
        "waiting",
        "Ready",
        "ready",
        "NotStarted",
        "not_started",
        "Starting",
        "starting",
        "Running",
        "running",
        "Active",
        "active",
        "InProgress",
        "in_progress",
        "Queued",
        "queued",
        "Created",
        "created",
        "Injecting",
        "injecting",
        "Injected",
        "injected",
        "Orbiting",
        "orbiting",
        "Unknown",
        "unknown",
        "Stopped",
        "stopped",
        "Dumped",
        "dumped",
        "Failed",
        "failed",
        "Aborted",
        "aborted",
        "Error",
        "error",
    ]
    .into_iter()
    .find_map(parse_phase_str)
    .unwrap_or(HudRunPhase::Extracted)
}

fn parse_ring(value: &Value) -> Option<RingKind> {
    serde_json::from_value(value.clone()).ok().or_else(|| match value.as_str()?.to_ascii_lowercase().as_str() {
        "linac" => Some(RingKind::Linac),
        "ps" => Some(RingKind::Ps),
        "sps" => Some(RingKind::Sps),
        "lhc" => Some(RingKind::Lhc),
        _ => None,
    })
}

fn infer_ring(variant: &str) -> Option<RingKind> {
    let l = variant.to_ascii_lowercase();
    [("linac", RingKind::Linac), ("lhc", RingKind::Lhc), ("sps", RingKind::Sps), ("ps", RingKind::Ps)]
        .into_iter()
        .find_map(|(p, r)| l.starts_with(p).then_some(r))
}

fn kind_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Object(m) if m.len() == 1 => m.keys().next().cloned().unwrap_or_default(),
        other => other.to_string(),
    }
}
