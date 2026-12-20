use hadron_core::RunLeaderboard;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::tempdir;

const EXPECTED_HEADER: &str = "# Hadron-RS Run Leaderboard";
const EXPECTED_TABLE_HEADER: &str = "| Rank | Run ID | Reaction | Extracted | Ring | Mean Composite | Tokens | Orbits | Elapsed (ms) |";

fn hadron_cmd(data_dir: &Path, iso_home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hadron"));
    cmd.env("HADRON_DATA_DIR", data_dir)
        .env("HOME", iso_home)
        .env("XDG_CONFIG_HOME", iso_home)
        .env("XDG_DATA_HOME", data_dir);
    cmd
}

fn run_leaderboard(data_dir: &Path, iso_home: &Path, args: &[&str]) -> Output {
    hadron_cmd(data_dir, iso_home)
        .arg("leaderboard")
        .args(args)
        .output()
        .expect("failed to invoke hadron binary")
}

fn stdout_utf8(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).expect("stdout must be valid UTF-8")
}

#[test]
fn leaderboard_help_documents_contract_flags() {
    let tmp = tempdir().expect("tempdir");
    let out = run_leaderboard(tmp.path(), tmp.path(), &["--help"]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = stdout_utf8(&out);
    assert!(text.contains("--workspace"), "missing --workspace: {text}");
    assert!(text.contains("--limit"), "missing --limit: {text}");
    assert!(text.contains("--json"), "missing --json: {text}");
}

#[test]
fn top_level_help_preserves_existing_subcommands_and_adds_leaderboard() {
    let tmp = tempdir().expect("tempdir");
    let out = hadron_cmd(tmp.path(), tmp.path())
        .arg("--help")
        .output()
        .expect("failed to invoke hadron binary");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = stdout_utf8(&out);
    for sub in [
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
    ] {
        assert!(text.contains(sub), "missing subcommand `{sub}` in:\n{text}");
    }
}

#[test]
fn leaderboard_empty_data_dir_json_matches_schema_and_is_pretty() {
    let data_dir = tempdir().expect("data tempdir");
    let home = tempdir().expect("home tempdir");

    let out = run_leaderboard(data_dir.path(), home.path(), &["--json"]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let text = stdout_utf8(&out);
    assert!(
        text.trim().contains('\n'),
        "expected pretty-printed multi-line JSON, got: {text:?}"
    );

    let val: Value = serde_json::from_str(&text).expect("stdout must be valid JSON");
    let obj = val.as_object().expect("root JSON must be an object");
    assert_eq!(obj.len(), 3, "unexpected extra keys in {val}");
    assert_eq!(val["total_runs"], Value::from(0));
    assert_eq!(val["extracted_runs"], Value::from(0));
    assert_eq!(val["rows"], Value::Array(Vec::new()));

    let typed: RunLeaderboard =
        serde_json::from_str(&text).expect("JSON must deserialize into RunLeaderboard");
    assert_eq!(typed, RunLeaderboard::default());
}

#[test]
fn leaderboard_empty_data_dir_markdown_renders_required_sections() {
    let data_dir = tempdir().expect("data tempdir");
    let home = tempdir().expect("home tempdir");

    let out = run_leaderboard(data_dir.path(), home.path(), &[]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let text = stdout_utf8(&out);
    assert!(
        text.contains(EXPECTED_HEADER),
        "missing heading in:\n{text}"
    );
    assert!(
        text.contains(EXPECTED_TABLE_HEADER),
        "missing table header in:\n{text}"
    );
    assert!(
        text.lines().any(|line| line.trim_start().starts_with("- ")),
        "expected summary bullets in:\n{text}"
    );
    assert!(text.contains('0'), "expected zero counts in:\n{text}");
}

#[test]
fn leaderboard_workspace_without_logs_matches_empty_data_dir() {
    let data_dir = tempdir().expect("data tempdir");
    let home = tempdir().expect("home tempdir");
    let ws_plain = tempdir().expect("plain workspace");
    let ws_empty_runs = tempdir().expect("workspace with empty runs");
    fs::create_dir_all(ws_empty_runs.path().join(".hadron").join("runs"))
        .expect("create empty .hadron/runs");

    let base = run_leaderboard(data_dir.path(), home.path(), &["--json"]);
    let plain = run_leaderboard(
        data_dir.path(),
        home.path(),
        &["--workspace", &ws_plain.path().to_string_lossy(), "--json"],
    );
    let empty_runs = run_leaderboard(
        data_dir.path(),
        home.path(),
        &[
            "--workspace",
            &ws_empty_runs.path().to_string_lossy(),
            "--json",
        ],
    );

    for out in [&base, &plain, &empty_runs] {
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let base_text = stdout_utf8(&base);
    assert_eq!(stdout_utf8(&plain), base_text);
    assert_eq!(stdout_utf8(&empty_runs), base_text);
}

#[test]
fn leaderboard_ignores_empty_flight_logs_and_non_log_entries() {
    let data_dir = tempdir().expect("data tempdir");
    let home = tempdir().expect("home tempdir");
    let ws = tempdir().expect("workspace tempdir");

    for runs_root in [
        data_dir.path().join("runs"),
        ws.path().join(".hadron").join("runs"),
    ] {
        let empty_log_dir = runs_root.join("00000000-0000-0000-0000-000000000001");
        let notes_only_dir = runs_root.join("00000000-0000-0000-0000-000000000002");
        let empty_child_dir = runs_root.join("00000000-0000-0000-0000-000000000003");
        fs::create_dir_all(&empty_log_dir).expect("mkdir empty_log_dir");
        fs::create_dir_all(&notes_only_dir).expect("mkdir notes_only_dir");
        fs::create_dir_all(&empty_child_dir).expect("mkdir empty_child_dir");

        fs::write(empty_log_dir.join("events.jsonl"), b"").expect("write empty events.jsonl");
        fs::write(notes_only_dir.join("notes.txt"), b"ignored").expect("write notes.txt");
        fs::write(runs_root.join("events.jsonl"), b"{}").expect("write loose events.jsonl");
    }

    let out = run_leaderboard(
        data_dir.path(),
        home.path(),
        &["--workspace", &ws.path().to_string_lossy(), "--json"],
    );
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let typed: RunLeaderboard =
        serde_json::from_str(&stdout_utf8(&out)).expect("valid RunLeaderboard JSON");
    assert_eq!(typed, RunLeaderboard::default());
}

#[test]
fn leaderboard_limit_and_flag_order_are_deterministic() {
    let data_dir = tempdir().expect("data tempdir");
    let home = tempdir().expect("home tempdir");
    let ws = tempdir().expect("workspace tempdir");
    let ws_arg = ws.path().to_string_lossy();

    let json_a = run_leaderboard(
        data_dir.path(),
        home.path(),
        &["--workspace", &ws_arg, "--limit", "0", "--json"],
    );
    let json_b = run_leaderboard(
        data_dir.path(),
        home.path(),
        &["--json", "--limit", "5", "--workspace", &ws_arg],
    );
    let md_a = run_leaderboard(data_dir.path(), home.path(), &["--limit", "0"]);
    let md_b = run_leaderboard(data_dir.path(), home.path(), &["--limit", "0"]);

    for out in [&json_a, &json_b, &md_a, &md_b] {
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(stdout_utf8(&json_a), stdout_utf8(&json_b));
    assert_eq!(stdout_utf8(&md_a), stdout_utf8(&md_b));
    assert!(stdout_utf8(&md_a).contains(EXPECTED_HEADER));
}

#[test]
fn leaderboard_rejects_invalid_arguments() {
    let data_dir = tempdir().expect("data tempdir");
    let home = tempdir().expect("home tempdir");

    for bad_args in [
        &["--limit", "-1"][..],
        &["--limit", "notanumber"][..],
        &["--workspace"][..],
        &["--nonexistent-flag"][..],
    ] {
        let out = run_leaderboard(data_dir.path(), home.path(), bad_args);
        assert!(
            !out.status.success(),
            "expected failure for args {bad_args:?}, got stdout: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}
