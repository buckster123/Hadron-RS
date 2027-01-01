use crate::distill::DistillConfig;
use crate::error::{HadronError, Result};
use crate::topology::TopologyConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CerebroMode {
    Auto,
    McpStdio,
    Http,
    Mock,
}

impl CerebroMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::McpStdio => "mcp_stdio",
            Self::Http => "http",
            Self::Mock => "mock",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[serde(rename = "openai_compat", alias = "open_ai_compat")]
    OpenAiCompat,
    Anthropic,
    Gemini,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiCompat => "openai_compat",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }
}

/// Execution locality of an RF Cavity endpoint pool (`D21` & `D22`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum EndpointLocality {
    #[default]
    Cloud,
    Local,
}

impl EndpointLocality {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cloud => "cloud",
            Self::Local => "local",
        }
    }
}

/// Returns `true` when `base_url` targets loopback (`127.0.0.1`, `localhost`, or `[::1]`).
pub fn is_loopback_base_url(base_url: &str) -> bool {
    let b = base_url.trim();
    b.contains("://127.0.0.1") || b.contains("://localhost") || b.contains("://[::1]")
}

/// Normalizes a provider `base_url` by trimming trailing slashes and redundant API version
/// suffixes (`/v1` for OpenAI-compatible/Anthropic, `/v1beta` or `/v1` for Gemini) so both
/// `http://127.0.0.1:8888` and `http://127.0.0.1:8888/v1` compose cleanly (`D21`).
pub fn normalize_provider_base_url(provider: ProviderKind, raw_base_url: &str) -> String {
    let mut s = raw_base_url.trim().trim_end_matches('/');
    match provider {
        ProviderKind::OpenAiCompat | ProviderKind::Anthropic => {
            if let Some(stripped) = s.strip_suffix("/v1") {
                s = stripped.trim_end_matches('/');
            }
        }
        ProviderKind::Gemini => {
            if let Some(stripped) = s.strip_suffix("/v1beta") {
                s = stripped.trim_end_matches('/');
            } else if let Some(stripped) = s.strip_suffix("/v1") {
                s = stripped.trim_end_matches('/');
            }
        }
    }
    s.to_string()
}

/// Named RF Cavity endpoint pool (`[llm.pools.<name>]` in `hadron.toml`, `D21`).
/// Manual `Default` implementation per `docs/gotchas.md` invariant #2.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmPoolConfig {
    pub provider: ProviderKind,
    pub base_url: String,
    pub api_key_env: Option<String>,
    pub locality: Option<EndpointLocality>,
    pub max_concurrent: Option<usize>,
    pub default_temperature: Option<f32>,
    pub max_output_tokens: Option<u32>,
    pub max_rate_limit_wait_secs: Option<u64>,
    pub max_429_retries: Option<u32>,
    /// Optional provider-specific JSON parameters merged into outgoing OpenAI-compatible requests (`D25`).
    #[serde(default)]
    pub extra_body: BTreeMap<String, serde_json::Value>,
}

impl Default for LlmPoolConfig {
    fn default() -> Self {
        Self {
            provider: ProviderKind::OpenAiCompat,
            base_url: "http://127.0.0.1:8888".to_string(),
            api_key_env: None,
            locality: None,
            max_concurrent: None,
            default_temperature: None,
            max_output_tokens: None,
            max_rate_limit_wait_secs: None,
            max_429_retries: None,
            extra_body: BTreeMap::new(),
        }
    }
}

impl LlmPoolConfig {
    pub fn normalized_base_url(&self) -> String {
        normalize_provider_base_url(self.provider, &self.base_url)
    }

    pub fn effective_locality(&self) -> EndpointLocality {
        self.locality.unwrap_or_else(|| {
            if is_loopback_base_url(&self.base_url) {
                EndpointLocality::Local
            } else {
                EndpointLocality::Cloud
            }
        })
    }
}

/// Logical RF Cavity roles mapped onto user-configured model IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    SpecArchitect,
    MatterCoder,
    AntimatterFalsifier,
    Healer,
    CoherenceCritic,
    System4Architect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HadronConfig {
    pub data_dir: PathBuf,
    pub max_budget_usd: f32,
    pub cerebro: CerebroConfig,
    pub llm: LlmConfig,
    pub topology: TopologyConfig,
    pub rings: RingsConfig,
    pub vsm: VsmConfig,
    pub morphogens: MorphogenConfig,
    pub sandbox: SandboxConfig,
    pub workspace: WorkspaceConfig,
    pub distill: DistillConfig,
}

impl Default for HadronConfig {
    fn default() -> Self {
        Self {
            data_dir: default_hadron_data_dir(),
            max_budget_usd: 5.0,
            cerebro: CerebroConfig::default(),
            llm: LlmConfig::default(),
            topology: TopologyConfig::default(),
            rings: RingsConfig::default(),
            vsm: VsmConfig::default(),
            morphogens: MorphogenConfig::default(),
            sandbox: SandboxConfig::default(),
            workspace: WorkspaceConfig::default(),
            distill: DistillConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CerebroConfig {
    pub mode: CerebroMode,
    pub binary_path: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub api_url: String,
    pub api_token_env: String,
    /// Runs a fast `$0` algorithmic `dream_run(max_llm_calls = 0, agent_id = "hadron:dream")`
    /// after verified `LHC` / `Super-LHC` extractions to update `associative_v1`, `cerebellum_v1`,
    /// Wilson `skill_competition`, and Phase 8 REM bridges (`D24`).
    pub auto_micro_dream: bool,
    /// Optional `CEREBRO_JEPA_MIN_STEPS` override forwarded when spawning `cerebro-mcp` (`D24`).
    pub jepa_min_steps: Option<u64>,
    /// Optional `CEREBRO_L5_BTSP_SURPRISE_Z` override forwarded when spawning `cerebro-mcp` (`D24`).
    pub btsp_surprise_z: Option<f32>,
}

impl Default for CerebroConfig {
    fn default() -> Self {
        Self {
            mode: CerebroMode::Auto,
            binary_path: None,
            data_dir: None,
            api_url: "http://127.0.0.1:8765".to_string(),
            api_token_env: "CEREBRO_API_TOKEN".to_string(),
            auto_micro_dream: true,
            jepa_min_steps: None,
            btsp_surprise_z: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub provider: ProviderKind,
    pub base_url: String,
    pub api_key_env: String,
    pub default_model: String,
    pub fast_override: Option<String>,
    pub deep_override: Option<String>,
    pub allow_tier_downshift: bool,
    pub default_temperature: f32,
    pub max_output_tokens: u32,
    pub max_rate_limit_wait_secs: u64,
    pub max_429_retries: u32,
    pub locality: Option<EndpointLocality>,
    pub max_concurrent: Option<usize>,
    pub pools: BTreeMap<String, LlmPoolConfig>,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: ProviderKind::OpenAiCompat,
            base_url: "http://127.0.0.1:8888".to_string(),
            api_key_env: "OPENAI_API_KEY".to_string(),
            default_model: "default".to_string(),
            fast_override: None,
            deep_override: None,
            allow_tier_downshift: false,
            default_temperature: 0.2,
            max_output_tokens: 65536,
            max_rate_limit_wait_secs: 65,
            max_429_retries: 5,
            locality: None,
            max_concurrent: None,
            pools: BTreeMap::new(),
        }
    }
}

impl LlmConfig {
    /// Materializes the implicit top-level `[llm]` configuration as a [`LlmPoolConfig`].
    pub fn default_pool_config(&self) -> LlmPoolConfig {
        LlmPoolConfig {
            provider: self.provider,
            base_url: self.base_url.clone(),
            api_key_env: (!self.api_key_env.trim().is_empty())
                .then(|| self.api_key_env.trim().to_string()),
            locality: self.locality,
            max_concurrent: self.max_concurrent,
            default_temperature: Some(self.default_temperature),
            max_output_tokens: Some(self.max_output_tokens),
            max_rate_limit_wait_secs: Some(self.max_rate_limit_wait_secs),
            max_429_retries: Some(self.max_429_retries),
            extra_body: BTreeMap::new(),
        }
    }

    /// Resolves either the top-level `[llm]` pool (`None`) or a named `[llm.pools.<name>]` entry,
    /// inheriting `default_temperature` and `max_output_tokens` from `[llm]` when unset on the pool.
    pub fn resolve_pool(&self, pool_name: Option<&str>) -> Result<LlmPoolConfig> {
        let Some(clean) = pool_name.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(self.default_pool_config());
        };
        if let Some(pool) = self.pools.get(clean) {
            let mut resolved = pool.clone();
            if resolved.default_temperature.is_none() {
                resolved.default_temperature = Some(self.default_temperature);
            }
            if resolved.max_output_tokens.is_none() {
                resolved.max_output_tokens = Some(self.max_output_tokens);
            }
            if resolved.max_rate_limit_wait_secs.is_none() {
                resolved.max_rate_limit_wait_secs = Some(self.max_rate_limit_wait_secs);
            }
            if resolved.max_429_retries.is_none() {
                resolved.max_429_retries = Some(self.max_429_retries);
            }
            return Ok(resolved);
        }
        if clean == "default" {
            return Ok(self.default_pool_config());
        }
        let available: Vec<&str> = self.pools.keys().map(String::as_str).collect();
        Err(HadronError::Config(format!(
            "unknown LLM pool '{}'; configured [llm.pools]: {:?}",
            clean, available
        )))
    }

    /// Resolves the model ID for a logical role while honoring `allow_tier_downshift`.
    /// Never downgrades the user's `default_model` unless `allow_tier_downshift == true`
    /// AND `fast_override` is explicitly configured.
    pub fn resolve_model(&self, role: ModelRole, downshift_requested: bool) -> &str {
        match role {
            ModelRole::SpecArchitect
            | ModelRole::Healer
            | ModelRole::CoherenceCritic
            | ModelRole::System4Architect => self
                .deep_override
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&self.default_model),
            ModelRole::MatterCoder | ModelRole::AntimatterFalsifier => {
                if downshift_requested && self.allow_tier_downshift {
                    self.fast_override
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&self.default_model)
                } else {
                    &self.default_model
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RingsConfig {
    pub linac: LinacRingConfig,
    pub ps: PsRingConfig,
    pub sps: SpsRingConfig,
    pub lhc: LhcRingConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LinacRingConfig {
    pub max_orbits: u32,
    pub min_composite: f32,
}

impl Default for LinacRingConfig {
    fn default() -> Self {
        Self {
            max_orbits: 4,
            min_composite: 0.55,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PsRingConfig {
    pub max_orbits: u32,
    pub min_focus: f32,
    pub max_bunch_spread: f32,
}

impl Default for PsRingConfig {
    fn default() -> Self {
        Self {
            max_orbits: 10,
            min_focus: 0.70,
            max_bunch_spread: 0.15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpsRingConfig {
    pub max_orbits: u32,
    pub min_luminosity: f32,
    pub min_composite: f32,
    pub min_frozen_contract_orbits: u32,
}

impl Default for SpsRingConfig {
    fn default() -> Self {
        Self {
            max_orbits: 9,
            min_luminosity: 0.85,
            min_composite: 0.82,
            min_frozen_contract_orbits: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LhcRingConfig {
    pub max_orbits: u32,
    pub min_coherence: f32,
    pub min_composite: f32,
}

impl Default for LhcRingConfig {
    fn default() -> Self {
        Self {
            max_orbits: 5,
            min_coherence: 0.80,
            min_composite: 0.90,
        }
    }
}

/// Polarity-scoped `S3*` enforcement policy for net-new TypeScript `: any` / `as any` /
/// `as unknown as T` type escapes in `Neutral` (`Linac`) and `Matter` (`src/*`) files (`D23`).
/// `Antimatter` (`tests/*`) files are always exempt so adversarial boundary tests can pass malformed inputs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TsAnyPolicy {
    #[default]
    Betrayal,
    FocusPenalty,
    Allow,
}

impl<'de> Deserialize<'de> for TsAnyPolicy {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = TsAnyPolicy;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(
                    "a boolean or string (`\"betrayal\"`, `\"focus_penalty\"`, `\"allow\"`)",
                )
            }

            fn visit_bool<E>(self, v: bool) -> std::result::Result<Self::Value, E> {
                Ok(if v {
                    TsAnyPolicy::Betrayal
                } else {
                    TsAnyPolicy::Allow
                })
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                match v.trim().to_ascii_lowercase().as_str() {
                    "true" | "betrayal" | "forbid" | "strict" => Ok(TsAnyPolicy::Betrayal),
                    "focus_penalty" | "penalty" | "warn" => Ok(TsAnyPolicy::FocusPenalty),
                    "false" | "allow" | "off" => Ok(TsAnyPolicy::Allow),
                    other => Err(E::custom(format!(
                        "unknown forbid_ts_any policy '{other}' (expected true/false, \"betrayal\", \"focus_penalty\", or \"allow\")"
                    ))),
                }
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VsmConfig {
    pub max_concurrent_permits: usize,
    pub initial_diff_line_cap: usize,
    pub min_diff_line_cap: usize,
    pub forbid_unsafe: bool,
    pub forbid_ts_any: TsAnyPolicy,
    pub stagnation_orbit_limit: u32,
    pub stagnation_min_delta: f32,
    pub ast_hash_window: usize,
    pub max_healer_attempts: u32,
    pub max_sps_matter_attempts: Option<u32>,
    pub max_sps_antimatter_attempts: u32,
    pub max_sps_total_waves: u32,
    pub max_s4_amendments: u32,
    pub max_wavefront_crates: usize,
    pub max_wavefront_backtracks: u32,
    pub pid: PidConfig,
}

impl VsmConfig {
    /// Effective per-particle `Matter` heal cap in `SPS` (`D14.1`), honoring legacy `max_healer_attempts` overrides.
    pub fn effective_max_sps_matter_attempts(&self) -> u32 {
        self.max_sps_matter_attempts
            .unwrap_or(self.max_healer_attempts)
    }
}

impl Default for VsmConfig {
    fn default() -> Self {
        Self {
            max_concurrent_permits: 4,
            initial_diff_line_cap: 150,
            min_diff_line_cap: 60,
            forbid_unsafe: true,
            forbid_ts_any: TsAnyPolicy::Betrayal,
            stagnation_orbit_limit: 3,
            stagnation_min_delta: 0.01,
            ast_hash_window: 8,
            max_healer_attempts: 3,
            max_sps_matter_attempts: None,
            max_sps_antimatter_attempts: 2,
            max_sps_total_waves: 5,
            max_s4_amendments: 2,
            max_wavefront_crates: 4,
            max_wavefront_backtracks: 1,
            pid: PidConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PidConfig {
    pub target_failure_rate: f32,
    pub alpha_up: f32,
    pub alpha_down: f32,
    pub kp: f32,
    pub ki: f32,
    pub kd: f32,
    pub thrash_threshold: f32,
}

impl Default for PidConfig {
    fn default() -> Self {
        Self {
            target_failure_rate: 0.15,
            alpha_up: 0.60,
            alpha_down: 0.45,
            kp: 0.80,
            ki: 0.25,
            kd: 0.30,
            thrash_threshold: 0.35,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MorphogenConfig {
    pub churn_decay: f32,
    pub churn_diffusion: f32,
    pub churn_impulse: f32,
    pub inflammation_decay: f32,
    pub inflammation_diffusion: f32,
    pub inflammation_error_impulse: f32,
    pub inflammation_heal_relief: f32,
    pub atp_decay: f32,
    pub atp_diffusion: f32,
    pub mitosis_mass_threshold: f32,
    pub mass_ceiling_loc: usize,
}

impl Default for MorphogenConfig {
    fn default() -> Self {
        Self {
            churn_decay: 0.30,
            churn_diffusion: 0.25,
            churn_impulse: 0.60,
            inflammation_decay: 0.15,
            inflammation_diffusion: 0.10,
            inflammation_error_impulse: 0.35,
            inflammation_heal_relief: 0.50,
            atp_decay: 0.20,
            atp_diffusion: 0.15,
            mitosis_mass_threshold: 0.85,
            mass_ceiling_loc: 600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SandboxConfig {
    pub collimator_timeout_secs: u64,
    pub detector_timeout_secs: u64,
    pub enable_landlock: bool,
    pub proptest_cases_ps: u32,
    pub proptest_cases_sps: u32,
    pub proptest_cases_lhc: u32,
    /// Unlocks inline `asm` / `__asm__` in `LanguageKind::C` `S3*` auditing when `true` (`default = false`).
    pub allow_inline_asm: bool,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            collimator_timeout_secs: 60,
            detector_timeout_secs: 90,
            enable_landlock: true,
            proptest_cases_ps: 32,
            proptest_cases_sps: 128,
            proptest_cases_lhc: 512,
            allow_inline_asm: false,
        }
    }
}

/// Cross-language `--wavefront auto` ordering mode when backend (`Rust`/`Python`) and
/// `TypeScript` packages are co-selected without an explicit `[workspace.polyglot]` edge (`D23`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolyglotOrder {
    #[default]
    BackendFirst,
    ExplicitOnly,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PolyglotWorkspaceConfig {
    pub polyglot_order: PolyglotOrder,
    pub edges: Vec<[String; 2]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceConfig {
    pub polyglot: PolyglotWorkspaceConfig,
}

pub fn expand_tilde(path: &Path) -> PathBuf {
    if let Ok(stripped) = path.strip_prefix("~")
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(home).join(stripped);
    }
    path.to_path_buf()
}

pub fn default_hadron_data_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local/share/hadron")
    } else {
        PathBuf::from("/tmp/hadron")
    }
}

pub fn default_user_config_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config/hadron/config.toml")
    } else {
        PathBuf::from("/tmp/hadron/config.toml")
    }
}

pub fn default_user_env_path() -> PathBuf {
    if let Ok(explicit) = std::env::var("HADRON_ENV_FILE")
        && !explicit.trim().is_empty()
    {
        return expand_tilde(Path::new(explicit.trim()));
    }
    if let Ok(home) = std::env::var("HOME") {
        let user_env = PathBuf::from(home).join(".config/hadron/env");
        if user_env.is_file() {
            return user_env;
        }
    }
    let system_env = PathBuf::from("/etc/hadron/env");
    if system_env.is_file() {
        return system_env;
    }
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config/hadron/env")
    } else {
        PathBuf::from("/tmp/hadron/env")
    }
}

/// Self-loads `KEY=VALUE` pairs from `~/.config/hadron/env` (or `$HADRON_ENV_FILE` / `/etc/hadron/env`)
/// for keys not already present in the process environment. Never prints secret values.
pub fn load_hadron_env_file() -> Option<PathBuf> {
    let path = default_user_env_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return None;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        let Some((k, v)) = body.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        // Process environment takes precedence over file defaults.
        if std::env::var_os(key).is_some() {
            continue;
        }
        let mut val = v.trim();
        if ((val.starts_with('"') && val.ends_with('"'))
            || (val.starts_with('\'') && val.ends_with('\'')))
            && val.len() >= 2
        {
            val = &val[1..val.len() - 1];
        }
        if !val.is_empty() {
            // SAFETY: Loaded synchronously at startup during config initialization.
            unsafe {
                std::env::set_var(key, val);
            }
        }
    }
    Some(path)
}

impl HadronConfig {
    pub fn from_toml_str(raw: &str) -> Result<Self> {
        let mut cfg: Self =
            toml::from_str(raw).map_err(|e| HadronError::Config(format!("invalid TOML: {e}")))?;
        cfg.normalize_paths();
        Ok(cfg)
    }

    pub fn load(explicit_path: Option<&Path>) -> Result<Self> {
        let _ = load_hadron_env_file();
        let candidate = if let Some(p) = explicit_path {
            Some(p.to_path_buf())
        } else if let Ok(env_cfg) = std::env::var("HADRON_CONFIG") {
            Some(PathBuf::from(env_cfg))
        } else {
            let local = PathBuf::from(".hadron/config.toml");
            if local.exists() {
                Some(local)
            } else {
                let user = default_user_config_path();
                user.exists().then_some(user)
            }
        };

        let mut cfg = if let Some(path) = candidate {
            let text = std::fs::read_to_string(&path).map_err(|e| {
                HadronError::Config(format!("failed reading config '{}': {e}", path.display()))
            })?;
            Self::from_toml_str(&text)?
        } else {
            Self::default()
        };

        cfg.apply_env_overrides();
        cfg.normalize_paths();
        Ok(cfg)
    }

    pub fn apply_env_overrides(&mut self) {
        if let Ok(v) = std::env::var("HADRON_DATA_DIR")
            && !v.trim().is_empty()
        {
            self.data_dir = PathBuf::from(v);
        }
        if let Ok(v) = std::env::var("HADRON_CEREBRO_MODE") {
            match v.trim().to_ascii_lowercase().as_str() {
                "auto" => self.cerebro.mode = CerebroMode::Auto,
                "mcp_stdio" | "stdio" | "mcp" => self.cerebro.mode = CerebroMode::McpStdio,
                "http" | "api" => self.cerebro.mode = CerebroMode::Http,
                "mock" => self.cerebro.mode = CerebroMode::Mock,
                _ => {}
            }
        }
        if let Ok(v) = std::env::var("HADRON_CEREBRO_BIN")
            && !v.trim().is_empty()
        {
            self.cerebro.binary_path = Some(PathBuf::from(v));
        }
        if let Ok(v) = std::env::var("CEREBRO_DATA_DIR")
            && !v.trim().is_empty()
        {
            self.cerebro.data_dir = Some(PathBuf::from(v));
        }
        if let Ok(v) = std::env::var("CEREBRO_API_URL")
            && !v.trim().is_empty()
        {
            self.cerebro.api_url = v;
        }
        if let Ok(v) = std::env::var("HADRON_CEREBRO_API_URL")
            && !v.trim().is_empty()
        {
            self.cerebro.api_url = v;
        }
        if let Ok(v) = std::env::var("HADRON_AUTO_MICRO_DREAM") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.cerebro.auto_micro_dream = true,
                "0" | "false" | "no" | "off" => self.cerebro.auto_micro_dream = false,
                _ => {}
            }
        }
        if let Ok(v) = std::env::var("CEREBRO_JEPA_MIN_STEPS")
            && let Ok(parsed) = v.trim().parse::<u64>()
        {
            self.cerebro.jepa_min_steps = Some(parsed.max(1));
        }
        if let Ok(v) = std::env::var("CEREBRO_L5_BTSP_SURPRISE_Z")
            && let Ok(parsed) = v.trim().parse::<f32>()
            && parsed.is_finite()
        {
            self.cerebro.btsp_surprise_z = Some(parsed.clamp(0.5, 3.0));
        }
        if let Ok(v) = std::env::var("HADRON_LLM_PROVIDER") {
            match v.trim().to_ascii_lowercase().as_str() {
                "openai_compat" | "openai" | "ollama" => {
                    self.llm.provider = ProviderKind::OpenAiCompat;
                }
                "anthropic" => self.llm.provider = ProviderKind::Anthropic,
                "gemini" | "google" => self.llm.provider = ProviderKind::Gemini,
                _ => {}
            }
        }
        if let Ok(v) = std::env::var("HADRON_LLM_BASE_URL")
            && !v.trim().is_empty()
        {
            self.llm.base_url = v;
        }
        if let Ok(v) = std::env::var("HADRON_MODEL")
            && !v.trim().is_empty()
        {
            self.llm.default_model = v;
        }
        if let Ok(v) = std::env::var("HADRON_REACTION")
            && !v.trim().is_empty()
        {
            self.topology.default_reaction = v.trim().to_string();
        }
        if let Ok(v) = std::env::var("HADRON_ALLOW_COULOMB_ESCALATION") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" => self.topology.allow_coulomb_escalation = true,
                "0" | "false" | "no" => self.topology.allow_coulomb_escalation = false,
                _ => {}
            }
        }
        if let Ok(v) = std::env::var("HADRON_DISTILL_ENABLED") {
            match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => self.distill.enabled = true,
                "0" | "false" | "no" | "off" => self.distill.enabled = false,
                _ => {}
            }
        }
        if let Ok(v) = std::env::var("HADRON_HARVEST_DIR")
            && !v.trim().is_empty()
        {
            self.distill.harvest_dir = Some(PathBuf::from(v.trim()));
        }
    }

    pub fn effective_cerebro_data_dir(&self) -> PathBuf {
        self.cerebro
            .data_dir
            .clone()
            .unwrap_or_else(|| self.data_dir.join("cerebro"))
    }

    fn normalize_paths(&mut self) {
        self.data_dir = expand_tilde(&self.data_dir);
        if let Some(p) = &self.cerebro.binary_path {
            self.cerebro.binary_path = Some(expand_tilde(p));
        }
        if let Some(p) = &self.cerebro.data_dir {
            self.cerebro.data_dir = Some(expand_tilde(p));
        }
        if let Some(p) = &self.distill.harvest_dir {
            self.distill.harvest_dir = Some(expand_tilde(p));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_toml_preserves_nonzero_subtable_defaults() {
        let cfg = HadronConfig::from_toml_str("").expect("empty TOML should parse");
        assert_eq!(cfg.rings.linac.max_orbits, 4);
        assert_eq!(cfg.rings.ps.max_orbits, 10);
        assert_eq!(cfg.rings.sps.min_frozen_contract_orbits, 2);
        assert_eq!(cfg.rings.lhc.max_orbits, 5);
        assert!((cfg.vsm.pid.target_failure_rate - 0.15).abs() < 1e-6);
        assert!((cfg.vsm.pid.alpha_up - 0.60).abs() < 1e-6);
        assert!((cfg.morphogens.mitosis_mass_threshold - 0.85).abs() < 1e-6);
        assert_eq!(cfg.morphogens.mass_ceiling_loc, 600);
        assert!(!cfg.llm.allow_tier_downshift);
    }

    #[test]
    fn shipped_default_toml_parses_cleanly() {
        let raw = include_str!("../../../config/hadron.default.toml");
        let cfg = HadronConfig::from_toml_str(raw).expect("hadron.default.toml must parse");
        assert_eq!(cfg.llm.provider, ProviderKind::OpenAiCompat);
        assert_eq!(cfg.cerebro.mode, CerebroMode::Auto);
        assert_eq!(cfg.sandbox.proptest_cases_lhc, 512);
    }

    #[test]
    fn role_resolution_never_downshifts_without_explicit_opt_in() {
        let mut llm = LlmConfig {
            default_model: "gemini-3.1-pro".to_string(),
            fast_override: Some("gemini-3.1-flash".to_string()),
            deep_override: None,
            allow_tier_downshift: false,
            ..Default::default()
        };
        assert_eq!(
            llm.resolve_model(ModelRole::MatterCoder, true),
            "gemini-3.1-pro",
            "must NOT downshift when allow_tier_downshift is false"
        );

        llm.allow_tier_downshift = true;
        assert_eq!(
            llm.resolve_model(ModelRole::MatterCoder, true),
            "gemini-3.1-flash",
            "may downshift only when allow_tier_downshift is true and downshift requested"
        );
        assert_eq!(
            llm.resolve_model(ModelRole::MatterCoder, false),
            "gemini-3.1-pro"
        );
    }

    #[test]
    fn parses_declarative_llm_pools_and_normalizes_versioned_base_urls() {
        let toml_src = r#"
            [llm]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta/"
            api_key_env = "GEMINI_API_KEY"
            default_model = "gemini-helium"

            [llm.pools.cloud_gemini]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            api_key_env = "GEMINI_API_KEY"
            locality = "cloud"
            max_concurrent = 4

            [llm.pools.local_router]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:8888/v1"
            api_key_env = "APEX_ROUTER_KEY"
            locality = "local"
            max_concurrent = 2

            [topology.elements]
            carbon = "gemini-4-carbon"

            [topology.elements.helium]
            pool = "local_router"
            model = "qwen3-coder-30b-a3b"
            temperature = 0.15
            max_output_tokens = 32768
            reasoning_effort = "medium"
        "#;
        let cfg = HadronConfig::from_toml_str(toml_src).expect("hybrid pool TOML must parse");
        let def_pool = cfg.llm.resolve_pool(None).unwrap();
        assert_eq!(
            def_pool.normalized_base_url(),
            "https://generativelanguage.googleapis.com"
        );
        assert_eq!(def_pool.effective_locality(), EndpointLocality::Cloud);

        let local_pool = cfg.llm.resolve_pool(Some("local_router")).unwrap();
        assert_eq!(local_pool.normalized_base_url(), "http://127.0.0.1:8888");
        assert_eq!(local_pool.effective_locality(), EndpointLocality::Local);
        assert_eq!(local_pool.max_concurrent, Some(2));
        assert_eq!(local_pool.max_output_tokens, Some(65536));

        assert_eq!(
            cfg.topology
                .elements
                .explicit_slug(crate::ElementTier::Carbon),
            Some("gemini-4-carbon")
        );
        assert_eq!(
            cfg.topology
                .elements
                .explicit_slug(crate::ElementTier::Helium),
            Some("qwen3-coder-30b-a3b")
        );
        assert_eq!(
            cfg.topology
                .elements
                .explicit_pool(crate::ElementTier::Helium),
            Some("local_router")
        );
        assert!(cfg.llm.resolve_pool(Some("nonexistent_pool")).is_err());
    }

    #[test]
    fn d23_parses_ts_any_policy_and_polyglot_workspace_edges() {
        let cfg_bool = HadronConfig::from_toml_str("[vsm]\nforbid_ts_any = false\n").unwrap();
        assert_eq!(cfg_bool.vsm.forbid_ts_any, TsAnyPolicy::Allow);

        let cfg_penalty = HadronConfig::from_toml_str(
            r#"
            [vsm]
            forbid_ts_any = "focus_penalty"

            [workspace.polyglot]
            polyglot_order = "backend_first"
            edges = [["hadron-core", "hadron-web-ui"]]
            "#,
        )
        .unwrap();
        assert_eq!(cfg_penalty.vsm.forbid_ts_any, TsAnyPolicy::FocusPenalty);
        assert_eq!(
            cfg_penalty.workspace.polyglot.polyglot_order,
            PolyglotOrder::BackendFirst
        );
        assert_eq!(
            cfg_penalty.workspace.polyglot.edges,
            vec![["hadron-core".to_string(), "hadron-web-ui".to_string()]]
        );
    }
}
