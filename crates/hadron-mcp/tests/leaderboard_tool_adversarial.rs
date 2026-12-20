use chrono::Utc;
use hadron_core::{RingKind, RunStateSnapshot, save_run_snapshot};
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::tempdir;
use uuid::Uuid;

const EXPECTED_MD_HEADER: &str = "# Hadron-RS Run Leaderboard";
const EXPECTED_TABLE_HEADER: &str = "| Rank | Run ID | Reaction | Extracted | Ring | Mean Composite | Tokens | Orbits | Elapsed (ms) |";

fn run_mcp_session_raw(data_dir: &Path, lines: &[String]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hadron-mcp"))
        .env("HADRON_DATA_DIR", data_dir)
        .env("XDG_CONFIG_HOME", data_dir.join("xdg_config"))
        .env("RUST_LOG", "warn")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hadron-mcp binary");

    if let Some(mut stdin) = child.stdin.take() {
        for line in lines {
            writeln!(stdin, "{line}").expect("write JSON-RPC line to stdin");
        }
        stdin.flush().expect("flush hadron-mcp stdin");
    }

    let output = child.wait_with_output().expect("wait for hadron-mcp exit");
    assert!(
        output.status.success(),
        "hadron-mcp exited with {:?}; stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).expect("stdout must be valid UTF-8");
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let parsed: Value = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("stdout frame must be valid JSON ({e}): {line}"));
            assert_eq!(parsed["jsonrpc"], "2.0", "missing jsonrpc 2.0 envelope");
            parsed
        })
        .collect()
}

fn run_mcp_session(data_dir: &Path, frames: &[Value]) -> Vec<Value> {
    let raw: Vec<String> = frames
        .iter()
        .map(|v| serde_json::to_string(v).expect("serialize frame"))
        .collect();
    run_mcp_session_raw(data_dir, &raw)
}

fn init_frame(id: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "leaderboard-adversarial", "version": "0.1.0" }
        }
    })
}

fn status_call_frame(id: Value, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": "hadron_status",
            "arguments": arguments
        }
    })
}

fn parse_tool_ok_payload(resp: &Value) -> Value {
    assert_eq!(
        resp["result"]["isError"], false,
        "expected isError=false, got: {resp}"
    );
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .expect("tool_ok must include text content");
    serde_json::from_str(text)
        .unwrap_or_else(|e| panic!("tool_ok content must be valid JSON ({e}): {text}"))
}

fn assert_leaderboard_payload_shape(payload: &Value) {
    assert!(
        payload["total_runs"].is_u64(),
        "total_runs must be u64: {payload}"
    );
    assert!(
        payload["extracted_runs"].is_u64(),
        "extracted_runs must be u64: {payload}"
    );
    assert!(payload["rows"].is_array(), "rows must be array: {payload}");
    let md = payload["markdown"]
        .as_str()
        .expect("markdown field must be a string");
    assert!(md.contains(EXPECTED_MD_HEADER), "missing heading in: {md}");
    assert!(
        md.contains(EXPECTED_TABLE_HEADER),
        "missing table header in: {md}"
    );
}

#[test]
fn tools_list_keeps_exact_nine_tools_and_exposes_leaderboard_schema() {
    let data_dir = tempdir().expect("temp data dir");
    let responses = run_mcp_session(
        data_dir.path(),
        &[
            init_frame(json!(1)),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
        ],
    );

    assert_eq!(responses.len(), 2, "notification must not emit a response");
    let tools = responses[1]["result"]["tools"]
        .as_array()
        .expect("tools must be an array");
    assert_eq!(tools.len(), 9, "must preserve exact 9-tool contract");

    let status_tool = tools
        .iter()
        .find(|t| t["name"] == "hadron_status")
        .expect("hadron_status must be advertised");
    let props = &status_tool["inputSchema"]["properties"];
    assert_eq!(props["leaderboard"]["type"], "boolean");
    assert_eq!(props["limit"]["type"], "integer");
    assert_eq!(props["workspace_path"]["type"], "string");
    assert!(
        status_tool["inputSchema"].get("required").is_none(),
        "leaderboard options on hadron_status must remain optional"
    );
}

#[test]
fn leaderboard_status_handles_missing_and_empty_workspace_paths() {
    let data_dir = tempdir().expect("temp data dir");
    let missing_ws = data_dir.path().join("does_not_exist");
    let responses = run_mcp_session(
        data_dir.path(),
        &[
            init_frame(json!(1)),
            status_call_frame(json!("lb-missing-runs"), json!({ "leaderboard": true })),
            status_call_frame(
                json!("lb-missing-ws"),
                json!({ "leaderboard": true, "workspace_path": missing_ws }),
            ),
            status_call_frame(
                json!("lb-empty-ws"),
                json!({ "leaderboard": true, "workspace_path": "" }),
            ),
        ],
    );

    assert_eq!(responses.len(), 4);
    assert_eq!(responses[1]["id"], "lb-missing-runs");
    assert_eq!(responses[2]["id"], "lb-missing-ws");
    assert_eq!(responses[3]["id"], "lb-empty-ws");

    for resp in &responses[1..] {
        let payload = parse_tool_ok_payload(resp);
        assert_leaderboard_payload_shape(&payload);
        assert_eq!(payload["total_runs"], 0);
        assert_eq!(payload["extracted_runs"], 0);
        assert_eq!(payload["rows"], json!([]));
    }
}

#[test]
fn leaderboard_status_ignores_snapshots_and_empty_flight_logs_while_preserving_default_status() {
    let data_dir = tempdir().expect("temp data dir");
    let ws_dir = tempdir().expect("temp workspace dir");
    let run_id = Uuid::new_v4();

    let snap = RunStateSnapshot {
        run_id,
        task: "snapshot-only run".to_string(),
        workspace_path: ws_dir.path().to_path_buf(),
        target_ring: RingKind::Lhc,
        reaction: Some("triple_alpha".to_string()),
        status: "extracted".to_string(),
        bunches: Vec::new(),
        particles: Vec::new(),
        pid_output: 0.0,
        active_permits: 2,
        current_diff_cap: 120,
        total_tokens_used: 42,
        extracted_branch: None,
        algedonic_alerts: Vec::new(),
        updated_at: Utc::now(),
    };
    save_run_snapshot(data_dir.path(), &snap).expect("save snapshot");

    let data_run_dir = data_dir.path().join("runs").join(run_id.to_string());
    std::fs::create_dir_all(&data_run_dir).expect("create data run dir");
    std::fs::write(data_run_dir.join("events.jsonl"), "").expect("write empty data events.jsonl");
    std::fs::write(data_dir.path().join("runs").join("stray.txt"), "ignore me")
        .expect("write stray file");

    let ws_run_dir = ws_dir
        .path()
        .join(".hadron")
        .join("runs")
        .join(run_id.to_string());
    std::fs::create_dir_all(&ws_run_dir).expect("create ws run dir");
    std::fs::write(ws_run_dir.join("events.jsonl"), "").expect("write empty ws events.jsonl");

    let responses = run_mcp_session(
        data_dir.path(),
        &[
            init_frame(json!(1)),
            status_call_frame(json!(2), json!({})),
            status_call_frame(json!(3), json!({ "leaderboard": false })),
            status_call_frame(json!(4), json!({ "leaderboard": "true" })),
            status_call_frame(json!(5), json!({ "leaderboard": true })),
            status_call_frame(
                json!(6),
                json!({ "leaderboard": true, "workspace_path": ws_dir.path() }),
            ),
        ],
    );

    assert_eq!(responses.len(), 6);
    for resp in &responses[1..=3] {
        let payload = parse_tool_ok_payload(resp);
        assert_eq!(
            payload["run_count"], 1,
            "non-leaderboard path must list snapshot"
        );
        assert!(payload.get("markdown").is_none());
    }
    for resp in &responses[4..=5] {
        let payload = parse_tool_ok_payload(resp);
        assert_leaderboard_payload_shape(&payload);
        assert_eq!(payload["total_runs"], 0);
        assert_eq!(payload["extracted_runs"], 0);
        assert_eq!(payload["rows"], json!([]));
    }
}

#[test]
fn leaderboard_status_precedence_and_limit_edge_cases() {
    let data_dir = tempdir().expect("temp data dir");
    let responses = run_mcp_session(
        data_dir.path(),
        &[
            init_frame(json!(1)),
            status_call_frame(json!(2), json!({ "run_id": "not-a-uuid" })),
            status_call_frame(
                json!(3),
                json!({ "leaderboard": true, "run_id": "not-a-uuid" }),
            ),
            status_call_frame(json!(4), json!({ "leaderboard": true, "limit": 0 })),
            status_call_frame(json!(5), json!({ "leaderboard": true, "limit": -5 })),
            status_call_frame(json!(6), json!({ "leaderboard": true, "limit": "two" })),
            status_call_frame(json!(7), json!({ "leaderboard": true, "limit": 10 })),
        ],
    );

    assert_eq!(responses.len(), 7);
    assert_eq!(responses[1]["result"]["isError"], true);

    for resp in &responses[2..] {
        let payload = parse_tool_ok_payload(resp);
        assert_leaderboard_payload_shape(&payload);
        assert_eq!(payload["total_runs"], 0);
        assert_eq!(payload["extracted_runs"], 0);
        assert_eq!(payload["rows"], json!([]));
    }
}

#[test]
fn pre_initialize_and_malformed_frames_preserve_jsonrpc_contract() {
    let data_dir = tempdir().expect("temp data dir");
    let raw_lines = vec![
        serde_json::to_string(&status_call_frame(json!(1), json!({ "leaderboard": true })))
            .expect("serialize"),
        "{not valid json".to_string(),
        serde_json::to_string(&init_frame(json!(2))).expect("serialize"),
        serde_json::to_string(&status_call_frame(json!(3), json!({ "leaderboard": true })))
            .expect("serialize"),
    ];

    let responses = run_mcp_session_raw(data_dir.path(), &raw_lines);
    assert_eq!(responses.len(), 4);
    assert_eq!(responses[0]["error"]["code"], -32601);
    assert_eq!(responses[1]["error"]["code"], -32700);
    assert_eq!(responses[2]["id"], 2);

    let payload = parse_tool_ok_payload(&responses[3]);
    assert_leaderboard_payload_shape(&payload);
    assert_eq!(payload["total_runs"], 0);
}
