use crate::models::{
    parse_anthropic_models_json, parse_gemini_models_json, parse_ollama_tags_json,
    parse_openai_models_json,
};
use crate::rf_prompts::{
    BuiltPrompt, build_coherence_prompt, build_rf_cavity_prompt, build_system4_arbitrator_prompt,
    parse_and_validate_rf_response, parse_coherence_verdict, parse_system4_verdict,
};
use async_trait::async_trait;
use hadron_core::config::LlmConfig;
use hadron_core::{
    CoherenceRequest, CoherenceVerdict, HadronError, LlmPort, ModelDescriptor, ModelRole,
    ProviderKind, Result, RfImpulseResponse, RfPromptContext, System4ArbitrationResponse,
    System4Request,
};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Production multi-provider HTTP client supporting dynamic `/models` discovery across
/// OpenAI-compatible (ApexRouter, Ollama, OpenRouter, OpenAI, xAI), Anthropic, and Google Gemini.
pub struct MultiProviderLlmClient {
    config: LlmConfig,
    http: reqwest::Client,
    total_tokens: AtomicU64,
}

impl MultiProviderLlmClient {
    pub fn new(config: LlmConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(20))
            .timeout(std::time::Duration::from_secs(240))
            .build()
            .map_err(|e| HadronError::Llm(format!("failed initializing reqwest client: {e}")))?;
        Ok(Self {
            config,
            http,
            total_tokens: AtomicU64::new(0),
        })
    }

    pub fn total_tokens_used(&self) -> u64 {
        self.total_tokens.load(Ordering::Relaxed)
    }

    fn base_url(&self) -> String {
        self.config.base_url.trim_end_matches('/').to_string()
    }

    fn is_loopback_base(&self) -> bool {
        let b = self.config.base_url.as_str();
        b.contains("://127.0.0.1") || b.contains("://localhost") || b.contains("://[::1]")
    }

    fn read_api_key(&self) -> Result<Option<String>> {
        let val = std::env::var(&self.config.api_key_env)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if val.is_none() && !self.is_loopback_base() {
            return Err(HadronError::Llm(format!(
                "API key env var '{}' is not set for remote provider '{}'",
                self.config.api_key_env,
                self.config.provider.as_str()
            )));
        }
        Ok(val)
    }

    async fn complete_prompt(
        &self,
        model_id: &str,
        temperature: f32,
        prompt: &BuiltPrompt,
    ) -> Result<(String, u32)> {
        let backoffs = [
            std::time::Duration::from_secs(2),
            std::time::Duration::from_secs(5),
        ];
        let mut last_err = None;
        for attempt in 0..=backoffs.len() {
            match self
                .complete_prompt_once(model_id, temperature, prompt)
                .await
            {
                Ok(res) => return Ok(res),
                Err((err, retryable)) if retryable && attempt < backoffs.len() => {
                    let wait = backoffs[attempt];
                    tracing::warn!(
                        attempt = attempt + 1,
                        wait_secs = wait.as_secs(),
                        error = %err,
                        "transient RF Cavity HTTP error; backing off and retrying"
                    );
                    tokio::time::sleep(wait).await;
                    last_err = Some(err);
                }
                Err((err, _)) => return Err(err),
            }
        }
        Err(last_err.unwrap_or_else(|| HadronError::Llm("RF Cavity retry loop exhausted".into())))
    }

    async fn complete_prompt_once(
        &self,
        model_id: &str,
        temperature: f32,
        prompt: &BuiltPrompt,
    ) -> std::result::Result<(String, u32), (HadronError, bool)> {
        let key = self.read_api_key().map_err(|e| (e, false))?;
        let base = self.base_url();

        match self.config.provider {
            ProviderKind::OpenAiCompat => {
                let mut rb = self
                    .http
                    .post(format!("{base}/v1/chat/completions"))
                    .json(&json!({
                        "model": model_id,
                        "temperature": temperature,
                        "max_tokens": self.config.max_output_tokens,
                        "messages": [
                            { "role": "system", "content": prompt.system },
                            { "role": "user", "content": prompt.user }
                        ]
                    }));
                if let Some(k) = &key {
                    rb = rb.bearer_auth(k);
                }
                let resp = rb.send().await.map_err(|e| {
                    (
                        HadronError::Llm(format!("OpenAI-compat request failed: {e}")),
                        true,
                    )
                })?;
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    let retryable = is_retryable_http_status(status);
                    return Err((
                        HadronError::Llm(format!("OpenAI-compat HTTP {status}: {body}")),
                        retryable,
                    ));
                }
                let val: Value = serde_json::from_str(&body).map_err(|e| {
                    (
                        HadronError::Llm(format!("invalid completion JSON: {e}")),
                        false,
                    )
                })?;
                let text = val["choices"][0]["message"]["content"]
                    .as_str()
                    .ok_or_else(|| {
                        (
                            HadronError::Llm(format!(
                                "missing choices[0].message.content in {val}"
                            )),
                            true,
                        )
                    })?
                    .to_string();
                let tokens = val["usage"]["total_tokens"].as_u64().unwrap_or(0) as u32;
                self.total_tokens
                    .fetch_add(u64::from(tokens), Ordering::Relaxed);
                Ok((text, tokens))
            }
            ProviderKind::Anthropic => {
                let k = key.ok_or_else(|| {
                    (
                        HadronError::Llm(format!(
                            "Anthropic requires API key in '{}'",
                            self.config.api_key_env
                        )),
                        false,
                    )
                })?;
                let resp = self
                    .http
                    .post(format!("{base}/v1/messages"))
                    .header("x-api-key", k)
                    .header("anthropic-version", "2023-06-01")
                    .json(&json!({
                        "model": model_id,
                        "max_tokens": self.config.max_output_tokens,
                        "temperature": temperature,
                        "system": prompt.system,
                        "messages": [
                            { "role": "user", "content": prompt.user }
                        ]
                    }))
                    .send()
                    .await
                    .map_err(|e| {
                        (
                            HadronError::Llm(format!("Anthropic request failed: {e}")),
                            true,
                        )
                    })?;
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    let retryable = is_retryable_http_status(status);
                    return Err((
                        HadronError::Llm(format!("Anthropic HTTP {status}: {body}")),
                        retryable,
                    ));
                }
                let val: Value = serde_json::from_str(&body).map_err(|e| {
                    (
                        HadronError::Llm(format!("invalid Anthropic JSON: {e}")),
                        false,
                    )
                })?;
                let text = val["content"]
                    .as_array()
                    .and_then(|arr| arr.iter().find_map(|b| b["text"].as_str()))
                    .ok_or_else(|| {
                        (
                            HadronError::Llm(format!("missing text block in {val}")),
                            true,
                        )
                    })?
                    .to_string();
                let in_tok = val["usage"]["input_tokens"].as_u64().unwrap_or(0);
                let out_tok = val["usage"]["output_tokens"].as_u64().unwrap_or(0);
                let tokens = (in_tok + out_tok) as u32;
                self.total_tokens
                    .fetch_add(u64::from(tokens), Ordering::Relaxed);
                Ok((text, tokens))
            }
            ProviderKind::Gemini => {
                let k = key.ok_or_else(|| {
                    (
                        HadronError::Llm(format!(
                            "Gemini requires API key in '{}'",
                            self.config.api_key_env
                        )),
                        false,
                    )
                })?;
                let clean_model = model_id.strip_prefix("models/").unwrap_or(model_id);
                let url = format!("{base}/v1beta/models/{clean_model}:generateContent");
                let resp = self
                    .http
                    .post(url)
                    .header("x-goog-api-key", k)
                    .json(&json!({
                        "systemInstruction": {
                            "parts": [{ "text": prompt.system }]
                        },
                        "contents": [{
                            "role": "user",
                            "parts": [{ "text": prompt.user }]
                        }],
                        "generationConfig": {
                            "temperature": temperature,
                            "maxOutputTokens": self.config.max_output_tokens,
                            "responseMimeType": "application/json",
                        }
                    }))
                    .send()
                    .await
                    .map_err(|e| {
                        (
                            HadronError::Llm(format!("Gemini request failed: {e}")),
                            true,
                        )
                    })?;
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    let retryable = is_retryable_http_status(status);
                    return Err((
                        HadronError::Llm(format!("Gemini HTTP {status}: {body}")),
                        retryable,
                    ));
                }
                let val: Value = serde_json::from_str(&body)
                    .map_err(|e| (HadronError::Llm(format!("invalid Gemini JSON: {e}")), false))?;
                let text = val["candidates"][0]["content"]["parts"][0]["text"]
                    .as_str()
                    .ok_or_else(|| {
                        (
                            HadronError::Llm(format!("missing Gemini text in {val}")),
                            true,
                        )
                    })?
                    .to_string();
                let tokens = val["usageMetadata"]["totalTokenCount"]
                    .as_u64()
                    .unwrap_or(0) as u32;
                self.total_tokens
                    .fetch_add(u64::from(tokens), Ordering::Relaxed);
                Ok((text, tokens))
            }
        }
    }
}

fn is_retryable_http_status(status: reqwest::StatusCode) -> bool {
    matches!(
        status.as_u16(),
        408 | 429 | 500 | 502 | 503 | 504 | 520..=529
    )
}

#[async_trait]
impl LlmPort for MultiProviderLlmClient {
    async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
        let key = self.read_api_key()?;
        let base = self.base_url();

        match self.config.provider {
            ProviderKind::OpenAiCompat => {
                let mut rb = self.http.get(format!("{base}/v1/models"));
                if let Some(k) = &key {
                    rb = rb.bearer_auth(k);
                }
                let resp = rb
                    .send()
                    .await
                    .map_err(|e| HadronError::Llm(format!("GET {base}/v1/models failed: {e}")))?;
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    // Fallback to native Ollama `/api/tags`
                    let ollama_resp = self
                        .http
                        .get(format!("{base}/api/tags"))
                        .send()
                        .await
                        .map_err(|e| {
                            HadronError::Llm(format!("GET {base}/api/tags failed: {e}"))
                        })?;
                    let status = ollama_resp.status();
                    let body = ollama_resp.text().await.unwrap_or_default();
                    if !status.is_success() {
                        return Err(HadronError::Llm(format!(
                            "Ollama /api/tags HTTP {status}: {body}"
                        )));
                    }
                    return parse_ollama_tags_json(&body);
                }
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(HadronError::Llm(format!(
                        "GET /v1/models HTTP {status}: {body}"
                    )));
                }
                parse_openai_models_json(&body)
            }
            ProviderKind::Anthropic => {
                let k = key.ok_or_else(|| {
                    HadronError::Llm(format!(
                        "Anthropic /v1/models requires '{}'",
                        self.config.api_key_env
                    ))
                })?;
                let resp = self
                    .http
                    .get(format!("{base}/v1/models"))
                    .header("x-api-key", k)
                    .header("anthropic-version", "2023-06-01")
                    .send()
                    .await
                    .map_err(|e| HadronError::Llm(format!("Anthropic /v1/models failed: {e}")))?;
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(HadronError::Llm(format!(
                        "Anthropic /v1/models HTTP {status}: {body}"
                    )));
                }
                parse_anthropic_models_json(&body)
            }
            ProviderKind::Gemini => {
                let k = key.ok_or_else(|| {
                    HadronError::Llm(format!(
                        "Gemini /v1beta/models requires '{}'",
                        self.config.api_key_env
                    ))
                })?;
                let resp = self
                    .http
                    .get(format!("{base}/v1beta/models"))
                    .header("x-goog-api-key", k)
                    .send()
                    .await
                    .map_err(|e| HadronError::Llm(format!("Gemini /v1beta/models failed: {e}")))?;
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(HadronError::Llm(format!(
                        "Gemini /v1beta/models HTTP {status}: {body}"
                    )));
                }
                parse_gemini_models_json(&body)
            }
        }
    }

    async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
        let prompt = build_rf_cavity_prompt(ctx);
        let (raw, tokens) = self
            .complete_prompt(&ctx.model_id, ctx.temperature, &prompt)
            .await?;

        let owned_filter: Option<Vec<PathBuf>> = match ctx.role {
            ModelRole::SpecArchitect | ModelRole::System4Architect => None,
            _ if !ctx.allowed_owned_paths.is_empty() => Some(ctx.allowed_owned_paths.clone()),
            _ => Some(ctx.owned_files.keys().cloned().collect()),
        };

        parse_and_validate_rf_response(&raw, owned_filter.as_deref(), tokens)
    }

    async fn evaluate_coherence(&self, req: &CoherenceRequest) -> Result<CoherenceVerdict> {
        let prompt = build_coherence_prompt(req);
        let (raw, tokens) = self.complete_prompt(&req.model_id, 0.1, &prompt).await?;
        parse_coherence_verdict(&raw, tokens)
    }

    async fn arbitrate_system4(&self, req: &System4Request) -> Result<System4ArbitrationResponse> {
        let prompt = build_system4_arbitrator_prompt(req);
        let (raw, tokens) = self.complete_prompt(&req.model_id, 0.1, &prompt).await?;
        parse_system4_verdict(&raw, &req.crate_rel_dir, tokens)
    }
}

// ---------------------------------------------------------------------------
// ScriptedMockLlmClient (Zero-spend deterministic simulator for Phases 3 & 4)
// ---------------------------------------------------------------------------

pub struct ScriptedMockLlmClient {
    models: Vec<ModelDescriptor>,
    rf_queue: Mutex<VecDeque<(String, u32)>>,
    coherence_score: f32,
    recorded_prompts: Mutex<Vec<BuiltPrompt>>,
}

impl ScriptedMockLlmClient {
    pub fn new(responses: Vec<(String, u32)>, coherence_score: f32) -> Self {
        Self {
            models: vec![ModelDescriptor {
                id: "mock-frontier-v1".to_string(),
                display_name: Some("Mock Frontier Model".to_string()),
                provider: ProviderKind::OpenAiCompat,
                owned_by: Some("hadron-mock".to_string()),
            }],
            rf_queue: Mutex::new(VecDeque::from(responses)),
            coherence_score,
            recorded_prompts: Mutex::new(Vec::new()),
        }
    }

    pub fn recorded_prompts(&self) -> Vec<BuiltPrompt> {
        self.recorded_prompts.lock().unwrap().clone()
    }
}

#[async_trait]
impl LlmPort for ScriptedMockLlmClient {
    async fn list_models(&self) -> Result<Vec<ModelDescriptor>> {
        Ok(self.models.clone())
    }

    async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
        let prompt = build_rf_cavity_prompt(ctx);
        self.recorded_prompts.lock().unwrap().push(prompt);

        let (raw, tokens) = self
            .rf_queue
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| HadronError::Llm("ScriptedMockLlmClient queue exhausted".into()))?;

        let owned_filter: Option<Vec<PathBuf>> = match ctx.role {
            ModelRole::SpecArchitect | ModelRole::System4Architect => None,
            _ if !ctx.allowed_owned_paths.is_empty() => Some(ctx.allowed_owned_paths.clone()),
            _ => Some(ctx.owned_files.keys().cloned().collect()),
        };

        parse_and_validate_rf_response(&raw, owned_filter.as_deref(), tokens)
    }

    async fn evaluate_coherence(&self, _req: &CoherenceRequest) -> Result<CoherenceVerdict> {
        Ok(CoherenceVerdict {
            coherence_score: self.coherence_score,
            rationale: "Scripted deterministic coherence pass".to_string(),
            tokens_used: 120,
        })
    }
}
