use crate::mcp_client::McpStdioClient;
use crate::provision::discover_cerebro_binary;
use async_trait::async_trait;
use hadron_core::{
    BootstrapPayload, CerebroMemoryType, CerebroMode, CortexStatsSnapshot, CreateSchemaRequest,
    DreamReport, HADRON_CORTEX_AGENT_ID, HADRON_DREAM_AGENT_ID, HadronConfig, HadronError,
    JepaModelSummary, MemoryPort, MemoryScope, ProcedureQuery, RecallQuery, RecalledMemory,
    RememberOutcome, RememberRequest, Result, SchemaQuery, StoreSkillRequest,
    estimate_jepa_maturity_gamma, filter_and_rank_procedures_for_language,
    filter_schemas_for_language, norm_cerebro_tag,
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

/// Builds extra environment variables forwarded to spawned `cerebro-mcp` subprocesses (`D24`).
pub fn cerebro_extra_env_from_config(cfg: &HadronConfig) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(steps) = cfg.cerebro.jepa_min_steps {
        env.push((
            "CEREBRO_JEPA_MIN_STEPS".to_string(),
            steps.max(1).to_string(),
        ));
    }
    if let Some(z) = cfg.cerebro.btsp_surprise_z
        && z.is_finite()
    {
        env.push((
            "CEREBRO_L5_BTSP_SURPRISE_Z".to_string(),
            format!("{:.3}", z.clamp(0.5, 3.0)),
        ));
    }
    env
}

fn sanitize_dream_agent_id(agent_id: Option<&str>) -> &str {
    agent_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(HADRON_DREAM_AGENT_ID)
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
            let extra_env = cerebro_extra_env_from_config(cfg);
            Ok(Arc::new(McpStdioAdapter::with_env(
                bin, data_dir, extra_env,
            )))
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
                        let extra_env = cerebro_extra_env_from_config(&self.cfg);
                        Ok(Arc::new(McpStdioAdapter::with_env(
                            bin,
                            self.cfg.effective_cerebro_data_dir(),
                            extra_env,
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

    async fn bootstrap_l5(&self, query: &str, agent_id: &str) -> Result<BootstrapPayload> {
        self.inner().await?.bootstrap_l5(query, agent_id).await
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        self.inner().await?.remember(req).await
    }

    async fn remember_with_outcome(&self, req: RememberRequest) -> Result<RememberOutcome> {
        self.inner().await?.remember_with_outcome(req).await
    }

    async fn associate_memories(
        &self,
        source_id: &str,
        target_id: &str,
        link_type: &str,
        weight: f32,
        agent_id: &str,
    ) -> Result<()> {
        self.inner()
            .await?
            .associate_memories(source_id, target_id, link_type, weight, agent_id)
            .await
    }

    async fn episode_start(&self, title: &str, agent_id: &str) -> Result<String> {
        self.inner().await?.episode_start(title, agent_id).await
    }

    async fn episode_add_step(
        &self,
        episode_id: &str,
        description: &str,
        memory_id: Option<&str>,
        agent_id: &str,
    ) -> Result<u32> {
        self.inner()
            .await?
            .episode_add_step(episode_id, description, memory_id, agent_id)
            .await
    }

    async fn episode_end(
        &self,
        episode_id: &str,
        summary: Option<&str>,
        agent_id: &str,
    ) -> Result<()> {
        self.inner()
            .await?
            .episode_end(episode_id, summary, agent_id)
            .await
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledMemory>> {
        self.inner().await?.recall(query).await
    }

    async fn find_relevant_procedures(&self, query: ProcedureQuery) -> Result<Vec<RecalledMemory>> {
        self.inner().await?.find_relevant_procedures(query).await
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

    async fn create_schema(&self, req: CreateSchemaRequest) -> Result<String> {
        self.inner().await?.create_schema(req).await
    }

    async fn find_matching_schemas(&self, query: SchemaQuery) -> Result<Vec<RecalledMemory>> {
        self.inner().await?.find_matching_schemas(query).await
    }

    async fn find_by_tags(
        &self,
        tags: &[String],
        scope: MemoryScope,
        limit: usize,
    ) -> Result<Vec<RecalledMemory>> {
        self.inner().await?.find_by_tags(tags, scope, limit).await
    }

    async fn cortex_stats(&self) -> Result<CortexStatsSnapshot> {
        self.inner().await?.cortex_stats().await
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        self.inner().await?.ingest_reference_file(path, tags).await
    }

    async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
        self.inner().await?.trigger_dream(agent_id).await
    }

    async fn trigger_dream_with_budget(
        &self,
        agent_id: Option<&str>,
        max_llm_calls: usize,
    ) -> Result<DreamReport> {
        self.inner()
            .await?
            .trigger_dream_with_budget(agent_id, max_llm_calls)
            .await
    }
}

// ---------------------------------------------------------------------------
// 1. McpStdioAdapter (Out-of-process cerebro-mcp over stdio JSON-RPC)
// ---------------------------------------------------------------------------

pub struct McpStdioAdapter {
    client: McpStdioClient,
}

impl McpStdioAdapter {
    pub fn new(binary_path: PathBuf, data_dir: PathBuf) -> Self {
        Self {
            client: McpStdioClient::new(binary_path, data_dir),
        }
    }

    pub fn with_env(
        binary_path: PathBuf,
        data_dir: PathBuf,
        extra_env: Vec<(String, String)>,
    ) -> Self {
        Self {
            client: McpStdioClient::with_env(binary_path, data_dir, extra_env),
        }
    }

    pub fn client(&self) -> &McpStdioClient {
        &self.client
    }
}

#[async_trait]
impl MemoryPort for McpStdioAdapter {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String> {
        Ok(self.bootstrap_l5(query, agent_id).await?.assembled_block)
    }

    async fn bootstrap_l5(&self, query: &str, agent_id: &str) -> Result<BootstrapPayload> {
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
        Ok(BootstrapPayload::from_wire_json(&val))
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        Ok(self.remember_with_outcome(req).await?.id)
    }

    async fn remember_with_outcome(&self, req: RememberRequest) -> Result<RememberOutcome> {
        let (agent_id, visibility) = req.scope.wire_agent_and_visibility();
        let mut args = json!({
            "content": req.content,
            "memory_type": req.memory_type.as_str(),
            "tags": req.tags,
            "agent_id": agent_id,
            "visibility": visibility,
        });
        // PF-06 / D24: omit `salience` completely when `None` so CerebroCortex-RS runs
        // predictive-coding surprise modulation and Layer-5 one-shot BTSP plateau!
        if let Some(sal) = req.salience {
            args["salience"] = json!(sal);
        }

        let val = self.client.call_tool("remember", args).await?;
        let outcome = parse_remember_outcome(&val)?;

        for target in &req.link_to_ids {
            if target.trim().is_empty() || target == &outcome.id {
                continue;
            }
            let _ = self
                .client
                .call_tool(
                    "associate",
                    json!({
                        "source_id": outcome.id,
                        "target_id": target,
                        "link_type": "derived_from",
                        "weight": 0.7,
                        "agent_id": agent_id,
                    }),
                )
                .await;
        }
        Ok(outcome)
    }

    async fn associate_memories(
        &self,
        source_id: &str,
        target_id: &str,
        link_type: &str,
        weight: f32,
        agent_id: &str,
    ) -> Result<()> {
        if source_id.trim().is_empty() || target_id.trim().is_empty() || source_id == target_id {
            return Ok(());
        }
        let _ = self
            .client
            .call_tool(
                "associate",
                json!({
                    "source_id": source_id,
                    "target_id": target_id,
                    "link_type": link_type,
                    "weight": weight.clamp(0.0, 1.0),
                    "agent_id": agent_id,
                }),
            )
            .await?;
        Ok(())
    }

    async fn episode_start(&self, title: &str, agent_id: &str) -> Result<String> {
        let val = self
            .client
            .call_tool(
                "episode_start",
                json!({
                    "title": title,
                    "agent_id": agent_id,
                }),
            )
            .await?;
        val["episode_id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| HadronError::Memory(format!("episode_start missing episode_id: {val}")))
    }

    async fn episode_add_step(
        &self,
        episode_id: &str,
        description: &str,
        memory_id: Option<&str>,
        agent_id: &str,
    ) -> Result<u32> {
        let mut args = json!({
            "episode_id": episode_id,
            "description": description,
            "agent_id": agent_id,
        });
        if let Some(mid) = memory_id {
            args["memory_id"] = json!(mid);
        }
        let val = self.client.call_tool("episode_add_step", args).await?;
        Ok(val["step_index"].as_u64().unwrap_or(0) as u32)
    }

    async fn episode_end(
        &self,
        episode_id: &str,
        summary: Option<&str>,
        agent_id: &str,
    ) -> Result<()> {
        let mut args = json!({
            "episode_id": episode_id,
            "agent_id": agent_id,
        });
        if let Some(sum) = summary {
            args["summary"] = json!(sum);
        }
        let _ = self.client.call_tool("episode_end", args).await?;
        Ok(())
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

    async fn find_relevant_procedures(&self, query: ProcedureQuery) -> Result<Vec<RecalledMemory>> {
        let overfetch = query.limit.max(1).saturating_mul(3).clamp(3, 50);
        let val = self
            .client
            .call_tool(
                "find_relevant_procedures",
                json!({
                    "tags": query.tags,
                    "concepts": query.concepts,
                    "query": query.query,
                    "limit": overfetch,
                    "agent_id": HADRON_CORTEX_AGENT_ID,
                }),
            )
            .await?;
        let arr = val.get("procedures").unwrap_or(&val);
        let items = parse_wire_nodes_unfiltered(arr, Some(CerebroMemoryType::Procedural));
        Ok(filter_and_rank_procedures_for_language(
            items,
            query.target_language,
            query.limit.max(1),
        ))
    }

    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
        let val = self
            .client
            .call_tool(
                "store_procedure",
                json!({
                    "content": req.content,
                    "agent_id": HADRON_CORTEX_AGENT_ID,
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
                    "agent_id": HADRON_CORTEX_AGENT_ID,
                }),
            )
            .await?;
        Ok(())
    }

    async fn create_schema(&self, req: CreateSchemaRequest) -> Result<String> {
        let mut tags = vec!["skill".to_string()];
        for t in req.tags {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        let mut args = json!({
            "content": req.content,
            "source_ids": req.source_ids,
            "tags": tags,
            "agent_id": HADRON_CORTEX_AGENT_ID,
        });
        if let Some(sal) = req.salience {
            args["salience"] = json!(sal);
        }
        let val = self.client.call_tool("create_schema", args).await?;
        val["id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| HadronError::Memory(format!("create_schema missing id: {val}")))
    }

    async fn find_matching_schemas(&self, query: SchemaQuery) -> Result<Vec<RecalledMemory>> {
        let overfetch = query.limit.max(1).saturating_mul(3).clamp(3, 50);
        let val = self
            .client
            .call_tool(
                "find_matching_schemas",
                json!({
                    "tags": query.tags,
                    "concepts": query.concepts,
                    "limit": overfetch,
                    "agent_id": HADRON_CORTEX_AGENT_ID,
                }),
            )
            .await?;
        let items = parse_wire_nodes_unfiltered(&val, Some(CerebroMemoryType::Schematic));
        Ok(filter_schemas_for_language(
            items,
            query.target_language,
            query.limit.max(1),
        ))
    }

    async fn find_by_tags(
        &self,
        tags: &[String],
        scope: MemoryScope,
        limit: usize,
    ) -> Result<Vec<RecalledMemory>> {
        if tags.is_empty() {
            return Ok(Vec::new());
        }
        let (agent_id, _) = scope.wire_agent_and_visibility();
        let val = self
            .client
            .call_tool(
                "find_by_tags",
                json!({
                    "tags": tags,
                    "limit": limit.max(1),
                    "agent_id": agent_id,
                }),
            )
            .await?;
        Ok(parse_wire_nodes_unfiltered(&val, None))
    }

    async fn cortex_stats(&self) -> Result<CortexStatsSnapshot> {
        let val = self.client.call_tool("cortex_stats", json!({})).await?;
        Ok(CortexStatsSnapshot::from_wire_json(&val))
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        let abs = std::fs::canonicalize(path)?;
        let val = self
            .client
            .call_tool(
                "ingest_file",
                json!({
                    "file_path": abs.to_string_lossy(),
                    "agent_id": HADRON_CORTEX_AGENT_ID,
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
        self.trigger_dream_with_budget(agent_id, 20).await
    }

    async fn trigger_dream_with_budget(
        &self,
        agent_id: Option<&str>,
        max_llm_calls: usize,
    ) -> Result<DreamReport> {
        let safe_agent = sanitize_dream_agent_id(agent_id);
        let val = self
            .client
            .call_tool(
                "dream_run",
                json!({
                    "max_llm_calls": max_llm_calls,
                    "agent_id": safe_agent,
                }),
            )
            .await?;
        Ok(DreamReport::from_wire_json(&val))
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

    async fn legacy_put_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
        let get_url = format!(
            "{}/memory/{procedure_id}?agent_id={HADRON_CORTEX_AGENT_ID}",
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
            "{}/memory/{procedure_id}?agent_id={HADRON_CORTEX_AGENT_ID}",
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
}

#[async_trait]
impl MemoryPort for HttpApiAdapter {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String> {
        Ok(self.bootstrap_l5(query, agent_id).await?.assembled_block)
    }

    async fn bootstrap_l5(&self, query: &str, agent_id: &str) -> Result<BootstrapPayload> {
        let safe_agent = if agent_id.trim().is_empty() {
            HADRON_CORTEX_AGENT_ID
        } else {
            agent_id.trim()
        };
        let recall_items = self
            .recall(RecallQuery {
                query: query.to_string(),
                scope: MemoryScope::Shared {
                    role_agent_id: safe_agent.to_string(),
                },
                shared_only: true,
                memory_types: None,
                tags_filter: Vec::new(),
                limit: 12,
            })
            .await
            .unwrap_or_default();

        let mut alerts = Vec::new();
        let mut procs = Vec::new();
        let mut skills = Vec::new();
        let mut mems = Vec::new();
        let mut pt_ids = Vec::new();
        let mut it_ids = Vec::new();

        for item in recall_items {
            if (item.btsp_plateau || item.rpe_alert) && alerts.len() < 2 {
                let badge = if item.rpe_alert {
                    "[RPE alert]"
                } else {
                    "[BTSP]"
                };
                alerts.push(format!("- {badge} {}", truncate_chars(&item.content, 220)));
                pt_ids.push(item.id);
                continue;
            }
            match item.memory_type {
                CerebroMemoryType::Procedural => {
                    if procs.len() < 3 {
                        procs.push(format!("- {}", truncate_chars(&item.content, 300)));
                        pt_ids.push(item.id);
                    }
                }
                CerebroMemoryType::Schematic if item.tags.iter().any(|t| t == "skill") => {
                    if skills.len() < 3 {
                        skills.push(format!("- {}", truncate_chars(&item.content, 300)));
                        it_ids.push(item.id);
                    }
                }
                CerebroMemoryType::Prospective => {}
                _ => {
                    if mems.len() < 5 {
                        mems.push(format!("- {}", truncate_chars(&item.content, 240)));
                        it_ids.push(item.id);
                    }
                }
            }
        }

        let mut pt_blocks = Vec::new();
        if !alerts.is_empty() {
            pt_blocks.push(format!(
                "## Critical alerts (BTSP / RPE)\n{}",
                alerts.join("\n")
            ));
        }
        if !procs.is_empty() {
            pt_blocks.push(format!("## Relevant procedures\n{}", procs.join("\n")));
        }

        let mut it_blocks = Vec::new();
        if !skills.is_empty() {
            it_blocks.push(format!(
                "## Skills (distilled competence)\n{}",
                skills.join("\n")
            ));
        }
        if !mems.is_empty() {
            it_blocks.push(format!("## Relevant memories\n{}", mems.join("\n")));
        }

        let pt_directives_block = pt_blocks.join("\n\n");
        let it_context_block = it_blocks.join("\n\n");
        let pt_tokens = pt_directives_block.len().div_ceil(4);
        let it_tokens = it_context_block.len().div_ceil(4);
        let mut all_blocks = pt_blocks;
        all_blocks.extend(it_blocks);
        let assembled_block = if all_blocks.is_empty() {
            format!(
                "# Cognitive Bootstrap — mode: standard | ~0/2000 tokens | sections: none\n\n(No dynamic priming yet for '{query}'.)"
            )
        } else {
            format!(
                "# Cognitive Bootstrap — mode: standard | ~{}/2000 tokens\n\n{}",
                pt_tokens + it_tokens,
                all_blocks.join("\n\n")
            )
        };

        Ok(BootstrapPayload {
            assembled_block,
            it_context_block,
            pt_directives_block,
            pt_ids,
            it_ids,
            pt_tokens,
            it_tokens,
            apical_active: pt_tokens > 0,
        })
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        Ok(self.remember_with_outcome(req).await?.id)
    }

    async fn remember_with_outcome(&self, req: RememberRequest) -> Result<RememberOutcome> {
        let (agent_id, visibility) = req.scope.wire_agent_and_visibility();
        let mut payload = json!({
            "content": req.content,
            "memory_type": req.memory_type.as_str(),
            "tags": req.tags,
            "agent_id": agent_id,
            "visibility": visibility,
        });
        if let Some(sal) = req.salience {
            payload["salience"] = json!(sal);
        }

        let http_req = self.auth(
            self.http
                .post(format!("{}/remember", self.base_url))
                .json(&payload),
        );
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /remember failed: {e}")))?;
        let val = self.check_json(resp, "POST /remember").await?;
        let outcome = parse_remember_outcome(&val)?;

        for target in &req.link_to_ids {
            if target.trim().is_empty() || target == &outcome.id {
                continue;
            }
            let _ = self
                .associate_memories(&outcome.id, target, "derived_from", 0.7, &agent_id)
                .await;
        }
        Ok(outcome)
    }

    async fn associate_memories(
        &self,
        source_id: &str,
        target_id: &str,
        link_type: &str,
        weight: f32,
        _agent_id: &str,
    ) -> Result<()> {
        if source_id.trim().is_empty() || target_id.trim().is_empty() || source_id == target_id {
            return Ok(());
        }
        let assoc_req = self.auth(self.http.post(format!("{}/associate", self.base_url)).json(
            &json!({
                "source_id": source_id,
                "target_id": target_id,
                "link_type": link_type,
                "weight": weight.clamp(0.0, 1.0),
            }),
        ));
        let _ = assoc_req.send().await;
        Ok(())
    }

    async fn episode_start(&self, title: &str, agent_id: &str) -> Result<String> {
        let req = self.auth(
            self.http
                .post(format!("{}/episodes", self.base_url))
                .json(&json!({
                    "title": title,
                    "agent_id": agent_id,
                })),
        );
        let resp = req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("POST /episodes failed: {e}")))?;
        let val = self.check_json(resp, "POST /episodes").await?;
        val["episode_id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| HadronError::Memory(format!("POST /episodes missing episode_id: {val}")))
    }

    async fn episode_add_step(
        &self,
        episode_id: &str,
        description: &str,
        memory_id: Option<&str>,
        _agent_id: &str,
    ) -> Result<u32> {
        let Some(mid) = memory_id else {
            return Ok(0);
        };
        let req = self.auth(
            self.http
                .post(format!("{}/episodes/{episode_id}/step", self.base_url))
                .json(&json!({
                    "memory_id": mid,
                    "role": description,
                })),
        );
        let resp = req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("POST /episodes/step failed: {e}")))?;
        let val = self.check_json(resp, "POST /episodes/{id}/step").await?;
        Ok(val["step_index"].as_u64().unwrap_or(0) as u32)
    }

    async fn episode_end(
        &self,
        episode_id: &str,
        summary: Option<&str>,
        _agent_id: &str,
    ) -> Result<()> {
        let req = self.auth(
            self.http
                .post(format!("{}/episodes/{episode_id}/end", self.base_url))
                .json(&json!({ "summary": summary })),
        );
        let resp = req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("POST /episodes/end failed: {e}")))?;
        let _ = self.check_json(resp, "POST /episodes/{id}/end").await?;
        Ok(())
    }

    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledMemory>> {
        // D3 / D24: NEVER pass `"agent_id": null` on `shared_only: true` over HTTP!
        // In `cerebro-api`, `scope_from(None)` evaluates `VisibilityScope::global()` (`1=1`) rather
        // than `shared_only()`. Passing a shared role agent (`"hadron:cortex"`) ensures SQL-level
        // exclusion of all `hadron:matter:<bunch>` and `hadron:antimatter:<bunch>` `Private` rows.
        let effective_agent = match &query.scope {
            MemoryScope::Shared { role_agent_id } if !role_agent_id.trim().is_empty() => {
                role_agent_id.clone()
            }
            _ if query.shared_only => HADRON_CORTEX_AGENT_ID.to_string(),
            other => other.wire_agent_and_visibility().0,
        };
        let http_req = self.auth(self.http.post(format!("{}/recall", self.base_url)).json(
            &json!({
                "query": query.query,
                "top_k": query.limit.max(1).saturating_mul(2).min(200),
                "agent_id": effective_agent,
            }),
        ));
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /recall failed: {e}")))?;
        let val = self.check_json(resp, "POST /recall").await?;
        Ok(parse_recalled_items(&val, &query))
    }

    async fn find_relevant_procedures(&self, query: ProcedureQuery) -> Result<Vec<RecalledMemory>> {
        let mut matched: Vec<RecalledMemory> = Vec::new();
        let list_url = format!(
            "{}/procedures?agent_id={HADRON_CORTEX_AGENT_ID}",
            self.base_url
        );
        if let Ok(resp) = self.auth(self.http.get(&list_url)).send().await
            && resp.status().is_success()
            && let Ok(val) = resp.json::<Value>().await
        {
            let all_procs = parse_wire_nodes_unfiltered(&val, Some(CerebroMemoryType::Procedural));
            let norm_tags: Vec<String> = query.tags.iter().map(|t| norm_cerebro_tag(t)).collect();
            let lc_concepts: Vec<String> = query
                .concepts
                .iter()
                .map(|c| c.to_ascii_lowercase())
                .collect();
            for p in all_procs {
                let tag_hit = norm_tags
                    .iter()
                    .any(|nt| p.tags.iter().any(|ct| norm_cerebro_tag(ct) == *nt));
                let content_lc = p.content.to_ascii_lowercase();
                let concept_hit = lc_concepts.iter().any(|c| content_lc.contains(c.as_str()));
                if (norm_tags.is_empty() && lc_concepts.is_empty()) || tag_hit || concept_hit {
                    matched.push(p);
                }
            }
        }

        let target_cap = query.limit.max(1);
        if matched.len() < target_cap {
            let qtext = if query.query.trim().is_empty() {
                query
                    .tags
                    .iter()
                    .chain(query.concepts.iter())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                query.query.clone()
            };
            if !qtext.trim().is_empty()
                && let Ok(recalled) = self
                    .recall(RecallQuery {
                        query: qtext,
                        scope: MemoryScope::shared_cortex(),
                        shared_only: true,
                        memory_types: Some(vec![CerebroMemoryType::Procedural]),
                        tags_filter: Vec::new(),
                        limit: target_cap.saturating_mul(3),
                    })
                    .await
            {
                for r in recalled {
                    if !matched.iter().any(|m| m.id == r.id) {
                        matched.push(r);
                    }
                }
            }
        }

        Ok(filter_and_rank_procedures_for_language(
            matched,
            query.target_language,
            target_cap,
        ))
    }

    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
        let http_req = self.auth(
            self.http
                .post(format!("{}/procedures", self.base_url))
                .json(&json!({
                    "content": req.content,
                    "tags": req.tags,
                    "agent_id": HADRON_CORTEX_AGENT_ID,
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
            let _ = self
                .associate_memories(&id, target, "derived_from", 0.7, HADRON_CORTEX_AGENT_ID)
                .await;
        }
        Ok(id)
    }

    async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
        // D24: prefer `POST /procedures/{id}/outcome` so `ProceduralEngine::record_outcome`
        // logs `procedure_outcomes` for `cerebellum_v1` and computes Layer-5 Procedural RPE!
        let outcome_url = format!("{}/procedures/{procedure_id}/outcome", self.base_url);
        let resp = self
            .auth(self.http.post(&outcome_url).json(&json!({
                "success": won,
                "agent_id": HADRON_CORTEX_AGENT_ID,
            })))
            .send()
            .await
            .map_err(|e| {
                HadronError::Memory(format!(
                    "POST /procedures/{procedure_id}/outcome failed: {e}"
                ))
            })?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            let body = resp.text().await.unwrap_or_default();
            if body.contains("unknown route") || body.trim().is_empty() {
                return self.legacy_put_skill_outcome(procedure_id, won).await;
            }
            return Err(HadronError::Memory(format!(
                "POST /procedures/{procedure_id}/outcome: HTTP 404: {body}"
            )));
        }
        let _ = self
            .check_json(resp, "POST /procedures/{id}/outcome")
            .await?;
        Ok(())
    }

    async fn create_schema(&self, req: CreateSchemaRequest) -> Result<String> {
        let mut tags = vec!["skill".to_string()];
        for t in req.tags {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        let http_req = self.auth(self.http.post(format!("{}/schemas", self.base_url)).json(
            &json!({
                "content": req.content,
                "tags": tags,
                "source_ids": req.source_ids,
                "agent_id": HADRON_CORTEX_AGENT_ID,
            }),
        ));
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("POST /schemas failed: {e}")))?;
        let val = self.check_json(resp, "POST /schemas").await?;
        val["id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| HadronError::Memory(format!("POST /schemas missing id: {val}")))
    }

    async fn find_matching_schemas(&self, query: SchemaQuery) -> Result<Vec<RecalledMemory>> {
        let url = format!(
            "{}/schemas?agent_id={HADRON_CORTEX_AGENT_ID}",
            self.base_url
        );
        let resp = self
            .auth(self.http.get(&url))
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("GET /schemas failed: {e}")))?;
        let val = self.check_json(resp, "GET /schemas").await?;
        let all = parse_wire_nodes_unfiltered(&val, Some(CerebroMemoryType::Schematic));
        let norm_tags: Vec<String> = query.tags.iter().map(|t| norm_cerebro_tag(t)).collect();
        let lc_concepts: Vec<String> = query
            .concepts
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let matched: Vec<RecalledMemory> = all
            .into_iter()
            .filter(|s| {
                if norm_tags.is_empty() && lc_concepts.is_empty() {
                    return true;
                }
                let tag_hit = norm_tags
                    .iter()
                    .any(|nt| s.tags.iter().any(|ct| norm_cerebro_tag(ct) == *nt));
                let c_lc = s.content.to_ascii_lowercase();
                let concept_hit = lc_concepts.iter().any(|c| c_lc.contains(c.as_str()));
                tag_hit || concept_hit
            })
            .collect();
        Ok(filter_schemas_for_language(
            matched,
            query.target_language,
            query.limit.max(1),
        ))
    }

    async fn cortex_stats(&self) -> Result<CortexStatsSnapshot> {
        let resp = self
            .auth(self.http.get(format!("{}/stats", self.base_url)))
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("GET /stats failed: {e}")))?;
        let val = self.check_json(resp, "GET /stats").await?;
        Ok(CortexStatsSnapshot::from_wire_json(&val))
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        let text = std::fs::read_to_string(path)?;
        let _ = self
            .remember(RememberRequest {
                content: text,
                memory_type: CerebroMemoryType::Semantic,
                salience: Some(0.75),
                tags,
                scope: MemoryScope::shared_cortex(),
                link_to_ids: Vec::new(),
            })
            .await?;
        Ok(1)
    }

    async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
        self.trigger_dream_with_budget(agent_id, 20).await
    }

    async fn trigger_dream_with_budget(
        &self,
        agent_id: Option<&str>,
        max_llm_calls: usize,
    ) -> Result<DreamReport> {
        let safe_agent = sanitize_dream_agent_id(agent_id);
        let url = format!(
            "{}/dream/run?max_llm_calls={max_llm_calls}&agent_id={safe_agent}",
            self.base_url
        );
        let http_req = self
            .auth(self.http.post(url))
            .header("X-Cerebro-Request", "1");
        let resp = http_req
            .send()
            .await
            .map_err(|e| HadronError::Memory(format!("cerebro-api /dream/run failed: {e}")))?;
        let val = self.check_json(resp, "POST /dream/run").await?;
        Ok(DreamReport::from_wire_json(&val))
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", &s[..idx]),
        None => s.to_string(),
    }
}

fn parse_remember_outcome(val: &Value) -> Result<RememberOutcome> {
    let id = val["id"]
        .as_str()
        .ok_or_else(|| HadronError::Memory(format!("remember response missing id: {val}")))?
        .to_string();
    let layer = val["layer"].as_str().unwrap_or("working").to_string();
    let salience = val["salience"].as_f64().unwrap_or(0.5) as f32;
    let meta = &val["metadata"];
    let jepa_prediction_error = meta["jepa_prediction_error"].as_f64().map(|x| x as f32);
    let jepa_surprise_z = meta["jepa_surprise_z"].as_f64().map(|x| x as f32);
    let btsp_plateau = meta["l5_plasticity"].as_str() == Some("btsp_plateau");
    Ok(RememberOutcome {
        id,
        layer,
        salience,
        jepa_prediction_error,
        jepa_surprise_z,
        btsp_plateau,
    })
}

fn parse_single_wire_node(
    entry: &Value,
    fallback_type: Option<CerebroMemoryType>,
) -> RecalledMemory {
    let node = entry.get("memory").unwrap_or(entry);
    let mem_type = serde_json::from_value::<CerebroMemoryType>(node["memory_type"].clone())
        .ok()
        .or(fallback_type)
        .unwrap_or(CerebroMemoryType::Semantic);
    let tags: Vec<String> = node["tags"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let meta = &node["metadata"];
    let outcomes = &meta["outcomes"];
    let wins = outcomes["successes"].as_u64().unwrap_or(0);
    let losses = outcomes["failures"].as_u64().unwrap_or(0);
    let is_skill_champion = tags
        .iter()
        .any(|t| t == "skill_champion" || t == "outcome:win")
        || (wins > losses);
    let btsp_plateau = meta["l5_plasticity"].as_str() == Some("btsp_plateau");
    let rpe_alert = meta["l5_rpe_alert"].as_bool().unwrap_or(false);
    let last_rpe = meta["last_rpe"].as_f64().map(|v| v as f32);
    let content = node["content"]
        .as_str()
        .or_else(|| node["content_head"].as_str())
        .unwrap_or_default()
        .to_string();
    let score = entry["score"]
        .as_f64()
        .or_else(|| node["salience"].as_f64())
        .unwrap_or(0.5) as f32;

    RecalledMemory {
        id: node["id"].as_str().unwrap_or_default().to_string(),
        content,
        memory_type: mem_type,
        score,
        tags,
        is_skill_champion,
        btsp_plateau,
        rpe_alert,
        last_rpe,
    }
}

fn parse_wire_nodes_unfiltered(
    val: &Value,
    fallback_type: Option<CerebroMemoryType>,
) -> Vec<RecalledMemory> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .map(|e| parse_single_wire_node(e, fallback_type))
        .collect()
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
        let item = parse_single_wire_node(entry, None);
        if let Some(allowed) = &query.memory_types
            && !allowed.contains(&item.memory_type)
        {
            continue;
        }
        if !query.tags_filter.is_empty()
            && !query
                .tags_filter
                .iter()
                .all(|req_tag| item.tags.contains(req_tag))
        {
            continue;
        }
        out.push(item);
    }
    out.truncate(query.limit);
    out
}

// ---------------------------------------------------------------------------
// 3. InMemoryMockAdapter (Deterministic CI & Offline Simulator — D4 & D24)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StoredMockMemory {
    pub id: String,
    pub content: String,
    pub memory_type: CerebroMemoryType,
    pub layer: String,
    pub salience: f32,
    pub tags: Vec<String>,
    pub agent_id: String,
    pub visibility: String,
    pub wins: u32,
    pub losses: u32,
    pub btsp_plateau: bool,
    pub rpe_alert: bool,
    pub last_rpe: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct StoredMockEpisode {
    pub episode_id: String,
    pub title: String,
    pub agent_id: String,
    pub steps: Vec<(String, Option<String>)>,
    pub ended: bool,
    pub summary: Option<String>,
}

#[derive(Default)]
pub struct InMemoryMockAdapter {
    entries: RwLock<Vec<StoredMockMemory>>,
    outcomes: RwLock<HashMap<String, (u32, u32)>>,
    links: RwLock<Vec<(String, String, String, f32)>>,
    episodes: RwLock<Vec<StoredMockEpisode>>,
    jepa_steps: RwLock<(u64, u64, u64)>, // (associative_steps, cerebellum_steps, outcome_samples)
}

impl InMemoryMockAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot_entries(&self) -> Vec<StoredMockMemory> {
        self.entries.read().unwrap().clone()
    }

    pub fn snapshot_episodes(&self) -> Vec<StoredMockEpisode> {
        self.episodes.read().unwrap().clone()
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

fn mock_is_high_arousal_anomaly(content: &str) -> bool {
    let lc = content.to_ascii_lowercase();
    content.contains('!')
        || [
            "critical",
            "anomaly",
            "betrayal",
            "panic",
            "breakthrough",
            "coulomb",
            "deadlock",
        ]
        .iter()
        .any(|kw| lc.contains(kw))
}

#[async_trait]
impl MemoryPort for InMemoryMockAdapter {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String> {
        Ok(self.bootstrap_l5(query, agent_id).await?.assembled_block)
    }

    async fn bootstrap_l5(&self, query: &str, agent_id: &str) -> Result<BootstrapPayload> {
        let guard = self.entries.read().unwrap();
        let mut alerts = Vec::new();
        let mut procs = Vec::new();
        let mut skills = Vec::new();
        let mut mems = Vec::new();
        let mut pt_ids = Vec::new();
        let mut it_ids = Vec::new();

        for m in guard.iter().rev() {
            if !(m.visibility == "shared" || (m.visibility == "private" && m.agent_id == agent_id))
            {
                continue;
            }
            if (m.btsp_plateau || m.rpe_alert) && alerts.len() < 2 {
                let badge = if m.rpe_alert { "[RPE alert]" } else { "[BTSP]" };
                alerts.push(format!("- {badge} {}", truncate_chars(&m.content, 220)));
                pt_ids.push(m.id.clone());
                continue;
            }
            match m.memory_type {
                CerebroMemoryType::Procedural => {
                    if procs.len() < 3 {
                        procs.push(format!("- {}", truncate_chars(&m.content, 300)));
                        pt_ids.push(m.id.clone());
                    }
                }
                CerebroMemoryType::Schematic if m.tags.iter().any(|t| t == "skill") => {
                    if skills.len() < 3 {
                        skills.push(format!("- {}", truncate_chars(&m.content, 300)));
                        it_ids.push(m.id.clone());
                    }
                }
                CerebroMemoryType::Prospective => {}
                _ => {
                    if mems.len() < 5 {
                        mems.push(format!("- {}", truncate_chars(&m.content, 240)));
                        it_ids.push(m.id.clone());
                    }
                }
            }
        }

        let mut pt_secs = Vec::new();
        if !alerts.is_empty() {
            pt_secs.push(format!(
                "## Critical alerts (BTSP / RPE)\n{}",
                alerts.join("\n")
            ));
        }
        if !procs.is_empty() {
            pt_secs.push(format!("## Relevant procedures\n{}", procs.join("\n")));
        }

        let mut it_secs = Vec::new();
        if !skills.is_empty() {
            it_secs.push(format!(
                "## Skills (distilled competence)\n{}",
                skills.join("\n")
            ));
        }
        if !mems.is_empty() {
            it_secs.push(format!("## Relevant memories\n{}", mems.join("\n")));
        }

        let pt_directives_block = pt_secs.join("\n\n");
        let it_context_block = it_secs.join("\n\n");
        let pt_tokens = pt_directives_block.len().div_ceil(4);
        let it_tokens = it_context_block.len().div_ceil(4);
        let mut all = pt_secs;
        all.extend(it_secs);
        let count = guard.len();
        let assembled_block = if all.is_empty() {
            format!(
                "# Cognitive Bootstrap — mode: standard | ~0/2000 tokens | sections: none\n\nMock cognitive bootstrap for {agent_id} (query: '{query}', entries: {count})"
            )
        } else {
            format!(
                "# Cognitive Bootstrap — mode: standard | ~{}/2000 tokens\n\n{}",
                pt_tokens + it_tokens,
                all.join("\n\n")
            )
        };

        Ok(BootstrapPayload {
            assembled_block,
            it_context_block,
            pt_directives_block,
            pt_ids,
            it_ids,
            pt_tokens,
            it_tokens,
            apical_active: count > 0,
        })
    }

    async fn remember(&self, req: RememberRequest) -> Result<String> {
        Ok(self.remember_with_outcome(req).await?.id)
    }

    async fn remember_with_outcome(&self, req: RememberRequest) -> Result<RememberOutcome> {
        let id = format!("mem_{}", Uuid::new_v4().simple());
        let (agent_id, visibility) = req.scope.wire_agent_and_visibility();

        let has_prior_trajectory = self
            .entries
            .read()
            .unwrap()
            .iter()
            .any(|m| m.agent_id == agent_id);
        // Mirror CerebroCortex-RS `PF-06`: BTSP & surprise fire ONLY when `req.salience.is_none()`!
        let (salience, layer, err_opt, z_opt, btsp_plateau) = match req.salience {
            Some(explicit) => (explicit, "working".to_string(), None, None, false),
            None if has_prior_trajectory && mock_is_high_arousal_anomaly(&req.content) => {
                (0.92, "long_term".to_string(), Some(0.86), Some(2.74), true)
            }
            None if has_prior_trajectory => {
                (0.62, "working".to_string(), Some(0.32), Some(0.45), false)
            }
            None => (0.55, "working".to_string(), None, None, false),
        };

        self.entries.write().unwrap().push(StoredMockMemory {
            id: id.clone(),
            content: req.content,
            memory_type: req.memory_type,
            layer: layer.clone(),
            salience,
            tags: req.tags,
            agent_id: agent_id.clone(),
            visibility: visibility.to_string(),
            wins: 0,
            losses: 0,
            btsp_plateau,
            rpe_alert: false,
            last_rpe: None,
        });

        if !req.link_to_ids.is_empty() {
            let mut lguard = self.links.write().unwrap();
            for tgt in req.link_to_ids {
                lguard.push((id.clone(), tgt, "derived_from".to_string(), 0.7));
            }
        }

        Ok(RememberOutcome {
            id,
            layer,
            salience,
            jepa_prediction_error: err_opt,
            jepa_surprise_z: z_opt,
            btsp_plateau,
        })
    }

    async fn associate_memories(
        &self,
        source_id: &str,
        target_id: &str,
        link_type: &str,
        weight: f32,
        _agent_id: &str,
    ) -> Result<()> {
        if source_id.trim().is_empty() || target_id.trim().is_empty() || source_id == target_id {
            return Ok(());
        }
        self.links.write().unwrap().push((
            source_id.to_string(),
            target_id.to_string(),
            link_type.to_string(),
            weight.clamp(0.0, 1.0),
        ));
        Ok(())
    }

    async fn episode_start(&self, title: &str, agent_id: &str) -> Result<String> {
        let ep_id = format!("ep_{}", Uuid::new_v4().simple());
        self.episodes.write().unwrap().push(StoredMockEpisode {
            episode_id: ep_id.clone(),
            title: title.to_string(),
            agent_id: agent_id.to_string(),
            steps: Vec::new(),
            ended: false,
            summary: None,
        });
        Ok(ep_id)
    }

    async fn episode_add_step(
        &self,
        episode_id: &str,
        description: &str,
        memory_id: Option<&str>,
        _agent_id: &str,
    ) -> Result<u32> {
        let mut guard = self.episodes.write().unwrap();
        if let Some(ep) = guard.iter_mut().find(|e| e.episode_id == episode_id) {
            ep.steps
                .push((description.to_string(), memory_id.map(str::to_string)));
            return Ok(ep.steps.len() as u32);
        }
        Ok(0)
    }

    async fn episode_end(
        &self,
        episode_id: &str,
        summary: Option<&str>,
        _agent_id: &str,
    ) -> Result<()> {
        let mut guard = self.episodes.write().unwrap();
        if let Some(ep) = guard.iter_mut().find(|e| e.episode_id == episode_id) {
            ep.ended = true;
            ep.summary = summary.map(str::to_string);
        }
        Ok(())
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
                let rpe_pen = if m.rpe_alert { 0.12 } else { 0.0 };
                let score = (0.6 * term_score + 0.4 * m.salience)
                    + if is_champion { 0.15 } else { 0.0 }
                    - rpe_pen;
                RecalledMemory {
                    id: m.id.clone(),
                    content: m.content.clone(),
                    memory_type: m.memory_type,
                    score,
                    tags: m.tags.clone(),
                    is_skill_champion: is_champion,
                    btsp_plateau: m.btsp_plateau,
                    rpe_alert: m.rpe_alert,
                    last_rpe: m.last_rpe,
                }
            })
            .collect();

        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(query.limit);
        Ok(hits)
    }

    async fn find_relevant_procedures(&self, query: ProcedureQuery) -> Result<Vec<RecalledMemory>> {
        let norm_tags: Vec<String> = query.tags.iter().map(|t| norm_cerebro_tag(t)).collect();
        let lc_concepts: Vec<String> = query
            .concepts
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let items: Vec<RecalledMemory> = {
            let guard = self.entries.read().unwrap();
            guard
                .iter()
                .filter(|m| {
                    m.visibility == "shared" && m.memory_type == CerebroMemoryType::Procedural
                })
                .filter_map(|m| {
                    let tag_hit = norm_tags
                        .iter()
                        .any(|nt| m.tags.iter().any(|ct| norm_cerebro_tag(ct) == *nt));
                    let c_lc = m.content.to_ascii_lowercase();
                    let concept_hit = lc_concepts.iter().any(|c| c_lc.contains(c.as_str()));
                    let q_hit = !query.query.trim().is_empty()
                        && query
                            .query
                            .to_ascii_lowercase()
                            .split_whitespace()
                            .any(|w| c_lc.contains(w));
                    if (norm_tags.is_empty() && lc_concepts.is_empty() && query.query.is_empty())
                        || tag_hit
                        || concept_hit
                        || q_hit
                    {
                        let is_champ =
                            m.wins > m.losses || m.tags.iter().any(|t| t == "skill_champion");
                        let base = 0.65
                            + if tag_hit { 0.15 } else { 0.0 }
                            + if is_champ { 0.10 } else { 0.0 };
                        Some(RecalledMemory {
                            id: m.id.clone(),
                            content: m.content.clone(),
                            memory_type: m.memory_type,
                            score: base,
                            tags: m.tags.clone(),
                            is_skill_champion: is_champ,
                            btsp_plateau: m.btsp_plateau,
                            rpe_alert: m.rpe_alert,
                            last_rpe: m.last_rpe,
                        })
                    } else {
                        None
                    }
                })
                .collect()
        };
        Ok(filter_and_rank_procedures_for_language(
            items,
            query.target_language,
            query.limit.max(1),
        ))
    }

    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
        let id = format!("proc_{}", Uuid::new_v4().simple());
        let mut tags = vec!["procedure".to_string()];
        for t in req.tags {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        self.entries.write().unwrap().push(StoredMockMemory {
            id: id.clone(),
            content: req.content,
            memory_type: CerebroMemoryType::Procedural,
            layer: "working".to_string(),
            salience: 0.85,
            tags,
            agent_id: HADRON_CORTEX_AGENT_ID.to_string(),
            visibility: "shared".to_string(),
            wins: 1,
            losses: 0,
            btsp_plateau: false,
            rpe_alert: false,
            last_rpe: None,
        });
        self.outcomes.write().unwrap().insert(id.clone(), (1, 0));
        if !req.derived_from.is_empty() {
            let mut lguard = self.links.write().unwrap();
            for tgt in req.derived_from {
                lguard.push((id.clone(), tgt, "derived_from".to_string(), 0.7));
            }
        }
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
        {
            let mut js = self.jepa_steps.write().unwrap();
            js.2 += 1;
        }
        let mut entries = self.entries.write().unwrap();
        if let Some(mem) = entries.iter_mut().find(|m| m.id == procedure_id) {
            if won {
                mem.wins += 1;
                mem.salience = (mem.salience + 0.10).min(1.0);
                mem.layer = "long_term".to_string();
                mem.rpe_alert = false;
                mem.last_rpe = Some(0.75);
            } else {
                let was_champ = mem.wins > 0;
                mem.losses += 1;
                mem.salience = (mem.salience - 0.15).max(0.0);
                if was_champ {
                    mem.rpe_alert = true;
                    mem.last_rpe = Some(-0.80);
                }
            }
        }
        Ok(())
    }

    async fn create_schema(&self, req: CreateSchemaRequest) -> Result<String> {
        let mut tags = vec!["schema".to_string(), "skill".to_string()];
        for t in req.tags {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        self.remember(RememberRequest {
            content: req.content,
            memory_type: CerebroMemoryType::Schematic,
            salience: req.salience.or(Some(0.80)),
            tags,
            scope: MemoryScope::shared_cortex(),
            link_to_ids: req.source_ids,
        })
        .await
    }

    async fn find_matching_schemas(&self, query: SchemaQuery) -> Result<Vec<RecalledMemory>> {
        let norm_tags: Vec<String> = query.tags.iter().map(|t| norm_cerebro_tag(t)).collect();
        let lc_concepts: Vec<String> = query
            .concepts
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let items: Vec<RecalledMemory> = {
            let guard = self.entries.read().unwrap();
            guard
                .iter()
                .filter(|m| {
                    m.visibility == "shared" && m.memory_type == CerebroMemoryType::Schematic
                })
                .filter_map(|m| {
                    let tag_hit = norm_tags
                        .iter()
                        .any(|nt| m.tags.iter().any(|ct| norm_cerebro_tag(ct) == *nt));
                    let c_lc = m.content.to_ascii_lowercase();
                    let concept_hit = lc_concepts.iter().any(|c| c_lc.contains(c.as_str()));
                    if (norm_tags.is_empty() && lc_concepts.is_empty()) || tag_hit || concept_hit {
                        Some(RecalledMemory {
                            id: m.id.clone(),
                            content: m.content.clone(),
                            memory_type: m.memory_type,
                            score: m.salience,
                            tags: m.tags.clone(),
                            is_skill_champion: false,
                            btsp_plateau: m.btsp_plateau,
                            rpe_alert: m.rpe_alert,
                            last_rpe: m.last_rpe,
                        })
                    } else {
                        None
                    }
                })
                .collect()
        };
        Ok(filter_schemas_for_language(
            items,
            query.target_language,
            query.limit.max(1),
        ))
    }

    async fn cortex_stats(&self) -> Result<CortexStatsSnapshot> {
        let entries = self.entries.read().unwrap();
        let links_len = self.links.read().unwrap().len() as u64;
        let (assoc_steps, cereb_steps, outcome_samples) = *self.jepa_steps.read().unwrap();
        let btsp = entries.iter().filter(|m| m.btsp_plateau).count() as u64;
        let rpe = entries.iter().filter(|m| m.rpe_alert).count() as u64;
        let mut models = Vec::new();
        if assoc_steps > 0 {
            models.push(JepaModelSummary {
                model_key: "associative_v1".to_string(),
                step_count: assoc_steps,
                ema_loss: 1.45,
                ema_surprise: 0.42,
                var_surprise: 0.01,
            });
        }
        if cereb_steps > 0 {
            models.push(JepaModelSummary {
                model_key: "cerebellum_v1".to_string(),
                step_count: cereb_steps,
                ema_loss: 0.38,
                ema_surprise: 0.0,
                var_surprise: 0.0,
            });
        }
        let gamma = if assoc_steps > 0 {
            estimate_jepa_maturity_gamma(assoc_steps, 1.45, 64)
        } else {
            0.0
        };
        Ok(CortexStatsSnapshot {
            total_memories: entries.len() as u64,
            total_links: links_len,
            procedure_outcomes: outcome_samples,
            jepa_models: models,
            maturity_gamma: gamma,
            btsp_memories: btsp,
            rpe_alerts: rpe,
            nascent_spines: 0,
            mature_rem_spines: 0,
            ..Default::default()
        })
    }

    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize> {
        let content = std::fs::read_to_string(path)?;
        let _ = self
            .remember(RememberRequest {
                content,
                memory_type: CerebroMemoryType::Semantic,
                salience: Some(0.75),
                tags,
                scope: MemoryScope::shared_cortex(),
                link_to_ids: Vec::new(),
            })
            .await?;
        Ok(1)
    }

    async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport> {
        self.trigger_dream_with_budget(agent_id, 20).await
    }

    async fn trigger_dream_with_budget(
        &self,
        agent_id: Option<&str>,
        max_llm_calls: usize,
    ) -> Result<DreamReport> {
        let safe_agent = sanitize_dream_agent_id(agent_id);
        // D3 enforcement: harvest strictly `Shared` memories or rows owned by `safe_agent`!
        let visible_shared_pairs = {
            let eps = self.episodes.read().unwrap();
            let step_pairs: usize = eps
                .iter()
                .filter(|e| e.agent_id == safe_agent || e.agent_id == HADRON_CORTEX_AGENT_ID)
                .map(|e| e.steps.len().saturating_sub(1))
                .sum();
            let links_count = self.links.read().unwrap().len();
            step_pairs + links_count
        };
        let visible_count = self
            .entries
            .read()
            .unwrap()
            .iter()
            .filter(|m| m.visibility == "shared" || m.agent_id == safe_agent)
            .count();

        let (mut jepa_steps, mut cereb_steps) = (0u64, 0u64);
        {
            let mut js = self.jepa_steps.write().unwrap();
            if visible_shared_pairs >= 8 {
                js.0 += 3;
                jepa_steps = 3;
            }
            if js.2 >= 8 {
                js.1 += 30;
                cereb_steps = 30;
            }
        }
        Ok(DreamReport {
            summary: format!(
                "Mock dream (agent={safe_agent}, max_llm={max_llm_calls}) consolidated {visible_count} visible memories (pairs={visible_shared_pairs})"
            ),
            consolidated_count: visible_count,
            jepa_steps,
            jepa_pairs_trained: if jepa_steps > 0 {
                visible_shared_pairs
            } else {
                0
            },
            jepa_loss: (jepa_steps > 0).then_some(1.45),
            cerebellum_steps: cereb_steps,
        })
    }
}
