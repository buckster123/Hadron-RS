use hadron_core::{FleetDigest, build_fleet_digest};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;
use uuid::Uuid;

fn hadron_cmd(data_dir: &Path, cwd: &Path, config_home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hadron"));
    cmd.current_dir(cwd)
        .env("HADRON_DATA_DIR", data_dir)
        .env("XDG_CONFIG_HOME", config_home)
        .env_remove("RUST_LOG");
    cmd
}

fn stdout_str(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).expect("stdout must be valid UTF-8")
}

fn stderr_str(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).expect("stderr must be valid UTF-8")
}

fn assert_markdown_schema(md: &str) {
    assert!(
        md.contains("# Hadron-RS Fleet Digest"),
        "missing digest title in markdown:\n{md}"
    );
    assert!(
        md.contains("## Reaction Breakdown"),
        "missing reaction section heading in markdown:\n{md}"
    );
    assert!(
        md.contains(
            "| Reaction | Runs | Extracted | Extraction Rate | Extracted E_comp | Mean Tokens (Extr) | Mean Orbits (Extr) | Tokens | Orbits | Coulomb Ignitions |"
        ),
        "missing reaction table header in markdown:\n{md}"
    );
    assert!(
        md.contains("## Isotope Breakdown"),
        "missing isotope section heading in markdown:\n{md}"
    );
    assert!(
        md.contains("| Element | Z | Impulses | Tokens | Coulomb Ignitions | Skills Minted |"),
        "missing isotope table header in markdown:\n{md}"
    );
    assert!(
        !md.contains("\u{1b}["),
        "markdown output must not contain ANSI escape sequences:\n{md}"
    );
}

#[test]
fn help_preserves_existing_subcommands_and_advertises_digest() {
    let temp = TempDir::new().expect("create temp dir");
    let cfg_home = temp.path().join("cfg");
    let out = hadron_cmd(temp.path(), temp.path(), &cfg_home)
        .arg("--help")
        .output()
        .expect("run hadron --help");
    assert!(
        out.status.success(),
        "hadron --help failed: {}",
        stderr_str(&out)
    );
    let help = stdout_str(&out);
    for subcmd in [
        "setup",
        "doctor",
        "models",
        "run",
        "top",
        "resume",
        "status",
        "particles",
        "inspect",
        "abort",
        "recall",
        "dream",
        "dossier",
        "leaderboard",
        "digest",
    ] {
        assert!(
            help.contains(subcmd),
            "expected subcommand `{subcmd}` in hadron --help:\n{help}"
        );
    }
    #[cfg(feature = "viz")]
    assert!(
        help.contains("viz"),
        "expected `viz` subcommand in hadron --help:\n{help}"
    );

    let digest_help_out = hadron_cmd(temp.path(), temp.path(), &cfg_home)
        .args(["digest", "--help"])
        .output()
        .expect("run hadron digest --help");
    assert!(digest_help_out.status.success());
    let digest_help = stdout_str(&digest_help_out);
    assert!(digest_help.contains("--workspace"));
    assert!(digest_help.contains("--json"));
    assert!(
        !digest_help.contains("--limit"),
        "digest subcommand must not expose leaderboard's --limit flag:\n{digest_help}"
    );

    let lb_help_out = hadron_cmd(temp.path(), temp.path(), &cfg_home)
        .args(["leaderboard", "--help"])
        .output()
        .expect("run hadron leaderboard --help");
    assert!(lb_help_out.status.success());
    let lb_help = stdout_str(&lb_help_out);
    assert!(lb_help.contains("--workspace"));
    assert!(lb_help.contains("--limit"));
    assert!(lb_help.contains("--json"));
}

#[test]
fn digest_empty_data_dir_emits_deterministic_pretty_json() {
    let data_dir = TempDir::new().expect("create data dir");
    let cwd = TempDir::new().expect("create cwd");
    let cfg_home = TempDir::new().expect("create cfg dir");

    let out1 = hadron_cmd(data_dir.path(), cwd.path(), cfg_home.path())
        .args(["digest", "--json"])
        .output()
        .expect("run hadron digest --json (1)");
    let out2 = hadron_cmd(data_dir.path(), cwd.path(), cfg_home.path())
        .args(["digest", "--json"])
        .output()
        .expect("run hadron digest --json (2)");

    assert!(
        out1.status.success(),
        "hadron digest --json failed: {}",
        stderr_str(&out1)
    );
    assert!(out2.status.success());
    assert_eq!(
        out1.stdout, out2.stdout,
        "JSON output must be deterministic"
    );

    let raw = stdout_str(&out1);
    assert!(raw.contains('\n'), "JSON output must be pretty-printed");
    assert!(raw.contains("  "), "JSON output must be indented");

    let val: Value = serde_json::from_str(&raw).expect("stdout must be valid JSON");
    let obj = val.as_object().expect("digest JSON must be an object");
    let keys: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
    let expected_keys: BTreeSet<&str> = [
        "total_runs",
        "extracted_runs",
        "extraction_rate",
        "total_tokens",
        "cloud_tokens",
        "local_tokens",
        "local_offload_pct",
        "unclassified_tokens",
        "total_orbits",
        "total_coulomb_ignitions",
        "total_cross_crate_backtracks",
        "reactions",
        "isotopes",
    ]
    .into_iter()
    .collect();
    assert_eq!(keys, expected_keys);

    let parsed: FleetDigest = serde_json::from_str(&raw).expect("deserialize FleetDigest");
    let expected = build_fleet_digest(&[]);
    assert_eq!(parsed, expected);
    assert_eq!(
        raw.trim_end(),
        expected.to_json().expect("serialize expected").trim_end()
    );
}

#[test]
fn digest_empty_data_dir_emits_deterministic_markdown_matching_core() {
    let data_dir = TempDir::new().expect("create data dir");
    let cwd = TempDir::new().expect("create cwd");
    let cfg_home = TempDir::new().expect("create cfg dir");

    let out1 = hadron_cmd(data_dir.path(), cwd.path(), cfg_home.path())
        .arg("digest")
        .output()
        .expect("run hadron digest (1)");
    let out2 = hadron_cmd(data_dir.path(), cwd.path(), cfg_home.path())
        .arg("digest")
        .output()
        .expect("run hadron digest (2)");

    assert!(
        out1.status.success(),
        "hadron digest failed: {}",
        stderr_str(&out1)
    );
    assert!(out2.status.success());
    assert_eq!(
        out1.stdout, out2.stdout,
        "Markdown output must be deterministic"
    );

    let md = stdout_str(&out1);
    assert_markdown_schema(&md);
    assert_eq!(
        md.trim_end(),
        FleetDigest::default().to_markdown().trim_end()
    );
}

#[test]
fn digest_handles_missing_data_dir_and_empty_or_stray_run_entries() {
    let temp = TempDir::new().expect("create temp dir");
    let missing_data = temp.path().join("never-created-data-dir");
    let cwd = temp.path().join("cwd");
    let cfg_home = temp.path().join("cfg");
    fs::create_dir_all(&cwd).expect("create cwd");

    let missing_out = hadron_cmd(&missing_data, &cwd, &cfg_home)
        .args(["digest", "--json"])
        .output()
        .expect("run digest with missing HADRON_DATA_DIR");
    assert!(
        missing_out.status.success(),
        "missing HADRON_DATA_DIR should succeed: {}",
        stderr_str(&missing_out)
    );
    let missing_digest: FleetDigest =
        serde_json::from_str(&stdout_str(&missing_out)).expect("parse missing-dir JSON");
    assert_eq!(missing_digest, FleetDigest::default());

    let ws_spaces = temp.path().join("workspace with spaces");
    fs::create_dir_all(ws_spaces.join(".hadron/runs")).expect("create workspace runs dir");
    let data_dir = temp.path().join("data");
    let orphan_run = data_dir.join("runs").join(Uuid::new_v4().to_string());
    fs::create_dir_all(&orphan_run).expect("create orphan run dir");
    fs::write(data_dir.join("runs/README.txt"), "stray file").expect("write stray file");

    let ws_json_out = hadron_cmd(&data_dir, &cwd, &cfg_home)
        .args(["digest", "--workspace"])
        .arg(&ws_spaces)
        .arg("--json")
        .output()
        .expect("run digest with workspace and stray entries");
    assert!(
        ws_json_out.status.success(),
        "digest with workspace/stray entries failed: {}",
        stderr_str(&ws_json_out)
    );
    let ws_digest: FleetDigest =
        serde_json::from_str(&stdout_str(&ws_json_out)).expect("parse workspace JSON");
    assert_eq!(ws_digest, FleetDigest::default());

    let ws_md_out = hadron_cmd(&data_dir, &cwd, &cfg_home)
        .args(["digest", "--workspace"])
        .arg(&ws_spaces)
        .output()
        .expect("run digest markdown with workspace");
    assert!(ws_md_out.status.success());
    assert_markdown_schema(&stdout_str(&ws_md_out));

    let same_dir_out = hadron_cmd(&data_dir, &cwd, &cfg_home)
        .args(["digest", "--workspace"])
        .arg(&data_dir)
        .arg("--json")
        .output()
        .expect("run digest with workspace equal to data_dir");
    assert!(same_dir_out.status.success());
    let same_digest: FleetDigest =
        serde_json::from_str(&stdout_str(&same_dir_out)).expect("parse same-dir JSON");
    assert_eq!(same_digest, FleetDigest::default());
}

#[test]
fn digest_rejects_invalid_and_leaderboard_only_flags() {
    let temp = TempDir::new().expect("create temp dir");
    let cfg_home = temp.path().join("cfg");

    for bad_args in [
        &["digest", "--limit", "5"][..],
        &["digest", "--unknown-flag"][..],
        &["digest", "--workspace"][..],
    ] {
        let out = hadron_cmd(temp.path(), temp.path(), &cfg_home)
            .args(bad_args)
            .output()
            .expect("run hadron with invalid digest args");
        assert!(
            !out.status.success(),
            "expected failure for args {bad_args:?}, got stdout: {}",
            stdout_str(&out)
        );
        assert!(
            !stderr_str(&out).trim().is_empty(),
            "expected error message on stderr for args {bad_args:?}"
        );
    }
}
