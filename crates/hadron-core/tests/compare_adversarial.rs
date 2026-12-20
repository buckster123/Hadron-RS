use hadron_core::compare::{
    ElementCrossSectionDelta, RingComparisonBreakdown, RingMetricsDelta, RunComparison,
    compare_run_dossiers,
};
use hadron_core::{RingKind, RunDossier};
use proptest::prelude::*;
use serde_json::Value;
use uuid::Uuid;

const HDR_TITLE: &str = "# Hadron-RS Run Comparison";
const HDR_META: &str = "## Run Metadata & Deltas";
const HDR_RINGS: &str = "## Ring Telemetry Deltas";
const HDR_XS: &str = "## Nucleosynthesis Cross-Section Shifts";
const EMPTY_XS_NOTICE: &str = "_No elemental RF impulses recorded._";

fn ring_delta(
    ring: RingKind,
    events: (u64, u64),
    orbits: (u32, u32),
    collimators: (u64, u64),
    detectors: (u64, u64),
) -> RingMetricsDelta {
    let (b_ev, c_ev) = events;
    let (b_orb, c_orb) = orbits;
    let (b_col, c_col) = collimators;
    let (b_det, c_det) = detectors;
    RingMetricsDelta {
        ring,
        baseline_event_count: b_ev,
        candidate_event_count: c_ev,
        event_count_delta: i128::from(c_ev) - i128::from(b_ev),
        baseline_orbit_count: b_orb,
        candidate_orbit_count: c_orb,
        orbit_count_delta: i64::from(c_orb) - i64::from(b_orb),
        baseline_collimator_count: b_col,
        candidate_collimator_count: c_col,
        collimator_count_delta: i128::from(c_col) - i128::from(b_col),
        baseline_detector_count: b_det,
        candidate_detector_count: c_det,
        detector_count_delta: i128::from(c_det) - i128::from(b_det),
    }
}

fn sample_rings() -> RingComparisonBreakdown {
    RingComparisonBreakdown {
        linac: ring_delta(RingKind::Linac, (10, 14), (1, 2), (3, 2), (4, 6)),
        ps: ring_delta(RingKind::Ps, (20, 15), (4, 3), (5, 5), (6, 4)),
        sps: ring_delta(RingKind::Sps, (30, 42), (6, 9), (7, 11), (8, 12)),
        lhc: ring_delta(RingKind::Lhc, (40, 40), (2, 1), (0, 3), (9, 0)),
    }
}

fn sample_comparison() -> RunComparison {
    RunComparison {
        baseline_run_id: Some(Uuid::from_bytes([0x11; 16])),
        candidate_run_id: Some(Uuid::from_bytes([0x22; 16])),
        baseline_reaction: Some("alpha_baseline".to_string()),
        candidate_reaction: Some("beta_candidate".to_string()),
        baseline_extracted: false,
        candidate_extracted: true,
        baseline_orbits: 13,
        candidate_orbits: 15,
        orbit_delta: 2,
        baseline_tokens: 1_000,
        candidate_tokens: 750,
        token_delta: -250,
        token_pct_change: Some(-25.0),
        baseline_elapsed_ms: 4_200,
        candidate_elapsed_ms: 3_150,
        elapsed_ms_delta: -1_050,
        baseline_coulomb_ignitions: 5,
        candidate_coulomb_ignitions: 9,
        coulomb_ignition_delta: 4,
        baseline_mean_active_composite: 0.625,
        candidate_mean_active_composite: 0.875,
        mean_active_composite_delta: 0.25,
        rings: sample_rings(),
        cross_sections: Vec::new(),
    }
}

fn find_token_ci(haystack: &str, needle: &str) -> Option<usize> {
    let lower = haystack.to_ascii_lowercase();
    let target = needle.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(rel) = lower[start..].find(&target) {
        let idx = start + rel;
        let end = idx + target.len();
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return Some(idx);
        }
        start = idx + 1;
    }
    None
}

fn assert_markdown_sections_and_order(md: &str) {
    let p_title = md.find(HDR_TITLE).expect("missing title heading");
    let p_meta = md.find(HDR_META).expect("missing metadata heading");
    let p_rings = md.find(HDR_RINGS).expect("missing ring telemetry heading");
    let p_xs = md.find(HDR_XS).expect("missing cross-section heading");
    assert!(p_title < p_meta && p_meta < p_rings && p_rings < p_xs);

    let ring_section = &md[p_rings..p_xs];
    let p_linac = find_token_ci(ring_section, "linac").expect("missing Linac row");
    let p_ps = find_token_ci(ring_section, "ps").expect("missing Ps row");
    let p_sps = find_token_ci(ring_section, "sps").expect("missing Sps row");
    let p_lhc = find_token_ci(ring_section, "lhc").expect("missing Lhc row");
    assert!(p_linac < p_ps && p_ps < p_sps && p_sps < p_lhc);

    let xs_section = &md[p_xs..];
    assert!(xs_section.contains(EMPTY_XS_NOTICE));
}

fn verify_comparator_fn(f: fn(&RunDossier, &RunDossier) -> RunComparison) -> Option<RunComparison> {
    let _ = f;
    None
}

fn verify_element_delta_reexport(
    x: Option<hadron_core::ElementCrossSectionDelta>,
) -> Option<ElementCrossSectionDelta> {
    x
}

fn verify_ring_types_reexport(
    b: Option<hadron_core::RingComparisonBreakdown>,
    m: Option<hadron_core::RingMetricsDelta>,
) -> (Option<RingComparisonBreakdown>, Option<RingMetricsDelta>) {
    (b, m)
}

#[test]
fn public_reexports_and_signatures_match_contract() {
    assert!(verify_comparator_fn(compare_run_dossiers).is_none());
    assert!(verify_comparator_fn(hadron_core::compare_run_dossiers).is_none());
    assert!(verify_comparator_fn(RunComparison::from_dossiers).is_none());
    assert!(verify_comparator_fn(hadron_core::RunComparison::from_dossiers).is_none());
    assert!(verify_element_delta_reexport(None).is_none());
    let (b, m) = verify_ring_types_reexport(None, None);
    assert!(b.is_none() && m.is_none());
}

#[test]
fn ring_breakdown_get_and_as_array_follow_canonical_slots() {
    // Deliberately place mismatched `.ring` tags inside each slot to verify lookup uses slot identity.
    let rings = RingComparisonBreakdown {
        linac: ring_delta(RingKind::Lhc, (0, u64::MAX), (0, u32::MAX), (1, 2), (3, 4)),
        ps: ring_delta(RingKind::Sps, (u64::MAX, 0), (u32::MAX, 0), (5, 6), (7, 8)),
        sps: ring_delta(RingKind::Ps, (10, 20), (3, 4), (u64::MAX, 0), (9, 10)),
        lhc: ring_delta(
            RingKind::Linac,
            (30, 40),
            (5, 6),
            (0, u64::MAX),
            (u64::MAX, 0),
        ),
    };

    assert!(std::ptr::eq(rings.get(RingKind::Linac), &rings.linac));
    assert!(std::ptr::eq(rings.get(RingKind::Ps), &rings.ps));
    assert!(std::ptr::eq(rings.get(RingKind::Sps), &rings.sps));
    assert!(std::ptr::eq(rings.get(RingKind::Lhc), &rings.lhc));

    let arr = rings.as_array();
    assert!(std::ptr::eq(arr[0], &rings.linac));
    assert!(std::ptr::eq(arr[1], &rings.ps));
    assert!(std::ptr::eq(arr[2], &rings.sps));
    assert!(std::ptr::eq(arr[3], &rings.lhc));

    assert_eq!(arr[0].event_count_delta, i128::from(u64::MAX));
    assert_eq!(arr[1].event_count_delta, -i128::from(u64::MAX));
    assert_eq!(arr[0].orbit_count_delta, i64::from(u32::MAX));
    assert_eq!(arr[1].orbit_count_delta, -i64::from(u32::MAX));
}

#[test]
fn json_round_trip_matches_schema_and_extreme_signed_deltas() {
    let cmp = sample_comparison();
    let json1 = cmp.to_json().expect("to_json should succeed");
    let json2 = cmp.to_json().expect("to_json should be repeatable");
    assert_eq!(json1, json2);
    assert!(json1.contains('\n'), "expected pretty-printed JSON");
    assert_eq!(
        json1,
        serde_json::to_string_pretty(&cmp).expect("pretty json must match")
    );

    let value: Value = serde_json::from_str(&json1).expect("valid JSON object");
    let obj = value.as_object().expect("root must be object");
    for key in [
        "baseline_run_id",
        "candidate_run_id",
        "baseline_reaction",
        "candidate_reaction",
        "baseline_extracted",
        "candidate_extracted",
        "baseline_orbits",
        "candidate_orbits",
        "orbit_delta",
        "baseline_tokens",
        "candidate_tokens",
        "token_delta",
        "token_pct_change",
        "baseline_elapsed_ms",
        "candidate_elapsed_ms",
        "elapsed_ms_delta",
        "baseline_coulomb_ignitions",
        "candidate_coulomb_ignitions",
        "coulomb_ignition_delta",
        "baseline_mean_active_composite",
        "candidate_mean_active_composite",
        "mean_active_composite_delta",
        "rings",
        "cross_sections",
    ] {
        assert!(obj.contains_key(key), "missing JSON key: {key}");
    }
    assert_eq!(obj["cross_sections"].as_array().map(Vec::len), Some(0));

    let decoded: RunComparison = serde_json::from_str(&json1).expect("deserialize RunComparison");
    assert_eq!(decoded, cmp);

    let extreme = RunComparison {
        baseline_run_id: None,
        candidate_run_id: None,
        baseline_reaction: None,
        candidate_reaction: Some("pipe|quote\"slash\\unicode-\u{03b1}".to_string()),
        baseline_extracted: true,
        candidate_extracted: false,
        baseline_orbits: u32::MAX,
        candidate_orbits: 0,
        orbit_delta: -i64::from(u32::MAX),
        baseline_tokens: 0,
        candidate_tokens: u64::MAX,
        token_delta: i128::from(u64::MAX),
        token_pct_change: None,
        baseline_elapsed_ms: u64::MAX,
        candidate_elapsed_ms: 0,
        elapsed_ms_delta: -i128::from(u64::MAX),
        baseline_coulomb_ignitions: u64::MAX,
        candidate_coulomb_ignitions: 0,
        coulomb_ignition_delta: -i128::from(u64::MAX),
        baseline_mean_active_composite: -0.0,
        candidate_mean_active_composite: 1.0,
        mean_active_composite_delta: 1.0,
        rings: RingComparisonBreakdown {
            linac: ring_delta(
                RingKind::Linac,
                (u64::MAX, 0),
                (u32::MAX, 0),
                (0, u64::MAX),
                (0, 0),
            ),
            ps: ring_delta(
                RingKind::Ps,
                (0, u64::MAX),
                (0, u32::MAX),
                (u64::MAX, 0),
                (0, 0),
            ),
            sps: ring_delta(RingKind::Sps, (0, 0), (0, 0), (0, 0), (u64::MAX, 0)),
            lhc: ring_delta(RingKind::Lhc, (0, 0), (0, 0), (0, 0), (0, u64::MAX)),
        },
        cross_sections: Vec::new(),
    };
    let ext_json = extreme.to_json().expect("extreme to_json should succeed");
    assert!(ext_json.contains("\"token_pct_change\": null"));
    assert!(!ext_json.contains("NaN") && !ext_json.contains("Infinity"));
    let ext_decoded: RunComparison =
        serde_json::from_str(&ext_json).expect("extreme JSON must round-trip");
    assert_eq!(ext_decoded, extreme);
}

#[test]
fn markdown_renders_deterministically_with_metadata_and_no_nan() {
    let cmp = sample_comparison();
    let md1 = cmp.to_markdown();
    let md2 = cmp.to_markdown();
    assert_eq!(md1, md2);
    assert_markdown_sections_and_order(&md1);

    let base_prefix = &Uuid::from_bytes([0x11; 16]).to_string()[..8];
    let cand_prefix = &Uuid::from_bytes([0x22; 16]).to_string()[..8];
    assert!(md1.contains(base_prefix));
    assert!(md1.contains(cand_prefix));
    assert!(md1.contains("alpha_baseline"));
    assert!(md1.contains("beta_candidate"));
    assert!(md1.contains("-250") || md1.contains("-25"));

    let p_meta = md1.find(HDR_META).expect("meta heading");
    let p_rings = md1.find(HDR_RINGS).expect("rings heading");
    let meta_section = &md1[p_meta..p_rings];
    assert!(find_token_ci(meta_section, "nan").is_none());
    assert!(find_token_ci(meta_section, "inf").is_none());

    let mut no_pct = cmp;
    no_pct.baseline_run_id = None;
    no_pct.candidate_run_id = None;
    no_pct.baseline_reaction = None;
    no_pct.candidate_reaction = None;
    no_pct.baseline_tokens = 0;
    no_pct.candidate_tokens = u64::MAX;
    no_pct.token_delta = i128::from(u64::MAX);
    no_pct.token_pct_change = None;
    no_pct.elapsed_ms_delta = -i128::from(u64::MAX);
    no_pct.orbit_delta = -i64::from(u32::MAX);
    let md_extreme = no_pct.to_markdown();
    assert_eq!(md_extreme, no_pct.to_markdown());
    assert_markdown_sections_and_order(&md_extreme);
    let meta_ext =
        &md_extreme[md_extreme.find(HDR_META).expect("m")..md_extreme.find(HDR_RINGS).expect("r")];
    assert!(find_token_ci(meta_ext, "nan").is_none());
    assert!(find_token_ci(meta_ext, "inf").is_none());
}

fn arb_ring_delta(ring: RingKind) -> impl Strategy<Value = RingMetricsDelta> {
    (
        any::<u64>(),
        any::<u64>(),
        any::<u32>(),
        any::<u32>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
    )
        .prop_map(
            move |(b_ev, c_ev, b_orb, c_orb, b_col, c_col, b_det, c_det)| {
                ring_delta(
                    ring,
                    (b_ev, c_ev),
                    (b_orb, c_orb),
                    (b_col, c_col),
                    (b_det, c_det),
                )
            },
        )
}

fn arb_comparison() -> impl Strategy<Value = RunComparison> {
    (
        prop::option::of(any::<[u8; 16]>().prop_map(Uuid::from_bytes)),
        prop::option::of(any::<[u8; 16]>().prop_map(Uuid::from_bytes)),
        prop::option::of("[a-z0-9_-]{0,18}"),
        prop::option::of("[a-z0-9_-]{0,18}"),
        (any::<bool>(), any::<bool>(), any::<u32>(), any::<u32>()),
        (any::<u64>(), any::<u64>(), any::<u64>(), any::<u64>()),
        (
            any::<u64>(),
            any::<u64>(),
            -10.0_f32..10.0_f32,
            -10.0_f32..10.0_f32,
        ),
        (
            arb_ring_delta(RingKind::Linac),
            arb_ring_delta(RingKind::Ps),
            arb_ring_delta(RingKind::Sps),
            arb_ring_delta(RingKind::Lhc),
        ),
    )
        .prop_map(
            |(
                baseline_run_id,
                candidate_run_id,
                baseline_reaction,
                candidate_reaction,
                (baseline_extracted, candidate_extracted, baseline_orbits, candidate_orbits),
                (baseline_tokens, candidate_tokens, baseline_elapsed_ms, candidate_elapsed_ms),
                (baseline_coulomb_ignitions, candidate_coulomb_ignitions, b_comp, c_comp),
                (linac, ps, sps, lhc),
            )| {
                let token_pct_change = if baseline_tokens == 0 {
                    None
                } else {
                    Some(
                        ((candidate_tokens as f64) - (baseline_tokens as f64))
                            / (baseline_tokens as f64)
                            * 100.0,
                    )
                };
                RunComparison {
                    baseline_run_id,
                    candidate_run_id,
                    baseline_reaction,
                    candidate_reaction,
                    baseline_extracted,
                    candidate_extracted,
                    baseline_orbits,
                    candidate_orbits,
                    orbit_delta: i64::from(candidate_orbits) - i64::from(baseline_orbits),
                    baseline_tokens,
                    candidate_tokens,
                    token_delta: i128::from(candidate_tokens) - i128::from(baseline_tokens),
                    token_pct_change,
                    baseline_elapsed_ms,
                    candidate_elapsed_ms,
                    elapsed_ms_delta: i128::from(candidate_elapsed_ms)
                        - i128::from(baseline_elapsed_ms),
                    baseline_coulomb_ignitions,
                    candidate_coulomb_ignitions,
                    coulomb_ignition_delta: i128::from(candidate_coulomb_ignitions)
                        - i128::from(baseline_coulomb_ignitions),
                    baseline_mean_active_composite: b_comp,
                    candidate_mean_active_composite: c_comp,
                    mean_active_composite_delta: c_comp - b_comp,
                    rings: RingComparisonBreakdown {
                        linac,
                        ps,
                        sps,
                        lhc,
                    },
                    cross_sections: Vec::new(),
                }
            },
        )
}

proptest! {
    #[test]
    fn prop_json_markdown_and_ring_lookup_invariants(cmp in arb_comparison()) {
        let json = cmp.to_json().expect("to_json must succeed");
        prop_assert_eq!(&json, &cmp.to_json().expect("repeatable JSON"));
        prop_assert!(!json.contains("NaN") && !json.contains("Infinity"));
        if cmp.baseline_tokens == 0 {
            prop_assert!(json.contains("\"token_pct_change\": null"));
        }

        let rt: RunComparison = serde_json::from_str(&json).expect("JSON round-trip");
        prop_assert_eq!(rt.baseline_run_id, cmp.baseline_run_id);
        prop_assert_eq!(rt.candidate_run_id, cmp.candidate_run_id);
        prop_assert_eq!(&rt.baseline_reaction, &cmp.baseline_reaction);
        prop_assert_eq!(&rt.candidate_reaction, &cmp.candidate_reaction);
        prop_assert_eq!(rt.baseline_extracted, cmp.baseline_extracted);
        prop_assert_eq!(rt.candidate_extracted, cmp.candidate_extracted);
        prop_assert_eq!(rt.orbit_delta, cmp.orbit_delta);
        prop_assert_eq!(rt.token_delta, cmp.token_delta);
        prop_assert_eq!(rt.elapsed_ms_delta, cmp.elapsed_ms_delta);
        prop_assert_eq!(rt.coulomb_ignition_delta, cmp.coulomb_ignition_delta);
        prop_assert!((rt.baseline_mean_active_composite - cmp.baseline_mean_active_composite).abs() <= 1e-5);
        prop_assert!((rt.candidate_mean_active_composite - cmp.candidate_mean_active_composite).abs() <= 1e-5);
        prop_assert!((rt.mean_active_composite_delta - cmp.mean_active_composite_delta).abs() <= 1e-5);
        prop_assert_eq!(&rt.rings, &cmp.rings);
        prop_assert!(rt.cross_sections.is_empty());
        match (rt.token_pct_change, cmp.token_pct_change) {
            (None, None) => {}
            (Some(a), Some(b)) => prop_assert!((a - b).abs() <= b.abs() * 1e-12 + 1e-9),
            other => {
                return Err(TestCaseError::fail(format!(
                    "mismatched token_pct_change: {other:?}"
                )));
            }
        }

        let md = cmp.to_markdown();
        prop_assert_eq!(&md, &cmp.to_markdown());
        assert_markdown_sections_and_order(&md);

        let arr = cmp.rings.as_array();
        prop_assert!(std::ptr::eq(arr[0], cmp.rings.get(RingKind::Linac)));
        prop_assert!(std::ptr::eq(arr[1], cmp.rings.get(RingKind::Ps)));
        prop_assert!(std::ptr::eq(arr[2], cmp.rings.get(RingKind::Sps)));
        prop_assert!(std::ptr::eq(arr[3], cmp.rings.get(RingKind::Lhc)));
    }
}
