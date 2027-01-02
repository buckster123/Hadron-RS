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
    CrossCrateSystem4Response, EndpointLocality, EnvelopeFormat, GOTCHA_REFLEX_PROBE_CHARS,
    GotchaReflexHit, GotchaReflexProbe, HadronError, LlmPoolConfig, LlmPort, ModelDescriptor,
    ModelRole, Polarity, ProviderKind, Result, RfImpulseResponse, RfPromptContext,
    SuperBunchPlannerRequest, SuperBunchPlannerResponse, System4ArbitrationResponse,
    System4Request, append_gotcha_reflex_tail, is_loopback_base_url, reasoning_effort_is_active,
    snap_think_to_clause_boundary,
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

/// Default local OpenAI-compatible NPU/Vulkan sampling repetition penalty (`D25.1` `MSG-078`).
pub const DEFAULT_LOCAL_REPETITION_PENALTY: f64 = 1.04;

/// Default local OpenAI-compatible NPU/Vulkan sampling presence penalty (`D25.1` `MSG-078`).
pub const DEFAULT_LOCAL_PRESENCE_PENALTY: f64 = 0.10;

/// Minimum total UTF-8 byte length before the periodic multi-line block circuit-breaker arms (`D25.1`).
const DEGENERATE_BLOCK_MIN_TEXT_BYTES: usize = 600;

/// Detects degenerate periodic repetition at the tail of visible post-`<think>` output (`D25.1` `MSG-078`):
/// 1. `>= 4` consecutive identical non-empty trimmed lines of `>= 18` Unicode scalar values each at the tail
///    (including when a multi-token SSE delta has already begun streaming a prefix of the 5th identical line), OR
/// 2. Once `text.len() >= 600`, `>= 3` consecutive identical `80`-byte or `140`-byte UTF-8-aligned
///    (`str::floor_char_boundary`) non-whitespace blocks at the tail.
#[must_use]
pub fn has_degenerate_repetition(text: &str) -> bool {
    if has_tail_identical_lines(text, 4, 18) {
        return true;
    }
    if text.len() >= DEGENERATE_BLOCK_MIN_TEXT_BYTES
        && (tail_has_repeated_utf8_block(text, 80, 3) || tail_has_repeated_utf8_block(text, 140, 3))
    {
        return true;
    }
    false
}

fn has_tail_identical_lines(text: &str, min_consecutive: usize, min_chars: usize) -> bool {
    let mut rev_non_empty = text.lines().rev().map(str::trim).filter(|l| !l.is_empty());
    let Some(first) = rev_non_empty.next() else {
        return false;
    };
    let Some(second) = rev_non_empty.next() else {
        return false;
    };

    if first == second {
        if first.chars().count() < min_chars {
            return false;
        }
        let mut run = 2usize;
        for next in rev_non_empty {
            if next == first {
                run += 1;
                if run >= min_consecutive {
                    return true;
                }
            } else {
                break;
            }
        }
        run >= min_consecutive
    } else if !text.ends_with('\n')
        && second.chars().count() >= min_chars
        && second.starts_with(first)
    {
        // Multi-token SSE chunks can deliver `...\n<prefix_of_5th_copy>` in one frame right after
        // completing the 4th identical line.
        let mut run = 1usize;
        for next in rev_non_empty {
            if next == second {
                run += 1;
                if run >= min_consecutive {
                    return true;
                }
            } else {
                break;
            }
        }
        run >= min_consecutive
    } else {
        false
    }
}

fn tail_has_repeated_utf8_block(text: &str, block_bytes: usize, min_repeats: usize) -> bool {
    if block_bytes == 0 || min_repeats < 2 || text.len() < block_bytes.saturating_mul(min_repeats) {
        return false;
    }
    let start = text.floor_char_boundary(text.len() - block_bytes);
    let unit = &text[start..];
    if unit.trim().is_empty() {
        return false;
    }
    let mut rest = &text[..start];
    for _ in 1..min_repeats {
        let Some(stripped) = rest.strip_suffix(unit) else {
            return false;
        };
        rest = stripped;
    }
    true
}

/// Strictly monotonic per-orbit OpenAI-compatible SSE stream state machine (`D25.1` Guard #3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum OrbitStreamPhase {
    #[default]
    Streaming,
    ProbedAt240,
    CircuitBrokenAt1400,
}

impl OrbitStreamPhase {
    fn transition_to(&mut self, next: Self) {
        debug_assert!(
            next > *self,
            "non-monotonic OrbitStreamPhase transition: {self:?} -> {next:?}"
        );
        *self = next;
    }
}

#[derive(Clone, Copy)]
struct CompletionOverrides<'a> {
    pool_name: Option<&'a str>,
    max_output_tokens: Option<u32>,
    reasoning_effort: Option<&'a str>,
    extra_body: Option<&'a BTreeMap<String, Value>>,
    force_json_mime: bool,
    max_think_chars: Option<u32>,
    gotcha_reflex: Option<&'a GotchaReflexProbe>,
    initial_stream_phase: OrbitStreamPhase,
}

impl Default for CompletionOverrides<'_> {
    fn default() -> Self {
        Self {
            pool_name: None,
            max_output_tokens: None,
            reasoning_effort: None,
            extra_body: None,
            force_json_mime: true,
            max_think_chars: None,
            gotcha_reflex: None,
            initial_stream_phase: OrbitStreamPhase::Streaming,
        }
    }
}

#[derive(Debug, Clone)]
struct CompletionOutput {
    text: String,
    thinking: Option<String>,
    tokens: u32,
    effective_prompt_user: String,
    think_circuit_broken: bool,
    gotcha_reflex_id: Option<String>,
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
                let is_local_pool = rt.pool.effective_locality() == EndpointLocality::Local;
                let user_has_extra_key = |key: &str| -> bool {
                    rt.pool.extra_body.contains_key(key)
                        || overrides.extra_body.is_some_and(|m| m.contains_key(key))
                };
                let inject_default_rep_penalty =
                    is_local_pool && !user_has_extra_key("repetition_penalty");
                let inject_default_pres_penalty =
                    is_local_pool && !user_has_extra_key("presence_penalty");
                let has_local_default_penalties =
                    inject_default_rep_penalty || inject_default_pres_penalty;
                let has_pool_extra = !rt.pool.extra_body.is_empty();
                let has_override_extra = overrides.extra_body.is_some_and(|m| !m.is_empty());
                let has_any_extra =
                    has_pool_extra || has_override_extra || has_local_default_penalties;
                let effort_active = reasoning_effort_is_active(overrides.reasoning_effort);
                let effective_think_cap: Option<usize> = overrides
                    .max_think_chars
                    .filter(|&n| n > 0 && effort_active)
                    .map(|n| n as usize);

                let inject_extra_fields =
                    |map: &mut serde_json::Map<String, Value>, phase2_mode: bool| {
                        if inject_default_rep_penalty {
                            map.insert(
                                "repetition_penalty".to_string(),
                                json!(DEFAULT_LOCAL_REPETITION_PENALTY),
                            );
                        }
                        if inject_default_pres_penalty {
                            map.insert(
                                "presence_penalty".to_string(),
                                json!(DEFAULT_LOCAL_PRESENCE_PENALTY),
                            );
                        }
                        let is_reserved = |k: &str| -> bool {
                            matches!(k, "model" | "messages" | "stream")
                                || (phase2_mode
                                    && matches!(
                                        k,
                                        "continue_final_message"
                                            | "add_generation_prompt"
                                            | "reasoning_effort"
                                    ))
                        };
                        for (k, v) in &rt.pool.extra_body {
                            if !is_reserved(k.as_str()) {
                                map.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(ext) = overrides.extra_body {
                            for (k, v) in ext {
                                if !is_reserved(k.as_str()) {
                                    map.insert(k.clone(), v.clone());
                                }
                            }
                        }
                    };

                let is_extra_rejected_body = |err_body: &str| -> bool {
                    has_any_extra
                        && (rt.pool.extra_body.keys().any(|k| err_body.contains(k))
                            || overrides
                                .extra_body
                                .is_some_and(|m| m.keys().any(|k| err_body.contains(k)))
                            || (has_local_default_penalties
                                && (err_body.contains("repetition_penalty")
                                    || err_body.contains("presence_penalty")))
                            || err_body.to_ascii_lowercase().contains("unknown")
                            || err_body.to_ascii_lowercase().contains("unrecognized")
                            || err_body.to_ascii_lowercase().contains("unsupported")
                            || err_body.to_ascii_lowercase().contains("extra inputs"))
                };

                let build_payload = |include_stream_opts: bool,
                                     include_effort: bool,
                                     include_extra: bool,
                                     user_content: &str|
                 -> Value {
                    let mut obj = json!({
                        "model": model_id,
                        "stream": true,
                        "temperature": temperature,
                        "max_tokens": max_out,
                        "messages": [
                            { "role": "system", "content": prompt.system },
                            { "role": "user", "content": user_content }
                        ]
                    });
                    if include_extra && let Some(map) = obj.as_object_mut() {
                        inject_extra_fields(map, false);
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

                let mut active_user_prompt = prompt.user.clone();
                let mut stream_phase = overrides.initial_stream_phase;
                let mut recorded_reflex_id: Option<String> = None;
                let mut accumulated_abort_tokens: u32 = 0;

                // At most 2 Phase-1 stream attempts per orbit: initial stream (`Streaming`) and
                // at most 1 `[PRE-FLIGHT GOTCHA REFLEX]` tail-appended retry (`ProbedAt240`, `D25.1` Guard #3).
                for attempt_idx in 0..2 {
                    let mut include_stream_opts = true;
                    let mut include_extra = true;
                    let mut resp = self
                        .send_openai_stream_request(
                            &url,
                            key.as_deref(),
                            build_payload(true, true, true, &active_user_prompt),
                        )
                        .await?;
                    if resp.status() == reqwest::StatusCode::BAD_REQUEST {
                        let err_body = resp.text().await.unwrap_or_default();
                        let extra_rejected = is_extra_rejected_body(&err_body);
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
                            include_stream_opts = false;
                            include_extra = !extra_rejected;
                            resp = self
                                .send_openai_stream_request(
                                    &url,
                                    key.as_deref(),
                                    build_payload(false, false, include_extra, &active_user_prompt),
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

                    let stream_tag =
                        format!("OpenAI-compat SSE `{model_id}` (pool '{}')", rt.label);
                    let reflex_for_stream = if attempt_idx == 0
                        && effort_active
                        && stream_phase == OrbitStreamPhase::Streaming
                    {
                        overrides.gotcha_reflex
                    } else {
                        None
                    };

                    let outcome = scan_openai_sse_stream_incremental(
                        &mut resp,
                        &stream_tag,
                        &active_user_prompt,
                        &mut stream_phase,
                        reflex_for_stream,
                        effective_think_cap,
                    )
                    .await?;
                    // Drop Phase-1 HTTP socket immediately so FastFlowLM `is_cancelled()` halts NPU decode
                    // whenever `scan_openai_sse_stream_incremental` completes or aborts early.
                    drop(resp);

                    match outcome {
                        OpenAiStreamOutcome::Completed {
                            text,
                            thinking,
                            tokens,
                        } => {
                            if let Some(th) = &thinking {
                                tracing::debug!(
                                    pool = %rt.label,
                                    model = %model_id,
                                    thinking_chars = th.len(),
                                    "stripped reasoning block from OpenAiCompatSse response"
                                );
                            }
                            let total_tok = accumulated_abort_tokens.saturating_add(tokens);
                            self.total_tokens
                                .fetch_add(u64::from(total_tok), Ordering::Relaxed);
                            return Ok(CompletionOutput {
                                text,
                                thinking,
                                tokens: total_tok,
                                effective_prompt_user: active_user_prompt,
                                think_circuit_broken: false,
                                gotcha_reflex_id: recorded_reflex_id,
                            });
                        }
                        OpenAiStreamOutcome::ReflexTriggered {
                            hit,
                            partial_tokens,
                        } => {
                            accumulated_abort_tokens =
                                accumulated_abort_tokens.saturating_add(partial_tokens);
                            tracing::info!(
                                pool = %rt.label,
                                model = %model_id,
                                procedure_id = %hit.procedure_id,
                                phase = ?stream_phase,
                                "early-<think> Order-A Cerebro v1.4 reflex hit; aborting Phase 1 and retrying once with tail directive"
                            );
                            active_user_prompt = append_gotcha_reflex_tail(
                                &active_user_prompt,
                                &hit.procedure_id,
                                &hit.hint_text,
                            );
                            recorded_reflex_id = Some(hit.procedure_id);
                            continue;
                        }
                        OpenAiStreamOutcome::ThinkCapReached {
                            snapped_reasoning,
                            partial_tokens,
                        } => {
                            // Execute Phase 2 via `continue_final_message: true` (`temperature = 0.2`,
                            // reflex bypassed because `stream_phase == CircuitBrokenAt1400`, Guard #3).
                            accumulated_abort_tokens =
                                accumulated_abort_tokens.saturating_add(partial_tokens);
                            let cap_val = effective_think_cap.unwrap_or(1_400);
                            tracing::info!(
                                pool = %rt.label,
                                model = %model_id,
                                max_think_chars = cap_val,
                                snapped_len = snapped_reasoning.len(),
                                "Phase-1 <think> ceiling reached; switching to Phase-2 continue_final_message completion"
                            );
                            let closed_think = format!(
                                "<think>\n{snapped_reasoning}\nConcluding analysis: emit the complete solution envelope now.\n</think>\n"
                            );
                            let mut phase2_payload = json!({
                                "model": model_id,
                                "stream": true,
                                "continue_final_message": true,
                                "temperature": 0.2_f32,
                                "top_p": 0.95_f32,
                                "max_tokens": max_out,
                                "messages": [
                                    { "role": "system", "content": prompt.system },
                                    { "role": "user", "content": active_user_prompt },
                                    { "role": "assistant", "content": closed_think }
                                ]
                            });
                            if include_extra && let Some(map) = phase2_payload.as_object_mut() {
                                inject_extra_fields(map, true);
                            }
                            if include_stream_opts {
                                phase2_payload["stream_options"] = json!({ "include_usage": true });
                            }

                            let mut p2_resp = self
                                .send_openai_stream_request(&url, key.as_deref(), phase2_payload)
                                .await?;

                            // Guard #2: Graceful HTTP 400 / 422 fallback if a strict non-flm/vLLM server
                            // rejects `continue_final_message: true` or optional penalty/extra keys.
                            if matches!(
                                p2_resp.status(),
                                reqwest::StatusCode::BAD_REQUEST
                                    | reqwest::StatusCode::UNPROCESSABLE_ENTITY
                            ) {
                                let p2_err_body = p2_resp.text().await.unwrap_or_default();
                                let p2_extra_rejected = is_extra_rejected_body(&p2_err_body);
                                let mut fallback = build_payload(
                                    include_stream_opts && !p2_err_body.contains("stream_options"),
                                    false,
                                    include_extra && !p2_extra_rejected,
                                    &active_user_prompt,
                                );
                                fallback["temperature"] = json!(0.2_f32);
                                if !p2_err_body.contains("reasoning_effort") {
                                    fallback["reasoning_effort"] = json!("none");
                                }
                                p2_resp = self
                                    .send_openai_stream_request(&url, key.as_deref(), fallback)
                                    .await?;
                            }

                            let p2_status = p2_resp.status();
                            if !p2_status.is_success() {
                                let headers = p2_resp.headers().clone();
                                let body = p2_resp.text().await.unwrap_or_default();
                                return Err(classify_http_failure(
                                    p2_status,
                                    &headers,
                                    &body,
                                    format!(
                                        "OpenAI-compat Phase-2 HTTP {p2_status} (pool '{}'): {body}",
                                        rt.label
                                    ),
                                ));
                            }

                            let p2_tag = format!(
                                "OpenAI-compat Phase-2 SSE `{model_id}` (pool '{}')",
                                rt.label
                            );
                            let mut p2_phase = OrbitStreamPhase::CircuitBrokenAt1400;
                            let p2_outcome = scan_openai_sse_stream_incremental(
                                &mut p2_resp,
                                &p2_tag,
                                &active_user_prompt,
                                &mut p2_phase,
                                None,
                                None,
                            )
                            .await?;
                            drop(p2_resp);
                            let (p2_text, _p2_thinking, p2_tokens) = match p2_outcome {
                                OpenAiStreamOutcome::Completed {
                                    text,
                                    thinking,
                                    tokens,
                                } => (text, thinking, tokens),
                                OpenAiStreamOutcome::ReflexTriggered { .. }
                                | OpenAiStreamOutcome::ThinkCapReached { .. } => {
                                    unreachable!(
                                        "Phase-2 stream runs at CircuitBrokenAt1400 with reflex and think cap disarmed"
                                    )
                                }
                            };
                            let total_tok = accumulated_abort_tokens.saturating_add(p2_tokens);
                            self.total_tokens
                                .fetch_add(u64::from(total_tok), Ordering::Relaxed);
                            let combined_thinking = format!(
                                "{snapped_reasoning}\n[think circuit-breaker: capped at {cap_val} chars]"
                            );
                            return Ok(CompletionOutput {
                                text: p2_text,
                                thinking: Some(combined_thinking),
                                tokens: total_tok,
                                effective_prompt_user: active_user_prompt,
                                think_circuit_broken: true,
                                gotcha_reflex_id: recorded_reflex_id,
                            });
                        }
                    }
                }
                Err((
                    HadronError::Llm(format!(
                        "OpenAI-compat orbit stream loop exhausted unexpectedly on `{model_id}`"
                    )),
                    false,
                )
                    .into())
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
                    effective_prompt_user: prompt.user.clone(),
                    think_circuit_broken: false,
                    gotcha_reflex_id: None,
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
                    effective_prompt_user: prompt.user.clone(),
                    think_circuit_broken: false,
                    gotcha_reflex_id: None,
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

enum OpenAiStreamOutcome {
    Completed {
        text: String,
        thinking: Option<String>,
        tokens: u32,
    },
    ReflexTriggered {
        hit: GotchaReflexHit,
        partial_tokens: u32,
    },
    ThinkCapReached {
        snapped_reasoning: String,
        partial_tokens: u32,
    },
}

struct IncrementalOpenAiScanner {
    out_text: String,
    reasoning_buf: String,
    in_inline_think: bool,
    inline_scan_buf: String,
    saw_think_close: bool,
    saw_visible_output: bool,
    saw_tool_calls: bool,
    max_tokens: u64,
    frames_seen: usize,
}

impl IncrementalOpenAiScanner {
    fn new() -> Self {
        Self {
            out_text: String::new(),
            reasoning_buf: String::new(),
            in_inline_think: false,
            inline_scan_buf: String::new(),
            saw_think_close: false,
            saw_visible_output: false,
            saw_tool_calls: false,
            max_tokens: 0,
            frames_seen: 0,
        }
    }

    fn think_disarmed(&self) -> bool {
        self.saw_think_close || self.saw_visible_output || self.saw_tool_calls
    }

    fn visible_post_think_slice(&self) -> Option<&str> {
        if self.in_inline_think || self.out_text.is_empty() {
            return None;
        }
        let (visible, _) = strip_leading_reasoning_slice(&self.out_text);
        (!visible.is_empty()).then_some(visible)
    }

    fn estimated_partial_tokens(&self) -> u32 {
        if self.max_tokens > 0 {
            self.max_tokens as u32
        } else {
            (((self.reasoning_buf.len() + self.out_text.len()) as u32) / 4).max(1)
        }
    }

    fn finish_early_on_repetition(
        self,
    ) -> std::result::Result<(String, Option<String>, u32), (HadronError, bool)> {
        let est_tokens = self.estimated_partial_tokens();
        let (text, thinking, reported_tokens) = self.finish()?;
        let tokens = if reported_tokens > 0 {
            reported_tokens
        } else {
            est_tokens
        };
        Ok((text, thinking, tokens))
    }

    fn feed_sse_line(&mut self, raw_line: &str) -> std::result::Result<(), (HadronError, bool)> {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
            return Ok(());
        }
        let Some(data_str) = line.strip_prefix("data:") else {
            return Ok(());
        };
        let payload = data_str.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return Ok(());
        }
        let val: Value = serde_json::from_str(payload).map_err(|e| {
            (
                HadronError::Llm(format!("invalid OpenAI-compat SSE JSON frame: {e}")),
                false,
            )
        })?;
        self.frames_seen += 1;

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
                self.max_tokens = self.max_tokens.max(tot);
            } else {
                let pt = usage["prompt_tokens"].as_u64().unwrap_or(0);
                let ct = usage["completion_tokens"].as_u64().unwrap_or(0);
                self.max_tokens = self.max_tokens.max(pt.saturating_add(ct));
            }
        }

        if let Some(choice) = val["choices"].as_array().and_then(|c| c.first()) {
            let delta = &choice["delta"];
            if !delta.is_null() {
                if let Some(rc) = delta["reasoning_content"]
                    .as_str()
                    .or_else(|| delta["reasoning"].as_str())
                    .or_else(|| delta["thinking"].as_str())
                    && !rc.is_empty()
                {
                    self.reasoning_buf.push_str(rc);
                }
                if let Some(tcs) = delta["tool_calls"].as_array()
                    && !tcs.is_empty()
                {
                    self.saw_tool_calls = true;
                }
                if let Some(c) = delta["content"].as_str()
                    && !c.is_empty()
                {
                    self.feed_inline_content(c);
                }
            } else {
                let msg = &choice["message"];
                if let Some(rc) = msg["reasoning_content"]
                    .as_str()
                    .or_else(|| msg["reasoning"].as_str())
                    .or_else(|| msg["thinking"].as_str())
                    && !rc.is_empty()
                {
                    self.reasoning_buf.push_str(rc);
                }
                if let Some(tcs) = msg["tool_calls"].as_array()
                    && !tcs.is_empty()
                {
                    self.saw_tool_calls = true;
                }
                if let Some(c) = msg["content"].as_str()
                    && !c.is_empty()
                {
                    self.feed_inline_content(c);
                }
            }
        }
        Ok(())
    }

    fn feed_inline_content(&mut self, chunk: &str) {
        self.inline_scan_buf.push_str(chunk);
        loop {
            if !self.in_inline_think {
                if let Some(pos) = self.inline_scan_buf.find("<think>") {
                    let before = &self.inline_scan_buf[..pos];
                    if !before.is_empty() {
                        if !before.trim().is_empty() {
                            self.saw_visible_output = true;
                        }
                        self.out_text.push_str(before);
                    }
                    self.inline_scan_buf.drain(..pos + "<think>".len());
                    self.in_inline_think = true;
                    continue;
                }
                let hold = partial_tag_hold_len(&self.inline_scan_buf, "<think>");
                let safe_len = self.inline_scan_buf.len() - hold;
                if safe_len > 0 {
                    let emit = &self.inline_scan_buf[..safe_len];
                    if !self.reasoning_buf.is_empty() || !emit.trim().is_empty() {
                        self.saw_visible_output = true;
                    }
                    self.out_text.push_str(emit);
                    self.inline_scan_buf.drain(..safe_len);
                }
                break;
            } else {
                if let Some(pos) = self.inline_scan_buf.find("</think>") {
                    let thought = &self.inline_scan_buf[..pos];
                    if !thought.is_empty() {
                        self.reasoning_buf.push_str(thought);
                    }
                    self.inline_scan_buf.drain(..pos + "</think>".len());
                    self.in_inline_think = false;
                    self.saw_think_close = true;
                    continue;
                }
                let hold = partial_tag_hold_len(&self.inline_scan_buf, "</think>");
                let safe_len = self.inline_scan_buf.len() - hold;
                if safe_len > 0 {
                    self.reasoning_buf
                        .push_str(&self.inline_scan_buf[..safe_len]);
                    self.inline_scan_buf.drain(..safe_len);
                }
                break;
            }
        }
    }

    fn finish(mut self) -> std::result::Result<(String, Option<String>, u32), (HadronError, bool)> {
        if !self.inline_scan_buf.is_empty() {
            if self.in_inline_think {
                self.reasoning_buf.push_str(&self.inline_scan_buf);
            } else {
                self.out_text.push_str(&self.inline_scan_buf);
            }
            self.inline_scan_buf.clear();
        }
        if self.frames_seen == 0 {
            return Err((
                HadronError::Llm("no valid OpenAI-compat SSE frames found in response".into()),
                true,
            ));
        }
        let (clean_slice, inline_thought) = strip_leading_reasoning_slice(&self.out_text);
        if let Some(th) = inline_thought {
            if !self.reasoning_buf.is_empty() {
                self.reasoning_buf.push('\n');
            }
            self.reasoning_buf.push_str(th);
        }
        if clean_slice.is_empty() {
            return Err((
                HadronError::Llm(format!(
                    "missing non-thought assistant content across {} OpenAI-compat frame(s) (reasoning_chars={})",
                    self.frames_seen,
                    self.reasoning_buf.len()
                )),
                true,
            ));
        }
        let extracted_reasoning =
            (!self.reasoning_buf.trim().is_empty()).then_some(self.reasoning_buf);
        Ok((
            clean_slice.to_string(),
            extracted_reasoning,
            self.max_tokens as u32,
        ))
    }
}

fn partial_tag_hold_len(buf: &str, tag: &str) -> usize {
    let max_check = (tag.len() - 1).min(buf.len());
    for len in (1..=max_check).rev() {
        let start = buf.len() - len;
        if buf.is_char_boundary(start) && tag.starts_with(&buf[start..]) {
            return len;
        }
    }
    0
}

/// Incremental OpenAI-compat SSE reader enforcing `180s` idle / `900s` total ceilings (`D18`/`D21`)
/// alongside the monotonic `Streaming -> ProbedAt240 -> CircuitBrokenAt1400` state machine (`D25.1`).
async fn scan_openai_sse_stream_incremental(
    resp: &mut reqwest::Response,
    stream_tag: &str,
    prompt_user: &str,
    phase: &mut OrbitStreamPhase,
    gotcha_reflex: Option<&GotchaReflexProbe>,
    max_think_chars: Option<usize>,
) -> std::result::Result<OpenAiStreamOutcome, (HadronError, bool)> {
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("application/json") && !content_type.contains("event-stream") {
        let raw_bytes = read_sse_stream_with_idle_ceiling(resp, stream_tag).await?;
        let body = String::from_utf8_lossy(&raw_bytes);
        let (text, thinking, tokens) = parse_openai_sse_or_json_body(&body)?;
        return Ok(OpenAiStreamOutcome::Completed {
            text,
            thinking,
            tokens,
        });
    }

    let stream_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(900);
    let mut raw_fallback: Vec<u8> = Vec::new();
    let mut mode_decided = content_type.contains("event-stream");
    let mut is_single_json = false;
    let mut line_buf = String::new();
    let mut scanner = IncrementalOpenAiScanner::new();
    let mut bytes_received = 0usize;
    let mut last_checked_out_len = 0usize;

    loop {
        let now = tokio::time::Instant::now();
        if now >= stream_deadline {
            return Err((
                HadronError::Llm(format!(
                    "{stream_tag} exceeded 900s safety ceiling ({bytes_received} bytes received)"
                )),
                false,
            ));
        }
        let wait = (stream_deadline - now).min(std::time::Duration::from_secs(180));
        match tokio::time::timeout(wait, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                bytes_received += chunk.len();
                if !mode_decided {
                    raw_fallback.extend_from_slice(&chunk);
                    let preview = String::from_utf8_lossy(&raw_fallback);
                    let trimmed = preview.trim_start();
                    if trimmed.is_empty() {
                        continue;
                    }
                    mode_decided = true;
                    if trimmed.starts_with('{') {
                        is_single_json = true;
                        continue;
                    }
                    line_buf.push_str(&preview);
                    raw_fallback.clear();
                } else if is_single_json {
                    raw_fallback.extend_from_slice(&chunk);
                    continue;
                } else {
                    line_buf.push_str(&String::from_utf8_lossy(&chunk));
                }

                while let Some(nl) = line_buf.find('\n') {
                    let line = line_buf[..nl].trim_end_matches('\r').to_string();
                    line_buf.drain(..=nl);
                    scanner.feed_sse_line(&line)?;

                    if !scanner.think_disarmed() {
                        // Monotonic Transition 1: `Streaming -> ProbedAt240` (at most once per orbit, Guard #3)
                        if *phase == OrbitStreamPhase::Streaming
                            && scanner.reasoning_buf.len() >= GOTCHA_REFLEX_PROBE_CHARS
                        {
                            phase.transition_to(OrbitStreamPhase::ProbedAt240);
                            if let Some(probe) = gotcha_reflex
                                && let Some(hit) =
                                    probe.evaluate(prompt_user, &scanner.reasoning_buf).await
                            {
                                return Ok(OpenAiStreamOutcome::ReflexTriggered {
                                    hit,
                                    partial_tokens: scanner.estimated_partial_tokens(),
                                });
                            }
                        }

                        // Monotonic Transition 2: `{Streaming | ProbedAt240} -> CircuitBrokenAt1400` (Guard #2 & #3)
                        if *phase < OrbitStreamPhase::CircuitBrokenAt1400
                            && let Some(cap) = max_think_chars
                            && scanner.reasoning_buf.len() >= cap
                        {
                            phase.transition_to(OrbitStreamPhase::CircuitBrokenAt1400);
                            let snapped =
                                snap_think_to_clause_boundary(&scanner.reasoning_buf, cap)
                                    .to_string();
                            return Ok(OpenAiStreamOutcome::ThinkCapReached {
                                snapped_reasoning: snapped,
                                partial_tokens: scanner.estimated_partial_tokens(),
                            });
                        }
                    }

                    // Rolling post-think repetition circuit-breaker (`D25.1` `MSG-078`):
                    // Checks strictly visible post-`<think>` text so `<think>` stays governed by
                    // `max_think_chars` while degenerate code/line loops abort immediately.
                    if scanner.out_text.len() != last_checked_out_len {
                        last_checked_out_len = scanner.out_text.len();
                        if let Some(visible) = scanner.visible_post_think_slice()
                            && has_degenerate_repetition(visible)
                        {
                            tracing::warn!(
                                stream = %stream_tag,
                                visible_chars = visible.len(),
                                "periodic repetition detected on OpenAiCompatSse; aborting stream early for diagnostic repair orbit"
                            );
                            let (text, thinking, tokens) = scanner.finish_early_on_repetition()?;
                            return Ok(OpenAiStreamOutcome::Completed {
                                text,
                                thinking,
                                tokens,
                            });
                        }
                    }
                }
            }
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
                        "{stream_tag} went idle for >180s ({bytes_received} bytes received)"
                    )),
                    false,
                ));
            }
        }
    }

    if is_single_json || (!mode_decided && !raw_fallback.is_empty()) {
        let body = String::from_utf8_lossy(&raw_fallback);
        let (text, thinking, tokens) = parse_openai_sse_or_json_body(&body)?;
        return Ok(OpenAiStreamOutcome::Completed {
            text,
            thinking,
            tokens,
        });
    }

    if !line_buf.trim().is_empty() {
        let tail = line_buf.trim_end_matches('\r').to_string();
        scanner.feed_sse_line(&tail)?;
    }

    let (text, thinking, tokens) = scanner.finish()?;
    Ok(OpenAiStreamOutcome::Completed {
        text,
        thinking,
        tokens,
    })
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
        let reflex_override = (ctx.polarity == Polarity::Matter
            && reasoning_effort_is_active(ctx.reasoning_effort.as_deref()))
        .then_some(ctx.gotcha_reflex.as_ref())
        .flatten();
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
                    max_think_chars: ctx.max_think_chars,
                    gotcha_reflex: reflex_override,
                    initial_stream_phase: OrbitStreamPhase::Streaming,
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
            prompt_user: out.effective_prompt_user,
            raw_completion: out.text,
            thinking: out.thinking,
            reasoning_chars,
            envelope_used,
            think_circuit_broken: out.think_circuit_broken,
            gotcha_reflex_id: out.gotcha_reflex_id,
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
            think_circuit_broken: false,
            gotcha_reflex_id: None,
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

#[cfg(test)]
mod d25_1_sse_tests {
    use super::*;
    use hadron_core::{
        CerebroMemoryType, CrateTargetKind, DreamReport, LanguageKind, MorphogenState,
        ProcedureQuery, RecallQuery, RecalledMemory, RememberRequest, RingKind, StoreSkillRequest,
    };
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    struct CountingReflexMemory {
        calls: AtomicUsize,
        procedure: Option<RecalledMemory>,
        last_queries: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl hadron_core::MemoryPort for CountingReflexMemory {
        async fn bootstrap_session(&self, _q: &str, _a: &str) -> Result<String> {
            Ok(String::new())
        }
        async fn remember(&self, _r: RememberRequest) -> Result<String> {
            Ok("mem_1".into())
        }
        async fn recall(&self, _q: RecallQuery) -> Result<Vec<RecalledMemory>> {
            Ok(Vec::new())
        }
        async fn store_repair_skill(&self, _r: StoreSkillRequest) -> Result<String> {
            Ok("proc_1".into())
        }
        async fn record_skill_outcome(&self, _id: &str, _won: bool) -> Result<()> {
            Ok(())
        }
        async fn ingest_reference_file(&self, _p: &Path, _t: Vec<String>) -> Result<usize> {
            Ok(0)
        }
        async fn trigger_dream(&self, _a: Option<&str>) -> Result<DreamReport> {
            Ok(DreamReport::default())
        }
        async fn find_relevant_procedures(
            &self,
            query: ProcedureQuery,
        ) -> Result<Vec<RecalledMemory>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.last_queries.lock().unwrap().push(query.query);
            Ok(self.procedure.iter().cloned().collect())
        }
    }

    async fn read_mock_http_json(sock: &mut TcpStream) -> Value {
        let mut buf = Vec::with_capacity(8192);
        let mut tmp = [0u8; 2048];
        let mut hdr_end_opt = None;
        let mut content_len = 0usize;
        loop {
            let n = sock.read(&mut tmp).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if hdr_end_opt.is_none()
                && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
            {
                let end = pos + 4;
                hdr_end_opt = Some(end);
                for line in String::from_utf8_lossy(&buf[..pos]).lines() {
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            if let Some(end) = hdr_end_opt
                && buf.len() >= end + content_len
            {
                return serde_json::from_slice(&buf[end..end + content_len]).unwrap();
            }
        }
        panic!("incomplete HTTP JSON request");
    }

    fn sample_matter_ctx(
        effort: &str,
        max_think_chars: Option<u32>,
        gotcha_reflex: Option<GotchaReflexProbe>,
    ) -> RfPromptContext {
        let mut owned = BTreeMap::new();
        owned.insert(
            PathBuf::from("src/guard.rs"),
            "pub fn hash_seq(seq: u64) -> u64 { todo!() }\n".to_string(),
        );
        RfPromptContext {
            role: ModelRole::MatterCoder,
            model_id: "dory2-loopdraft:4b".to_string(),
            temperature: 0.6,
            diff_line_cap: 120,
            task_goal: "Implement FNV-1a u64 hash".to_string(),
            module_name: "guard".to_string(),
            ring: RingKind::Ps,
            polarity: Polarity::Matter,
            contract_files: BTreeMap::new(),
            owned_files: owned,
            active_diagnostics: Vec::new(),
            recalled_memories: Vec::new(),
            morphogens: MorphogenState::default(),
            request_mitosis: false,
            cytokinesis_stem: None,
            allowed_owned_paths: vec![PathBuf::from("src/guard.rs")],
            mass_ceiling_loc: 400,
            target_package: None,
            crate_rel_dir: PathBuf::new(),
            language: LanguageKind::Rust,
            target_kind: CrateTargetKind::default(),
            repo_skeleton_summary: None,
            upstream_delta_skeletons: None,
            focus_files: BTreeMap::new(),
            s4_binding_ruling: None,
            pool_name: None,
            max_output_tokens_override: Some(2048),
            reasoning_effort: Some(effort.to_string()),
            l5_it_context: None,
            l5_pt_directives: None,
            extra_body: BTreeMap::new(),
            active_num_loops: Some(1),
            envelope_format: EnvelopeFormat::FencedFiles,
            max_think_chars,
            gotcha_reflex,
        }
    }

    #[tokio::test]
    async fn sse_reflex_aborts_at_240_chars_retries_once_with_tail_hint_and_persists_post_hint_prompt()
     {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Attempt 1: stream >240 chars of `<think>` -> aborted by client when reflex hits!
            let (mut s1, _) = listener.accept().await.unwrap();
            let req1 = read_mock_http_json(&mut s1).await;
            let u1 = req1["messages"][1]["content"].as_str().unwrap();
            assert!(!u1.contains("PRE-FLIGHT GOTCHA REFLEX"));

            let hdr =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            let _ = s1.write_all(hdr.as_bytes()).await;
            let long_cot = "┌─ Analyzing E0614 borrow failure on `for &b in seq.to_be_bytes()` — in Rust 2024 fixed arrays iterate by value (`u8`), let me double-check every trait impl and loop invariant across 300+ characters so we cross the 240-byte early-think reflex gate cleanly. ";
            let frame1 = format!(
                "data: {}\n\n",
                json!({"choices":[{"delta":{"reasoning_content": long_cot}}]})
            );
            let _ = s1.write_all(frame1.as_bytes()).await;
            let _ = s1.flush().await;

            // Attempt 2 (post-reflex retry): MUST carry `[PRE-FLIGHT GOTCHA REFLEX]` at tail of `user`
            // and MUST NOT re-trigger reflex even when `<think>` crosses 240 chars again!
            let (mut s2, _) = listener.accept().await.unwrap();
            let req2 = read_mock_http_json(&mut s2).await;
            let u2 = req2["messages"][1]["content"].as_str().unwrap();
            assert!(u2.contains("[PRE-FLIGHT GOTCHA REFLEX id=`proc_e0614`]"));
            assert!(
                u2.trim_end()
                    .ends_with("Iterate `seq.to_be_bytes()` by value (`for b in ...`).")
            );

            let fenced = "### SUMMARY: Implemented FNV-1a hash\n### CONTRACT_COMPLIANT: false\n### FILE: src/guard.rs\n```rust\npub fn hash_seq(seq: u64) -> u64 {\n    let mut h = 0xcbf29ce484222325_u64;\n    for b in seq.to_be_bytes() {\n        h ^= u64::from(b);\n        h = h.wrapping_mul(0x100000001b3);\n    }\n    h\n}\n```\n";
            let sse2 = format!(
                "{hdr}data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"reasoning_content": long_cot}}]}),
                json!({"choices":[{"delta":{"content": fenced},"finish_reason":"stop"}],"usage":{"total_tokens":180}})
            );
            s2.write_all(sse2.as_bytes()).await.unwrap();
        });

        let mem = Arc::new(CountingReflexMemory {
            calls: AtomicUsize::new(0),
            procedure: Some(RecalledMemory {
                id: "proc_e0614".to_string(),
                content: "Iterate `seq.to_be_bytes()` by value (`for b in ...`).".to_string(),
                memory_type: CerebroMemoryType::Procedural,
                score: 0.91,
                tags: vec!["lang:rust".to_string(), "hadron:repair".to_string()],
                is_skill_champion: true,
                btsp_plateau: false,
                rpe_alert: false,
                last_rpe: None,
            }),
            last_queries: Mutex::new(Vec::new()),
        });
        let probe = GotchaReflexProbe {
            memory: mem.clone(),
            language: LanguageKind::Rust,
            module_name: "guard".to_string(),
            active_diagnostics: Vec::new(),
            excluded_ids: BTreeSet::new(),
            min_score: 0.45,
        };
        let cfg = LlmConfig {
            provider: ProviderKind::OpenAiCompat,
            base_url: format!("http://{addr}"),
            locality: Some(EndpointLocality::Local),
            ..Default::default()
        };
        let client = MultiProviderLlmClient::new(cfg).unwrap();
        let ctx = sample_matter_ctx("low", Some(1_400), Some(probe));
        let captured = client.execute_rf_impulse_captured(&ctx).await.unwrap();

        server.await.unwrap();
        // Reflex probe MUST fire at most ONCE across the entire orbit (`Streaming -> ProbedAt240`)!
        assert_eq!(mem.calls.load(Ordering::SeqCst), 1);
        assert_eq!(captured.gotcha_reflex_id.as_deref(), Some("proc_e0614"));
        assert!(!captured.think_circuit_broken);
        assert!(
            captured
                .prompt_user
                .contains("[PRE-FLIGHT GOTCHA REFLEX id=`proc_e0614`]"),
            "CapturedRfImpulse.prompt_user must persist effective post-hint prompt for RLVR/SFT!"
        );
        assert_eq!(captured.response.files.len(), 1);
    }

    #[tokio::test]
    async fn sse_think_cap_transitions_to_phase2_continue_final_message_and_bypasses_reflex_on_phase2()
     {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Phase 1: stream >320 chars of unclosed `<think>` (reflex returns None at 240, cap trips at 320).
            let (mut s1, _) = listener.accept().await.unwrap();
            let req1 = read_mock_http_json(&mut s1).await;
            assert!(req1.get("continue_final_message").is_none());

            let hdr =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            let _ = s1.write_all(hdr.as_bytes()).await;
            let spiral =
                "Step 1: check u64 overflow — æøå.\nStep 2: verify wrapping_mul constant.\n"
                    .repeat(6);
            let frame1 = format!(
                "data: {}\n\n",
                json!({"choices":[{"delta":{"content": format!("<think>{spiral}")}}]})
            );
            let _ = s1.write_all(frame1.as_bytes()).await;
            let _ = s1.flush().await;

            // Phase 2: verify `continue_final_message: true`, `temperature: 0.2`, and closed `<think>...</think>\n`.
            let (mut s2, _) = listener.accept().await.unwrap();
            let req2 = read_mock_http_json(&mut s2).await;
            assert_eq!(req2["continue_final_message"], json!(true));
            assert!((req2["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-5);
            let msgs = req2["messages"].as_array().unwrap();
            assert_eq!(msgs.len(), 3);
            assert_eq!(msgs[2]["role"], "assistant");
            let closed = msgs[2]["content"].as_str().unwrap();
            assert!(closed.starts_with("<think>\n"));
            assert!(closed.ends_with("</think>\n"));

            let fenced = "### SUMMARY: Clean Phase-2 code\n### CONTRACT_COMPLIANT: false\n### FILE: src/guard.rs\n```rust\npub fn hash_seq(seq: u64) -> u64 { seq }\n```\n";
            let sse2 = format!(
                "{hdr}data: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content": fenced},"finish_reason":"stop"}],"usage":{"total_tokens":140}})
            );
            s2.write_all(sse2.as_bytes()).await.unwrap();
        });

        let mem = Arc::new(CountingReflexMemory {
            calls: AtomicUsize::new(0),
            procedure: None,
            last_queries: Mutex::new(Vec::new()),
        });
        let probe = GotchaReflexProbe {
            memory: mem.clone(),
            language: LanguageKind::Rust,
            module_name: "guard".to_string(),
            active_diagnostics: Vec::new(),
            excluded_ids: BTreeSet::new(),
            min_score: 0.45,
        };
        let cfg = LlmConfig {
            provider: ProviderKind::OpenAiCompat,
            base_url: format!("http://{addr}"),
            locality: Some(EndpointLocality::Local),
            ..Default::default()
        };
        let client = MultiProviderLlmClient::new(cfg).unwrap();
        let ctx = sample_matter_ctx("low", Some(320), Some(probe));
        let captured = client.execute_rf_impulse_captured(&ctx).await.unwrap();

        server.await.unwrap();
        // Probed once at 240 chars during Phase 1, NEVER probed during Phase 2 (`Streaming -> ProbedAt240 -> CircuitBrokenAt1400`)!
        assert_eq!(mem.calls.load(Ordering::SeqCst), 1);
        assert!(captured.think_circuit_broken);
        assert!(captured.gotcha_reflex_id.is_none());
        assert!(
            captured
                .thinking
                .as_deref()
                .unwrap_or("")
                .contains("capped at 320 chars")
        );
        assert_eq!(captured.response.files.len(), 1);
    }

    #[test]
    fn has_degenerate_repetition_detects_line_and_block_loops_with_utf8_safety() {
        // 1. `< 4` identical lines or `< 18` chars per line must NOT false-trigger.
        let three_lines = "let x = state.counter.wrapping_add(1);\n".repeat(3);
        assert!(!has_degenerate_repetition(&three_lines));

        let short_four_lines = "    return Ok(x);\n".repeat(4); // 13 trimmed chars < 18
        assert!(!has_degenerate_repetition(&short_four_lines));

        // 2. `>= 4` consecutive identical non-empty trimmed lines of `>= 18` chars trigger immediately.
        let four_lines = "    let x = state.counter.wrapping_add(1);\n".repeat(4);
        assert!(has_degenerate_repetition(&four_lines));
        assert!(has_degenerate_repetition(four_lines.trim_end()));
        // Also triggers when a multi-token SSE delta already started the 5th copy without `\n`:
        let four_plus_partial = format!("{four_lines}    let x = state");
        assert!(has_degenerate_repetition(&four_plus_partial));
        // Does NOT trigger once a distinct non-prefix line breaks the repetition at the tail:
        let broken_out = format!("{four_lines}    return x;");
        assert!(!has_degenerate_repetition(&broken_out));

        // 3. Periodic 80-byte and 140-byte multi-line blocks trigger once `text.len() >= 600` (`>= 3` copies),
        //    even when no 2 adjacent single lines are identical!
        let mut block_80 =
            "if a > 0 {\n    acc += 1;\n} else {\n    /* ┌æøå┐ */\n    acc -= 1;\n}\n".to_string();
        assert!(block_80.len() <= 80);
        while block_80.len() < 80 {
            block_80.push(' ');
        }
        assert_eq!(block_80.len(), 80);
        let under_600 = block_80.repeat(3); // 240 bytes < 600
        assert!(!has_degenerate_repetition(&under_600));
        let prefix_400 = "pub fn driver(mut acc: i32, a: i32) -> i32 {\n".to_string()
            + &"    let _step_init = acc.saturating_add(a);\n".repeat(9);
        assert!(prefix_400.len() >= 380);
        assert!(!has_degenerate_repetition(&format!(
            "{prefix_400}{}{}",
            block_80, block_80
        )));
        assert!(has_degenerate_repetition(&format!(
            "{prefix_400}{}",
            block_80.repeat(3)
        )));

        let mut block_140 =
            "match slot {\n    Some(v) => {\n        /* ┌─ UTF-8 🦀 ─┐ */\n        total = total.wrapping_add(v);\n    }\n    None => break,\n}\n"
                .to_string();
        assert!(block_140.len() <= 140);
        while block_140.len() < 140 {
            block_140.push(' ');
        }
        assert_eq!(block_140.len(), 140);
        assert!(!has_degenerate_repetition(&format!(
            "{prefix_400}{}{}",
            block_140, block_140
        )));
        assert!(has_degenerate_repetition(&format!(
            "{prefix_400}{}",
            block_140.repeat(3)
        )));

        // 4. Exhaustive multi-byte UTF-8 boundary sweep around 80 / 140 / 600 offsets: zero panics!
        let multibyte_soup = "┌─│→—æøå🦀blåbær_λ_∑_∆\n".repeat(36);
        for cut in 1..multibyte_soup.len() {
            let safe = &multibyte_soup[..multibyte_soup.floor_char_boundary(cut)];
            let _ = has_degenerate_repetition(safe);
        }
    }

    #[tokio::test]
    async fn local_pools_inject_default_penalties_cloud_omits_and_http_400_strips_cleanly() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let hdr =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            let ok_fenced = "### SUMMARY: Hash impl\n### FILE: src/guard.rs\n```rust\npub fn hash_seq(seq: u64) -> u64 { seq }\n```\n";
            let ok_sse = format!(
                "{hdr}data: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content": ok_fenced},"finish_reason":"stop"}],"usage":{"total_tokens":88}})
            );

            // 1. Local pool default request: MUST carry `repetition_penalty = 1.04` and `presence_penalty = 0.10`.
            let (mut s1, _) = listener.accept().await.unwrap();
            let req1 = read_mock_http_json(&mut s1).await;
            assert!((req1["repetition_penalty"].as_f64().unwrap() - 1.04).abs() < 1e-9);
            assert!((req1["presence_penalty"].as_f64().unwrap() - 0.10).abs() < 1e-9);
            s1.write_all(ok_sse.as_bytes()).await.unwrap();
            let _ = s1.shutdown().await;
            drop(s1);

            // 2. Local pool with explicit `extra_body` override (`repetition_penalty = 1.12`):
            //    explicit `1.12` wins while default `presence_penalty = 0.10` still injects!
            let (mut s2, _) = listener.accept().await.unwrap();
            let req2 = read_mock_http_json(&mut s2).await;
            assert!((req2["repetition_penalty"].as_f64().unwrap() - 1.12).abs() < 1e-9);
            assert!((req2["presence_penalty"].as_f64().unwrap() - 0.10).abs() < 1e-9);
            s2.write_all(ok_sse.as_bytes()).await.unwrap();
            let _ = s2.shutdown().await;
            drop(s2);

            // 3. Cloud pool (`EndpointLocality::Cloud`): MUST NOT inject `repetition_penalty` or `presence_penalty`!
            let (mut s3, _) = listener.accept().await.unwrap();
            let req3 = read_mock_http_json(&mut s3).await;
            assert!(req3.get("repetition_penalty").is_none());
            assert!(req3.get("presence_penalty").is_none());
            s3.write_all(ok_sse.as_bytes()).await.unwrap();
            let _ = s3.shutdown().await;
            drop(s3);

            // 4. Strict mock server rejecting `repetition_penalty` with HTTP 400 -> 1-shot retry strips both cleanly!
            let (mut s4a, _) = listener.accept().await.unwrap();
            let req4a = read_mock_http_json(&mut s4a).await;
            assert!(req4a.get("repetition_penalty").is_some());
            let bad_body = r#"{"error":{"message":"Invalid field: repetition_penalty is not permitted on strict endpoint"}}"#;
            let bad_resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                bad_body.len(),
                bad_body
            );
            s4a.write_all(bad_resp.as_bytes()).await.unwrap();
            let _ = s4a.shutdown().await;
            drop(s4a);

            let (mut s4b, _) = listener.accept().await.unwrap();
            let req4b = read_mock_http_json(&mut s4b).await;
            assert!(req4b.get("repetition_penalty").is_none());
            assert!(req4b.get("presence_penalty").is_none());
            s4b.write_all(ok_sse.as_bytes()).await.unwrap();
            let _ = s4b.shutdown().await;
            drop(s4b);
        });

        let key_var = "HADRON_TEST_CLOUD_COMPAT_KEY";
        unsafe {
            std::env::set_var(key_var, "test-cloud-key");
        }
        let mut pools = BTreeMap::new();
        pools.insert(
            "local_npu".to_string(),
            LlmPoolConfig {
                provider: ProviderKind::OpenAiCompat,
                base_url: format!("http://{addr}"),
                locality: Some(EndpointLocality::Local),
                ..Default::default()
            },
        );
        pools.insert(
            "cloud_oai".to_string(),
            LlmPoolConfig {
                provider: ProviderKind::OpenAiCompat,
                base_url: format!("http://{addr}"),
                api_key_env: Some(key_var.to_string()),
                locality: Some(EndpointLocality::Cloud),
                ..Default::default()
            },
        );
        let cfg = LlmConfig {
            provider: ProviderKind::OpenAiCompat,
            base_url: format!("http://{addr}"),
            locality: Some(EndpointLocality::Local),
            pools,
            ..Default::default()
        };
        let client = MultiProviderLlmClient::new(cfg).unwrap();

        // Call 1: Local defaults
        let mut ctx_local = sample_matter_ctx("none", None, None);
        ctx_local.pool_name = Some("local_npu".to_string());
        let _ = client
            .execute_rf_impulse_captured(&ctx_local)
            .await
            .unwrap();

        // Call 2: Explicit override in `extra_body`
        let mut ctx_override = ctx_local.clone();
        ctx_override
            .extra_body
            .insert("repetition_penalty".to_string(), json!(1.12));
        let _ = client
            .execute_rf_impulse_captured(&ctx_override)
            .await
            .unwrap();

        // Call 3: Cloud pool omits local penalty defaults
        let mut ctx_cloud = sample_matter_ctx("none", None, None);
        ctx_cloud.pool_name = Some("cloud_oai".to_string());
        let _ = client
            .execute_rf_impulse_captured(&ctx_cloud)
            .await
            .unwrap();

        // Call 4: Local pool hits strict HTTP 400 -> strips penalties & succeeds
        let res4 = client
            .execute_rf_impulse_captured(&ctx_local)
            .await
            .unwrap();
        assert_eq!(res4.response.files.len(), 1);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn sse_repetition_circuit_breaker_ignores_think_and_aborts_visible_spiral_early_returning_partial_code()
     {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let trailing_frames_skipped = Arc::new(AtomicUsize::new(0));
        let skipped_srv = trailing_frames_skipped.clone();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let req = read_mock_http_json(&mut sock).await;
            assert!((req["repetition_penalty"].as_f64().unwrap() - 1.04).abs() < 1e-9);

            let hdr =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            sock.write_all(hdr.as_bytes()).await.unwrap();

            // 1. Stream 5 identical lines inside `<think>` (under `max_think_chars = 1400`):
            //    MUST NOT abort inside `<think>`!
            let think_repeat = "<think>\nChecking invariant alpha_beta_gamma_12345\nChecking invariant alpha_beta_gamma_12345\nChecking invariant alpha_beta_gamma_12345\nChecking invariant alpha_beta_gamma_12345\nChecking invariant alpha_beta_gamma_12345\n</think>\n";
            let f_think = format!(
                "data: {}\n\n",
                json!({"choices":[{"delta":{"content": think_repeat}}]})
            );
            sock.write_all(f_think.as_bytes()).await.unwrap();
            sock.flush().await.unwrap();

            // 2. Begin visible `FencedFiles` code, then enter a degenerate 4-line loop followed by
            //    200 extra frames that should NEVER be consumed because the client aborts early!
            let header_and_start = "### SUMMARY: Draft FNV-1a\n### FILE: src/guard.rs\n```rust\npub fn hash_seq(seq: u64) -> u64 {\n    let mut h = seq;\n";
            let f_start = format!(
                "data: {}\n\n",
                json!({"choices":[{"delta":{"content": header_and_start}}]})
            );
            sock.write_all(f_start.as_bytes()).await.unwrap();
            sock.flush().await.unwrap();

            let repeated_stmt = "    h = h.wrapping_mul(0x100000001b3);\n";
            for idx in 0..120 {
                let frame = format!(
                    "data: {}\n\n",
                    json!({"choices":[{"delta":{"content": repeated_stmt}}]})
                );
                if sock.write_all(frame.as_bytes()).await.is_err() || sock.flush().await.is_err() {
                    skipped_srv.store(120 - idx, Ordering::SeqCst);
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        });

        let cfg = LlmConfig {
            provider: ProviderKind::OpenAiCompat,
            base_url: format!("http://{addr}"),
            locality: Some(EndpointLocality::Local),
            ..Default::default()
        };
        let client = MultiProviderLlmClient::new(cfg).unwrap();
        let ctx = sample_matter_ctx("low", Some(1_400), None);
        let captured = client.execute_rf_impulse_captured(&ctx).await.unwrap();

        server.await.unwrap();
        assert_eq!(captured.envelope_used, EnvelopeFormat::FencedFiles);
        assert_eq!(captured.response.files.len(), 1);
        assert_eq!(
            captured.response.files[0].path,
            PathBuf::from("src/guard.rs")
        );
        let code = &captured.response.files[0].content;
        let occurrences = code.matches("wrapping_mul(0x100000001b3)").count();
        assert_eq!(
            occurrences, 4,
            "SSE stream must abort right on the 4th consecutive identical visible line, got {occurrences} copies:\n{code}"
        );
        assert!(
            trailing_frames_skipped.load(Ordering::SeqCst) > 100,
            "HTTP socket must close early so upstream stops generating tokens!"
        );
        assert!(captured.response.tokens_used > 0);
    }
}
