use crate::mcp_client::McpStdioClient;
use crate::provision::discover_cerebro_binary;
use async_trait::async_trait;
use hadron_core::{
    CerebroMemoryType, CerebroMode, DreamReport, HadronConfig, HadronError, MemoryPort,
    RecallQuery, RecalledMemory, RememberRequest, Result, StoreSkillRequest,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tokio::sync::OnceCell;
use uuid::Uuid;

/// Outcome of probing `CerebroMode::Auto` against a running `cerebro-api` daemon and local `cerebro-mcp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CerebroProbeResult {
    SharedHttp {
        api_url: String,
    },
    FallbackMcpStdio {
        reason: String,
        binary_path: PathBuf,
    },
    MissingFallbackBinary {
        http_reason: String,
    },
}

/// Probes `cfg.cerebro.api_url/health` (`1500 ms` timeout, authenticated when token env is set)
/// and reports whether `CerebroMode::Auto` binds `HttpApiAdapter` or falls back to `McpStdioAdapter`.
pub async fn probe_auto_transport(cfg: &HadronConfig) -> CerebroProbeResult {
    let token = std::env::var(&cfg.cerebro.api_token_env)
        .ok()
        .filter(|s| !s.trim().is_empty());
    let http_reason = match HttpApiAdapter::new(cfg.cerebro.api_url.clone(), token) {
        Ok(http) => match http.probe_health().await {
            Ok(()) => {
                return CerebroProbeResult::SharedHttp {
                    api_url: cfg.cerebro.api_url.clone(),
                };
            }
            Err(reason) => reason,
        },
        Err(e) => e.to_string(),
    };

    match discover_cerebro_binary(cfg.cerebro.binary_path.as_deref()) {
        Some(binary_path) => CerebroProbeResult::FallbackMcpStdio {
            reason: http_reason,
            binary_path,
        },
        None => CerebroProbeResult::MissingFallbackBinary { http_reason },
    }
}

/// Factory creating the configured `MemoryPort` (`AutoMemoryAdapter`, `McpStdioAdapter`,
/// `HttpApiAdapter`, or `InMemoryMockAdapter`).
pub fn build_memory_adapter(cfg: &HadronConfig) -> Result<Arc<dyn MemoryPort>> {
    match cfg.cerebro.mode {
        CerebroMode::Auto => Ok(Arc::new(AutoMemoryAdapter::new(cfg.clone()))),
        CerebroMode::Mock => Ok(Arc::new(InMemoryMockAdapter::new())),
        CerebroMode::Http => {
            let token = std::env::var(&cfg.cerebro.api_token_env)
                .ok()
                .filter(|s| !s.trim().is_empty());
            Ok(Arc::new(HttpApiAdapter::new(
                cfg.cerebro.api_url.clone(),
                token,
            )?))
        }
        CerebroMode::McpStdio => {
            let bin = discover_cerebro_binary(cfg.cerebro.binary_path.as_deref()).ok_or_else(|| {
                HadronError::Memory(
                    "cerebro-mcp binary not found (run `hadron setup --install-cerebro` or set HADRON_CEREBRO_BIN)".into(),
                )
            })?;
            let data_dir = cfg.effective_cerebro_data_dir();
            Ok(Arc::new(McpStdioAdapter::new(bin, data_dir)))
        }
    }
}

// ---------------------------------------------------------------------------
// 0. AutoMemoryAdapter (Zero-Duplicate-RAM HTTP Probe -> MCP Stdio Fallback)
// ---------------------------------------------------------------------------

pub struct AutoMemoryAdapter {
    cfg: HadronConfig,
    resolved: OnceCell<Arc<dyn MemoryPort>>,
}

impl AutoMemoryAdapter {
    pub fn new(cfg: HadronConfig) -> Self {
        Self {
            cfg,
            resolved: OnceCell::new(),
        }
    }

    async fn inner(&self) -> Result<&Arc<dyn MemoryPort>> {
        self.resolved
            .get_or_try_init(|| async {
                let token = std::env::var(&self.cfg.cerebro.api_token_env)
                    .ok()
                    .filter(|s| !s.trim().is_empty());
                let http = HttpApiAdapter::new(self.cfg.cerebro.api_url.clone(), token)?;
                match http.probe_health().await {
                    Ok(()) => {
                        tracing::info!(
                            api_url = %self.cfg.cerebro.api_url,
                            "CerebroMode::Auto bound shared HttpApiAdapter (0 MB extra BGE RSS)"
                        );
                        Ok(Arc::new(http) as Arc<dyn MemoryPort>)
                    }
                    Err(reason) => {
                        tracing::info!(
                            api_url = %self.cfg.cerebro.api_url,
                            %reason,
                            "CerebroMode::Auto falling back to McpStdioAdapter"
                        );
                        let bin = discover_cerebro_binary(self.cfg.cerebro.binary_path.as_deref())
                            .ok_or_else(|| {
                                HadronError::Memory(format!(
                                    "CerebroMode::Auto unavailable: cerebro-api {} failed health check ({reason}) and cerebro-mcp binary not found (run `hadron setup --install-cerebro` or set HADRON_CEREBRO_BIN)",
                                    self.cfg.cerebro.api_url
                                ))
                            })?;
                        Ok(Arc::new(McpStdioAdapter::new(
                            bin,
                            self.cfg.effective_cerebro_data_dir(),
                        )) as Arc<dyn MemoryPort>)
                    }
                }
            })
            .await
    }
}

#[async_trait]
impl MemoryPort for AutoMemoryAdapter {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String> {
        self.inner().await?.bootstrap_session(query, agent_id).await
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        self.inner().await?.remember(req).await
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledMemory>> {
        self.inner().await?.recall(query).await
    }

    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
        self.inner().await?.store_repair_skill(req).await
    }

    async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
        self.inner()
            .await?
            .record_skill_outcome(procedure_id, won)
            .await
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        self.inner().await?.ingest_reference_file(path, tags).await
    }

    async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
        self.inner().await?.trigger_dream(agent_id).await
    }
}

// ---------------------------------------------------------------------------
// 1. McpStdioAdapter (Out-of-process cerebro-mcp over stdio JSON-RPC)
// ---------------------------------------------------------------------------

pub struct McpStdioAdapter {
    client: McpStdioClient,
}

impl McpStdioAdapter {
    pub fn new(binary_path: std::path::PathBuf, data_dir: std::path::PathBuf) -> Self {
        Self {
            client: McpStdioClient::new(binary_path, data_dir),
        }
    }

    pub fn client(&self) -> &McpStdioClient {
        &self.client
    }
}

#[async_trait]
impl MemoryPort for McpStdioAdapter {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String> {
        let val = self
            .client
            .call_tool(
                "cognitive_bootstrap",
                json!({
                    "query": query,
                    "agent_id": agent_id,
                    "mode": "standard",
                }),
            )
            .await?;
        Ok(val["assembled_block"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| val.to_string()))
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        let (agent_id, visibility) = req.scope.wire_agent_and_visibility();
        let mut args = json!({
            "content": req.content,
            "memory_type": req.memory_type.as_str(),
            "tags": req.tags,
            "agent_id": agent_id,
            "visibility": visibility,
        });
        if let Some(sal) = req.salience {
            args["salience"] = json!(sal);
        }

        let val = self.client.call_tool("remember", args).await?;
        let id = val["id"]
            .as_str()
            .ok_or_else(|| HadronError::Memory(format!("remember response missing id: {val}")))?
            .to_string();

        for target in &req.link_to_ids {
            let _ = self
                .client
                .call_tool(
                    "associate",
                    json!({
                        "source_id": id,
                        "target_id": target,
                        "link_type": "derived_from",
                        "weight": 0.7,
                    }),
                )
                .await;
        }
        Ok(id)
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledMemory>> {
        let (agent_id, _) = query.scope.wire_agent_and_visibility();
        let mut args = json!({
            "query": query.query,
            "agent_id": agent_id,
            "top_k": query.limit.max(1),
        });
        if query.shared_only {
            args["visibility"] = json!("shared");
        }

        let val = self.client.call_tool("recall", args).await?;
        Ok(parse_recalled_items(&val, &query))
    }

    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
        let val = self
            .client
            .call_tool(
                "store_procedure",
                json!({
                    "content": req.content,
                    "agent_id": "hadron:healer",
                    "tags": req.tags,
                    "derived_from": req.derived_from,
                }),
            )
            .await?;
        val["id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| HadronError::Memory(format!("store_procedure missing id: {val}")))
    }

    async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
        let _ = self
            .client
            .call_tool(
                "record_procedure_outcome",
                json!({
                    "procedure_id": procedure_id,
                    "success": won,
                    "agent_id": "hadron:healer",
                }),
            )
            .await?;
        Ok(())
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        let abs = std::fs::canonicalize(path)?;
        let val = self
            .client
            .call_tool(
                "ingest_file",
                json!({
                    "file_path": abs.to_string_lossy(),
                    "agent_id": "hadron:s4",
                    "tags": tags,
                }),
            )
            .await?;
        Ok(val["imported_count"]
            .as_u64()
            .or_else(|| val["count"].as_u64())
            .unwrap_or(1) as usize)
    }

    async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
        let mut args = json!({ "max_llm_calls": 20 });
        if let Some(a) = agent_id {
            args["agent_id"] = json!(a);
        }
        let val = self.client.call_tool("dream_run", args).await?;
        Ok(DreamReport {
            summary: val.to_string(),
            consolidated_count: val["consolidated"]
                .as_u64()
                .or_else(|| val["schemas_created"].as_u64())
                .unwrap_or(0) as usize,
        })
    }
}

// ---------------------------------------------------------------------------
// 2. HttpApiAdapter (Shared daemon mode against cerebro-api :8765)
// ---------------------------------------------------------------------------

pub struct HttpApiAdapter {
    base_url: String,
    bearer_token: Option<String>,
    http: reqwest::Client,
}

impl HttpApiAdapter {
    pub fn new(base_url: String, bearer_token: Option<String>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| HadronError::Memory(format!("failed building reqwest client: {e}")))?;
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            bearer_token,
            http,
        })
    }

    fn auth(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(tok) = &self.bearer_token {
            rb.bearer_auth(tok)
        } else {
            rb
        }
    }

    async fn check_json(&self, resp: reqwest::Response, ctx: &str) -> Result<Value> {
        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| HadronError::Memory(format!("{ctx}: failed reading body: {e}")))?;
        if !status.is_success() {
            return Err(HadronError::Memory(format!("{ctx}: HTTP {status}: {body}")));
        }
        serde_json::from_str(&body)
            .map_err(|e| HadronError::Memory(format!("{ctx}: invalid JSON response: {e}")))
    }

    /// Fast authenticated `GET /health` + `GET /stats` probe (`1500 ms` timeout).
    /// Standalone `cerebro-api` serves `GET /health` unauthenticated (`200 OK {"status":"ok"}`)
    /// while gating `/stats`, `/recall`, and `/remember` behind bearer auth (`401`), so we verify
    /// both `/health` and `/stats` before binding `HttpApiAdapter` in `CerebroMode::Auto`.
    pub async fn probe_health(&self) -> std::result::Result<(), String> {
        let req = self.auth(
            self.http
                .get(format!("{}/health", self.base_url))
                .timeout(std::time::Duration::from_millis(1500)),
        );
        let resp = req.send().await.map_err(|e| format!("unreachable ({e})"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        let body = resp
            .text()
            .await
            .map_err(|e| format!("failed reading /health body ({e})"))?;
        let val: Value =
            serde_json::from_str(&body).map_err(|e| format!("invalid /health JSON ({e})"))?;
        if val["status"].as_str() != Some("ok") {
            return Err(format!("unexpected /health status: {val}"));
        }

        let auth_req = self.auth(
            self.http
                .get(format!("{}/stats", self.base_url))
                .timeout(std::time::Duration::from_millis(1500)),
        );
        let auth_resp = auth_req
            .send()
            .await
            .map_err(|e| format!("/stats unreachable ({e})"))?;
        let auth_status = auth_resp.status();
        if !auth_status.is_success() {
            return Err(format!("/stats HTTP {auth_status}"));
        }
        Ok(())
    }
}

#[async_trait]
impl MemoryPort for HttpApiAdapter {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String> {
        let req = self.auth(
            self.http
                .post(format!("{}/recall", self.base_url))
                .json(&json!({
                    "query": query,
                    "top_k": 5,
                    "agent_id": agent_id,
                })),
        );
        let resp = req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /recall unreachable: {e}")))?;
        let val = self.check_json(resp, "bootstrap /recall").await?;
        Ok(val.to_string())
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        let (agent_id, visibility) = req.scope.wire_agent_and_visibility();
        let http_req = self.auth(self.http.post(format!("{}/remember", self.base_url)).json(
            &json!({
                "content": req.content,
                "memory_type": req.memory_type.as_str(),
                "tags": req.tags,
                "salience": req.salience,
                "agent_id": agent_id,
                "visibility": visibility,
            }),
        ));
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /remember failed: {e}")))?;
        let val = self.check_json(resp, "POST /remember").await?;
        let id = val["id"]
            .as_str()
            .ok_or_else(|| HadronError::Memory(format!("POST /remember missing id: {val}")))?
            .to_string();

        for target in &req.link_to_ids {
            let assoc_req = self.auth(self.http.post(format!("{}/associate", self.base_url)).json(
                &json!({
                    "source_id": id,
                    "target_id": target,
                    "link_type": "derived_from",
                    "weight": 0.7,
                }),
            ));
            let _ = assoc_req.send().await;
        }
        Ok(id)
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledMemory>> {
        let (agent_id, _) = query.scope.wire_agent_and_visibility();
        let http_req = self.auth(self.http.post(format!("{}/recall", self.base_url)).json(
            &json!({
                "query": query.query,
                "top_k": query.limit.max(1),
                "agent_id": if query.shared_only { Value::Null } else { json!(agent_id) },
            }),
        ));
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /recall failed: {e}")))?;
        let val = self.check_json(resp, "POST /recall").await?;
        Ok(parse_recalled_items(&val, &query))
    }

    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
        let http_req = self.auth(
            self.http
                .post(format!("{}/procedures", self.base_url))
                .json(&json!({
                    "content": req.content,
                    "tags": req.tags,
                    "agent_id": "hadron:healer",
                })),
        );
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /procedures failed: {e}")))?;
        let val = self.check_json(resp, "POST /procedures").await?;
        let id = val["id"]
            .as_str()
            .ok_or_else(|| HadronError::Memory(format!("POST /procedures missing id: {val}")))?
            .to_string();

        for target in &req.derived_from {
            let assoc_req = self.auth(self.http.post(format!("{}/associate", self.base_url)).json(
                &json!({
                    "source_id": id,
                    "target_id": target,
                    "link_type": "derived_from",
                    "weight": 0.7,
                }),
            ));
            let _ = assoc_req.send().await;
        }
        Ok(id)
    }

    async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
        // `PUT /memory/{id}` in cerebro-api replaces `node.tags` wholesale; read existing tags
        // first so `"procedure"` and failure-fingerprint tags are preserved!
        let get_url = format!(
            "{}/memory/{procedure_id}?agent_id=hadron:healer",
            self.base_url
        );
        let get_resp = self
            .auth(self.http.get(&get_url))
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("GET /memory/{procedure_id} failed: {e}")))?;
        let existing = self.check_json(get_resp, "GET /memory/{id}").await?;

        let mut tags: Vec<String> = existing["tags"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .filter(|t| t != "outcome:win" && t != "outcome:loss" && t != "skill_champion")
                    .collect()
            })
            .unwrap_or_default();
        if !tags.iter().any(|t| t == "procedure") {
            tags.push("procedure".to_string());
        }
        if won {
            tags.push("outcome:win".to_string());
            tags.push("skill_champion".to_string());
        } else {
            tags.push("outcome:loss".to_string());
        }

        let old_salience = existing["salience"].as_f64().unwrap_or(0.8);
        let new_salience = if won {
            (old_salience + 0.05).min(1.0)
        } else {
            (old_salience - 0.10).max(0.1)
        };

        let put_url = format!(
            "{}/memory/{procedure_id}?agent_id=hadron:healer",
            self.base_url
        );
        let put_resp = self
            .auth(self.http.put(&put_url).json(&json!({
                "tags": tags,
                "salience": new_salience,
            })))
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("PUT /memory/{procedure_id} failed: {e}")))?;
        let _ = self.check_json(put_resp, "PUT /memory/{id}").await?;
        Ok(())
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        let text = std::fs::read_to_string(path)?;
        let _ = self
            .remember(RememberRequest {
                content: text,
                memory_type: CerebroMemoryType::Semantic,
                salience: Some(0.75),
                tags,
                scope: hadron_core::MemoryScope::Shared {
                    role_agent_id: "hadron:s4".to_string(),
                },
                link_to_ids: Vec::new(),
            })
            .await?;
        Ok(1)
    }

    async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
        let mut url = format!("{}/dream/run?max_llm_calls=20", self.base_url);
        if let Some(a) = agent_id {
            url.push_str(&format!("&agent_id={a}"));
        }
        let http_req = self.auth(self.http.post(url));
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /dream/run failed: {e}")))?;
        let val = self.check_json(resp, "POST /dream/run").await?;
        Ok(DreamReport {
            summary: val.to_string(),
            consolidated_count: 0,
        })
    }
}

fn parse_recalled_items(val: &Value, query: &RecallQuery) -> Vec<RecalledMemory> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in arr {
        let node = entry.get("memory").unwrap_or(entry);
        if query.shared_only && node["visibility"].as_str() != Some("shared") {
            continue;
        }
        let mem_type = serde_json::from_value::<CerebroMemoryType>(node["memory_type"].clone())
            .unwrap_or(CerebroMemoryType::Semantic);
        if let Some(allowed) = &query.memory_types
            && !allowed.contains(&mem_type)
        {
            continue;
        }
        let tags: Vec<String> = node["tags"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| t.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if !query.tags_filter.is_empty()
            && !query
                .tags_filter
                .iter()
                .all(|req_tag| tags.contains(req_tag))
        {
            continue;
        }
        let is_skill_champion = tags
            .iter()
            .any(|t| t == "skill_champion" || t == "outcome:win");
        out.push(RecalledMemory {
            id: node["id"].as_str().unwrap_or_default().to_string(),
            content: node["content"].as_str().unwrap_or_default().to_string(),
            memory_type: mem_type,
            score: entry["score"].as_f64().unwrap_or(0.5) as f32,
            tags,
            is_skill_champion,
        });
    }
    out.truncate(query.limit);
    out
}

// ---------------------------------------------------------------------------
// 3. InMemoryMockAdapter (Deterministic CI & Offline Simulator)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StoredMockMemory {
    pub id: String,
    pub content: String,
    pub memory_type: CerebroMemoryType,
    pub salience: f32,
    pub tags: Vec<String>,
    pub agent_id: String,
    pub visibility: String,
    pub wins: u32,
    pub losses: u32,
}

#[derive(Default)]
pub struct InMemoryMockAdapter {
    entries: RwLock<Vec<StoredMockMemory>>,
    outcomes: RwLock<HashMap<String, (u32, u32)>>,
}

impl InMemoryMockAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot_entries(&self) -> Vec<StoredMockMemory> {
        self.entries.read().unwrap().clone()
    }

    pub fn skill_tallies(&self, procedure_id: &str) -> (u32, u32) {
        self.outcomes
            .read()
            .unwrap()
            .get(procedure_id)
            .copied()
            .unwrap_or((0, 0))
    }
}

#[async_trait]
impl MemoryPort for InMemoryMockAdapter {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String> {
        let count = self.entries.read().unwrap().len();
        Ok(format!(
            "Mock cognitive bootstrap for {agent_id} (query: '{query}', entries: {count})"
        ))
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        let id = format!("mem_{}", Uuid::new_v4().simple());
        let (agent_id, visibility) = req.scope.wire_agent_and_visibility();
        self.entries.write().unwrap().push(StoredMockMemory {
            id: id.clone(),
            content: req.content,
            memory_type: req.memory_type,
            salience: req.salience.unwrap_or(0.5),
            tags: req.tags,
            agent_id,
            visibility: visibility.to_string(),
            wins: 0,
            losses: 0,
        });
        Ok(id)
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledMemory>> {
        let (caller_agent_id, _) = query.scope.wire_agent_and_visibility();
        let needle_terms: Vec<String> = query
            .query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();

        let guard = self.entries.read().unwrap();
        let mut hits: Vec<RecalledMemory> = guard
            .iter()
            .filter(|m| {
                // Exact mirror of CerebroCortex-RS VisibilityScope::sql_filter():
                // `(visibility='shared' OR (visibility='private' AND agent_id=?))`
                if query.shared_only {
                    m.visibility == "shared"
                } else {
                    m.visibility == "shared"
                        || (m.visibility == "private" && m.agent_id == caller_agent_id)
                }
            })
            .filter(|m| {
                query
                    .memory_types
                    .as_ref()
                    .is_none_or(|allowed| allowed.contains(&m.memory_type))
            })
            .filter(|m| {
                query
                    .tags_filter
                    .iter()
                    .all(|req_tag| m.tags.contains(req_tag))
            })
            .map(|m| {
                let hay = format!(
                    "{} {}",
                    m.content.to_lowercase(),
                    m.tags.join(" ").to_lowercase()
                );
                let matched = needle_terms
                    .iter()
                    .filter(|term| hay.contains(term.as_str()))
                    .count();
                let term_score = if needle_terms.is_empty() {
                    0.5
                } else {
                    matched as f32 / needle_terms.len() as f32
                };
                let is_champion = m.wins > m.losses || m.tags.iter().any(|t| t == "skill_champion");
                let score =
                    (0.6 * term_score + 0.4 * m.salience) + if is_champion { 0.15 } else { 0.0 };
                RecalledMemory {
                    id: m.id.clone(),
                    content: m.content.clone(),
                    memory_type: m.memory_type,
                    score,
                    tags: m.tags.clone(),
                    is_skill_champion: is_champion,
                }
            })
            .collect();

        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(query.limit);
        Ok(hits)
    }

    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
        let id = format!("proc_{}", Uuid::new_v4().simple());
        self.entries.write().unwrap().push(StoredMockMemory {
            id: id.clone(),
            content: req.content,
            memory_type: CerebroMemoryType::Procedural,
            salience: 0.85,
            tags: req.tags,
            agent_id: "hadron:healer".to_string(),
            visibility: "shared".to_string(),
            wins: 1,
            losses: 0,
        });
        self.outcomes.write().unwrap().insert(id.clone(), (1, 0));
        Ok(id)
    }

    async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
        {
            let mut outcomes = self.outcomes.write().unwrap();
            let entry = outcomes.entry(procedure_id.to_string()).or_insert((0, 0));
            if won {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
        }
        let mut entries = self.entries.write().unwrap();
        if let Some(mem) = entries.iter_mut().find(|m| m.id == procedure_id) {
            if won {
                mem.wins += 1;
            } else {
                mem.losses += 1;
            }
        }
        Ok(())
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        let content = std::fs::read_to_string(path)?;
        let _ = self
            .remember(RememberRequest {
                content,
                memory_type: CerebroMemoryType::Semantic,
                salience: Some(0.75),
                tags,
                scope: hadron_core::MemoryScope::Shared {
                    role_agent_id: "hadron:s4".to_string(),
                },
                link_to_ids: Vec::new(),
            })
            .await?;
        Ok(1)
    }

    async fn trigger_dream(&self, _agent_id: Option<&str>) -> Result<DreamReport> {
        let count = self.entries.read().unwrap().len();
        Ok(DreamReport {
            summary: format!("Mock dream consolidated {count} memories"),
            consolidated_count: count,
        })
    }
}
