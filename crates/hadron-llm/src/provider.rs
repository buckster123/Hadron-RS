use crate::models::{
    parse_anthropic_models_json, parse_gemini_models_json, parse_ollama_tags_json,
    parse_openai_models_json,
};
use crate::rf_prompts::{
    BuiltPrompt, build_coherence_prompt, build_cross_crate_system4_prompt, build_rf_cavity_prompt,
    build_super_bunch_planner_prompt, build_system4_arbitrator_prompt,
    parse_and_validate_rf_response_with_envelope, parse_coherence_verdict,
    parse_cross_crate_system4_verdict, parse_super_bunch_planner_response, parse_system4_verdict,
    strip_leading_reasoning_slice,
};
use async_trait::async_trait;
use hadron_core::config::LlmConfig;
use hadron_core::{
    CapturedRfImpulse, CoherenceRequest, CoherenceVerdict, CrossCrateSystem4Request,
    CrossCrateSystem4Response, EndpointLocality, EnvelopeFormat, HadronError, LlmPoolConfig,
    LlmPort, ModelDescriptor, ModelRole, ProviderKind, Result, RfImpulseResponse, RfPromptContext,
    SuperBunchPlannerRequest, SuperBunchPlannerResponse, System4ArbitrationResponse,
    System4Request, is_loopback_base_url,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

struct PoolRuntime {
    label: String,
    pool: LlmPoolConfig,
    semaphore: Option<Arc<Semaphore>>,
    cooldown_until: Mutex<Option<tokio::time::Instant>>,
    cooldown_hits: AtomicUsize,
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
            cooldown_until: Mutex::new(None),
            cooldown_hits: AtomicUsize::new(0),
            active_flights: AtomicUsize::new(0),
            peak_flights: AtomicUsize::new(0),
        }
    }
}

struct AttemptError {
    err: HadronError,
    retryable: bool,
    is_rate_limit: bool,
    suggested_wait: Option<std::time::Duration>,
}

impl From<(HadronError, bool)> for AttemptError {
    fn from((err, retryable): (HadronError, bool)) -> Self {
        Self {
            err,
            retryable,
            is_rate_limit: false,
            suggested_wait: None,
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

#[derive(Clone, Copy)]
struct CompletionOverrides<'a> {
    pool_name: Option<&'a str>,
    max_output_tokens: Option<u32>,
    reasoning_effort: Option<&'a str>,
    extra_body: Option<&'a BTreeMap<String, Value>>,
    force_json_mime: bool,
}

impl Default for CompletionOverrides<'_> {
    fn default() -> Self {
        Self {
            pool_name: None,
            max_output_tokens: None,
            reasoning_effort: None,
            extra_body: None,
            force_json_mime: true,
        }
    }
}

#[derive(Debug, Clone)]
struct CompletionOutput {
    text: String,
    thinking: Option<String>,
    tokens: u32,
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
    cancel_token: Option<CancellationToken>,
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
            cancel_token: None,
        })
    }

    /// Attaches an optional VSM System 5 [`CancellationToken`] so `429` pool cooldown sleeps
    /// preempt immediately on abort (`D21.1`).
    pub fn with_cancellation_token(mut self, token: CancellationToken) -> Self {
        self.cancel_token = Some(token);
        self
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

    /// Number of HTTP `429` / rate-limit cooldown events recorded on `pool_name` (`None` = default pool).
    pub fn pool_cooldown_hits(&self, pool_name: Option<&str>) -> Option<usize> {
        self.resolve_runtime(pool_name)
            .ok()
            .map(|rt| rt.cooldown_hits.load(Ordering::SeqCst))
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

    async fn sleep_preemptible(&self, wait: std::time::Duration) -> Result<()> {
        if let Some(tok) = &self.cancel_token {
            tokio::select! {
                biased;
                _ = tok.cancelled() => Err(HadronError::AlgedonicHalt("aborted during RF Cavity backoff/cooldown".into())),
                _ = tokio::time::sleep(wait) => Ok(()),
            }
        } else {
            tokio::time::sleep(wait).await;
            Ok(())
        }
    }

    async fn await_pool_cooldown(&self, rt: &PoolRuntime) -> Result<()> {
        loop {
            if let Some(tok) = &self.cancel_token
                && tok.is_cancelled()
            {
                return Err(HadronError::AlgedonicHalt(
                    "aborted before RF Cavity pool request".into(),
                ));
            }
            let remaining = {
                let guard = rt.cooldown_until.lock().unwrap_or_else(|e| e.into_inner());
                guard.and_then(|until| until.checked_duration_since(tokio::time::Instant::now()))
            };
            let Some(wait) = remaining.filter(|d| !d.is_zero()) else {
                return Ok(());
            };
            self.sleep_preemptible(wait).await?;
        }
    }

    fn arm_pool_rate_limit_cooldown(
        &self,
        rt: &PoolRuntime,
        suggested_wait: Option<std::time::Duration>,
        rate_limit_attempt: u32,
    ) -> std::time::Duration {
        let hit_seq = rt.cooldown_hits.fetch_add(1, Ordering::SeqCst) + 1;
        let max_wait_secs = rt
            .pool
            .max_rate_limit_wait_secs
            .unwrap_or(self.config.max_rate_limit_wait_secs)
            .max(1);
        let fallback_secs = (5_u64.saturating_mul(u64::from(rate_limit_attempt))).max(2);
        let raw_wait =
            suggested_wait.unwrap_or_else(|| std::time::Duration::from_secs(fallback_secs));
        let clamped = raw_wait.clamp(
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(max_wait_secs),
        );
        // Deterministic `500ms..=1500ms` jitter (`D21.1`) seeded from monotonic hit sequence + nanos.
        let nanos_mix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::from(d.subsec_millis()))
            .unwrap_or(0);
        let jitter_ms = 500 + (((hit_seq as u64).wrapping_mul(313) ^ nanos_mix) % 1001);
        let target_wait = clamped + std::time::Duration::from_millis(jitter_ms);

        let now = tokio::time::Instant::now();
        let mut guard = rt.cooldown_until.lock().unwrap_or_else(|e| e.into_inner());
        let next_until = match *guard {
            Some(existing) if existing > now => {
                // Share active pool cooldown window across in-flight siblings (+ 150ms stagger).
                existing.max(now + target_wait) + std::time::Duration::from_millis(150)
            }
            _ => now + target_wait,
        };
        *guard = Some(next_until);
        next_until.saturating_duration_since(now)
    }

    async fn complete_prompt_routed(
        &self,
        model_id: &str,
        temperature: f32,
        prompt: &BuiltPrompt,
        overrides: CompletionOverrides<'_>,
    ) -> Result<CompletionOutput> {
        let rt = self.resolve_runtime(overrides.pool_name)?;
        // Acquire pool-scoped concurrency permit strictly inside any outer VSM S3 permit (`D21`),
        // dropping it immediately upon HTTP completion before CPU `rustc` collimation begins.
        let _pool_permit = match &rt.semaphore {
            Some(sem) => {
                if let Some(tok) = &self.cancel_token {
                    let permit = tokio::select! {
                            biased;
                            _ = tok.cancelled() => {
                                return Err(HadronError::AlgedonicHalt("aborted waiting for pool permit".into()));
                            }
                            res = sem.clone().acquire_owned() => res,
                        }
                        .map_err(|_| HadronError::Llm(format!("pool '{}' semaphore closed", rt.label)))?;
                    Some(permit)
                } else {
                    Some(sem.clone().acquire_owned().await.map_err(|_| {
                        HadronError::Llm(format!("pool '{}' semaphore closed", rt.label))
                    })?)
                }
            }
            None => None,
        };
        let _flight_guard = ActiveFlightGuard::enter(rt);

        let transient_backoffs = [
            std::time::Duration::from_secs(2),
            std::time::Duration::from_secs(5),
        ];
        let max_429_retries = rt
            .pool
            .max_429_retries
            .unwrap_or(self.config.max_429_retries);
        let mut transient_attempts = 0usize;
        let mut rate_limit_attempts = 0u32;

        loop {
            self.await_pool_cooldown(rt).await?;
            match self
                .complete_prompt_on_pool_once(rt, model_id, temperature, prompt, overrides)
                .await
            {
                Ok(res) => return Ok(res),
                Err(ae) if ae.is_rate_limit && rate_limit_attempts < max_429_retries => {
                    rate_limit_attempts += 1;
                    let armed_wait = self.arm_pool_rate_limit_cooldown(
                        rt,
                        ae.suggested_wait,
                        rate_limit_attempts,
                    );
                    tracing::warn!(
                        pool = %rt.label,
                        rate_limit_attempt = rate_limit_attempts,
                        max_429_retries,
                        cooldown_ms = armed_wait.as_millis() as u64,
                        error = %ae.err,
                        "pool rate-limited (429/503); armed shared pool cooldown_until"
                    );
                }
                Err(ae)
                    if !ae.is_rate_limit
                        && ae.retryable
                        && transient_attempts < transient_backoffs.len() =>
                {
                    let wait = transient_backoffs[transient_attempts];
                    transient_attempts += 1;
                    tracing::warn!(
                        pool = %rt.label,
                        attempt = transient_attempts,
                        wait_secs = wait.as_secs(),
                        error = %ae.err,
                        "transient RF Cavity HTTP error; backing off and retrying"
                    );
                    self.sleep_preemptible(wait).await?;
                }
                Err(ae) => return Err(ae.err),
            }
        }
    }

    async fn complete_prompt_on_pool_once(
        &self,
        rt: &PoolRuntime,
        model_id: &str,
        temperature: f32,
        prompt: &BuiltPrompt,
        overrides: CompletionOverrides<'_>,
    ) -> std::result::Result<CompletionOutput, AttemptError> {
        let key = Self::read_pool_api_key(rt).map_err(|e| (e, false))?;
        let base = rt.pool.normalized_base_url();
        let max_out = overrides
            .max_output_tokens
            .or(rt.pool.max_output_tokens)
            .unwrap_or(self.config.max_output_tokens);

        match rt.pool.provider {
            ProviderKind::OpenAiCompat => {
                let url = format!("{base}/v1/chat/completions");
                let has_pool_extra = !rt.pool.extra_body.is_empty();
                let has_override_extra = overrides.extra_body.is_some_and(|m| !m.is_empty());
                let has_any_extra = has_pool_extra || has_override_extra;
                let build_payload = |include_stream_opts: bool,
                                     include_effort: bool,
                                     include_extra: bool|
                 -> Value {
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
                    if include_extra && let Some(map) = obj.as_object_mut() {
                        for (k, v) in &rt.pool.extra_body {
                            if !matches!(k.as_str(), "model" | "messages" | "stream") {
                                map.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(ext) = overrides.extra_body {
                            for (k, v) in ext {
                                if !matches!(k.as_str(), "model" | "messages" | "stream") {
                                    map.insert(k.clone(), v.clone());
                                }
                            }
                        }
                    }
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
                    .send_openai_stream_request(
                        &url,
                        key.as_deref(),
                        build_payload(true, true, true),
                    )
                    .await?;
                if resp.status() == reqwest::StatusCode::BAD_REQUEST {
                    let err_body = resp.text().await.unwrap_or_default();
                    let extra_rejected = has_any_extra
                        && (rt.pool.extra_body.keys().any(|k| err_body.contains(k))
                            || overrides
                                .extra_body
                                .is_some_and(|m| m.keys().any(|k| err_body.contains(k)))
                            || err_body.to_ascii_lowercase().contains("unknown")
                            || err_body.to_ascii_lowercase().contains("unrecognized")
                            || err_body.to_ascii_lowercase().contains("unsupported")
                            || err_body.to_ascii_lowercase().contains("extra inputs"));
                    let unsupported_opt = err_body.contains("stream_options")
                        || err_body.contains("reasoning_effort")
                        || extra_rejected;
                    if unsupported_opt {
                        tracing::warn!(
                            pool = %rt.label,
                            model = %model_id,
                            err_body = %err_body,
                            "OpenAI-compat endpoint rejected optional request keys (HTTP 400); retrying with optional stream_options/reasoning_effort/extra_body stripped"
                        );
                        resp = self
                            .send_openai_stream_request(
                                &url,
                                key.as_deref(),
                                build_payload(false, false, !extra_rejected),
                            )
                            .await?;
                    } else {
                        return Err((
                            HadronError::Llm(format!(
                                "OpenAI-compat HTTP 400 (pool '{}'): {err_body}",
                                rt.label
                            )),
                            false,
                        )
                            .into());
                    }
                }

                let status = resp.status();
                if !status.is_success() {
                    let headers = resp.headers().clone();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(classify_http_failure(
                        status,
                        &headers,
                        &body,
                        format!("OpenAI-compat HTTP {status} (pool '{}'): {body}", rt.label),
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
                Ok(CompletionOutput {
                    text,
                    thinking,
                    tokens,
                })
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
                let headers = resp.headers().clone();
                let body = resp.text().await.unwrap_or_default();
                if !status.is_success() {
                    return Err(classify_http_failure(
                        status,
                        &headers,
                        &body,
                        format!("Anthropic HTTP {status}: {body}"),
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
                Ok(CompletionOutput {
                    text,
                    thinking: None,
                    tokens,
                })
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
                let mut gen_cfg = json!({
                    "temperature": temperature,
                    "maxOutputTokens": gemini_max_out,
                });
                if overrides.force_json_mime {
                    gen_cfg["responseMimeType"] = json!("application/json");
                }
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
                        "generationConfig": gen_cfg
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
                    let headers = resp.headers().clone();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(classify_http_failure(
                        status,
                        &headers,
                        &body,
                        format!("Gemini HTTP {status}: {body}"),
                    ));
                }

                let stream_tag = format!("Gemini SSE `{clean_model}` (pool '{}')", rt.label);
                let raw_bytes = read_sse_stream_with_idle_ceiling(&mut resp, &stream_tag).await?;
                let body = String::from_utf8_lossy(&raw_bytes);
                let (text, tokens) = parse_gemini_sse_or_json_body(&body)?;
                self.total_tokens
                    .fetch_add(u64::from(tokens), Ordering::Relaxed);
                Ok(CompletionOutput {
                    text,
                    thinking: None,
                    tokens,
                })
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
                    .or_else(|| delta["thinking"].as_str())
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
                    .or_else(|| msg["thinking"].as_str())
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

fn classify_http_failure(
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
    body: &str,
    msg: String,
) -> AttemptError {
    let suggested_wait = parse_rate_limit_retry_delay(headers, body);
    let lower = body.to_ascii_lowercase();
    let is_503_throttle = status == reqwest::StatusCode::SERVICE_UNAVAILABLE
        && (suggested_wait.is_some()
            || lower.contains("rate")
            || lower.contains("quota")
            || lower.contains("resource_exhausted")
            || lower.contains("overloaded")
            || lower.contains("capacity"));
    let is_rate_limit = status == reqwest::StatusCode::TOO_MANY_REQUESTS || is_503_throttle;
    AttemptError {
        err: HadronError::Llm(msg),
        retryable: is_rate_limit || is_retryable_http_status(status),
        is_rate_limit,
        suggested_wait,
    }
}

/// Parses human-readable rate-limit duration tokens such as `"38"`, `"41.2s"`, `"500ms"`,
/// `"1m2s"`, `"1m2.5s"`, or `"2h1m"` into a positive [`std::time::Duration`] (`D21.1`).
pub fn parse_human_duration_str(raw: &str) -> Option<std::time::Duration> {
    let s = raw.trim().trim_end_matches('.');
    if s.is_empty() {
        return None;
    }
    if let Ok(secs) = s.parse::<f64>()
        && secs.is_finite()
        && secs > 0.0
    {
        return std::time::Duration::try_from_secs_f64(secs).ok();
    }

    let mut total = std::time::Duration::ZERO;
    let mut matched_any = false;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let num_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if i == num_start {
            return None;
        }
        let val: f64 = s[num_start..i].parse().ok()?;
        if !val.is_finite() || val < 0.0 {
            return None;
        }
        let unit_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let unit = s[unit_start..i].to_ascii_lowercase();
        let part = match unit.as_str() {
            "ms" => std::time::Duration::try_from_secs_f64(val / 1000.0).ok()?,
            "" | "s" | "sec" | "secs" => std::time::Duration::try_from_secs_f64(val).ok()?,
            "m" | "min" | "mins" => std::time::Duration::try_from_secs_f64(val * 60.0).ok()?,
            "h" | "hr" | "hrs" => std::time::Duration::try_from_secs_f64(val * 3600.0).ok()?,
            _ => return None,
        };
        total = total.saturating_add(part);
        matched_any = true;
    }

    (matched_any && !total.is_zero()).then_some(total)
}

/// Extracts a provider-requested `429` / rate-limit retry delay (`D21.1`) in strict priority order:
/// 1. `Retry-After` HTTP header (numeric seconds or RFC-2822 / HTTP-date delta)
/// 2. `x-ratelimit-reset-tokens` / `x-ratelimit-reset-requests` duration headers (`"38s"`, `"500ms"`, `"1m2s"`)
/// 3. Google RPC JSON `error.details[*]` (`@type` ending in `google.rpc.RetryInfo` -> `retryDelay`)
///    or `"retry in <N>s"` message text fallback.
pub fn parse_rate_limit_retry_delay(
    headers: &reqwest::header::HeaderMap,
    body: &str,
) -> Option<std::time::Duration> {
    // 1. `Retry-After` header (seconds or HTTP-date)
    if let Some(ra) = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = ra.trim();
        if let Some(d) = parse_human_duration_str(trimmed) {
            return Some(d);
        }
        if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(trimmed) {
            let delta = dt.with_timezone(&chrono::Utc) - chrono::Utc::now();
            if delta.num_milliseconds() > 0 {
                return Some(std::time::Duration::from_millis(
                    delta.num_milliseconds() as u64
                ));
            }
        }
    }

    // 2. `x-ratelimit-reset-tokens` / `x-ratelimit-reset-requests`
    for hdr_name in ["x-ratelimit-reset-tokens", "x-ratelimit-reset-requests"] {
        if let Some(val) = headers.get(hdr_name).and_then(|v| v.to_str().ok())
            && let Some(d) = parse_human_duration_str(val)
        {
            return Some(d);
        }
    }

    // 3. Google RPC `RetryInfo.retryDelay` inside JSON body (`error.details[*]`)
    let trimmed_body = body.trim();
    if trimmed_body.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed_body)
    {
        if let Some(details) = val
            .pointer("/error/details")
            .and_then(Value::as_array)
            .or_else(|| val.get("details").and_then(Value::as_array))
        {
            for item in details {
                let is_retry_info = item
                    .get("@type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.ends_with("google.rpc.RetryInfo"));
                if is_retry_info
                    && let Some(delay_str) = item.get("retryDelay").and_then(Value::as_str)
                    && let Some(d) = parse_human_duration_str(delay_str)
                {
                    return Some(d);
                }
            }
        }
        if let Some(msg) = val.pointer("/error/message").and_then(Value::as_str)
            && let Some(d) = extract_retry_in_phrase(msg)
        {
            return Some(d);
        }
    }

    extract_retry_in_phrase(trimmed_body)
}

fn extract_retry_in_phrase(text: &str) -> Option<std::time::Duration> {
    let lower = text.to_ascii_lowercase();
    let idx = lower.find("retry in ")?;
    let after = text[idx + "retry in ".len()..].trim_start();
    let token_end = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .unwrap_or(after.len());
    parse_human_duration_str(&after[..token_end])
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
        Ok(self.execute_rf_impulse_captured(ctx).await?.response)
    }

    async fn execute_rf_impulse_captured(
        &self,
        ctx: &RfPromptContext,
    ) -> Result<CapturedRfImpulse> {
        let prompt = build_rf_cavity_prompt(ctx);
        let force_json_mime = ctx.envelope_format == EnvelopeFormat::HadronRfJson
            || matches!(
                ctx.role,
                ModelRole::SpecArchitect | ModelRole::System4Architect
            );
        let out = self
            .complete_prompt_routed(
                &ctx.model_id,
                ctx.temperature,
                &prompt,
                CompletionOverrides {
                    pool_name: ctx.pool_name.as_deref(),
                    max_output_tokens: ctx.max_output_tokens_override,
                    reasoning_effort: ctx.reasoning_effort.as_deref(),
                    extra_body: (!ctx.extra_body.is_empty()).then_some(&ctx.extra_body),
                    force_json_mime,
                },
            )
            .await?;

        let owned_filter: Option<Vec<PathBuf>> = match ctx.role {
            ModelRole::SpecArchitect | ModelRole::System4Architect => None,
            _ if !ctx.allowed_owned_paths.is_empty() => Some(ctx.allowed_owned_paths.clone()),
            _ => Some(ctx.owned_files.keys().cloned().collect()),
        };

        let (response, envelope_used) = parse_and_validate_rf_response_with_envelope(
            &out.text,
            owned_filter.as_deref(),
            ctx.envelope_format,
            out.tokens,
        )?;
        let reasoning_chars = out
            .thinking
            .as_ref()
            .map_or(0, |s| s.chars().count() as u32);
        Ok(CapturedRfImpulse {
            response,
            prompt_system: prompt.system,
            prompt_user: prompt.user,
            raw_completion: out.text,
            thinking: out.thinking,
            reasoning_chars,
            envelope_used,
        })
    }

    async fn evaluate_coherence(&self, req: &CoherenceRequest) -> Result<CoherenceVerdict> {
        let prompt = build_coherence_prompt(req);
        let out = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                    ..Default::default()
                },
            )
            .await?;
        parse_coherence_verdict(&out.text, out.tokens)
    }

    async fn arbitrate_system4(&self, req: &System4Request) -> Result<System4ArbitrationResponse> {
        let prompt = build_system4_arbitrator_prompt(req);
        let out = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                    ..Default::default()
                },
            )
            .await?;
        parse_system4_verdict(&out.text, &req.crate_rel_dir, out.tokens)
    }

    async fn plan_super_bunch(
        &self,
        req: &SuperBunchPlannerRequest,
    ) -> Result<SuperBunchPlannerResponse> {
        let prompt = build_super_bunch_planner_prompt(req);
        let out = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                    ..Default::default()
                },
            )
            .await?;
        parse_super_bunch_planner_response(&out.text, req.max_crates, out.tokens)
    }

    async fn arbitrate_cross_crate_system4(
        &self,
        req: &CrossCrateSystem4Request,
    ) -> Result<CrossCrateSystem4Response> {
        let prompt = build_cross_crate_system4_prompt(req);
        let out = self
            .complete_prompt_routed(
                &req.model_id,
                0.1,
                &prompt,
                CompletionOverrides {
                    pool_name: req.pool_name.as_deref(),
                    max_output_tokens: req.max_output_tokens_override,
                    reasoning_effort: req.reasoning_effort.as_deref(),
                    ..Default::default()
                },
            )
            .await?;
        parse_cross_crate_system4_verdict(&out.text, &req.upstream_crate_rel_dir, out.tokens)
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
        Ok(self.execute_rf_impulse_captured(ctx).await?.response)
    }

    async fn execute_rf_impulse_captured(
        &self,
        ctx: &RfPromptContext,
    ) -> Result<CapturedRfImpulse> {
        let prompt = build_rf_cavity_prompt(ctx);
        let prompt_system = prompt.system.clone();
        let prompt_user = prompt.user.clone();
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

        let (_, inline_thought) = strip_leading_reasoning_slice(&raw);
        let thinking = inline_thought.map(str::to_string);
        let reasoning_chars = thinking.as_ref().map_or(0, |s| s.chars().count() as u32);
        let (response, envelope_used) = parse_and_validate_rf_response_with_envelope(
            &raw,
            owned_filter.as_deref(),
            ctx.envelope_format,
            tokens,
        )?;
        Ok(CapturedRfImpulse {
            response,
            prompt_system,
            prompt_user,
            raw_completion: raw,
            thinking,
            reasoning_chars,
            envelope_used,
        })
    }

    async fn evaluate_coherence(&self, _req: &CoherenceRequest) -> Result<CoherenceVerdict> {
        Ok(CoherenceVerdict {
            coherence_score: self.coherence_score,
            rationale: "Scripted deterministic coherence pass".to_string(),
            tokens_used: 120,
        })
    }
}
