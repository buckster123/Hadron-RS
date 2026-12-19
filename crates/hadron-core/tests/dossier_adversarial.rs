use chrono::{DateTime, Utc};
use hadron_core::{
    CerebroOpsSummary, ContractAmendmentEntry, ContractAmendmentSummary, HudRunPhase,
    ParticleSummary, RingBreakdown, RingKind, RingMetrics, RunDossier, S3HomeostatSummary,
    build_run_dossier,
};
use proptest::prelude::*;
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

fn utc_at(secs: u64) -> DateTime<Utc> {
    DateTime::<Utc>::from(UNIX_EPOCH + Duration::from_secs(secs))
}

fn assert_f32_zero_pos(value: f32, label: &str) {
    assert!(value.is_finite(), "{label} must be finite, got {value}");
    assert!(
        value.abs() <= f32::EPSILON && value.is_sign_positive(),
        "{label} must be +0.0, got {value}"
    );
}

fn assert_f32_close(lhs: f32, rhs: f32, label: &str) {
    assert!(lhs.is_finite() && rhs.is_finite(), "{label} must be finite");
    assert!((lhs - rhs).abs() <= 1e-5, "{label}: {lhs} != {rhs}");
}

fn assert_dossier_approx_eq(lhs: &RunDossier, rhs: &RunDossier) {
    assert_eq!(lhs.run_id, rhs.run_id);
    assert_eq!(lhs.task, rhs.task);
    assert_eq!(lhs.terminal_phase, rhs.terminal_phase);
    assert_eq!(lhs.final_ring, rhs.final_ring);
    assert_eq!(lhs.extracted, rhs.extracted);
    assert_eq!(lhs.total_orbits, rhs.total_orbits);
    assert_eq!(lhs.total_tokens, rhs.total_tokens);
    assert_eq!(lhs.elapsed_ms, rhs.elapsed_ms);
    assert_eq!(lhs.event_count, rhs.event_count);
    assert_eq!(lhs.rings, rhs.rings);
    assert_eq!(
        lhs.particles.active_particle_count,
        rhs.particles.active_particle_count
    );
    assert_eq!(
        lhs.particles.fissioned_parent_count,
        rhs.particles.fissioned_parent_count
    );
    assert_f32_close(
        lhs.particles.min_active_composite,
        rhs.particles.min_active_composite,
        "min_active_composite",
    );
    assert_f32_close(
        lhs.particles.mean_active_composite,
        rhs.particles.mean_active_composite,
        "mean_active_composite",
    );
    assert_eq!(
        lhs.particles.total_active_loc,
        rhs.particles.total_active_loc
    );
    assert_eq!(
        lhs.s3_homeostat.waves_observed,
        rhs.s3_homeostat.waves_observed
    );
    assert_eq!(lhs.s3_homeostat.min_permits, rhs.s3_homeostat.min_permits);
    assert_eq!(lhs.s3_homeostat.max_permits, rhs.s3_homeostat.max_permits);
    assert_eq!(lhs.s3_homeostat.min_diff_cap, rhs.s3_homeostat.min_diff_cap);
    assert_eq!(lhs.s3_homeostat.max_diff_cap, rhs.s3_homeostat.max_diff_cap);
    assert_f32_close(
        lhs.s3_homeostat.peak_ema_failure,
        rhs.s3_homeostat.peak_ema_failure,
        "peak_ema_failure",
    );
    assert_eq!(lhs.amendments, rhs.amendments);
    assert_eq!(lhs.cerebro, rhs.cerebro);
}

fn sample_dossier() -> RunDossier {
    let run_id = Uuid::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888);
    let bunch_id = Uuid::from_u128(0xaaaa_bbbb_cccc_dddd_eeee_ffff_0000_1111);
    RunDossier {
        run_id: Some(run_id),
        task: "dossier-flight-analytics-check".to_string(),
        terminal_phase: HudRunPhase::Extracted,
        final_ring: RingKind::Lhc,
        extracted: true,
        total_orbits: 17,
        total_tokens: 941,
        elapsed_ms: 823,
        event_count: 64,
        rings: RingBreakdown {
            linac: RingMetrics {
                event_count: 11,
                orbit_count: 1,
                collimator_count: 2,
                detector_count: 1,
            },
            ps: RingMetrics {
                event_count: 14,
                orbit_count: 3,
                collimator_count: 4,
                detector_count: 2,
            },
            sps: RingMetrics {
                event_count: 18,
                orbit_count: 6,
                collimator_count: 5,
                detector_count: 3,
            },
            lhc: RingMetrics {
                event_count: 21,
                orbit_count: 7,
                collimator_count: 6,
                detector_count: 4,
            },
        },
        particles: ParticleSummary {
            active_particle_count: 3,
            fissioned_parent_count: 2,
            min_active_composite: 0.42,
            mean_active_composite: 0.77,
            total_active_loc: 419,
        },
        s3_homeostat: S3HomeostatSummary {
            waves_observed: 5,
            min_permits: Some(2),
            max_permits: Some(9),
            min_diff_cap: Some(3),
            max_diff_cap: Some(12),
            peak_ema_failure: 0.65,
        },
        amendments: ContractAmendmentSummary {
            amendment_count: 2,
            highest_epoch: 4,
            entries: vec![
                ContractAmendmentEntry {
                    seq: 19,
                    timestamp: utc_at(1_700_000_010),
                    bunch_id,
                    epoch: 2,
                    kind: "Additive".to_string(),
                    mutated_symbols: vec!["AlphaWidget".to_string()],
                    summary: "first-amendment-sentinel".to_string(),
                },
                ContractAmendmentEntry {
                    seq: 47,
                    timestamp: utc_at(1_700_000_050),
                    bunch_id,
                    epoch: 4,
                    kind: "SignatureChange".to_string(),
                    mutated_symbols: vec!["BetaReducer".to_string(), "GammaHook".to_string()],
                    summary: "second-amendment-sentinel".to_string(),
                },
            ],
        },
        cerebro: CerebroOpsSummary {
            skill_mints: 8,
            recalls: 13,
            remembers: 6,
            other_ops: 2,
            total_ops: 29,
        },
    }
}

#[test]
fn empty_slice_invariants_and_convenience_parity() {
    let from_method = RunDossier::from_envelopes(&[]);
    let from_fn = build_run_dossier(&[]);

    assert_eq!(from_method, from_fn);
    assert!(from_method.run_id.is_none());
    assert!(from_method.task.is_empty());
    assert_ne!(from_method.terminal_phase, HudRunPhase::Extracted);
    assert!(!from_method.extracted);
    assert_eq!(from_method.total_orbits, 0);
    assert_eq!(from_method.total_tokens, 0);
    assert_eq!(from_method.elapsed_ms, 0);
    assert_eq!(from_method.event_count, 0);
    assert_eq!(from_method.rings, RingBreakdown::default());
    assert_eq!(from_method.particles, ParticleSummary::default());
    assert_f32_zero_pos(
        from_method.particles.min_active_composite,
        "min_active_composite",
    );
    assert_f32_zero_pos(
        from_method.particles.mean_active_composite,
        "mean_active_composite",
    );
    assert_eq!(from_method.s3_homeostat, S3HomeostatSummary::default());
    assert_f32_zero_pos(
        from_method.s3_homeostat.peak_ema_failure,
        "peak_ema_failure",
    );
    assert_eq!(from_method.amendments, ContractAmendmentSummary::default());
    assert_eq!(from_method.cerebro, CerebroOpsSummary::default());

    let md = from_method.to_markdown();
    assert!(!md.trim().is_empty());
    assert_eq!(md, from_fn.to_markdown());

    let json = from_method.to_json().expect("empty dossier json");
    assert_eq!(json, from_fn.to_json().expect("empty dossier fn json"));
    let parsed: RunDossier = serde_json::from_str(&json).expect("parse empty dossier");
    assert_eq!(parsed, from_method);
}

#[test]
fn ring_breakdown_get_and_get_mut_isolate_each_ring() {
    let mut rings = RingBreakdown::default();
    let specs = [
        (RingKind::Linac, 10_u64, 1_u32, 2_u64, 3_u64),
        (RingKind::Ps, 20, 4, 5, 6),
        (RingKind::Sps, 30, 7, 8, 9),
        (RingKind::Lhc, 40, 10, 11, 12),
    ];
    for (ring, events, orbits, col, det) in specs {
        let m = rings.get_mut(ring);
        m.event_count = events;
        m.orbit_count = orbits;
        m.collimator_count = col;
        m.detector_count = det;
    }
    assert_eq!(rings.get(RingKind::Linac), &rings.linac);
    assert_eq!(rings.get(RingKind::Ps), &rings.ps);
    assert_eq!(rings.get(RingKind::Sps), &rings.sps);
    assert_eq!(rings.get(RingKind::Lhc), &rings.lhc);
    for (ring, event_count, orbit_count, collimator_count, detector_count) in specs {
        assert_eq!(
            rings.get(ring),
            &RingMetrics {
                event_count,
                orbit_count,
                collimator_count,
                detector_count
            }
        );
    }
}

#[test]
fn dossier_json_schema_pretty_print_and_roundtrip() {
    let dossier = sample_dossier();
    let json = dossier.to_json().expect("serialize dossier");
    assert_eq!(
        json,
        serde_json::to_string_pretty(&dossier).expect("pretty json")
    );
    assert!(json.contains('\n'), "to_json must emit pretty-printed JSON");

    let value: serde_json::Value = serde_json::from_str(&json).expect("valid json value");
    let obj = value.as_object().expect("top-level json object");
    for key in [
        "run_id",
        "task",
        "terminal_phase",
        "final_ring",
        "extracted",
        "total_orbits",
        "total_tokens",
        "elapsed_ms",
        "event_count",
        "rings",
        "particles",
        "s3_homeostat",
        "amendments",
        "cerebro",
    ] {
        assert!(obj.contains_key(key), "missing required JSON key: {key}");
    }

    let roundtripped: RunDossier = serde_json::from_str(&json).expect("roundtrip dossier");
    assert_dossier_approx_eq(&dossier, &roundtripped);
}

#[test]
fn dossier_markdown_covers_sections_and_preserves_amendment_order() {
    let dossier = sample_dossier();
    let md = dossier.to_markdown();
    assert_eq!(
        md,
        dossier.to_markdown(),
        "to_markdown must be deterministic"
    );
    assert!(!md.trim().is_empty());

    let lower = md.to_lowercase();
    for ring_label in ["linac", "ps", "sps", "lhc"] {
        assert!(
            lower.contains(ring_label),
            "markdown missing ring {ring_label}"
        );
    }
    let run_id_str = dossier.run_id.expect("run_id").to_string();
    for sentinel in [
        run_id_str.as_str(),
        "dossier-flight-analytics-check",
        "941",
        "823",
        "419",
        "AlphaWidget",
        "BetaReducer",
        "GammaHook",
        "Additive",
        "SignatureChange",
        "first-amendment-sentinel",
        "second-amendment-sentinel",
    ] {
        assert!(
            md.contains(sentinel),
            "markdown missing sentinel {sentinel}"
        );
    }
    let pos_first = md
        .find("first-amendment-sentinel")
        .expect("first amendment");
    let pos_second = md
        .find("second-amendment-sentinel")
        .expect("second amendment");
    assert!(
        pos_first < pos_second,
        "amendments must render in stream order"
    );

    let mut non_extracted = dossier;
    non_extracted.terminal_phase = RunDossier::from_envelopes(&[]).terminal_phase;
    non_extracted.extracted = false;
    assert_ne!(md, non_extracted.to_markdown());
}

#[test]
fn dossier_markdown_and_json_handle_extreme_and_special_inputs() {
    let empty_phase = RunDossier::from_envelopes(&[]).terminal_phase;
    let fission_only = RunDossier {
        run_id: None,
        task: String::new(),
        terminal_phase: empty_phase,
        final_ring: RingKind::Linac,
        extracted: false,
        total_orbits: 0,
        total_tokens: 0,
        elapsed_ms: 0,
        event_count: 1,
        rings: RingBreakdown::default(),
        particles: ParticleSummary {
            active_particle_count: 0,
            fissioned_parent_count: 5,
            min_active_composite: 0.0,
            mean_active_composite: 0.0,
            total_active_loc: 0,
        },
        s3_homeostat: S3HomeostatSummary::default(),
        amendments: ContractAmendmentSummary::default(),
        cerebro: CerebroOpsSummary::default(),
    };
    assert!(!fission_only.to_markdown().trim().is_empty());
    assert_eq!(fission_only.to_markdown(), fission_only.to_markdown());
    assert!(fission_only.to_json().is_ok());

    let extreme = RunDossier {
        run_id: Some(Uuid::nil()),
        task: "unicode-\u{03bb} | `tick` *bold* \nline2".to_string(),
        terminal_phase: empty_phase,
        final_ring: RingKind::Sps,
        extracted: false,
        total_orbits: u32::MAX,
        total_tokens: u64::MAX,
        elapsed_ms: u64::MAX,
        event_count: usize::MAX,
        rings: RingBreakdown::default(),
        particles: ParticleSummary {
            active_particle_count: 1,
            fissioned_parent_count: 0,
            min_active_composite: 1.0,
            mean_active_composite: 1.0,
            total_active_loc: usize::MAX,
        },
        s3_homeostat: S3HomeostatSummary {
            waves_observed: u32::MAX,
            min_permits: Some(0),
            max_permits: Some(usize::MAX),
            min_diff_cap: Some(0),
            max_diff_cap: Some(usize::MAX),
            peak_ema_failure: 1.0,
        },
        amendments: ContractAmendmentSummary {
            amendment_count: 1,
            highest_epoch: u32::MAX,
            entries: vec![ContractAmendmentEntry {
                seq: u64::MAX,
                timestamp: utc_at(1_700_000_000),
                bunch_id: Uuid::nil(),
                epoch: u32::MAX,
                kind: "Pipe|Kind".to_string(),
                mutated_symbols: vec!["Sym`1".to_string()],
                summary: "edge|summary\nline".to_string(),
            }],
        },
        cerebro: CerebroOpsSummary {
            skill_mints: u64::MAX,
            recalls: u64::MAX,
            remembers: u64::MAX,
            other_ops: u64::MAX,
            total_ops: u64::MAX,
        },
    };
    let extreme_json = extreme.to_json().expect("extreme json");
    let extreme_rt: RunDossier = serde_json::from_str(&extreme_json).expect("extreme roundtrip");
    assert_dossier_approx_eq(&extreme, &extreme_rt);
    assert_eq!(extreme.to_markdown(), extreme.to_markdown());
}

fn arb_ring_kind() -> impl Strategy<Value = RingKind> {
    prop_oneof![
        Just(RingKind::Linac),
        Just(RingKind::Ps),
        Just(RingKind::Sps),
        Just(RingKind::Lhc)
    ]
}

fn arb_ring_metrics() -> impl Strategy<Value = RingMetrics> {
    (0u64..10_000, 0u32..500, 0u64..500, 0u64..500).prop_map(
        |(event_count, orbit_count, collimator_count, detector_count)| RingMetrics {
            event_count,
            orbit_count,
            collimator_count,
            detector_count,
        },
    )
}

fn arb_ident() -> impl Strategy<Value = String> {
    "[A-Za-z][A-Za-z0-9]{1,14}"
}

proptest! {
    #[test]
    fn prop_ring_breakdown_bijection_and_isolation(
        m0 in arb_ring_metrics(),
        m1 in arb_ring_metrics(),
        m2 in arb_ring_metrics(),
        m3 in arb_ring_metrics(),
        target in arb_ring_kind(),
        replacement in arb_ring_metrics(),
    ) {
        let mut rings = RingBreakdown { linac: m0, ps: m1, sps: m2, lhc: m3 };
        let snapshot = rings.clone();
        *rings.get_mut(target) = replacement.clone();
        for ring in [RingKind::Linac, RingKind::Ps, RingKind::Sps, RingKind::Lhc] {
            let expected = if ring == target { &replacement } else { snapshot.get(ring) };
            prop_assert_eq!(rings.get(ring), expected);
        }
        let json = serde_json::to_string(&rings).expect("rings json");
        let parsed: RingBreakdown = serde_json::from_str(&json).expect("rings roundtrip");
        prop_assert_eq!(parsed, rings);
    }

    #[test]
    fn prop_dossier_json_roundtrip_and_markdown_order(
        task in arb_ident(),
        final_ring in arb_ring_kind(),
        extracted in any::<bool>(),
        orbits in 0u32..200,
        tokens in 0u64..50_000,
        elapsed_ms in 0u64..100_000,
        min_comp in 0u16..=100,
        mean_delta in 0u16..=100,
        ema_pct in 0u16..=100,
        permits_lo in 0usize..16,
        permits_span in 0usize..16,
        amendment_tags in prop::collection::vec(arb_ident(), 0..4),
        mints in 0u64..50,
        recalls in 0u64..50,
        remembers in 0u64..50,
    ) {
        let entries: Vec<ContractAmendmentEntry> = amendment_tags
            .iter()
            .enumerate()
            .map(|(i, tag)| ContractAmendmentEntry {
                seq: i as u64 + 1,
                timestamp: utc_at(1_700_000_000 + i as u64 * 10),
                bunch_id: Uuid::from_u128(i as u128 + 1),
                epoch: i as u32 + 1,
                kind: "Additive".to_string(),
                mutated_symbols: vec![format!("Sym{i}_{tag}")],
                summary: format!("AMEND_{i}_{tag}"),
            })
            .collect();
        let terminal_phase = if extracted {
            HudRunPhase::Extracted
        } else {
            RunDossier::from_envelopes(&[]).terminal_phase
        };
        let dossier = RunDossier {
            run_id: Some(Uuid::from_u128(99)),
            task: task.clone(),
            terminal_phase,
            final_ring,
            extracted,
            total_orbits: orbits,
            total_tokens: tokens,
            elapsed_ms,
            event_count: entries.len() + 1,
            rings: RingBreakdown::default(),
            particles: ParticleSummary {
                active_particle_count: usize::from(min_comp > 0),
                fissioned_parent_count: 1,
                min_active_composite: if min_comp > 0 { f32::from(min_comp) / 100.0 } else { 0.0 },
                mean_active_composite: if min_comp > 0 { f32::from((min_comp + mean_delta).min(100)) / 100.0 } else { 0.0 },
                total_active_loc: usize::from(min_comp) * 3,
            },
            s3_homeostat: S3HomeostatSummary {
                waves_observed: 1,
                min_permits: Some(permits_lo),
                max_permits: Some(permits_lo + permits_span),
                min_diff_cap: Some(1),
                max_diff_cap: Some(4),
                peak_ema_failure: f32::from(ema_pct) / 100.0,
            },
            amendments: ContractAmendmentSummary {
                amendment_count: entries.len(),
                highest_epoch: entries.len() as u32,
                entries: entries.clone(),
            },
            cerebro: CerebroOpsSummary {
                skill_mints: mints,
                recalls,
                remembers,
                other_ops: 0,
                total_ops: mints + recalls + remembers,
            },
        };

        let json = dossier.to_json().expect("prop dossier json");
        let parsed: RunDossier = serde_json::from_str(&json).expect("prop dossier roundtrip");
        assert_dossier_approx_eq(&dossier, &parsed);

        let md = dossier.to_markdown();
        prop_assert!(!md.trim().is_empty());
        prop_assert_eq!(&md, &dossier.to_markdown());
        prop_assert!(md.contains(&task));
        let mut last_pos = 0usize;
        for entry in &entries {
            let pos = md.find(&entry.summary).expect("amendment summary in markdown");
            prop_assert!(pos >= last_pos, "amendment summaries out of order");
            last_pos = pos + entry.summary.len();
            for sym in &entry.mutated_symbols {
                prop_assert!(md.contains(sym), "missing mutated symbol {sym}");
            }
        }
    }
}

#[test]
fn folds_multi_ring_fission_s3_s4_and_cerebro_envelopes_end_to_end() {
    use hadron_core::{
        EnergyVector, FlightRecordEnvelope, HadronEvent, HudParticleFinal, MorphogenState, Polarity,
    };
    use std::path::PathBuf;

    let run_id = Uuid::new_v4();
    let bunch_id = Uuid::new_v4();
    let parent_id = Uuid::new_v4();
    let child_a = Uuid::new_v4();
    let child_b = Uuid::new_v4();

    let e_green = EnergyVector {
        kinetic: 1.0,
        focus: 1.0,
        luminosity: 1.0,
        coherence: 0.95,
    };
    let envs = vec![
        FlightRecordEnvelope {
            seq: 1,
            timestamp: utc_at(1_700_000_000),
            run_id,
            event: HadronEvent::RunStarted {
                run_id,
                task: "self-hosted-dossier-stream".into(),
                target_ring: RingKind::Lhc,
                workspace_path: None,
                reaction: None,
            },
        },
        FlightRecordEnvelope {
            seq: 2,
            timestamp: utc_at(1_700_000_002),
            run_id,
            event: HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: parent_id,
                module_name: "telemetry".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/telemetry.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: Some((480, 480)),
            },
        },
        FlightRecordEnvelope {
            seq: 3,
            timestamp: utc_at(1_700_000_005),
            run_id,
            event: HadronEvent::OrbitCompleted {
                run_id,
                bunch_id,
                particle_id: parent_id,
                module_name: "telemetry".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                orbit: 1,
                energy: EnergyVector {
                    kinetic: 0.2,
                    focus: 0.5,
                    luminosity: 0.0,
                    coherence: 0.0,
                },
                composite: 0.15,
                morphogens: MorphogenState::default(),
            },
        },
        FlightRecordEnvelope {
            seq: 4,
            timestamp: utc_at(1_700_000_006),
            run_id,
            event: HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: child_a,
                module_name: "telemetry::ring".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/telemetry/ring.rs")],
                initial_energy: Some(e_green),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((140, 140)),
            },
        },
        FlightRecordEnvelope {
            seq: 5,
            timestamp: utc_at(1_700_000_006),
            run_id,
            event: HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: child_b,
                module_name: "telemetry::metrics".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/telemetry/metrics.rs")],
                initial_energy: Some(e_green),
                initial_morphogens: Some(MorphogenState::default()),
                initial_loc: Some((160, 160)),
            },
        },
        FlightRecordEnvelope {
            seq: 6,
            timestamp: utc_at(1_700_000_007),
            run_id,
            event: HadronEvent::ParticleFission {
                run_id,
                parent_id,
                children: vec![child_a, child_b],
                mass: 0.91,
                unlocked_subtree: Some("Stage-2".into()),
                max_file_loc: 480,
            },
        },
        FlightRecordEnvelope {
            seq: 7,
            timestamp: utc_at(1_700_000_010),
            run_id,
            event: HadronEvent::S3HomeostatWave {
                run_id,
                ring: RingKind::Ps,
                wave: 1,
                u_output: 0.3,
                ema_failure: 0.25,
                active_permits: 2,
                diff_line_cap: 90,
                consecutive_green_waves: 0,
            },
        },
        FlightRecordEnvelope {
            seq: 8,
            timestamp: utc_at(1_700_000_012),
            run_id,
            event: HadronEvent::S3HomeostatWave {
                run_id,
                ring: RingKind::Ps,
                wave: 2,
                u_output: -0.1,
                ema_failure: 0.12,
                active_permits: 4,
                diff_line_cap: 150,
                consecutive_green_waves: 1,
            },
        },
        FlightRecordEnvelope {
            seq: 9,
            timestamp: utc_at(1_700_000_015),
            run_id,
            event: HadronEvent::RingTransition {
                run_id,
                bunch_id,
                from: RingKind::Ps,
                to: RingKind::Sps,
            },
        },
        FlightRecordEnvelope {
            seq: 10,
            timestamp: utc_at(1_700_000_018),
            run_id,
            event: HadronEvent::ContractAmended {
                run_id,
                bunch_id,
                epoch: 2,
                kind: "amend_signatures".into(),
                mutated_symbols: vec!["TelemetrySink".into()],
                summary: "Widen TelemetrySink::flush return".into(),
            },
        },
        FlightRecordEnvelope {
            seq: 11,
            timestamp: utc_at(1_700_000_020),
            run_id,
            event: HadronEvent::CerebroActivity {
                run_id,
                op: "store_skill".into(),
                scope_label: "shared".into(),
                count: 1,
                has_champion: true,
                detail: "Minted skill".into(),
            },
        },
        FlightRecordEnvelope {
            seq: 12,
            timestamp: utc_at(1_700_000_022),
            run_id,
            event: HadronEvent::RingTransition {
                run_id,
                bunch_id,
                from: RingKind::Sps,
                to: RingKind::Lhc,
            },
        },
        FlightRecordEnvelope {
            seq: 13,
            timestamp: utc_at(1_700_000_025),
            run_id,
            event: HadronEvent::RunCompleted {
                run_id,
                extracted: true,
                branch_or_patch: Some("hadron/test".into()),
                total_orbits: 5,
                total_tokens: 123_456,
                final_energy: Some(e_green),
                final_particles: vec![
                    HudParticleFinal {
                        particle_id: child_a,
                        energy: e_green,
                        composite: 0.98,
                        morphogens: MorphogenState::default(),
                        max_file_loc: 140,
                        loc: 140,
                    },
                    HudParticleFinal {
                        particle_id: child_b,
                        energy: e_green,
                        composite: 0.96,
                        morphogens: MorphogenState::default(),
                        max_file_loc: 160,
                        loc: 160,
                    },
                ],
            },
        },
    ];

    let dossier = build_run_dossier(&envs);
    assert_eq!(dossier.run_id, Some(run_id));
    assert_eq!(dossier.terminal_phase, HudRunPhase::Extracted);
    assert!(dossier.extracted);
    assert_eq!(dossier.final_ring, RingKind::Lhc);
    assert_eq!(dossier.elapsed_ms, 25_000);
    assert_eq!(dossier.total_orbits, 5);
    assert_eq!(dossier.total_tokens, 123_456);

    // Fissioned parent (480 LOC, composite 0.15) MUST be excluded from active LOC & composite!
    assert_eq!(dossier.particles.fissioned_parent_count, 1);
    assert_eq!(dossier.particles.active_particle_count, 2);
    assert_eq!(dossier.particles.total_active_loc, 300);
    assert_f32_close(dossier.particles.min_active_composite, 0.96, "min_active");
    assert_f32_close(dossier.particles.mean_active_composite, 0.97, "mean_active");

    assert_eq!(dossier.s3_homeostat.waves_observed, 2);
    assert_eq!(dossier.s3_homeostat.min_permits, Some(2));
    assert_eq!(dossier.s3_homeostat.max_permits, Some(4));
    assert_eq!(dossier.s3_homeostat.min_diff_cap, Some(90));
    assert_eq!(dossier.s3_homeostat.max_diff_cap, Some(150));
    assert_f32_close(dossier.s3_homeostat.peak_ema_failure, 0.25, "peak_ema");

    assert_eq!(dossier.amendments.amendment_count, 1);
    assert_eq!(dossier.amendments.highest_epoch, 2);
    assert_eq!(dossier.cerebro.skill_mints, 1);
}
