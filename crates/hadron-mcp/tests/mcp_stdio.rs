use serde_json::{Value, json};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::Command;

async fn init_git_repo(dir: &Path) {
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "hadron@test.local"][..],
        &["config", "user.name", "Hadron Test"][..],
        &["add", "."][..],
        &["commit", "-q", "-m", "init"][..],
    ] {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .await
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed");
    }
}

/// Spawns a local hanging HTTP endpoint simulating a slow RF Cavity provider so we can test
/// `hadron_start` -> `hadron_poll` -> preemptive `hadron_abort` (`CancellationToken`) offline.
async fn spawn_hanging_llm_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut tmp = [0u8; 1024];
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                let req_head = String::from_utf8_lossy(&tmp[..n]);
                if req_head.starts_with("GET /v1/models") {
                    let body =
                        r#"{"object":"list","data":[{"id":"mock-rf-worker","owned_by":"test"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                }
                // Hold POST completion socket open for 60s until `hadron_abort` drops the reqwest future!
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            });
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn mcp_stdio_handles_discover_lists_nine_tools_verifies_and_drives_async_start_poll_abort() {
    let tmp = tempfile::tempdir().unwrap();
    let sample_crate = tmp.path().join("sample");
    std::fs::create_dir_all(sample_crate.join("src")).unwrap();
    std::fs::write(
        sample_crate.join("Cargo.toml"),
        "[package]\nname = \"mcp-sample\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(
        sample_crate.join("src/lib.rs"),
        "pub fn square(x: u32) -> u32 { x * x }\n#[cfg(test)]\nmod tests { #[test] fn t() { assert_eq!(super::square(4), 16); } }\n",
    )
    .unwrap();
    init_git_repo(&sample_crate).await;

    let fake_llm_url = spawn_hanging_llm_server().await;

    let bin = env!("CARGO_BIN_EXE_hadron-mcp");
    let mut child = Command::new(bin)
        .env("HADRON_DATA_DIR", tmp.path().join("hadron_data"))
        .env("HADRON_CEREBRO_MODE", "mock")
        .env("HADRON_LLM_PROVIDER", "openai_compat")
        .env("HADRON_LLM_BASE_URL", &fake_llm_url)
        .env("HADRON_MODEL", "mock-rf-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    async fn rpc(
        stdin: &mut tokio::process::ChildStdin,
        stdout: &mut BufReader<tokio::process::ChildStdout>,
        req: Value,
    ) -> Value {
        let s = serde_json::to_string(&req).unwrap();
        stdin.write_all(format!("{s}\n").as_bytes()).await.unwrap();
        stdin.flush().await.unwrap();
        let mut line = String::new();
        let n = stdout.read_line(&mut line).await.unwrap();
        assert!(n > 0, "unexpected EOF on hadron-mcp stdout");
        serde_json::from_str(line.trim()).expect("stdout must contain ONLY valid JSON-RPC frames!")
    }

    // 1. Pre-initialize AGY CLI `server/discover` fallback probe MUST NOT crash or block initialize!
    let pre = rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{}}),
    )
    .await;
    assert_eq!(pre["error"]["code"], -32601);

    // 2. Initialize handshake
    let init = rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
    )
    .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "hadron-mcp");

    // 3. tools/list -> all 9 tools present (including hadron_start, hadron_poll, hadron_abort)
    let list = rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}),
    )
    .await;
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9);
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "hadron_accelerate",
        "hadron_start",
        "hadron_poll",
        "hadron_abort",
        "hadron_status",
        "hadron_inspect_particle",
        "hadron_intervene",
        "hadron_collide_verify",
        "hadron_dream",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }

    // 4. hadron_status with zero stdout noise
    let st = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc":"2.0",
            "id":4,
            "method":"tools/call",
            "params":{"name":"hadron_status","arguments":{}}
        }),
    )
    .await;
    assert_eq!(st["result"]["isError"], false);
    let st_payload: Value =
        serde_json::from_str(st["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        st_payload["distill"]["enabled"],
        json!(false),
        "distill harvesting must report strictly opt-in (false) by default in hadron_status"
    );

    // 5. hadron_collide_verify running real Landlock Collimator + Detector over MCP!
    let verify = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc":"2.0",
            "id":5,
            "method":"tools/call",
            "params":{
                "name":"hadron_collide_verify",
                "arguments":{
                    "workspace_path": sample_crate,
                    "module_path": "src/lib.rs"
                }
            }
        }),
    )
    .await;
    assert_eq!(verify["result"]["isError"], false);
    let body: Value =
        serde_json::from_str(verify["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["kinetic"], 1.0);
    assert_eq!(body["detector"]["passed"], true);

    // 6. ApexOS-RS async supervisor lifecycle: `hadron_start` -> `hadron_poll(since_seq)` -> `hadron_abort`!
    let t_start = std::time::Instant::now();
    let started = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc":"2.0",
            "id":6,
            "method":"tools/call",
            "params":{
                "name":"hadron_start",
                "arguments":{
                    "task":"Implement saturating cube helper",
                    "workspace_path": sample_crate,
                    "target_ring": "ps"
                }
            }
        }),
    )
    .await;
    assert!(
        t_start.elapsed() < std::time::Duration::from_millis(250),
        "hadron_start must return non-blocking handle quickly, took {:?}",
        t_start.elapsed()
    );
    assert_eq!(started["result"]["isError"], false);
    let start_body: Value =
        serde_json::from_str(started["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(start_body["status"], "circulating");
    let run_id = start_body["run_id"].as_str().unwrap().to_string();
    assert_eq!(start_body["bunch_id"].as_str().unwrap(), run_id);
    let events_path = std::path::PathBuf::from(start_body["events_path"].as_str().unwrap());
    assert!(events_path.is_file(), "events.jsonl must exist immediately");
    assert_eq!(
        std::fs::read_to_string(sample_crate.join(".hadron/.gitignore")).unwrap(),
        "*\n"
    );

    // Poll until background task reaches Linac RF Cavity (`next_seq >= 3`)
    let mut seq_cursor = 0u64;
    for _ in 0..40 {
        let polled = rpc(
            &mut stdin,
            &mut stdout,
            json!({
                "jsonrpc":"2.0",
                "id":7,
                "method":"tools/call",
                "params":{
                    "name":"hadron_poll",
                    "arguments":{
                        "run_id": run_id,
                        "since_seq": 0
                    }
                }
            }),
        )
        .await;
        assert_eq!(polled["result"]["isError"], false);
        let poll_body: Value =
            serde_json::from_str(polled["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(poll_body["status"], "circulating");
        seq_cursor = poll_body["next_seq"].as_u64().unwrap();
        if seq_cursor >= 3 {
            assert_eq!(poll_body["current_ring"], "linac");
            assert_eq!(poll_body["phase"], "circulating");
            assert!(!poll_body["events"].as_array().unwrap().is_empty());
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        seq_cursor >= 3,
        "expected RunStarted + bootstrap + ParticleSpawned/OctantEntered events, got seq={seq_cursor}"
    );

    // Incremental cursor poll with `since_seq = seq_cursor` must return 0 duplicate events!
    let empty_delta = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc":"2.0",
            "id":8,
            "method":"tools/call",
            "params":{
                "name":"hadron_poll",
                "arguments":{
                    "bunch_id": run_id,
                    "since_seq": seq_cursor
                }
            }
        }),
    )
    .await;
    let delta_body: Value = serde_json::from_str(
        empty_delta["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(delta_body["events"].as_array().unwrap().is_empty());

    // Preemptive `hadron_abort` MUST cancel the 60s hanging RF HTTP request in < 1s!
    let t_abort = std::time::Instant::now();
    let aborted = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc":"2.0",
            "id":9,
            "method":"tools/call",
            "params":{
                "name":"hadron_abort",
                "arguments":{
                    "run_id": run_id,
                    "note": "ApexOS supervisor cancellation test"
                }
            }
        }),
    )
    .await;
    assert!(
        t_abort.elapsed() < std::time::Duration::from_secs(2),
        "hadron_abort must preempt hanging HTTP RF socket immediately, took {:?}",
        t_abort.elapsed()
    );
    assert_eq!(aborted["result"]["isError"], false);
    let abort_body: Value =
        serde_json::from_str(aborted["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(abort_body["status"], "aborted");

    // Final `hadron_poll` from `seq_cursor` must observe `status == "aborted"`, `phase == "beam_dumped"`,
    // and the terminal `algedonic_alert` + `run_completed` events!
    let final_poll = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc":"2.0",
            "id":10,
            "method":"tools/call",
            "params":{
                "name":"hadron_poll",
                "arguments":{
                    "run_id": run_id,
                    "since_seq": seq_cursor
                }
            }
        }),
    )
    .await;
    let final_body: Value =
        serde_json::from_str(final_poll["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(final_body["status"], "aborted");
    assert_eq!(final_body["phase"], "beam_dumped");
    assert!(final_body["s3_ema_sparkline"].is_array());
    assert!(final_body["feed"].is_array());
    assert!(final_body["cognitive"].is_object());
    assert!(final_body["next_seq"].as_u64().unwrap() > seq_cursor);
    let tail_events = final_body["events"].as_array().unwrap();
    assert!(
        tail_events
            .iter()
            .any(|e| e["event"]["type"] == "run_completed" && e["event"]["extracted"] == false),
        "expected terminal run_completed(extracted=false) event in tail: {tail_events:?}"
    );

    // `hadron_status` with `dossier: true` folds `events.jsonl` into `RunDossier` JSON + Markdown!
    let dossier_resp = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc":"2.0",
            "id":11,
            "method":"tools/call",
            "params":{
                "name":"hadron_status",
                "arguments":{
                    "run_id": run_id,
                    "dossier": true
                }
            }
        }),
    )
    .await;
    let dossier_body: Value = serde_json::from_str(
        dossier_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(dossier_body["run_id"].as_str().unwrap(), run_id);
    assert!(dossier_body["dossier"].is_object());
    assert!(
        dossier_body["markdown"]
            .as_str()
            .unwrap()
            .contains(&run_id.to_string())
    );
}
