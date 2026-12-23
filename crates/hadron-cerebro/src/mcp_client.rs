use hadron_core::{HadronError, Result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

struct LiveChild {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// Framing-safe newline-delimited JSON-RPC 2.0 stdio client for `cerebro-mcp` with auto-reconnect.
pub struct McpStdioClient {
    binary_path: PathBuf,
    data_dir: PathBuf,
    extra_env: Vec<(String, String)>,
    next_id: AtomicU64,
    conn: Mutex<Option<LiveChild>>,
}

impl McpStdioClient {
    pub fn new(binary_path: PathBuf, data_dir: PathBuf) -> Self {
        Self::with_env(binary_path, data_dir, Vec::new())
    }

    pub fn with_env(
        binary_path: PathBuf,
        data_dir: PathBuf,
        extra_env: Vec<(String, String)>,
    ) -> Self {
        Self {
            binary_path,
            data_dir,
            extra_env,
            next_id: AtomicU64::new(1),
            conn: Mutex::new(None),
        }
    }

    pub fn binary_path(&self) -> &Path {
        &self.binary_path
    }

    pub async fn list_tool_names(&self) -> Result<Vec<String>> {
        let resp = self.request("tools/list", json!({})).await?;
        let tools = resp["tools"].as_array().ok_or_else(|| {
            HadronError::Memory("cerebro-mcp tools/list missing tools array".into())
        })?;
        Ok(tools
            .iter()
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect())
    }

    /// Invokes an MCP tool via `tools/call` and parses the JSON text block returned by `cerebro-mcp`.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value> {
        let res = self
            .request(
                "tools/call",
                json!({
                    "name": name,
                    "arguments": arguments,
                }),
            )
            .await?;

        let is_err = res["isError"].as_bool().unwrap_or(false);
        let text = res["content"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|item| item["text"].as_str())
            .unwrap_or("");

        if is_err {
            return Err(HadronError::Memory(format!(
                "cerebro-mcp tool '{name}' returned error: {text}"
            )));
        }

        if text.trim().is_empty() {
            return Ok(Value::Null);
        }

        Ok(serde_json::from_str::<Value>(text).unwrap_or_else(|_| Value::String(text.to_string())))
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let mut guard = self.conn.lock().await;
        if guard.is_none() {
            *guard = Some(self.spawn_and_handshake().await?);
        }

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let first_attempt = if let Some(live) = guard.as_mut() {
            Self::send_and_recv(live, id, method, &params).await
        } else {
            unreachable!()
        };

        match first_attempt {
            Ok(val) => Ok(val),
            Err(e) => {
                tracing::warn!(error = %e, "cerebro-mcp connection dropped; attempting reconnect");
                if let Some(mut stale) = guard.take() {
                    let _ = stale.child.kill().await;
                }
                let mut fresh = self.spawn_and_handshake().await?;
                let retry_id = self.next_id.fetch_add(1, Ordering::Relaxed);
                let out = Self::send_and_recv(&mut fresh, retry_id, method, &params).await;
                *guard = Some(fresh);
                out
            }
        }
    }

    async fn spawn_and_handshake(&self) -> Result<LiveChild> {
        std::fs::create_dir_all(&self.data_dir)?;

        let fastembed_cache = std::env::var("FASTEMBED_CACHE_DIR")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(".cache/fastembed"))
                    .unwrap_or_else(|_| self.data_dir.join("models"))
            });
        let _ = std::fs::create_dir_all(&fastembed_cache);

        let mut cmd = Command::new(&self.binary_path);
        cmd.env("CEREBRO_DATA_DIR", &self.data_dir)
            .env("FASTEMBED_CACHE_DIR", &fastembed_cache)
            .env("RUST_LOG", "warn");
        for (k, v) in &self.extra_env {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| {
            HadronError::Memory(format!(
                "failed spawning cerebro-mcp at '{}': {e}",
                self.binary_path.display()
            ))
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| HadronError::Memory("missing cerebro-mcp stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| HadronError::Memory("missing cerebro-mcp stdout".into()))?;
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "cerebro_mcp_stderr", "{line}");
                }
            });
        }

        let mut live = LiveChild {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        };

        let init_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let _ = Self::send_and_recv(
            &mut live,
            init_id,
            "initialize",
            &json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {
                    "name": "hadron-cerebro",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )
        .await?;

        // Fire-and-forget initialized notification
        let notif = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .map_err(|e| HadronError::Memory(e.to_string()))?;
        live.stdin
            .write_all(format!("{notif}\n").as_bytes())
            .await
            .map_err(|e| HadronError::Memory(format!("failed sending initialized notif: {e}")))?;
        live.stdin.flush().await?;

        Ok(live)
    }

    async fn send_and_recv(
        live: &mut LiveChild,
        id: u64,
        method: &str,
        params: &Value,
    ) -> Result<Value> {
        let frame = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|e| HadronError::Memory(e.to_string()))?;

        live.stdin
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .map_err(|e| HadronError::Memory(format!("failed writing to cerebro-mcp: {e}")))?;
        live.stdin.flush().await?;

        let mut line = String::new();
        loop {
            line.clear();
            let n = live.stdout.read_line(&mut line).await.map_err(|e| {
                HadronError::Memory(format!("failed reading cerebro-mcp stdout: {e}"))
            })?;
            if n == 0 {
                return Err(HadronError::Memory(
                    "cerebro-mcp closed stdout unexpectedly (EOF)".into(),
                ));
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let msg: Value = serde_json::from_str(trimmed).map_err(|e| {
                HadronError::Memory(format!("invalid JSON-RPC frame from cerebro-mcp: {e}"))
            })?;

            // Skip server notifications while awaiting our matching request ID
            if msg.get("id").is_none() || msg["id"].is_null() {
                continue;
            }
            if msg["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(err) = msg.get("error")
                && !err.is_null()
            {
                return Err(HadronError::Memory(format!(
                    "cerebro-mcp JSON-RPC error on '{method}': {err}"
                )));
            }
            return Ok(msg["result"].clone());
        }
    }
}
