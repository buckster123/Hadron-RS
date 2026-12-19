use crate::mcp_client::McpStdioClient;
use hadron_core::{HadronError, Result};
use std::path::{Path, PathBuf};
use tokio::process::Command;

/// Discovers `cerebro-mcp` across explicit config, `$HADRON_CEREBRO_BIN`, `PATH`,
/// `~/.local/bin`, `~/.cargo/bin`, and `/usr/local/bin` (`ApexOS-RS` standard).
pub fn discover_cerebro_binary(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(explicit) = configured
        && explicit.is_file()
    {
        return Some(explicit.to_path_buf());
    }

    if let Ok(env_bin) = std::env::var("HADRON_CEREBRO_BIN") {
        let p = PathBuf::from(env_bin);
        if p.is_file() {
            return Some(p);
        }
    }

    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            let candidate = dir.join("cerebro-mcp");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Ok(home) = std::env::var("HOME") {
        let home_dir = PathBuf::from(home);
        for rel in [".local/bin/cerebro-mcp", ".cargo/bin/cerebro-mcp"] {
            let candidate = home_dir.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let apex_bin = PathBuf::from("/usr/local/bin/cerebro-mcp");
    if apex_bin.is_file() {
        return Some(apex_bin);
    }

    None
}

/// Installs `cerebro-mcp` from `buckster123/CerebroCortex-RS` using `cargo install --git`.
pub async fn install_cerebro_from_git() -> Result<PathBuf> {
    let status = Command::new("cargo")
        .args([
            "install",
            "--git",
            "https://github.com/buckster123/CerebroCortex-RS",
            "cerebro-mcp",
        ])
        .status()
        .await
        .map_err(|e| HadronError::Memory(format!("failed launching cargo install: {e}")))?;

    if !status.success() {
        return Err(HadronError::Memory(
            "cargo install cerebro-mcp exited with non-zero status".into(),
        ));
    }

    discover_cerebro_binary(None).ok_or_else(|| {
        HadronError::Memory(
            "cargo install succeeded, but cerebro-mcp was not found in ~/.cargo/bin or PATH".into(),
        )
    })
}

/// Verifies a live stdio JSON-RPC handshake (`initialize` -> `tools/list`) against `cerebro-mcp`.
pub async fn verify_cerebro_roundtrip(binary: &Path, data_dir: &Path) -> Result<Vec<String>> {
    let client = McpStdioClient::new(binary.to_path_buf(), data_dir.to_path_buf());
    client.list_tool_names().await
}
