use serde_json::{Value, json};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

#[tokio::test]
async fn acp_stdio_completes_initialize_session_new_and_session_cancel_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_hadron-acp");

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
        assert!(n > 0, "unexpected EOF on hadron-acp stdout");
        serde_json::from_str(line.trim()).expect("hadron-acp stdout must emit pure JSON-RPC!")
    }

    // 1. ACP v1 `initialize`
    let init = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": { "name": "zed-test", "version": "1.0.0" }
            }
        }),
    )
    .await;
    assert_eq!(init["result"]["protocolVersion"], 1);
    assert_eq!(init["result"]["agentInfo"]["name"], "hadron-acp");

    // 2. ACP v1 `session/new`
    let sess = rpc(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {
                "cwd": tmp.path(),
                "mcpServers": []
            }
        }),
    )
    .await;
    let session_id = sess["result"]["sessionId"]
        .as_str()
        .expect("session/new must return sessionId")
        .to_string();
    assert!(session_id.starts_with("hadron-sess-"));

    // 3. ACP v1 `session/cancel` notification + clean stdin EOF shutdown
    let cancel = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": { "sessionId": session_id }
    }))
    .unwrap();
    stdin
        .write_all(format!("{cancel}\n").as_bytes())
        .await
        .unwrap();
    stdin.flush().await.unwrap();
    drop(stdin);

    let status = tokio::time::timeout(std::time::Duration::from_secs(5), child.wait())
        .await
        .expect("hadron-acp should exit promptly on clean stdin EOF")
        .unwrap();
    assert!(status.success());
}
