use hadron_core::{
    LeaderboardRow, RingKind, RunDossier, RunLeaderboard, build_run_dossier, build_run_leaderboard,
    load_dossiers_from_runs_dir,
};
use proptest::prelude::*;
use std::fs;
use tempfile::TempDir;
use uuid::Uuid;

const EXPECTED_HEADER: &str = "# Hadron-RS Run Leaderboard";
const EXPECTED_TABLE_HEADER: &str = "| Rank | Run ID | Reaction | Extracted | Ring | Mean Composite | Tokens | Orbits | Elapsed (ms) |";

fn sanitize_composite(value: f32) -> f32 {
    if !value.is_finite() || value == 0.0 {
        0.0
    } else {
        value
    }
}

fn row_cmp(a: &LeaderboardRow, b: &LeaderboardRow) -> std::cmp::Ordering {
    b.extracted
        .cmp(&a.extracted)
        .then_with(|| {
            sanitize_composite(b.mean_active_composite)
                .total_cmp(&sanitize_composite(a.mean_active_composite))
        })
        .then_with(|| a.total_tokens.cmp(&b.total_tokens))
        .then_with(|| a.total_orbits.cmp(&b.total_orbits))
        .then_with(|| a.elapsed_ms.cmp(&b.elapsed_ms))
        .then_with(|| a.run_id.cmp(&b.run_id))
}

fn patch_key(
    obj: &mut serde_json::Map<String, serde_json::Value>,
    candidates: &[&str],
    value: serde_json::Value,
) {
    for &key in candidates {
        if obj.contains_key(key) {
            obj.insert(key.to_string(), value);
            return;
        }
    }
    let available: Vec<&str> = obj.keys().map(String::as_str).collect();
    panic!("none of {candidates:?} found in RunDossier JSON keys: {available:?}");
}

#[allow(clippy::too_many_arguments)]
fn make_dossier(
    run_id: Option<Uuid>,
    task: &str,
    reaction: Option<&str>,
    extracted: bool,
    mean_active_composite: f32,
    total_tokens: u64,
    total_orbits: u32,
    elapsed_ms: u64,
) -> RunDossier {
    let mut val = serde_json::to_value(build_run_dossier(&[])).expect("serialize empty dossier");
    let obj = val
        .as_object_mut()
        .expect("RunDossier serializes as object");
    obj.insert("run_id".to_string(), serde_json::json!(run_id));
    obj.insert("reaction".to_string(), serde_json::json!(reaction));
    patch_key(
        obj,
        &["task", "objective", "prompt"],
        serde_json::json!(task),
    );
    patch_key(obj, &["extracted"], serde_json::json!(extracted));
    patch_key(
        obj,
        &["total_tokens", "tokens"],
        serde_json::json!(total_tokens),
    );
    patch_key(
        obj,
        &["total_orbits", "orbits"],
        serde_json::json!(total_orbits),
    );
    patch_key(
        obj,
        &["elapsed_ms", "duration_ms"],
        serde_json::json!(elapsed_ms),
    );
    let mut dossier: RunDossier = serde_json::from_value(val).expect("deserialize patched dossier");
    dossier.particles.mean_active_composite = mean_active_composite;
    dossier
}

fn assert_markdown_contract(md: &str, total_runs: usize, extracted_runs: usize, row_count: usize) {
    assert!(
        md.contains(EXPECTED_HEADER),
        "missing title header in:\n{md}"
    );
    let total_line = md
        .lines()
        .find(|line| line.contains("Total Runs"))
        .expect("missing Total Runs bullet");
    assert!(
        total_line.contains(&total_runs.to_string()),
        "wrong Total Runs line: {total_line}"
    );
    let extracted_line = md
        .lines()
        .find(|line| line.contains("Extracted Runs"))
        .expect("missing Extracted Runs bullet");
    assert!(
        extracted_line.contains(&extracted_runs.to_string()),
        "wrong Extracted Runs line: {extracted_line}"
    );
    assert!(
        md.contains(EXPECTED_TABLE_HEADER),
        "missing table header in:\n{md}"
    );
    let pipe_rows = md.lines().filter(|line| line.starts_with('|')).count();
    assert_eq!(
        pipe_rows,
        2 + row_count,
        "unexpected markdown table row count in:\n{md}"
    );
}

#[test]
fn empty_and_default_invariants() {
    let default_lb = RunLeaderboard::default();
    let from_empty = RunLeaderboard::from_dossiers(&[]);
    let built_empty = build_run_leaderboard(&[]);
    assert_eq!(default_lb, from_empty);
    assert_eq!(from_empty, built_empty);
    assert_eq!(from_empty.total_runs, 0);
    assert_eq!(from_empty.extracted_runs, 0);
    assert!(from_empty.rows.is_empty());
    assert_eq!(from_empty.truncate_top(None), from_empty);
    assert_eq!(from_empty.truncate_top(Some(0)), from_empty);
    assert_eq!(from_empty.truncate_top(Some(10)), from_empty);
    let json = from_empty.to_json().expect("empty json");
    let round_trip: RunLeaderboard = serde_json::from_str(&json).expect("parse empty json");
    assert_eq!(round_trip, from_empty);
    assert_markdown_contract(&from_empty.to_markdown(), 0, 0, 0);
}

#[test]
fn non_finite_and_negative_zero_sanitization() {
    let samples = [
        (0.5_f32, 1),
        (f32::NAN, 2),
        (f32::INFINITY, 3),
        (f32::NEG_INFINITY, 4),
        (-0.0_f32, 5),
        (-0.5_f32, 6),
    ];
    let mut dossiers = Vec::new();
    for &(composite, id) in &samples {
        let mut d = build_run_dossier(&[]);
        d.particles.mean_active_composite = composite;
        let _ = id;
        dossiers.push(d);
    }
    let lb = RunLeaderboard::from_dossiers(&dossiers);
    assert_eq!(lb, build_run_leaderboard(&dossiers));
    assert_eq!(lb, lb, "PartialEq reflexivity must hold after NaN input");
    assert_eq!(lb.total_runs, samples.len());
    assert_eq!(lb.rows.len(), samples.len());
    for (idx, row) in lb.rows.iter().enumerate() {
        assert_eq!(row.rank, idx + 1);
        assert!(row.mean_active_composite.is_finite());
        if row.mean_active_composite == 0.0 {
            assert_eq!(
                row.mean_active_composite.to_bits(),
                0.0_f32.to_bits(),
                "-0.0 must normalize"
            );
        }
    }
    let scores: Vec<f32> = lb.rows.iter().map(|r| r.mean_active_composite).collect();
    assert_eq!(scores, vec![0.5, 0.0, 0.0, 0.0, 0.0, -0.5]);
    let json = lb.to_json().expect("sanitized json");
    let decoded: RunLeaderboard = serde_json::from_str(&json).expect("decode sanitized json");
    assert_eq!(decoded, lb);
    let md = lb.to_markdown();
    assert_markdown_contract(&md, samples.len(), lb.extracted_runs, samples.len());
    assert!(!md.contains("NaN") && !md.contains("inf"));
}

#[test]
fn ranking_order_and_all_tiebreakers() {
    let u1 = Uuid::from_u128(1);
    let u2 = Uuid::from_u128(2);
    let u3 = Uuid::from_u128(3);
    let u4 = Uuid::from_u128(4);
    let u5 = Uuid::from_u128(5);
    let u6 = Uuid::from_u128(6);
    let u7 = Uuid::from_u128(7);
    let u8 = Uuid::from_u128(8);

    let dossiers = vec![
        make_dossier(Some(u8), "fail-high", Some("r"), false, 0.99, 10, 1, 10),
        make_dossier(Some(u7), "id-high", Some("r"), true, 0.50, 100, 2, 50),
        make_dossier(Some(u6), "id-low", Some("r"), true, 0.50, 100, 2, 50),
        make_dossier(None, "id-none", Some("r"), true, 0.50, 100, 2, 50),
        make_dossier(Some(u5), "slow", Some("r"), true, 0.50, 100, 2, 60),
        make_dossier(Some(u4), "many-orbits", Some("r"), true, 0.50, 100, 3, 10),
        make_dossier(Some(u3), "many-tokens", Some("r"), true, 0.50, 101, 1, 1),
        make_dossier(Some(u2), "top", Some("r"), true, 0.80, 9999, 99, 99999),
        make_dossier(Some(u1), "fail-low", Some("r"), false, 0.10, 1, 1, 1),
    ];

    let lb = RunLeaderboard::from_dossiers(&dossiers);
    assert_eq!(lb.total_runs, 9);
    assert_eq!(lb.extracted_runs, 7);
    let ordered_ids: Vec<Option<Uuid>> = lb.rows.iter().map(|r| r.run_id).collect();
    assert_eq!(
        ordered_ids,
        vec![
            Some(u2),
            None,
            Some(u6),
            Some(u7),
            Some(u5),
            Some(u4),
            Some(u3),
            Some(u8),
            Some(u1)
        ]
    );
    for (idx, row) in lb.rows.iter().enumerate() {
        assert_eq!(row.rank, idx + 1);
    }
    for pair in lb.rows.windows(2) {
        assert_ne!(row_cmp(&pair[0], &pair[1]), std::cmp::Ordering::Greater);
    }

    let top0 = lb.truncate_top(Some(0));
    assert_eq!(top0.total_runs, 9);
    assert_eq!(top0.extracted_runs, 7);
    assert!(top0.rows.is_empty());
    assert_markdown_contract(&top0.to_markdown(), 9, 7, 0);

    let top3 = lb.truncate_top(Some(3));
    assert_eq!(top3.total_runs, 9);
    assert_eq!(top3.extracted_runs, 7);
    assert_eq!(top3.rows, lb.rows[..3].to_vec());
    assert_markdown_contract(&top3.to_markdown(), 9, 7, 3);

    assert_eq!(lb.truncate_top(None), lb);
    assert_eq!(lb.truncate_top(Some(usize::MAX)), lb);
    assert_eq!(lb.rows.len(), 9, "truncate_top must not mutate source");
}

#[test]
fn to_json_and_to_markdown_contract_and_determinism() {
    let lb = RunLeaderboard {
        total_runs: 4,
        extracted_runs: 2,
        rows: vec![
            LeaderboardRow {
                rank: 1,
                run_id: Some(Uuid::nil()),
                task: "alpha".to_string(),
                reaction: Some("baseline".to_string()),
                extracted: true,
                final_ring: RingKind::Lhc,
                mean_active_composite: 0.9125,
                total_tokens: u64::MAX,
                total_orbits: u32::MAX,
                elapsed_ms: u64::MAX,
            },
            LeaderboardRow {
                rank: 2,
                run_id: None,
                task: "beta-λ".to_string(),
                reaction: None,
                extracted: true,
                final_ring: RingKind::Sps,
                mean_active_composite: 0.5,
                total_tokens: 0,
                total_orbits: 0,
                elapsed_ms: 0,
            },
            LeaderboardRow {
                rank: 3,
                run_id: Some(Uuid::max()),
                task: "gamma".to_string(),
                reaction: Some("custom".to_string()),
                extracted: false,
                final_ring: RingKind::Ps,
                mean_active_composite: 0.25,
                total_tokens: 42,
                total_orbits: 3,
                elapsed_ms: 17,
            },
            LeaderboardRow {
                rank: 4,
                run_id: None,
                task: "delta".to_string(),
                reaction: None,
                extracted: false,
                final_ring: RingKind::Linac,
                mean_active_composite: 0.0,
                total_tokens: 10,
                total_orbits: 1,
                elapsed_ms: 5,
            },
        ],
    };
    let j1 = lb.to_json().expect("json 1");
    let j2 = lb.to_json().expect("json 2");
    assert_eq!(j1, j2);
    assert!(j1.contains('\n'), "to_json should be pretty-printed");
    let parsed: RunLeaderboard = serde_json::from_str(&j1).expect("round-trip json");
    assert_eq!(parsed, lb);

    let m1 = lb.to_markdown();
    let m2 = lb.to_markdown();
    assert_eq!(m1, m2);
    assert_markdown_contract(&m1, 4, 2, 4);
    assert!(m1.contains(&Uuid::nil().to_string()));
    assert!(m1.contains(&u64::MAX.to_string()));
    assert!(m1.contains("baseline"));
}

#[test]
fn load_dossiers_from_runs_dir_edge_cases() {
    let tmp = TempDir::new().expect("tempdir");
    let missing = tmp.path().join("does_not_exist");
    assert!(
        load_dossiers_from_runs_dir(&missing)
            .expect("missing dir ok")
            .is_empty()
    );

    let empty = tmp.path().join("empty_runs");
    fs::create_dir(&empty).expect("create empty dir");
    assert!(
        load_dossiers_from_runs_dir(&empty)
            .expect("empty dir ok")
            .is_empty()
    );

    // Top-level events.jsonl (not in a child directory) must be ignored.
    fs::write(empty.join("events.jsonl"), "").expect("write top-level file");
    // Child directory without events.jsonl must be skipped.
    fs::create_dir(empty.join("no_log_dir")).expect("create no_log_dir");
    // Child directory with an empty events.jsonl must be skipped.
    let empty_log_dir = empty.join("empty_log_dir");
    fs::create_dir(&empty_log_dir).expect("create empty_log_dir");
    fs::write(empty_log_dir.join("events.jsonl"), "").expect("write empty events.jsonl");
    assert!(
        load_dossiers_from_runs_dir(&empty)
            .expect("skip invalid entries")
            .is_empty()
    );

    let regular_file = tmp.path().join("not_a_dir");
    fs::write(&regular_file, "hello").expect("write regular file");
    assert!(load_dossiers_from_runs_dir(&regular_file).is_err());
}

fn arb_composite() -> impl Strategy<Value = f32> {
    prop_oneof![
        Just(f32::NAN),
        Just(f32::INFINITY),
        Just(f32::NEG_INFINITY),
        Just(-0.0_f32),
        Just(0.0_f32),
        -10.0_f32..=10.0_f32,
    ]
}

proptest! {
    #[test]
    fn prop_ranking_invariants_and_reverse_invariance(
        entries in prop::collection::vec(
            (any::<bool>(), arb_composite(), any::<u64>(), any::<u32>(), any::<u64>()),
            0..16
        ),
        limit in prop::option::of(0usize..24),
    ) {
        let dossiers: Vec<RunDossier> = entries
            .iter()
            .enumerate()
            .map(|(i, &(extracted, comp, tokens, orbits, elapsed))| {
                make_dossier(
                    Some(Uuid::from_u128(i as u128 + 1)),
                    "task",
                    Some("baseline"),
                    extracted,
                    comp,
                    tokens,
                    orbits,
                    elapsed,
                )
            })
            .collect();
        let mut reversed = dossiers.clone();
        reversed.reverse();

        let lb = RunLeaderboard::from_dossiers(&dossiers);
        let lb_rev = RunLeaderboard::from_dossiers(&reversed);
        prop_assert_eq!(&lb, &lb_rev);
        prop_assert_eq!(&lb, &build_run_leaderboard(&dossiers));
        prop_assert_eq!(lb.total_runs, entries.len());
        prop_assert_eq!(lb.rows.len(), entries.len());
        prop_assert_eq!(
            lb.extracted_runs,
            entries.iter().filter(|e| e.0).count()
        );

        for (idx, row) in lb.rows.iter().enumerate() {
            prop_assert_eq!(row.rank, idx + 1);
            prop_assert!(row.mean_active_composite.is_finite());
            if row.mean_active_composite == 0.0 {
                prop_assert_eq!(row.mean_active_composite.to_bits(), 0.0_f32.to_bits());
            }
        }
        for pair in lb.rows.windows(2) {
            prop_assert_ne!(row_cmp(&pair[0], &pair[1]), std::cmp::Ordering::Greater);
        }

        let trunc = lb.truncate_top(limit);
        let expected_len = limit.map_or(entries.len(), |k| k.min(entries.len()));
        prop_assert_eq!(trunc.total_runs, lb.total_runs);
        prop_assert_eq!(trunc.extracted_runs, lb.extracted_runs);
        prop_assert_eq!(trunc.rows.len(), expected_len);

        let json = trunc.to_json().expect("json ok");
        let decoded: RunLeaderboard = serde_json::from_str(&json).expect("decode ok");
        prop_assert_eq!(&decoded, &trunc);
        assert_markdown_contract(&trunc.to_markdown(), lb.total_runs, lb.extracted_runs, expected_len);
    }
}
