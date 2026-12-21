use serde_json::Value;
use std::process::Command;

#[test]
fn hadron_bench_dry_run_validates_suite_and_renders_markdown_and_json_zero_spend() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let suite_path = tmp.path().join("suite.toml");
    let out_dir = tmp.path().join("out");

    std::fs::write(
        &suite_path,
        r#"
        suite_id = "cli-dry-run-v09"
        description = "CLI dry-run matrix validation"

        [[tasks]]
        id = "crc-ring"
        prompt = "Implement a CRC32 ring buffer"

        [[matrix]]
        label = "triple-alpha"
        reaction = "triple_alpha"
        repeats = 2

        [[matrix]]
        label = "oxygen"
        reaction = "oxygen"
        repeats = 1
        "#,
    )
    .unwrap();

    // 1. Markdown dry-run
    let md_out = Command::new(env!("CARGO_BIN_EXE_hadron"))
        .env("HADRON_DATA_DIR", tmp.path().join("data"))
        .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
        .args(["bench"])
        .arg(&suite_path)
        .arg("--out-dir")
        .arg(&out_dir)
        .arg("--dry-run")
        .output()
        .expect("run hadron bench --dry-run");
    assert!(
        md_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&md_out.stderr)
    );
    let md = String::from_utf8_lossy(&md_out.stdout);
    assert!(md.contains("# Hadron-RS Benchmark Dry-Run Plan: `cli-dry-run-v09`"));
    assert!(md.contains("- **Total Planned Trials**: `3`"));
    assert!(md.contains("/tmp/hadron-bench-cli-dry-run-v09/triple-alpha_crc-ring_r1"));

    // 2. JSON dry-run
    let json_out = Command::new(env!("CARGO_BIN_EXE_hadron"))
        .env("HADRON_DATA_DIR", tmp.path().join("data"))
        .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
        .args(["bench"])
        .arg(&suite_path)
        .arg("--out-dir")
        .arg(&out_dir)
        .args(["--dry-run", "--json"])
        .output()
        .expect("run hadron bench --dry-run --json");
    assert!(json_out.status.success());
    let parsed: Value = serde_json::from_slice(&json_out.stdout).expect("valid JSON");
    assert_eq!(parsed["suite_id"], "cli-dry-run-v09");
    assert_eq!(parsed["total_trials"], 3);
    assert_eq!(parsed["trials"].as_array().unwrap().len(), 3);

    // 3. Invalid reaction in matrix fails fast with non-zero exit
    let bad_suite = tmp.path().join("bad_suite.toml");
    std::fs::write(
        &bad_suite,
        r#"
        suite_id = "bad"
        [[tasks]]
        id = "t1"
        prompt = "do work"
        [[matrix]]
        label = "c1"
        reaction = "unobtanium"
        "#,
    )
    .unwrap();
    let bad_out = Command::new(env!("CARGO_BIN_EXE_hadron"))
        .env("HADRON_DATA_DIR", tmp.path().join("data"))
        .env("XDG_CONFIG_HOME", tmp.path().join("cfg"))
        .arg("bench")
        .arg(&bad_suite)
        .arg("--dry-run")
        .output()
        .unwrap();
    assert!(!bad_out.status.success());
}
