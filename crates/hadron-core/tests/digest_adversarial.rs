use std::any::TypeId;
use std::fmt::{Debug, Display};

use hadron_core::digest;
use hadron_core::{
    FleetDigest, IsotopeDigestRow, ReactionDigestRow, RunDossier, build_fleet_digest,
};
use proptest::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

const TITLE: &str = "# Hadron-RS Fleet Digest";
const REACTION_HEADING: &str = "## Reaction Breakdown";
const ISOTOPE_HEADING: &str = "## Isotope Breakdown";
const REACTION_HEADER: &str = "| Reaction | Runs | Extracted | Extraction Rate | Extracted E_comp | Mean Tokens (Extr) | Mean Orbits (Extr) | Tokens | Orbits | Coulomb Ignitions |";
const ISOTOPE_HEADER: &str =
    "| Element | Z | Impulses | Tokens | Coulomb Ignitions | Skills Minted |";

fn assert_digest_traits<
    T: Debug + Clone + PartialEq + Serialize + DeserializeOwned + Send + Sync + 'static,
>() {
}
fn assert_eq_trait<T: Eq>() {}
fn assert_default_trait<T: Default>() {}

fn make_row(
    reaction: impl Into<String>,
    runs: usize,
    extracted_runs: usize,
    mean_composite: f32,
    total_tokens: u64,
    total_orbits: u32,
    coulomb_ignitions: u64,
) -> ReactionDigestRow {
    ReactionDigestRow {
        reaction: reaction.into(),
        runs,
        extracted_runs,
        extraction_rate: if runs == 0 {
            0.0
        } else {
            ((extracted_runs as f64 / runs as f64) * 1024.0).round() / 1024.0
        },
        mean_composite,
        extracted_mean_composite: mean_composite,
        extracted_mean_tokens: if extracted_runs == 0 {
            0
        } else {
            total_tokens / extracted_runs as u64
        },
        extracted_mean_orbits: if extracted_runs == 0 {
            0.0
        } else {
            (((total_orbits % 1_048_576) as f64 / extracted_runs as f64 * 64.0).round() / 64.0)
                as f32
        },
        total_tokens,
        cloud_tokens: total_tokens,
        local_tokens: 0,
        total_orbits,
        coulomb_ignitions,
    }
}

fn contains_number(haystack: &str, value: impl Display) -> bool {
    let plain = value.to_string();
    if haystack.contains(&plain) {
        return true;
    }
    haystack.replace([',', '_'], "").contains(&plain)
}

fn reaction_section(md: &str) -> &str {
    let start = md.find(REACTION_HEADING).expect("missing reaction heading");
    let end = md.find(ISOTOPE_HEADING).expect("missing isotope heading");
    assert!(start < end, "reaction heading must precede isotope heading");
    &md[start..end]
}

fn assert_markdown_skeleton(md: &str) {
    let i_title = md.find(TITLE).expect("missing fleet digest title");
    let i_r_head = md.find(REACTION_HEADING).expect("missing reaction heading");
    let i_r_tbl = md
        .find(REACTION_HEADER)
        .expect("missing reaction table header");
    let i_i_head = md.find(ISOTOPE_HEADING).expect("missing isotope heading");
    let i_i_tbl = md
        .find(ISOTOPE_HEADER)
        .expect("missing isotope table header");
    assert!(i_title < i_r_head, "title must precede reaction heading");
    assert!(
        i_r_head < i_r_tbl,
        "reaction heading must precede its header"
    );
    assert!(
        i_r_tbl < i_i_head,
        "reaction header must precede isotope heading"
    );
    assert!(
        i_i_head < i_i_tbl,
        "isotope heading must precede its header"
    );
}

fn arb_reaction_row() -> impl Strategy<Value = ReactionDigestRow> {
    (
        "[A-Za-z0-9_-]{1,24}",
        0usize..=1000,
        0usize..=1000,
        (-10_000i32..=10_000).prop_map(|n| (n as f32) / 1024.0),
        any::<u64>(),
        any::<u32>(),
        any::<u64>(),
    )
        .prop_map(
            |(reaction, runs, extracted, mean, tokens, orbits, coulomb)| {
                make_row(
                    reaction,
                    runs,
                    extracted.min(runs),
                    mean,
                    tokens,
                    orbits,
                    coulomb,
                )
            },
        )
}

fn arb_fleet_digest() -> impl Strategy<Value = FleetDigest> {
    (
        any::<usize>(),
        any::<usize>(),
        any::<u64>(),
        any::<u32>(),
        any::<u64>(),
        any::<u64>(),
        prop::collection::vec(arb_reaction_row(), 0..=16),
    )
        .prop_map(
            |(runs, extracted, tokens, orbits, coulomb, backtracks, reactions)| FleetDigest {
                total_runs: runs,
                extracted_runs: extracted,
                extraction_rate: 0.5,
                total_tokens: tokens,
                cloud_tokens: tokens,
                local_tokens: 0,
                local_offload_pct: 0.0,
                unclassified_tokens: 0,
                total_orbits: orbits,
                total_coulomb_ignitions: coulomb,
                total_cross_crate_backtracks: backtracks,
                reactions,
                isotopes: Vec::new(),
            },
        )
}

#[test]
fn reexports_and_trait_bounds_match_contract() {
    assert_eq!(
        TypeId::of::<FleetDigest>(),
        TypeId::of::<digest::FleetDigest>()
    );
    assert_eq!(
        TypeId::of::<ReactionDigestRow>(),
        TypeId::of::<digest::ReactionDigestRow>()
    );
    assert_eq!(
        TypeId::of::<IsotopeDigestRow>(),
        TypeId::of::<digest::IsotopeDigestRow>()
    );

    assert_digest_traits::<FleetDigest>();
    assert_digest_traits::<ReactionDigestRow>();
    assert_digest_traits::<IsotopeDigestRow>();
    assert_eq_trait::<IsotopeDigestRow>();
    assert_default_trait::<FleetDigest>();

    let f_top: fn(&[RunDossier]) -> FleetDigest = build_fleet_digest;
    let f_mod: fn(&[RunDossier]) -> FleetDigest = digest::build_fleet_digest;
    let f_assoc: fn(&[RunDossier]) -> FleetDigest = FleetDigest::from_dossiers;
    assert_eq!(f_top(&[]), f_mod(&[]));
    assert_eq!(f_top(&[]), f_assoc(&[]));
}

#[test]
fn empty_fleet_digest_matches_default_and_is_deterministic() {
    let empty: &[RunDossier] = &[];
    let d1 = FleetDigest::from_dossiers(empty);
    let d2 = build_fleet_digest(empty);
    let def = FleetDigest::default();

    assert_eq!(d1, def);
    assert_eq!(d2, def);
    assert_eq!(d1.total_runs, 0);
    assert_eq!(d1.extracted_runs, 0);
    assert_eq!(d1.total_tokens, 0);
    assert_eq!(d1.total_orbits, 0);
    assert_eq!(d1.total_coulomb_ignitions, 0);
    assert_eq!(d1.total_cross_crate_backtracks, 0);
    assert!(d1.reactions.is_empty());
    assert!(d1.isotopes.is_empty());

    let j1 = d1.to_json().expect("empty to_json");
    let j2 = d2.to_json().expect("empty to_json");
    assert_eq!(j1, j2);
    assert_eq!(
        serde_json::from_str::<FleetDigest>(&j1).expect("parse"),
        def
    );

    let m1 = d1.to_markdown();
    let m2 = d2.to_markdown();
    assert_eq!(m1, m2);
    assert_markdown_skeleton(&m1);
}

#[test]
fn to_json_is_pretty_contains_schema_keys_and_round_trips() {
    let d = FleetDigest {
        total_runs: 5,
        extracted_runs: 3,
        extraction_rate: 0.6,
        total_tokens: 123_456,
        cloud_tokens: 23_456,
        local_tokens: 100_000,
        local_offload_pct: 81.0,
        unclassified_tokens: 0,
        total_orbits: 42,
        total_coulomb_ignitions: 9,
        total_cross_crate_backtracks: 4,
        reactions: vec![
            make_row("default", 3, 2, 0.75, 100_000, 30, 6),
            make_row("multi-wave", 2, 1, 1.25, 23_456, 12, 3),
        ],
        isotopes: Vec::new(),
    };

    let json = d.to_json().expect("to_json");
    assert_eq!(json, d.to_json().expect("deterministic to_json"));
    assert!(json.contains('\n'), "to_json must emit pretty-printed JSON");

    let val: Value = serde_json::from_str(&json).expect("valid JSON");
    for key in [
        "total_runs",
        "extracted_runs",
        "total_tokens",
        "total_orbits",
        "total_coulomb_ignitions",
        "total_cross_crate_backtracks",
        "reactions",
        "isotopes",
    ] {
        assert!(val.get(key).is_some(), "missing top-level JSON key {key}");
    }
    let row0 = &val["reactions"][0];
    for key in [
        "reaction",
        "runs",
        "extracted_runs",
        "mean_composite",
        "total_tokens",
        "total_orbits",
        "coulomb_ignitions",
    ] {
        assert!(
            row0.get(key).is_some(),
            "missing reaction row JSON key {key}"
        );
    }

    let parsed: FleetDigest = serde_json::from_str(&json).expect("round-trip parse");
    assert_eq!(parsed, d);
}

#[test]
fn to_json_preserves_integer_extremes_and_duplicate_rows() {
    let d = FleetDigest {
        total_runs: usize::MAX,
        extracted_runs: usize::MAX,
        extraction_rate: 1.0,
        total_tokens: u64::MAX,
        cloud_tokens: u64::MAX,
        local_tokens: 0,
        local_offload_pct: 0.0,
        unclassified_tokens: 0,
        total_orbits: u32::MAX,
        total_coulomb_ignitions: u64::MAX,
        total_cross_crate_backtracks: u64::MAX,
        reactions: vec![
            make_row(
                "dup",
                usize::MAX,
                usize::MAX,
                0.5,
                u64::MAX,
                u32::MAX,
                u64::MAX,
            ),
            make_row("dup", 1, 0, 0.0, 0, 0, 0),
        ],
        isotopes: Vec::new(),
    };

    let json = d.to_json().expect("extremes to_json");
    let parsed: FleetDigest = serde_json::from_str(&json).expect("extremes parse");
    assert_eq!(parsed, d);
    assert_eq!(parsed.reactions.len(), 2);
}

#[test]
fn json_deserialization_rejects_malformed_and_incomplete_payloads() {
    for bad in [
        "",
        "{",
        "null",
        "[]",
        "{}",
        r#"{"total_runs":0,"extracted_runs":0,"total_tokens":0,"total_orbits":0,"total_coulomb_ignitions":0,"total_cross_crate_backtracks":0,"reactions":[]}"#,
        r#"{"total_runs":"wrong","extracted_runs":0,"total_tokens":0,"total_orbits":0,"total_coulomb_ignitions":0,"total_cross_crate_backtracks":0,"reactions":[],"isotopes":[]}"#,
    ] {
        assert!(
            serde_json::from_str::<FleetDigest>(bad).is_err(),
            "expected deserialization error for payload: {bad}"
        );
    }
}

#[test]
fn to_markdown_structure_ordering_and_summary_sentinels() {
    let d = FleetDigest {
        total_runs: 1_048_573,
        extracted_runs: 2_097_143,
        extraction_rate: 1.0,
        total_tokens: 3_145_721,
        cloud_tokens: 3_145_721,
        local_tokens: 0,
        local_offload_pct: 0.0,
        unclassified_tokens: 0,
        total_orbits: 4_194_301,
        total_coulomb_ignitions: 5_242_879,
        total_cross_crate_backtracks: 6_291_469,
        reactions: vec![make_row(
            "alpha-rx", 7_340_033, 8_388_607, 0.75, 9_437_183, 1_114_111, 2_228_221,
        )],
        isotopes: Vec::new(),
    };

    let md = d.to_markdown();
    assert_eq!(md, d.to_markdown(), "to_markdown must be deterministic");
    assert_markdown_skeleton(&md);

    let preamble = &md[..md.find(REACTION_HEADING).expect("reaction heading")];
    for sentinel in [
        1_048_573u64,
        2_097_143,
        3_145_721,
        4_194_301,
        5_242_879,
        6_291_469,
    ] {
        assert!(
            contains_number(preamble, sentinel),
            "summary preamble missing sentinel {sentinel}:\n{preamble}"
        );
    }

    let rx = reaction_section(&md);
    assert!(rx.contains("---"), "reaction table missing separator row");
    assert!(rx.contains("alpha-rx"));
    for v in [7_340_033u64, 8_388_607, 9_437_183, 1_114_111, 2_228_221] {
        assert!(
            contains_number(rx, v),
            "reaction section missing {v}:\n{rx}"
        );
    }
    assert!(
        rx.contains("0.75"),
        "reaction section missing mean composite:\n{rx}"
    );

    let iso = &md[md.find(ISOTOPE_HEADING).expect("isotope heading")..];
    assert!(iso.contains("---"), "isotope table missing separator row");
    assert!(
        !iso.contains("alpha-rx"),
        "reaction row leaked into isotope section"
    );
}

#[test]
fn to_markdown_survives_adversarial_strings_and_non_finite_floats() {
    let long_name = "r".repeat(4096);
    let d = FleetDigest {
        total_runs: usize::MAX,
        extracted_runs: usize::MAX,
        extraction_rate: f64::NAN,
        total_tokens: u64::MAX,
        cloud_tokens: u64::MAX,
        local_tokens: 0,
        local_offload_pct: f64::INFINITY,
        unclassified_tokens: 128,
        total_orbits: u32::MAX,
        total_coulomb_ignitions: u64::MAX,
        total_cross_crate_backtracks: u64::MAX,
        reactions: vec![
            make_row("", 0, 0, f32::NAN, 0, 0, 0),
            make_row("   ", 1, 0, f32::INFINITY, 10, 1, 0),
            make_row("pipe|line\nbreak", 2, 1, f32::NEG_INFINITY, 20, 2, 1),
            make_row("# *bold* `code` \u{1F680}", 3, 2, -0.0, 30, 3, 2),
            make_row(long_name, 4, 3, 1.25, u64::MAX, u32::MAX, u64::MAX),
        ],
        isotopes: Vec::new(),
    };

    let md = d.to_markdown();
    assert_markdown_skeleton(&md);
    assert!(contains_number(&md, u64::MAX));
    assert!(contains_number(&md, u32::MAX));
}

#[test]
fn to_markdown_preserves_all_rows_in_large_fleet() {
    let reactions = (0..200)
        .map(|i| {
            make_row(
                format!("rx-{i:03}"),
                i + 1,
                i,
                0.5,
                (i as u64) * 100,
                i as u32,
                i as u64,
            )
        })
        .collect();
    let d = FleetDigest {
        total_runs: 20_100,
        extracted_runs: 19_900,
        extraction_rate: 0.99,
        total_tokens: 1_990_000,
        cloud_tokens: 1_990_000,
        local_tokens: 0,
        local_offload_pct: 0.0,
        unclassified_tokens: 0,
        total_orbits: 19_900,
        total_coulomb_ignitions: 19_900,
        total_cross_crate_backtracks: 12,
        reactions,
        isotopes: Vec::new(),
    };

    let md = d.to_markdown();
    let rx = reaction_section(&md);
    for i in 0..200 {
        let tag = format!("rx-{i:03}");
        assert!(
            rx.contains(&tag),
            "large digest markdown truncated row {tag}"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_fleet_digest_json_round_trip_and_determinism(d in arb_fleet_digest()) {
        let j1 = d.to_json().expect("to_json");
        let j2 = d.to_json().expect("to_json determinism");
        prop_assert_eq!(&j1, &j2);
        prop_assert!(j1.contains('\n'));
        let parsed: FleetDigest = serde_json::from_str(&j1).expect("round-trip parse");
        prop_assert_eq!(parsed, d);
    }

    #[test]
    fn prop_fleet_digest_markdown_invariants_and_isolation(
        tokens in 1_000_000u64..9_000_000,
        backtracks in 1_000_000u64..9_000_000,
        rows in prop::collection::vec(arb_reaction_row(), 0..=12),
    ) {
        let d = FleetDigest {
            total_runs: rows.iter().map(|r| r.runs).sum(),
            extracted_runs: rows.iter().map(|r| r.extracted_runs).sum(),
            extraction_rate: 1.0,
            total_tokens: tokens,
            cloud_tokens: tokens,
            local_tokens: 0,
            local_offload_pct: 0.0,
            unclassified_tokens: 0,
            total_orbits: rows.len() as u32,
            total_coulomb_ignitions: 7_654_321,
            total_cross_crate_backtracks: backtracks,
            reactions: rows.clone(),
            isotopes: Vec::new(),
        };
        let md = d.to_markdown();
        prop_assert_eq!(&md, &d.to_markdown());
        assert_markdown_skeleton(&md);

        let preamble = &md[..md.find(REACTION_HEADING).expect("reaction heading")];
        prop_assert!(contains_number(preamble, tokens));
        prop_assert!(contains_number(preamble, backtracks));
        prop_assert!(contains_number(preamble, 7_654_321u64));

        let rx = reaction_section(&md);
        for row in &rows {
            prop_assert!(rx.contains(&row.reaction));
            prop_assert!(contains_number(rx, row.total_tokens));
        }
    }

    #[test]
    fn prop_fleet_digest_markdown_never_panics_on_arbitrary_inputs(
        name in ".{0,128}",
        mean in any::<f32>(),
        runs in any::<usize>(),
        tokens in any::<u64>(),
        orbits in any::<u32>(),
    ) {
        let d = FleetDigest {
            total_runs: runs,
            extracted_runs: runs,
            extraction_rate: 1.0,
            total_tokens: tokens,
            cloud_tokens: tokens,
            local_tokens: 0,
            local_offload_pct: 0.0,
            unclassified_tokens: 0,
            total_orbits: orbits,
            total_coulomb_ignitions: tokens,
            total_cross_crate_backtracks: tokens,
            reactions: vec![make_row(name, runs, runs, mean, tokens, orbits, tokens)],
            isotopes: Vec::new(),
        };
        let md = d.to_markdown();
        assert_markdown_skeleton(&md);
    }
}

#[test]
fn d22_calibrated_digest_isolates_extracted_ecomp_offload_pct_and_unclassified_tokens() {
    let mut extracted_oxygen = RunDossier::from_envelopes(&[]);
    extracted_oxygen.reaction = Some("oxygen".into());
    extracted_oxygen.extracted = true;
    extracted_oxygen.particles.mean_active_composite = 0.998;
    extracted_oxygen.total_tokens = 400_000;
    extracted_oxygen.cloud_tokens = 100_000;
    extracted_oxygen.local_tokens = 300_000;
    extracted_oxygen.total_orbits = 8;
    extracted_oxygen.cross_sections = vec![
        hadron_core::ElementCrossSection {
            tier: hadron_core::ElementTier::Helium,
            symbol: "He".into(),
            atomic_number: 2,
            impulses: 6,
            tokens: 300_000,
            coulomb_ignitions: 0,
            skills_minted: 1,
        },
        hadron_core::ElementCrossSection {
            tier: hadron_core::ElementTier::Carbon,
            symbol: "C".into(),
            atomic_number: 6,
            impulses: 3,
            tokens: 100_000,
            coulomb_ignitions: 0,
            skills_minted: 0,
        },
    ];

    // Aborted unextracted shot (`0.000` composite) + legacy untagged 50k tokens:
    let mut aborted_oxygen = RunDossier::from_envelopes(&[]);
    aborted_oxygen.reaction = Some("oxygen".into());
    aborted_oxygen.extracted = false;
    aborted_oxygen.particles.mean_active_composite = 0.0;
    aborted_oxygen.total_tokens = 50_000;
    aborted_oxygen.cloud_tokens = 50_000;
    aborted_oxygen.local_tokens = 0;
    aborted_oxygen.total_orbits = 1;

    let digest = build_fleet_digest(&[extracted_oxygen, aborted_oxygen]);
    assert_eq!(digest.total_runs, 2);
    assert_eq!(digest.extracted_runs, 1);
    assert!((digest.extraction_rate - 0.5).abs() < 1e-6);
    assert_eq!(digest.total_tokens, 450_000);
    assert_eq!(digest.cloud_tokens, 150_000);
    assert_eq!(digest.local_tokens, 300_000);
    assert!((digest.local_offload_pct - (300_000.0 / 450_000.0 * 100.0)).abs() < 1e-4);
    assert_eq!(digest.unclassified_tokens, 50_000);

    let ox_row = &digest.reactions[0];
    assert!((ox_row.extracted_mean_composite - 0.998).abs() < 1e-5);
    assert_eq!(ox_row.extracted_mean_tokens, 400_000);
    assert!((ox_row.extracted_mean_orbits - 8.0).abs() < 1e-5);
    assert!(
        digest
            .to_markdown()
            .contains("| unclassified | 0 | 0 | 50000 | 0 | 0 |")
    );
}
