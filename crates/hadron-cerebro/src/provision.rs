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

/// Live `hadron doctor` diagnostic summary for `cerebro-mcp` (`D17` topology + `D18` `cerebro-infer`).
#[derive(Debug, Clone, Default)]
pub struct CerebroDoctorProbe {
    pub tool_names: Vec<String>,
    pub infer_models_cached: Vec<String>,
    pub topology_enabled: bool,
    pub jepa_enabled: bool,
}

/// Discovers cached pure-Rust `cerebro-infer` `.safetensors` models under `$CEREBRO_MODEL_CACHE`
/// or `~/.cache/cerebro-models` (`D18` / `D23.1`).
pub fn discover_cerebro_infer_models() -> Vec<String> {
    let cache_root = std::env::var("CEREBRO_MODEL_CACHE")
        .ok()
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".cache/cerebro-models"))
        });
    let Some(root) = cache_root.filter(|p| p.is_dir()) else {
        return Vec::new();
    };
    let mut models = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir()
                && std::fs::read_dir(&path).is_ok_and(|mut sub| {
                    sub.any(|f| {
                        f.ok()
                            .and_then(|e| e.path().extension().map(|x| x == "safetensors"))
                            .unwrap_or(false)
                    })
                })
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                models.push(name.to_string());
            }
        }
    }
    models.sort();
    models
}

/// Verifies a live stdio JSON-RPC handshake (`initialize` -> `tools/list`) against `cerebro-mcp`.
pub async fn verify_cerebro_roundtrip(binary: &Path, data_dir: &Path) -> Result<Vec<String>> {
    let client = McpStdioClient::new(binary.to_path_buf(), data_dir.to_path_buf());
    client.list_tool_names().await
}

/// Probes `cerebro-mcp` tool count, `D17` flag-complex topology, `D13` Micro-JEPA, and `D18`
/// pure-Rust `cerebro-infer` `.safetensors` cache readiness in one stdio session (`D23.1`).
pub async fn probe_cerebro_doctor(binary: &Path, data_dir: &Path) -> Result<CerebroDoctorProbe> {
    let client = McpStdioClient::new(binary.to_path_buf(), data_dir.to_path_buf());
    let tool_names = client.list_tool_names().await?;
    let (topology_enabled, jepa_enabled) = match client
        .call_tool("cortex_stats", serde_json::json!({}))
        .await
    {
        Ok(val) => (
            val["topology"]["enabled"].as_bool().unwrap_or(false),
            val["jepa"]["enabled"].as_bool().unwrap_or(false),
        ),
        Err(_) => (false, false),
    };
    Ok(CerebroDoctorProbe {
        tool_names,
        infer_models_cached: discover_cerebro_infer_models(),
        topology_enabled,
        jepa_enabled,
    })
}
