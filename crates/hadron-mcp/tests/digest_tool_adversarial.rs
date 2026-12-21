use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const EXPECTED_TOOLS: &[&str] = &[
    "hadron_accelerate",
    "hadron_start",
    "hadron_poll",
    "hadron_abort",
    "hadron_status",
    "hadron_inspect_particle",
    "hadron_intervene",
    "hadron_collide_verify",
    "hadron_dream",
];

fn run_mcp_session(data_dir: &Path, home_dir: &Path, requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hadron-mcp"))
        .env("HADRON_DATA_DIR", data_dir)
        .env("HOME", home_dir)
        .env("XDG_CONFIG_HOME", home_dir.join("config"))
        .env("XDG_DATA_HOME", home_dir.join("data"))
        .env("RUST_LOG", "warn")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hadron-mcp binary");

    {
        let mut stdin = child.stdin.take().expect("take stdin");
        for req in requests {
            let line = serde_json::to_string(req).expect("serialize JSON-RPC request");
            writeln!(stdin, "{line}").expect("write JSON-RPC line");
        }
        stdin.flush().expect("flush stdin");
    }

    let output = child.wait_with_output().expect("wait on hadron-mcp");
    assert!(
        output.status.success(),
        "hadron-mcp exited non-zero ({}): stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).expect("stdout must be valid UTF-8");
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str::<Value>(line)
                .unwrap_or_else(|e| panic!("non-JSON frame on stdout ({e}): {line}"))
        })
        .collect()
}

fn init_request(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "digest-test", "version": "0.1.0" }
        }
    })
}

fn status_call(id: u64, arguments: Value) -> Value {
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

fn parse_tool_ok(resp: &Value, expected_id: u64) -> (String, Value) {
    assert_eq!(resp["jsonrpc"], json!("2.0"));
    assert_eq!(resp["id"], json!(expected_id));
    assert!(resp.get("error").is_none(), "unexpected RPC error: {resp}");
    assert_eq!(
        resp["result"]["isError"],
        json!(false),
        "expected isError=false, got: {resp}"
    );
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .expect("tool text payload")
        .to_string();
    let parsed: Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("tool payload must be valid JSON ({e}): {text}"));
    (text, parsed)
}

fn assert_empty_digest_payload(payload: &Value) {
    assert_eq!(payload["total_runs"], json!(0));
    assert_eq!(payload["extracted_runs"], json!(0));
    assert_eq!(payload["total_tokens"], json!(0));
    assert_eq!(payload["total_orbits"], json!(0));
    assert_eq!(payload["reactions"], json!([]));
    assert_eq!(payload["isotopes"], json!([]));

    let md = payload["markdown"].as_str().expect("markdown string");
    for expected in [
        "# Hadron-RS Fleet Digest",
        "## Reaction Breakdown",
        "| Reaction | Runs | Extracted | Extraction Rate | Extracted E_comp | Mean Tokens (Extr) | Mean Orbits (Extr) | Tokens | Orbits | Coulomb Ignitions |",
        "## Isotope Breakdown",
        "| Element | Z | Impulses | Tokens | Coulomb Ignitions | Skills Minted |",
    ] {
        assert!(
            md.contains(expected),
            "markdown missing expected marker '{expected}':\n{md}"
        );
    }
}

#[test]
fn tools_list_preserves_nine_tools_and_adds_optional_digest_property() {
    let tmp = TempDir::new().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&home_dir).expect("create home_dir");

    let frames = run_mcp_session(
        &data_dir,
        &home_dir,
        &[
            init_request(1),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        ],
    );
    assert_eq!(frames.len(), 2);

    let tools = frames[1]["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(
        tools.len(),
        9,
        "advertised_tools() must stay at exact length 9"
    );

    for name in EXPECTED_TOOLS {
        assert!(
            tools.iter().any(|t| t["name"].as_str() == Some(name)),
            "missing tool '{name}'"
        );
    }

    let status_tool = tools
        .iter()
        .find(|t| t["name"] == json!("hadron_status"))
        .expect("hadron_status tool");
    let schema = &status_tool["inputSchema"];
    assert!(
        schema.get("required").is_none(),
        "hadron_status must not declare required fields: {schema}"
    );

    let props = &schema["properties"];
    assert_eq!(props["run_id"]["type"], json!("string"));
    assert_eq!(props["leaderboard"]["type"], json!("boolean"));
    assert_eq!(props["digest"]["type"], json!("boolean"));
    assert_eq!(props["limit"]["type"], json!("integer"));
    assert_eq!(props["workspace_path"]["type"], json!("string"));
}

#[test]
fn digest_status_empty_fleet_is_deterministic_and_ignores_notifications() {
    let tmp = TempDir::new().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&home_dir).expect("create home_dir");

    let frames = run_mcp_session(
        &data_dir,
        &home_dir,
        &[
            init_request(1),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            status_call(2, json!({ "digest": true })),
            status_call(3, json!({ "digest": true })),
        ],
    );
    assert_eq!(frames.len(), 3, "notification must not emit a response");
    assert_eq!(frames[0]["result"]["protocolVersion"], json!("2025-03-26"));

    let (first_text, first_json) = parse_tool_ok(&frames[1], 2);
    let (second_text, second_json) = parse_tool_ok(&frames[2], 3);
    assert_empty_digest_payload(&first_json);
    assert_eq!(first_json, second_json);
    assert_eq!(first_text, second_text);
}

#[test]
fn digest_status_tolerates_edge_workspace_paths_and_corrupt_flight_logs() {
    let tmp = TempDir::new().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    let ws_corrupt = tmp.path().join("ws_corrupt");
    let regular_file = tmp.path().join("not_a_dir.txt");
    let nonexistent = tmp.path().join("does_not_exist");

    let data_run = data_dir
        .join("runs")
        .join("11111111-1111-4111-8111-111111111111");
    let ws_run = ws_corrupt
        .join(".hadron")
        .join("runs")
        .join("22222222-2222-4222-8222-222222222222");
    std::fs::create_dir_all(&home_dir).expect("create home_dir");
    std::fs::create_dir_all(&data_run).expect("create data run dir");
    std::fs::create_dir_all(&ws_run).expect("create ws run dir");
    std::fs::write(&regular_file, "placeholder").expect("write regular file");
    std::fs::write(data_run.join("events.jsonl"), "\n   \nnot json at all\n")
        .expect("write corrupt data events");
    std::fs::write(ws_run.join("events.jsonl"), "{truncated\n{\"seq\":1}\n")
        .expect("write corrupt ws events");

    let frames = run_mcp_session(
        &data_dir,
        &home_dir,
        &[
            init_request(1),
            status_call(2, json!({ "digest": true, "workspace_path": "" })),
            status_call(3, json!({ "digest": true, "workspace_path": "   " })),
            status_call(4, json!({ "digest": true, "workspace_path": nonexistent })),
            status_call(5, json!({ "digest": true, "workspace_path": regular_file })),
            status_call(6, json!({ "digest": true, "workspace_path": ws_corrupt })),
            status_call(7, json!({ "digest": true, "workspace_path": 42 })),
        ],
    );
    assert_eq!(frames.len(), 7);

    for id in 2..=7 {
        let (_, payload) = parse_tool_ok(&frames[(id - 1) as usize], id);
        assert_empty_digest_payload(&payload);
    }
}

#[test]
fn digest_dispatch_precedence_and_non_digest_regressions() {
    let tmp = TempDir::new().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&home_dir).expect("create home_dir");

    let frames = run_mcp_session(
        &data_dir,
        &home_dir,
        &[
            init_request(1),
            status_call(2, json!({})),
            status_call(3, json!({ "digest": false })),
            status_call(4, json!({ "digest": "true" })),
            status_call(5, json!({ "digest": true, "leaderboard": true })),
            status_call(6, json!({ "digest": true, "run_id": "not-a-uuid" })),
            status_call(7, json!({ "leaderboard": true })),
        ],
    );
    assert_eq!(frames.len(), 7);

    for id in 2..=4 {
        let (_, payload) = parse_tool_ok(&frames[(id - 1) as usize], id);
        assert_eq!(payload["run_count"], json!(0));
        assert!(payload.get("reactions").is_none());
        assert!(payload.get("isotopes").is_none());
        assert!(payload.get("markdown").is_none());
    }

    let (_, digest_over_lb) = parse_tool_ok(&frames[4], 5);
    assert_empty_digest_payload(&digest_over_lb);

    let (_, digest_over_run_id) = parse_tool_ok(&frames[5], 6);
    assert_empty_digest_payload(&digest_over_run_id);

    let (_, leaderboard_payload) = parse_tool_ok(&frames[6], 7);
    assert!(leaderboard_payload.get("reactions").is_none());
    assert!(leaderboard_payload.get("isotopes").is_none());
}

#[test]
fn digest_status_before_initialize_is_rejected() {
    let tmp = TempDir::new().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let home_dir = tmp.path().join("home");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&home_dir).expect("create home_dir");

    let frames = run_mcp_session(
        &data_dir,
        &home_dir,
        &[status_call(1, json!({ "digest": true }))],
    );
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0]["id"], json!(1));
    assert_eq!(frames[0]["error"]["code"], json!(-32601));
}
