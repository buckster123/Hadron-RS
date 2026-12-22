use crate::models::{
    parse_anthropic_models_json, parse_gemini_models_json, parse_ollama_tags_json,
    parse_openai_models_json,
};
use crate::rf_prompts::{
    BuiltPrompt, build_coherence_prompt, build_cross_crate_system4_prompt, build_rf_cavity_prompt,
    build_super_bunch_planner_prompt, build_system4_arbitrator_prompt,
    parse_and_validate_rf_response, parse_coherence_verdict, parse_cross_crate_system4_verdict,
    parse_super_bunch_planner_response, parse_system4_verdict, strip_leading_reasoning_slice,
};
use async_trait::async_trait;
use hadron_core::config::LlmConfig;
use hadron_core::{
    CoherenceRequest, CoherenceVerdict, CrossCrateSystem4Request, CrossCrateSystem4Response,
    EndpointLocality, HadronError, LlmPoolConfig, LlmPort, ModelDescriptor, ModelRole,
    ProviderKind, Result, RfImpulseResponse, RfPromptContext, SuperBunchPlannerRequest,
    SuperBunchPlannerResponse, System4ArbitrationResponse, System4Request, is_loopback_base_url,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

struct PoolRuntime {
    label: String,
    pool: LlmPoolConfig,
    semaphore: Option<Arc<Semaphore>>,
    active_flights: AtomicUsize,
    peak_flights: AtomicUsize,
}

impl PoolRuntime {
    fn from_pool_config(label: String, pool: LlmPoolConfig) -> Self {
        let semaphore = pool
            .max_concurrent
            .filter(|&n| n > 0)
            .map(|n| Arc::new(Semaphore::new(n)));
        Self {
            label,
            pool,
            semaphore,
            active_flights: AtomicUsize::new(0),
            peak_flights: AtomicUsize::new(0),
        }
    }
}

struct ActiveFlightGuard<'a> {
    rt: &'a PoolRuntime,
}

impl<'a> ActiveFlightGuard<'a> {
    fn enter(rt: &'a PoolRuntime) -> Self {
        let now_active = rt.active_flights.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = rt.peak_flights.fetch_max(now_active, Ordering::SeqCst);
        Self { rt }
    }
}

impl Drop for ActiveFlightGuard<'_> {
    fn drop(&mut self) {
        self.rt.active_flights.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Default, Clone, Copy)]
struct CompletionOverrides<'a> {
    pool_name: Option<&'a str>,
    max_output_tokens: Option<u32>,
    reasoning_effort: Option<&'a str>,
}

/// Production multi-provider & multi-pool HTTP client supporting dynamic `/models` discovery,
/// pool-level concurrency semaphores (`D21`), and SSE streaming (`OpenAiCompatSse` + `GeminiSse`)
/// across OpenAI-compatible (ApexRouter, Ollama, vLLM, llama.cpp, OpenRouter, OpenAI, xAI),
/// Anthropic, and Google Gemini.
pub struct MultiProviderLlmClient {
    config: LlmConfig,
    default_pool: PoolRuntime,
    named_pools: BTreeMap<String, PoolRuntime>,
    http: reqwest::Client,
    total_tokens: AtomicU64,
}

impl MultiProviderLlmClient {
    pub fn new(config: LlmConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(20))
            .tcp_keepalive(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| HadronError::Llm(format!("failed initializing reqwest client: {e}")))?;

        let default_pool =
            PoolRuntime::from_pool_config("default".to_string(), config.default_pool_config());
        let mut named_pools = BTreeMap::new();
        for name in config.pools.keys() {
            let resolved = config.resolve_pool(Some(name))?;
            named_pools.insert(
                name.clone(),
                PoolRuntime::from_pool_config(name.clone(), resolved),
            );
        }

        Ok(Self {
            config,
            default_pool,
            named_pools,
            http,
            total_tokens: AtomicU64::new(0),
        })
    }

    pub fn total_tokens_used(&self) -> u64 {
        self.total_tokens.load(Ordering::Relaxed)
    }

    /// Peak concurrent in-flight HTTP completions observed on `pool_name` (`None` = default pool).
    pub fn pool_peak_concurrency(&self, pool_name: Option<&str>) -> Option<usize> {
        self.resolve_runtime(pool_name)
            .ok()
            .map(|rt| rt.peak_flights.load(Ordering::SeqCst))
    }

    pub fn pool_max_concurrent(&self, pool_name: Option<&str>) -> Option<usize> {
        self.resolve_runtime(pool_name)
            .ok()
            .and_then(|rt| rt.pool.max_concurrent)
    }

    fn resolve_runtime(&self, pool_name: Option<&str>) -> Result<&PoolRuntime> {
        let Some(clean) = pool_name.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(&self.default_pool);
        };
        if let Some(rt) = self.named_pools.get(clean) {
            return Ok(rt);
        }
        if clean == "default" {
            return Ok(&self.default_pool);
        }
        let available: Vec<&str> = self.named_pools.keys().map(String::as_str).collect();
        Err(HadronError::Config(format!(
            "unknown LLM pool '{}'; configured [llm.pools]: {:?}",
            clean, available
        )))
    }

    fn read_pool_api_key(rt: &PoolRuntime) -> Result<Option<String>> {
        let env_name = rt
            .pool
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let val = env_name
            .and_then(|k| std::env::var(k).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let optional_key = rt.pool.provider == ProviderKind::OpenAiCompat
            && (rt.pool.effective_locality() == EndpointLocality::Local
                || is_loopback_base_url(&rt.pool.base_url));
        if val.is_none() && !optional_key {
            return Err(HadronError::Llm(format!(
                "API key env var '{}' is not set for remote provider '{}' (pool '{}')",
                env_name.unwrap_or("<unset>"),
                rt.pool.provider.as_str(),
                rt.label
            )));
        }
        Ok(val)
    }

    async fn complete_prompt_routed(
        &self,
        model_id: &str,
        temperature: f32,
        prompt: &BuiltPrompt,
        overrides: CompletionOverrides<'_>,
    ) -> Result<(String, u32)> {
        let rt = self.resolve_runtime(overrides.pool_name)?;
        // Acquire pool-scoped concurrency permit strictly inside any outer VSM S3 permit (`D21`),
        // dropping it immediately upon HTTP completion before CPU `rustc` collimation begins.
        let _pool_permit =
            match &rt.semaphore {
                Some(sem) => Some(sem.clone().acquire_owned().await.map_err(|_| {
                    HadronError::Llm(format!("pool '{}' semaphore closed", rt.label))
                })?),
                None => None,
            };
        let _flight_guard = ActiveFlightGuard::enter(rt);

        let backoffs = [
            std::time::Duration::from_secs(2),
            std::time::Duration::from_secs(5),
        ];
        let mut last_err = None;
        for attempt in 0..=backoffs.len() {
            match self
                .complete_prompt_on_pool_once(rt, model_id, temperature, prompt, overrides)
                .await
            {
                Ok(res) => return Ok(res),
                Err((err, retryable)) if retryable && attempt < backoffs.len() => {
                    let wait = backoffs[attempt];
                    tracing::warn!(
                        pool = %rt.label,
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

    async fn complete_prompt_on_pool_once(
        &self,
        rt: &PoolRuntime,
        model_id: &str,
        temperature: f32,
        prompt: &BuiltPrompt,
        overrides: CompletionOverrides<'_>,
    ) -> std::result::Result<(String, u32), (HadronError, bool)> {
        let key = Self::read_pool_api_key(rt).map_err(|e| (e, false))?;
        let base = rt.pool.normalized_base_url();
        let max_out = overrides
            .max_output_tokens
            .or(rt.pool.max_output_tokens)
            .unwrap_or(self.config.max_output_tokens);

        match rt.pool.provider {
            ProviderKind::OpenAiCompat => {
                let url = format!("{base}/v1/chat/completions");
                let build_payload = |include_stream_opts: bool, include_effort: bool| -> Value {
                    let mut obj = json!({
                        "model": model_id,
                        "stream": true,
                        "temperature": temperature,
                        "max_tokens": max_out,
                        "messages": [
                            { "role": "system", "content": prompt.system },
                            { "role": "user", "content": prompt.user }
                        ]
                    });
                    if include_stream_opts {
                        obj["stream_options"] = json!({ "include_usage": true });
                    }
                    if include_effort
                        && let Some(eff) = overrides.reasoning_effort.filter(|s| !s.is_empty())
                    {
                        obj["reasoning_effort"] = json!(eff);
                    }
                    obj
                };

                let mut resp = self
                    .send_openai_stream_request(&url, key.as_deref(), build_payload(true, true))
                    .await?;
                if resp.status() == reqwest::StatusCode::BAD_REQUEST {
                    let err_body = resp.text().await.unwrap_or_default();
                    let unsupported_opt = err_body.contains("stream_options")
                        || err_body.contains("reasoning_effort");
                    if unsupported_opt {
                        resp = self
                            .send_openai_stream_request(
                                &url,
                                key.as_deref(),
                                build_payload(false, false),
                            )
                            .await?;
                    } else {
                        return Err((
                            HadronError::Llm(format!(
                                "OpenAI-compat HTTP 400 (pool '{}'): {err_body}",
                                rt.label
                            )),
                            false,
                        ));
                    }
                }

                let status = resp.status();
                if !status.is_success() {
                    let body = resp.text().await.unwrap_or_default();
                    let retryable = is_retryable_http_status(status);
                    return Err((
                        HadronError::Llm(format!(
                            "OpenAI-compat HTTP {status} (pool '{}'): {body}",
                            rt.label
                        )),
                        retryable,
                    ));
                }

                let stream_tag = format!("OpenAI-compat SSE `{model_id}` (pool '{}')", rt.label);
                let raw_bytes = read_sse_stream_with_idle_ceiling(&mut resp, &stream_tag).await?;
                let body = String::from_utf8_lossy(&raw_bytes);
                let (text, thinking, tokens) = parse_openai_sse_or_json_body(&body)?;
                if let Some(th) = &thinking {
                    tracing::debug!(
                        pool = %rt.label,
                        model = %model_id,
                        thinking_chars = th.len(),
                        "stripped reasoning block from OpenAiCompatSse response"
                    );
                }
                self.total_tokens
                    .fetch_add(u64::from(tokens), Ordering::Relaxed);
                Ok((text, tokens))
            }
            ProviderKind::Anthropic => {
                let k = key.ok_or_else(|| {
                    (
                        HadronError::Llm(format!(
                            "Anthropic requires API key in {:?}",
                            rt.pool.api_key_env
                        )),
                        false,
                    )
                })?;
                let resp = self
                    .http
                    .post(format!("{base}/v1/messages"))
                    .timeout(std::time::Duration::from_secs(600))
                    .header("x-api-key", k)
                    .header("anthropic-version", "2023-06-01")
                    .json(&json!({
                        "model": model_id,
                        "max_tokens": max_out,
                        "temperature": temperature,
                        "system": prompt.system,
                        "messages": [
                            { "role": "user", "content": prompt.user }
                        ]
                    }))
                    .send()
                    .await
                    .map_err(|e| {
                        let retryable = !e.is_timeout();
                        (
                            HadronError::Llm(format!("Anthropic request failed: {e}")),
                            retryable,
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
                            "Gemini requires API key in {:?}",
                            rt.pool.api_key_env
                        )),
                        false,
                    )
                })?;
                let clean_model = model_id.strip_prefix("models/").unwrap_or(model_id);
                // Gemma 4 models hosted on `/v1beta` advertise `outputTokenLimit = 32768` (vs 65536 on Gemini 4).
                let gemini_max_out = if clean_model.to_ascii_lowercase().starts_with("gemma-") {
                    max_out.min(32_768)
                } else {
                    max_out
                };
                let url =
                    format!("{base}/v1beta/models/{clean_model}:streamGenerateContent?alt=sse");
                let send_fut = self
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
                            "maxOutputTokens": gemini_max_out,
                            "responseMimeType": "application/json",
                        }
                    }))
                    .send();

                let mut resp =
                    tokio::time::timeout(std::time::Duration::from_secs(360), send_fut)
                        .await
                        .map_err(|_| {
                            (
                                HadronError::Llm(format!(
                                    "Gemini stream initial response timed out after 360s on `{clean_model}`"
                                )),
                                false,
                            )
                        })?
                        .map_err(|e| {
                            let retryable = !e.is_timeout();
                            (
                                HadronError::Llm(format!("Gemini request failed: {e}")),
                                retryable,
                            )
                        })?;
                let status = resp.status();
                if !status.is_success() {
                    let body = resp.text().await.unwrap_or_default();
                    let retryable = is_retryable_http_status(status);
                    return Err((
                        HadronError::Llm(format!("Gemini HTTP {status}: {body}")),
                        retryable,
                    ));
                }

                let stream_tag = format!("Gemini SSE `{clean_model}` (pool '{}')", rt.label);
                let raw_bytes = read_sse_stream_with_idle_ceiling(&mut resp, &stream_tag).await?;
                let body = String::from_utf8_lossy(&raw_bytes);
                let (text, tokens) = parse_gemini_sse_or_json_body(&body)?;
                self.total_tokens
                    .fetch_add(u64::from(tokens), Ordering::Relaxed);
                Ok((text, tokens))
            }
        }
    }

    async fn send_openai_stream_request(
        &self,
        url: &str,
        key: Option<&str>,
        payload: Value,
    ) -> std::result::Result<reqwest::Response, (HadronError, bool)> {
        let mut rb = self.http.post(url).json(&payload);
        if let Some(k) = key {
            rb = rb.bearer_auth(k);
        }
        tokio::time::timeout(std::time::Duration::from_secs(360), rb.send())
            .await
            .map_err(|_| {
                (
                    HadronError::Llm(format!(
                        "OpenAI-compat stream initial response timed out after 360s ({url})"
                    )),
                    false,
                )
            })?
            .map_err(|e| {
                let retryable = !e.is_timeout();
                (
                    HadronError::Llm(format!("OpenAI-compat request failed: {e}")),
                    retryable,
                )
            })
    }
}

/// Streams HTTP response chunks enforcing a `180s` between-chunk idle timeout and a `900s`
/// overall RF safety ceiling (`D18` & `D21`) so local 15–45 tok/s coders and heavy cloud
/// reasoning isotopes never get decapitated mid-generation.
async fn read_sse_stream_with_idle_ceiling(
    resp: &mut reqwest::Response,
    stream_tag: &str,
) -> std::result::Result<Vec<u8>, (HadronError, bool)> {
    let stream_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(900);
    let mut raw_bytes: Vec<u8> = Vec::with_capacity(16 * 1024);
    loop {
        let now = tokio::time::Instant::now();
        if now >= stream_deadline {
            return Err((
                HadronError::Llm(format!(
                    "{stream_tag} exceeded 900s safety ceiling ({} bytes received)",
                    raw_bytes.len()
                )),
                false,
            ));
        }
        let wait = (stream_deadline - now).min(std::time::Duration::from_secs(180));
        match tokio::time::timeout(wait, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => raw_bytes.extend_from_slice(&chunk),
            Ok(Ok(None)) => break,
            Ok(Err(e)) => {
                let retryable = !e.is_timeout();
                return Err((
                    HadronError::Llm(format!("{stream_tag} read failed: {e}")),
                    retryable,
                ));
            }
            Err(_) => {
                return Err((
                    HadronError::Llm(format!(
                        "{stream_tag} went idle for >180s ({} bytes received)",
                        raw_bytes.len()
                    )),
                    false,
                ));
            }
        }
    }
    Ok(raw_bytes)
}

/// Parses either an OpenAI-compatible SSE stream (`data: {...}` frames + `data: [DONE]`) or a
/// single non-streaming OpenAI chat completion JSON object (`D21`), separating `reasoning_content`
/// and leading `<think>...</think>` blocks into diagnostic metadata (`Option<String>`) before
/// returning `(clean_assistant_text, extracted_reasoning, total_tokens)`.
pub fn parse_openai_sse_or_json_body(
    body: &str,
) -> std::result::Result<(String, Option<String>, u32), (HadronError, bool)> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err((
            HadronError::Llm("empty OpenAI-compat response body".into()),
            true,
        ));
    }

    let mut frames: Vec<Value> = Vec::new();
    let is_single_json = trimmed.starts_with('{');
    if is_single_json {
        let val: Value = serde_json::from_str(trimmed).map_err(|e| {
            (
                HadronError::Llm(format!("invalid OpenAI-compat JSON: {e}")),
                false,
            )
        })?;
        frames.push(val);
    } else {
        for line in trimmed.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
                continue;
            }
            if let Some(data_str) = line.strip_prefix("data:") {
                let payload = data_str.trim();
                if payload.is_empty() || payload == "[DONE]" {
                    continue;
                }
                let val: Value = serde_json::from_str(payload).map_err(|e| {
                    (
                        HadronError::Llm(format!("invalid OpenAI-compat SSE JSON frame: {e}")),
                        false,
                    )
                })?;
                frames.push(val);
            }
        }
    }

    if frames.is_empty() {
        return Err((
            HadronError::Llm(format!(
                "no valid OpenAI-compat SSE/JSON frames found in response ({} chars)",
                trimmed.len()
            )),
            true,
        ));
    }

    let mut out_text = String::new();
    let mut reasoning_buf = String::new();
    let mut max_tokens: u64 = 0;

    for val in &frames {
        if let Some(err_obj) = val.get("error")
            && !err_obj.is_null()
        {
            return Err((
                HadronError::Llm(format!("OpenAI-compat stream error frame: {err_obj}")),
                true,
            ));
        }
        if let Some(usage) = val.get("usage") {
            if let Some(tot) = usage["total_tokens"].as_u64() {
                max_tokens = max_tokens.max(tot);
            } else {
                let pt = usage["prompt_tokens"].as_u64().unwrap_or(0);
                let ct = usage["completion_tokens"].as_u64().unwrap_or(0);
                max_tokens = max_tokens.max(pt.saturating_add(ct));
            }
        }

        if let Some(choice) = val["choices"].as_array().and_then(|c| c.first()) {
            let delta = &choice["delta"];
            if !delta.is_null() {
                if let Some(rc) = delta["reasoning_content"]
                    .as_str()
                    .or_else(|| delta["reasoning"].as_str())
                {
                    reasoning_buf.push_str(rc);
                }
                if let Some(c) = delta["content"].as_str() {
                    out_text.push_str(c);
                }
            } else {
                let msg = &choice["message"];
                if let Some(rc) = msg["reasoning_content"]
                    .as_str()
                    .or_else(|| msg["reasoning"].as_str())
                {
                    reasoning_buf.push_str(rc);
                }
                if let Some(c) = msg["content"].as_str() {
                    out_text.push_str(c);
                }
            }
        }
    }

    let (clean_slice, inline_thought) = strip_leading_reasoning_slice(&out_text);
    if let Some(th) = inline_thought {
        if !reasoning_buf.is_empty() {
            reasoning_buf.push('\n');
        }
        reasoning_buf.push_str(th);
    }

    if clean_slice.is_empty() {
        return Err((
            HadronError::Llm(format!(
                "missing non-thought assistant content across {} OpenAI-compat frame(s) (reasoning_chars={})",
                frames.len(),
                reasoning_buf.len()
            )),
            true,
        ));
    }

    let extracted_reasoning = (!reasoning_buf.trim().is_empty()).then_some(reasoning_buf);
    Ok((
        clean_slice.to_string(),
        extracted_reasoning,
        max_tokens as u32,
    ))
}

/// Parses either a Gemini `:streamGenerateContent?alt=sse` multi-event body (`data: {...}` frames)
/// or a single `:generateContent` JSON body, skipping internal `thought: true` reasoning parts and
/// concatenating all model output text chunks in stream order.
pub fn parse_gemini_sse_or_json_body(
    body: &str,
) -> std::result::Result<(String, u32), (HadronError, bool)> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err((HadronError::Llm("empty Gemini response body".into()), true));
    }

    let mut frames: Vec<Value> = Vec::new();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let val: Value = serde_json::from_str(trimmed)
            .map_err(|e| (HadronError::Llm(format!("invalid Gemini JSON: {e}")), false))?;
        if let Some(arr) = val.as_array() {
            frames.extend(arr.iter().cloned());
        } else {
            frames.push(val);
        }
    } else {
        for line in trimmed.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            if let Some(data_str) = line.strip_prefix("data:") {
                let payload = data_str.trim();
                if payload.is_empty() || payload == "[DONE]" {
                    continue;
                }
                let val: Value = serde_json::from_str(payload).map_err(|e| {
                    (
                        HadronError::Llm(format!("invalid Gemini SSE JSON frame: {e}")),
                        false,
                    )
                })?;
                frames.push(val);
            }
        }
    }

    if frames.is_empty() {
        return Err((
            HadronError::Llm(format!(
                "no valid Gemini SSE/JSON frames found in response ({} chars)",
                trimmed.len()
            )),
            true,
        ));
    }

    let mut out_text = String::new();
    let mut max_tokens: u64 = 0;
    let mut finish_reason: Option<String> = None;

    for val in &frames {
        if let Some(tok) = val["usageMetadata"]["totalTokenCount"].as_u64() {
            max_tokens = max_tokens.max(tok);
        }
        if let Some(fr) = val["candidates"][0]["finishReason"].as_str() {
            finish_reason = Some(fr.to_string());
        }
        if let Some(parts) = val["candidates"][0]["content"]["parts"].as_array() {
            for part in parts {
                if part["thought"].as_bool().unwrap_or(false) {
                    continue;
                }
                if let Some(t) = part["text"].as_str() {
                    out_text.push_str(t);
                }
            }
        }
    }

    if out_text.is_empty() {
        return Err((
            HadronError::Llm(format!(
                "missing non-thought Gemini text across {} frame(s) (finishReason={:?})",
                frames.len(),
                finish_reason
            )),
            true,
        ));
    }

    Ok((out_text, max_tokens as u32))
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
        self.list_pool_models(None).await
    }

    async fn list_pool_models(&self, pool_name: Option<&str>) -> Result<Vec<ModelDescriptor>> {
        let rt = self.resolve_runtime(pool_name)?;
        let key = Self::read_pool_api_key(rt)?;
        let base = rt.pool.normalized_base_url();

        match rt.pool.provider {
            ProviderKind::OpenAiCompat => {
                let mut rb = self.http.get(format!("{base}/v1/models"));
                if let Some(k) = &key {
                    rb = rb.bearer_auth(k);
                }
                let resp = rb.send().await.map_err(|e| {
                    HadronError::Llm(format!(
                        "GET {base}/v1/models (pool '{}') failed: {e}",
                        rt.label
                    ))
                })?;
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    // Fallback to native Ollama `/api/tags`
                    let ollama_resp = self
                        .http
                        .get(format!("{base}/api/tags"))
                        .send()
                        .await
                        .map_err(|e| {
                            HadronError::Llm(format!(
                                "GET {base}/api/tags (pool '{}') failed: {e}",
                                rt.label
                            ))
                        })?;
                    let status = ollama_resp.status();
                    let body = ollama_resp.text().await.unwrap_or_default();
                    if !status.is_success() {
                        return Err(HadronError::Llm(format!(
                            "Ollama /api/tags HTTP {status} (pool '{}'): {body}",
                            rt.label
                        )));
                    }
                    return parse_ollama_tags_json(&body);
                }
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(HadronError::Llm(format!(
                        "GET /v1/models HTTP {status} (pool '{}'): {body}",
                        rt.label
                    )));
                }
                parse_openai_models_json(&body)
            }
            ProviderKind::Anthropic => {
                let k = key.ok_or_else(|| {
                    HadronError::Llm(format!(
                        "Anthropic /v1/models requires {:?} (pool '{}')",
                        rt.pool.api_key_env, rt.label
                    ))
                })?;
                let resp = self
                    .http
                    .get(format!("{base}/v1/models"))
                    .header("x-api-key", k)
                    .header("anthropic-version", "2023-06-01")
                    .send()
                    .await
                    .map_err(|e| {
                        HadronError::Llm(format!(
                            "Anthropic /v1/models (pool '{}') failed: {e}",
                            rt.label
                        ))
                    })?;
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(HadronError::Llm(format!(
                        "Anthropic /v1/models HTTP {status} (pool '{}'): {body}",
                        rt.label
                    )));
                }
                parse_anthropic_models_json(&body)
            }
            ProviderKind::Gemini => {
                let k = key.ok_or_else(|| {
                    HadronError::Llm(format!(
                        "Gemini /v1beta/models requires {:?} (pool '{}')",
                        rt.pool.api_key_env, rt.label
                    ))
                })?;
                let resp = self
                    .http
                    .get(format!("{base}/v1beta/models"))
                    .header("x-goog-api-key", k)
                    .send()
                    .await
                    .map_err(|e| {
                        HadronError::Llm(format!(
                            "Gemini /v1beta/models (pool '{}') failed: {e}",
                            rt.label
                        ))
                    })?;
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(HadronError::Llm(format!(
                        "Gemini /v1beta/models HTTP {status} (pool '{}'): {body}",
                        rt.label
                    )));
                }
                parse_gemini_models_json(&body)
            }
        }
    }

    async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse> {
        let prompt = build_rf_cavity_prompt(ctx);
        let (raw, tokens) = self
            .complete_prompt_routed(
                &ctx.model_id,
                ctx.temperature,
                &prompt,
                CompletionOverrides {
                    pool_name: ctx.pool_name.as_deref(),
                    max_output_tokens: ctx.max_output_tokens_override,
                    reasoning_effort: ctx.reasoning_effort.as_deref(),
                },
            )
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
        let (raw, tokens) = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                },
            )
            .await?;
        parse_coherence_verdict(&raw, tokens)
    }

    async fn arbitrate_system4(&self, req: &System4Request) -> Result<System4ArbitrationResponse> {
        let prompt = build_system4_arbitrator_prompt(req);
        let (raw, tokens) = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                },
            )
            .await?;
        parse_system4_verdict(&raw, &req.crate_rel_dir, tokens)
    }

    async fn plan_super_bunch(
        &self,
        req: &SuperBunchPlannerRequest,
    ) -> Result<SuperBunchPlannerResponse> {
        let prompt = build_super_bunch_planner_prompt(req);
        let (raw, tokens) = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                },
            )
            .await?;
        parse_super_bunch_planner_response(&raw, req.max_crates, tokens)
    }

    async fn arbitrate_cross_crate_system4(
        &self,
        req: &CrossCrateSystem4Request,
    ) -> Result<CrossCrateSystem4Response> {
        let prompt = build_cross_crate_system4_prompt(req);
        let (raw, tokens) = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                },
            )
            .await?;
        parse_cross_crate_system4_verdict(&raw, &req.upstream_crate_rel_dir, tokens)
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
