use serde_json::{Value, json};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

#[tokio::test]
async fn mcp_stdio_handles_discover_probe_lists_six_tools_and_verifies_module_cleanly() {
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

    let bin = env!("CARGO_BIN_EXE_hadron-mcp");
    let mut child = Command::new(bin)
        .env("HADRON_DATA_DIR", tmp.path().join("hadron_data"))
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

    // 3. tools/list -> all 6 tools present
    let list = rpc(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}),
    )
    .await;
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 6);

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
}
