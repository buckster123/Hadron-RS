//! VSM Nucleosynthesis Reaction Topologies, Elemental Mass Tiers & `t = 0` Pre-Flight Ignition (`D18`).
//!
//! Models RF Cavity routing as calibrated nuclear reaction topologies across five provider-agnostic
//! [`ElementTier`]s (`Hydrogen` $Z=1$, `Helium` $Z=2$, `Carbon` $Z=6$, `Neon` $Z=10$, `Argon` $Z=18$),
//! enforcing `Z(Linac) >= Z(Antimatter)` nuclear stability, ordered `/models` candidate matching,
//! and `t = 0` pre-flight ignition validation before `Linac` Orbit 1 executes.

use crate::config::{EndpointLocality, LlmConfig, ModelRole, ProviderKind};
use crate::distill::EnvelopeFormat;
use crate::error::{HadronError, Result};
use crate::ports::ModelDescriptor;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Five canonical provider-agnostic nuclear mass tiers ordered strictly by atomic number `Z` (`D18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementTier {
    /// `Z = 1`: Ultra-fast / low-cost Clippy & focus polish (`K == 1.0 && F < min_focus`).
    Hydrogen,
    /// `Z = 2`: High-luminosity `PS`/`SPS` circulation workhorse (`alpha` particle).
    Helium,
    /// `Z = 6`: Structural contract architecture & Stage-1 Coulomb-barrier repair.
    Carbon,
    /// `Z = 10`: Heavy-ion adversarial falsification & deep `System 4` arbitration.
    Neon,
    /// `Z = 18`: Frontier surgical architecture & apex Coulomb ceiling.
    Argon,
}

impl ElementTier {
    pub const ALL: [Self; 5] = [
        Self::Hydrogen,
        Self::Helium,
        Self::Carbon,
        Self::Neon,
        Self::Argon,
    ];

    pub const fn atomic_number(self) -> u8 {
        match self {
            Self::Hydrogen => 1,
            Self::Helium => 2,
            Self::Carbon => 6,
            Self::Neon => 10,
            Self::Argon => 18,
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Hydrogen => "H",
            Self::Helium => "He",
            Self::Carbon => "C",
            Self::Neon => "Ne",
            Self::Argon => "Ar",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hydrogen => "hydrogen",
            Self::Helium => "helium",
            Self::Carbon => "carbon",
            Self::Neon => "neon",
            Self::Argon => "argon",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "h" | "hydrogen" => Some(Self::Hydrogen),
            "he" | "helium" | "alpha" => Some(Self::Helium),
            "c" | "carbon" => Some(Self::Carbon),
            "ne" | "neon" => Some(Self::Neon),
            "ar" | "argon" => Some(Self::Argon),
            _ => None,
        }
    }

    /// Ordered Gemini `/v1beta/models` candidate slugs verified against live discovery (`D18`).
    pub const fn gemini_candidates(self) -> &'static [&'static str] {
        match self {
            Self::Hydrogen => &["gemini-4-hydrogen", "gemini-hydrogen"],
            Self::Helium => &["gemini-helium", "gemini-4-helium"],
            Self::Carbon => &["gemini-4-carbon", "gemini-carbon"],
            Self::Neon => &["gemini-4-neon", "gemini-neon"],
            Self::Argon => &["gemini-4-argon", "gemini-argon"],
        }
    }

    /// Zero-based array index (`0..5`) matching [`Self::ALL`] ascending atomic order.
    pub const fn index(self) -> usize {
        match self {
            Self::Hydrogen => 0,
            Self::Helium => 1,
            Self::Carbon => 2,
            Self::Neon => 3,
            Self::Argon => 4,
        }
    }

    /// Infers `(ElementTier, coulomb_active)` from an RF `OctantEntered.detail` string
    /// (e.g. `"role=MatterCoder tier=C⚡ model=gemini-4-carbon ..."` or legacy pre-`v0.6`
    /// `"role=MatterCoder model=gemini-helium ..."`) without requiring external configuration.
    pub fn infer_from_rf_detail(detail: &str) -> Option<(Self, bool)> {
        for tok in detail.split_whitespace() {
            if let Some(raw_tier) = tok.strip_prefix("tier=") {
                let coulomb = raw_tier.contains('⚡');
                let clean = raw_tier.trim_end_matches('⚡');
                if let Some(t) = Self::from_name(clean) {
                    return Some((t, coulomb));
                }
            }
        }
        for tok in detail.split_whitespace() {
            if let Some(model_slug) = tok.strip_prefix("model=") {
                let lc = model_slug.to_ascii_lowercase();
                for tier in Self::ALL {
                    if tier.gemini_candidates().iter().any(|c| lc == *c)
                        || lc.contains(tier.as_str())
                    {
                        return Some((tier, false));
                    }
                }
            }
        }
        None
    }

    /// Parses an explicit `[element:<tier>...]` catalytic tag from a `CerebroActivity.detail` string.
    pub fn parse_from_skill_detail(detail: &str) -> Option<Self> {
        let rest = detail.split("[element:").nth(1)?;
        let raw = rest
            .split(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or("");
        Self::from_name(raw)
    }
}

fn default_loop_param() -> String {
    "num_loops".to_string()
}

/// Detailed per-tier pool & generation binding (`[topology.elements.<tier>]` in `hadron.toml`, `D21` & `D25`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ElementEndpointConfig {
    pub pool: Option<String>,
    pub model: Option<String>,
    pub temperature: Option<f32>,
    pub max_output_tokens: Option<u32>,
    pub reasoning_effort: Option<String>,
    /// Optional provider-specific JSON parameters merged into OpenAI-compatible requests (`D25`).
    #[serde(default)]
    pub extra_body: BTreeMap<String, serde_json::Value>,
    /// Optional per-orbit recurrent loop escalation schedule (e.g. `[1, 2, 4]`, `D25`).
    #[serde(default)]
    pub loop_schedule: Vec<u32>,
    /// JSON field name injected for `loop_schedule` (`"num_loops"` default, `D25`).
    #[serde(default = "default_loop_param")]
    pub loop_param: String,
    /// Optional per-orbit `reasoning_effort` escalation schedule (e.g. `["none", "low", "high"]`, `PF-01`).
    #[serde(default)]
    pub effort_schedule: Vec<String>,
    /// Optional `<think>` UTF-8 byte ceiling (`0` = unlimited; `None` defaults to `1,400` on `Local`
    /// `OpenAiCompat` pools whenever `reasoning_effort != "none"`, `D25.1`).
    #[serde(default)]
    pub max_think_chars: Option<u32>,
    /// Preferred wire envelope format for RF Cavity code mutations (`"hadron_rf"` | `"fenced_files"`, `PF-03`).
    #[serde(default)]
    pub envelope_format: EnvelopeFormat,
}

impl Default for ElementEndpointConfig {
    fn default() -> Self {
        Self {
            pool: None,
            model: None,
            temperature: None,
            max_output_tokens: None,
            reasoning_effort: None,
            extra_body: BTreeMap::new(),
            loop_schedule: Vec::new(),
            loop_param: default_loop_param(),
            effort_schedule: Vec::new(),
            max_think_chars: None,
            envelope_format: EnvelopeFormat::HadronRfJson,
        }
    }
}

/// Backward-compatible `[topology.elements]` binding supporting both string shorthand
/// (`helium = "gemini-helium"`) and detailed pool tables (`[topology.elements.helium]`, `D21`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ElementBinding {
    Slug(String),
    Detailed(ElementEndpointConfig),
}

impl ElementBinding {
    pub fn model_slug(&self) -> Option<&str> {
        match self {
            Self::Slug(s) => Some(s.trim()).filter(|v| !v.is_empty()),
            Self::Detailed(d) => d.model.as_deref().map(str::trim).filter(|v| !v.is_empty()),
        }
    }

    pub fn pool_name(&self) -> Option<&str> {
        match self {
            Self::Slug(_) => None,
            Self::Detailed(d) => d.pool.as_deref().map(str::trim).filter(|v| !v.is_empty()),
        }
    }

    pub fn temperature(&self) -> Option<f32> {
        match self {
            Self::Slug(_) => None,
            Self::Detailed(d) => d.temperature,
        }
    }

    pub fn max_output_tokens(&self) -> Option<u32> {
        match self {
            Self::Slug(_) => None,
            Self::Detailed(d) => d.max_output_tokens,
        }
    }

    pub fn reasoning_effort(&self) -> Option<&str> {
        match self {
            Self::Slug(_) => None,
            Self::Detailed(d) => d
                .reasoning_effort
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty()),
        }
    }

    pub fn max_think_chars(&self) -> Option<u32> {
        match self {
            Self::Slug(_) => None,
            Self::Detailed(d) => d.max_think_chars,
        }
    }

    pub fn detailed(&self) -> Option<&ElementEndpointConfig> {
        match self {
            Self::Slug(_) => None,
            Self::Detailed(d) => Some(d),
        }
    }
}

/// Optional explicit model slug or pool bindings per [`ElementTier`] (`[topology.elements]` in `hadron.toml`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ElementsConfig {
    pub hydrogen: Option<ElementBinding>,
    pub helium: Option<ElementBinding>,
    pub carbon: Option<ElementBinding>,
    pub neon: Option<ElementBinding>,
    pub argon: Option<ElementBinding>,
}

impl ElementsConfig {
    pub fn binding(&self, tier: ElementTier) -> Option<&ElementBinding> {
        match tier {
            ElementTier::Hydrogen => self.hydrogen.as_ref(),
            ElementTier::Helium => self.helium.as_ref(),
            ElementTier::Carbon => self.carbon.as_ref(),
            ElementTier::Neon => self.neon.as_ref(),
            ElementTier::Argon => self.argon.as_ref(),
        }
    }

    pub fn explicit_slug(&self, tier: ElementTier) -> Option<&str> {
        self.binding(tier).and_then(ElementBinding::model_slug)
    }

    pub fn explicit_pool(&self, tier: ElementTier) -> Option<&str> {
        self.binding(tier).and_then(ElementBinding::pool_name)
    }
}

/// Custom user-defined reaction topology (`[topology.custom.<name>]` in `hadron.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomReactionConfig {
    #[serde(default)]
    pub formula: String,
    pub linac_spec: ElementTier,
    pub ps_matter: ElementTier,
    pub ps_antimatter: ElementTier,
    pub base_healer: ElementTier,
    pub coulomb_healer: ElementTier,
    pub system4: ElementTier,
    pub lhc_critic: ElementTier,
    /// When `true` (default), enforces `Z(Linac) >= Z(Antimatter)` & `Z(System4) >= Z(Linac)`.
    #[serde(default = "default_true")]
    pub enforce_stability: bool,
}

fn default_true() -> bool {
    true
}

/// Optional per-role [`ElementTier`] overrides (`[topology.roles]` in `hadron.toml`, `D21.1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TopologyRolesConfig {
    #[serde(alias = "linac")]
    pub linac_spec: Option<ElementTier>,
    pub ps_matter: Option<ElementTier>,
    pub ps_antimatter: Option<ElementTier>,
    pub base_healer: Option<ElementTier>,
    pub coulomb_healer: Option<ElementTier>,
    pub system4: Option<ElementTier>,
    pub lhc_critic: Option<ElementTier>,
    /// Shorthand overriding both `system4` and `lhc_critic` when explicit `system4`/`lhc_critic` are unset.
    pub system4_critic: Option<ElementTier>,
}

impl TopologyRolesConfig {
    pub fn apply_to(&self, topo: &mut ReactionTopology) {
        if let Some(t) = self.linac_spec {
            topo.linac_spec = t;
        }
        if let Some(t) = self.ps_matter {
            topo.ps_matter = t;
        }
        if let Some(t) = self.ps_antimatter {
            topo.ps_antimatter = t;
        }
        if let Some(t) = self.base_healer {
            topo.base_healer = t;
        }
        if let Some(t) = self.coulomb_healer {
            topo.coulomb_healer = t;
        }
        if let Some(t) = self.system4_critic {
            topo.system4 = t;
            topo.lhc_critic = t;
        }
        if let Some(t) = self.system4 {
            topo.system4 = t;
        }
        if let Some(t) = self.lhc_critic {
            topo.lhc_critic = t;
        }
    }
}

/// `[topology]` section in `hadron.toml` (`D18` & `D21.1`).
/// Manual `Default` implementation per `docs/gotchas.md` invariant #2.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TopologyConfig {
    pub default_reaction: String,
    pub allow_coulomb_escalation: bool,
    pub coulomb_barrier_attempts: u32,
    pub verify_ignition_models: bool,
    pub elements: ElementsConfig,
    pub roles: TopologyRolesConfig,
    pub custom: BTreeMap<String, CustomReactionConfig>,
}

impl Default for TopologyConfig {
    fn default() -> Self {
        Self {
            default_reaction: "triple_alpha".to_string(),
            allow_coulomb_escalation: false,
            coulomb_barrier_attempts: 2,
            verify_ignition_models: true,
            elements: ElementsConfig::default(),
            roles: TopologyRolesConfig::default(),
            custom: BTreeMap::new(),
        }
    }
}

/// Calibrated nuclear reaction mapping accelerator rings & roles onto [`ElementTier`]s (`D18`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionTopology {
    pub name: String,
    pub formula: String,
    pub linac_spec: ElementTier,
    pub ps_matter: ElementTier,
    pub ps_antimatter: ElementTier,
    pub base_healer: ElementTier,
    pub coulomb_healer: ElementTier,
    pub system4: ElementTier,
    pub lhc_critic: ElementTier,
}

/// Default 3-orbit local closed-loop `reasoning_effort` schedule for `dory_local` (`D25.1` `MSG-078`):
/// - `Orbit 1` (`"none"`): fast direct code draft with zero `<think>` overhead
/// - `Orbit 2` (`"low"`): structural / borrow compiler diagnostic repair (`max_think_chars = 1,400`)
/// - `Orbit 3` (`"low"`): residual `clippy -D warnings` & assertion polish (`max_think_chars = 1,400`)
pub const DORY_LOCAL_DEFAULT_EFFORT_SCHEDULE: [&str; 3] = ["none", "low", "low"];

impl ReactionTopology {
    pub const BUILTIN_NAMES: [&'static str; 7] = [
        "triple_alpha",
        "dory_local",
        "oxygen",
        "cno_cycle",
        "magnesium",
        "heavy_ion",
        "argon_forge",
    ];

    /// Resolves one of the seven calibrated built-in reaction topologies (`D18`, `D21.1`, `D25.1`).
    pub fn builtin(raw_name: &str) -> Option<Self> {
        let norm = raw_name.trim().to_ascii_lowercase().replace('-', "_");
        match norm.as_str() {
            "triple_alpha" => Some(Self {
                name: "triple_alpha".to_string(),
                formula: "3 4He -> 12C".to_string(),
                linac_spec: ElementTier::Helium,
                ps_matter: ElementTier::Helium,
                ps_antimatter: ElementTier::Helium,
                base_healer: ElementTier::Helium,
                coulomb_healer: ElementTier::Helium,
                system4: ElementTier::Helium,
                lhc_critic: ElementTier::Helium,
            }),
            "dory_local" | "pp_chain" => Some(Self {
                name: "dory_local".to_string(),
                formula: "1H + 1H -> 2H (3-orbit local NPU)".to_string(),
                linac_spec: ElementTier::Hydrogen,
                ps_matter: ElementTier::Hydrogen,
                ps_antimatter: ElementTier::Hydrogen,
                base_healer: ElementTier::Hydrogen,
                coulomb_healer: ElementTier::Hydrogen,
                system4: ElementTier::Hydrogen,
                lhc_critic: ElementTier::Hydrogen,
            }),
            "oxygen" => Some(Self {
                name: "oxygen".to_string(),
                formula: "12C + 4He -> 16O".to_string(),
                linac_spec: ElementTier::Carbon,
                ps_matter: ElementTier::Helium,
                ps_antimatter: ElementTier::Helium,
                base_healer: ElementTier::Helium,
                coulomb_healer: ElementTier::Carbon,
                system4: ElementTier::Carbon,
                lhc_critic: ElementTier::Carbon,
            }),
            "cno_cycle" | "hybrid_oxygen" => Some(Self {
                name: "cno_cycle".to_string(),
                formula: "12C + 1H -> 4He (CNO catalytic)".to_string(),
                linac_spec: ElementTier::Carbon,
                ps_matter: ElementTier::Hydrogen,
                ps_antimatter: ElementTier::Helium,
                base_healer: ElementTier::Hydrogen,
                coulomb_healer: ElementTier::Carbon,
                system4: ElementTier::Carbon,
                lhc_critic: ElementTier::Carbon,
            }),
            "magnesium" => Some(Self {
                name: "magnesium".to_string(),
                formula: "20Ne + 4He -> 24Mg".to_string(),
                linac_spec: ElementTier::Neon,
                ps_matter: ElementTier::Helium,
                ps_antimatter: ElementTier::Carbon,
                base_healer: ElementTier::Helium,
                coulomb_healer: ElementTier::Carbon,
                system4: ElementTier::Neon,
                lhc_critic: ElementTier::Neon,
            }),
            "heavy_ion" | "silicon" | "sulfur" => Some(Self {
                name: "heavy_ion".to_string(),
                formula: "12C + 20Ne -> 32S".to_string(),
                linac_spec: ElementTier::Neon,
                ps_matter: ElementTier::Carbon,
                ps_antimatter: ElementTier::Neon,
                base_healer: ElementTier::Carbon,
                coulomb_healer: ElementTier::Neon,
                system4: ElementTier::Neon,
                lhc_critic: ElementTier::Neon,
            }),
            "argon_forge" => Some(Self {
                name: "argon_forge".to_string(),
                formula: "36Ar + 4He -> 40Ca".to_string(),
                linac_spec: ElementTier::Argon,
                ps_matter: ElementTier::Carbon,
                ps_antimatter: ElementTier::Neon,
                base_healer: ElementTier::Carbon,
                coulomb_healer: ElementTier::Argon,
                system4: ElementTier::Argon,
                lhc_critic: ElementTier::Argon,
            }),
            _ => None,
        }
    }

    /// Enforces `D18` nuclear stability invariants:
    /// - `Z(Linac) >= Z(Antimatter)` (contract architect is never out-reasoned by blind falsifier)
    /// - `Z(System4) >= Z(Linac)` (arbitrator has at least contract-architect authority)
    /// - `Z(coulomb_healer) >= Z(base_healer)` (Coulomb tunneling never steps down in atomic mass)
    pub fn validate_nuclear_stability(&self) -> Result<()> {
        if self.linac_spec < self.ps_antimatter {
            return Err(HadronError::Config(format!(
                "reaction '{}' violates nuclear stability Z(Linac) >= Z(Antimatter): linac={} (Z={}) < antimatter={} (Z={})",
                self.name,
                self.linac_spec.as_str(),
                self.linac_spec.atomic_number(),
                self.ps_antimatter.as_str(),
                self.ps_antimatter.atomic_number()
            )));
        }
        if self.system4 < self.linac_spec {
            return Err(HadronError::Config(format!(
                "reaction '{}' violates nuclear stability Z(System4) >= Z(Linac): system4={} (Z={}) < linac={} (Z={})",
                self.name,
                self.system4.as_str(),
                self.system4.atomic_number(),
                self.linac_spec.as_str(),
                self.linac_spec.atomic_number()
            )));
        }
        if self.coulomb_healer < self.base_healer {
            return Err(HadronError::Config(format!(
                "reaction '{}' violates Z(coulomb_healer) >= Z(base_healer): coulomb={} < base={}",
                self.name,
                self.coulomb_healer.as_str(),
                self.base_healer.as_str()
            )));
        }
        Ok(())
    }

    /// Returns every distinct [`ElementTier`] reachable during a run under this reaction
    /// (including `coulomb_healer`, `system4`, and `Hydrogen` if `allow_tier_downshift` is enabled).
    pub fn reachable_tiers(&self, allow_tier_downshift: bool) -> BTreeSet<ElementTier> {
        let mut set = BTreeSet::from([
            self.linac_spec,
            self.ps_matter,
            self.ps_antimatter,
            self.base_healer,
            self.coulomb_healer,
            self.system4,
            self.lhc_critic,
        ]);
        if allow_tier_downshift {
            set.insert(ElementTier::Hydrogen);
        }
        set
    }

    pub fn has_coulomb_upshift(&self) -> bool {
        self.coulomb_healer > self.base_healer
    }
}

/// Concrete `t = 0` validated pool, locality, model, and parameter binding for a single [`ElementTier`] (`D21` & `D25`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTierBinding {
    pub tier: ElementTier,
    #[serde(default)]
    pub pool_name: Option<String>,
    pub provider: ProviderKind,
    pub locality: EndpointLocality,
    pub model_id: String,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub extra_body: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub loop_schedule: Vec<u32>,
    #[serde(default = "default_loop_param")]
    pub loop_param: String,
    #[serde(default)]
    pub effort_schedule: Vec<String>,
    #[serde(default)]
    pub max_think_chars: Option<u32>,
    #[serde(default)]
    pub envelope_format: EnvelopeFormat,
    #[serde(default)]
    pub active_num_loops: Option<u32>,
}

/// Returns `true` when `reasoning_effort` enables an explicit CoT `<think>` budget (`"low"`, `"medium"`, `"high"`).
#[must_use]
pub fn reasoning_effort_is_active(effort: Option<&str>) -> bool {
    effort.map(str::trim).is_some_and(|e| {
        !e.is_empty() && !matches!(e.to_ascii_lowercase().as_str(), "none" | "off" | "0")
    })
}

impl ResolvedTierBinding {
    /// Effective `<think>` byte ceiling for the active spin state (`D25.1`):
    /// - `None` whenever `reasoning_effort` is unset or `"none"` (`Orbit 1` fast direct-code baseline).
    /// - `None` when `max_think_chars == Some(0)` (explicitly unlimited).
    /// - `Some(n)` when explicitly configured to `n > 0`.
    /// - `Some(1_400)` (`DEFAULT_LOCAL_MAX_THINK_CHARS`) by default on `EndpointLocality::Local`
    ///   `ProviderKind::OpenAiCompat` repair orbits (`reasoning_effort != "none"`).
    #[must_use]
    pub fn effective_max_think_chars(&self) -> Option<u32> {
        if !reasoning_effort_is_active(self.reasoning_effort.as_deref()) {
            return None;
        }
        match self.max_think_chars {
            Some(0) => None,
            Some(n) => Some(n),
            None if self.locality == EndpointLocality::Local
                && self.provider == ProviderKind::OpenAiCompat =>
            {
                Some(crate::distill::DEFAULT_LOCAL_MAX_THINK_CHARS)
            }
            None => None,
        }
    }

    /// Total number of configured local spin steps (`max(loop_schedule.len(), effort_schedule.len())`, `PF-01`/`PF-02`).
    pub fn spin_schedule_len(&self) -> usize {
        self.loop_schedule.len().max(self.effort_schedule.len())
    }

    /// Projects a concrete orbit-scoped [`ResolvedTierBinding`] at `spin_idx` (`0` = Orbit-1 / ground polish;
    /// `> 0` = excited local self-heal step prior to `D18` Coulomb escalation, `D25`).
    pub fn with_spin_index(&self, spin_idx: usize) -> Self {
        let mut out = self.clone();
        if !self.loop_schedule.is_empty() {
            let k = self.loop_schedule[spin_idx.min(self.loop_schedule.len() - 1)];
            out.active_num_loops = Some(k);
            let key = if self.loop_param.trim().is_empty() {
                "num_loops"
            } else {
                self.loop_param.trim()
            };
            out.extra_body
                .insert(key.to_string(), serde_json::Value::from(k));
        } else {
            let key = if self.loop_param.trim().is_empty() {
                "num_loops"
            } else {
                self.loop_param.trim()
            };
            out.active_num_loops = out
                .extra_body
                .get(key)
                .and_then(|v| v.as_u64())
                .map(|n| n as u32);
        }
        if !self.effort_schedule.is_empty() {
            let eff = self.effort_schedule[spin_idx.min(self.effort_schedule.len() - 1)]
                .trim()
                .to_string();
            if !eff.is_empty() {
                out.reasoning_effort = Some(eff);
            }
        }
        out
    }
}

/// Concrete `t = 0` validated reaction execution plan binding every reachable [`ElementTier`]
/// to a verified provider `model_id` and endpoint pool (`D18` & `D21`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedReactionPlan {
    pub topology: ReactionTopology,
    pub tier_models: BTreeMap<ElementTier, String>,
    #[serde(default)]
    pub tier_bindings: BTreeMap<ElementTier, ResolvedTierBinding>,
    pub allow_tier_downshift: bool,
    pub coulomb_barrier_attempts: u32,
}

impl ResolvedReactionPlan {
    pub fn model_for_tier(&self, tier: ElementTier) -> &str {
        self.tier_models
            .get(&tier)
            .map(String::as_str)
            .or_else(|| {
                self.tier_models
                    .get(&self.topology.ps_matter)
                    .map(String::as_str)
            })
            .unwrap_or("default")
    }

    pub fn binding_for_tier(&self, tier: ElementTier) -> ResolvedTierBinding {
        if let Some(b) = self.tier_bindings.get(&tier) {
            return b.clone();
        }
        if let Some(b) = self.tier_bindings.get(&self.topology.ps_matter) {
            let mut cloned = b.clone();
            cloned.tier = tier;
            cloned.model_id = self.model_for_tier(tier).to_string();
            return cloned;
        }
        ResolvedTierBinding {
            tier,
            pool_name: None,
            provider: ProviderKind::OpenAiCompat,
            locality: EndpointLocality::Cloud,
            model_id: self.model_for_tier(tier).to_string(),
            temperature: None,
            max_output_tokens: None,
            reasoning_effort: None,
            extra_body: BTreeMap::new(),
            loop_schedule: Vec::new(),
            loop_param: default_loop_param(),
            effort_schedule: Vec::new(),
            max_think_chars: None,
            envelope_format: EnvelopeFormat::HadronRfJson,
            active_num_loops: None,
        }
    }

    /// Effective consecutive failure threshold before igniting `D18` Coulomb escalation (`PF-02`):
    /// guarantees every local `loop_schedule` / `effort_schedule` spin step executes before calling cloud `Carbon⚡`.
    pub fn effective_coulomb_threshold(&self, ground_binding: &ResolvedTierBinding) -> u32 {
        self.coulomb_barrier_attempts
            .max(ground_binding.spin_schedule_len() as u32)
    }

    /// Deterministic role + excited/polish state selector enforcing `D18` precedence:
    /// **`Coulomb Upshift > Ground State > S3 Focus-Polish Downshift`**.
    ///
    /// - `coulomb_ignited`: `true` ONLY when an individual `PS` or `SPS` particle is trapped
    ///   in an `S2` limit cycle or `>= coulomb_barrier_attempts` consecutive failures on the
    ///   same error fingerprint (`K == 0.0` or `Detector` fail).
    /// - `polish_downshift_eligible`: `true` ONLY when `allow_tier_downshift == true`, `S3`
    ///   requested downshift, AND the particle ALREADY compiles cleanly (`K == 1.0 && F < min_focus`).
    pub fn select_role_tier_and_model(
        &self,
        role: ModelRole,
        polarity_is_antimatter: bool,
        coulomb_ignited: bool,
        polish_downshift_eligible: bool,
    ) -> (ElementTier, &str) {
        let tier = self.select_role_tier(
            role,
            polarity_is_antimatter,
            coulomb_ignited,
            polish_downshift_eligible,
        );
        (tier, self.model_for_tier(tier))
    }

    /// Full multi-pool [`ResolvedTierBinding`] selector for `D21` hybrid routing.
    pub fn select_role_binding(
        &self,
        role: ModelRole,
        polarity_is_antimatter: bool,
        coulomb_ignited: bool,
        polish_downshift_eligible: bool,
    ) -> ResolvedTierBinding {
        let tier = self.select_role_tier(
            role,
            polarity_is_antimatter,
            coulomb_ignited,
            polish_downshift_eligible,
        );
        self.binding_for_tier(tier)
    }

    fn select_role_tier(
        &self,
        role: ModelRole,
        polarity_is_antimatter: bool,
        coulomb_ignited: bool,
        polish_downshift_eligible: bool,
    ) -> ElementTier {
        match role {
            ModelRole::SpecArchitect => self.topology.linac_spec,
            ModelRole::System4Architect => self.topology.system4,
            ModelRole::CoherenceCritic => self.topology.lhc_critic,
            ModelRole::Healer => {
                // Ground-Tier Healer Floor (`D14.1`): never down-route a higher-Z beam
                // (e.g. Carbon-authored Antimatter in `magnesium`, or Helium Antimatter in `cno_cycle`)
                // onto a lower-Z `base_healer`!
                let particle_ground = if polarity_is_antimatter {
                    self.topology.ps_antimatter
                } else {
                    self.topology.ps_matter
                };
                let effective_base = self.topology.base_healer.max(particle_ground);
                if coulomb_ignited {
                    self.topology.coulomb_healer.max(effective_base)
                } else {
                    effective_base
                }
            }
            ModelRole::MatterCoder | ModelRole::AntimatterFalsifier => {
                let ground = if polarity_is_antimatter || role == ModelRole::AntimatterFalsifier {
                    self.topology.ps_antimatter
                } else {
                    self.topology.ps_matter
                };
                if coulomb_ignited {
                    // Coulomb tunneling in PS (`K == 0.0` trap) ALWAYS overrides S3 downshift!
                    self.topology.coulomb_healer.max(ground)
                } else if polish_downshift_eligible
                    && self.allow_tier_downshift
                    && self.tier_models.contains_key(&ElementTier::Hydrogen)
                {
                    ElementTier::Hydrogen
                } else {
                    ground
                }
            }
        }
    }
}

pub(crate) fn resolve_base_topology(
    topo_cfg: &TopologyConfig,
    reaction_override: Option<&str>,
) -> Result<ReactionTopology> {
    let raw_name = reaction_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(topo_cfg.default_reaction.as_str());
    let norm_name = raw_name.trim().to_ascii_lowercase().replace('-', "_");

    let (mut topology, enforce_stability) = if let Some(custom) = topo_cfg
        .custom
        .get(raw_name)
        .or_else(|| topo_cfg.custom.get(&norm_name))
    {
        let t = ReactionTopology {
            name: norm_name.clone(),
            formula: if custom.formula.trim().is_empty() {
                format!("custom:{norm_name}")
            } else {
                custom.formula.clone()
            },
            linac_spec: custom.linac_spec,
            ps_matter: custom.ps_matter,
            ps_antimatter: custom.ps_antimatter,
            base_healer: custom.base_healer,
            coulomb_healer: custom.coulomb_healer,
            system4: custom.system4,
            lhc_critic: custom.lhc_critic,
        };
        (t, custom.enforce_stability)
    } else if let Some(builtin) = ReactionTopology::builtin(&norm_name) {
        (builtin, true)
    } else {
        return Err(HadronError::Config(format!(
            "unknown reaction preset '{}'; built-in presets: {}",
            raw_name,
            ReactionTopology::BUILTIN_NAMES.join(", ")
        )));
    };

    topo_cfg.roles.apply_to(&mut topology);
    if enforce_stability {
        topology.validate_nuclear_stability()?;
    }

    // Opt-in Coulomb escalation on `triple_alpha` when `allow_coulomb_escalation = true`
    if topology.name == "triple_alpha"
        && topo_cfg.allow_coulomb_escalation
        && topology.coulomb_healer == ElementTier::Helium
    {
        topology.coulomb_healer = ElementTier::Carbon;
    }
    Ok(topology)
}

/// Computes the deduplicated set of pool keys (`None` for top-level `[llm]`, `Some(name)` for
/// `[llm.pools.<name>]`) reachable by the active reaction at `t = 0`, validating that every
/// referenced pool exists in `llm_cfg.pools` before firing parallel `/models` probes (`D21`).
pub fn reachable_reaction_pools(
    llm_cfg: &LlmConfig,
    topo_cfg: &TopologyConfig,
    reaction_override: Option<&str>,
) -> Result<BTreeSet<Option<String>>> {
    let topology = resolve_base_topology(topo_cfg, reaction_override)?;
    let mut tiers = topology.reachable_tiers(llm_cfg.allow_tier_downshift);
    if reaction_override.is_none()
        && topology.name == "triple_alpha"
        && llm_cfg
            .deep_override
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    {
        tiers.insert(ElementTier::Carbon);
    }

    let mut pools = BTreeSet::new();
    for tier in tiers {
        let pool_opt = topo_cfg.elements.explicit_pool(tier).map(str::to_string);
        let _ = llm_cfg.resolve_pool(pool_opt.as_deref())?;
        pools.insert(pool_opt);
    }
    if pools.is_empty() {
        pools.insert(None);
    }
    Ok(pools)
}

/// Resolves the active [`ReactionTopology`] and validates every reachable [`ElementTier`] against
/// single-pool `discovered_models` at `t = 0` before `Linac` Orbit 1 executes (`D18`).
pub fn resolve_and_validate_reaction_plan(
    llm_cfg: &LlmConfig,
    topo_cfg: &TopologyConfig,
    reaction_override: Option<&str>,
    discovered_models: &[ModelDescriptor],
) -> Result<ResolvedReactionPlan> {
    let mut by_pool = BTreeMap::new();
    by_pool.insert(None, discovered_models.to_vec());
    resolve_and_validate_multi_pool_reaction_plan(llm_cfg, topo_cfg, reaction_override, &by_pool)
}

/// Multi-pool `t = 0` reaction resolver validating every reachable `(pool, ElementTier)` pair
/// against its respective pool's `/models` catalog (`D21`).
pub fn resolve_and_validate_multi_pool_reaction_plan(
    llm_cfg: &LlmConfig,
    topo_cfg: &TopologyConfig,
    reaction_override: Option<&str>,
    discovered_by_pool: &BTreeMap<Option<String>, Vec<ModelDescriptor>>,
) -> Result<ResolvedReactionPlan> {
    let mut topology = resolve_base_topology(topo_cfg, reaction_override)?;
    let reachable = topology.reachable_tiers(llm_cfg.allow_tier_downshift);
    let is_pure_triple_alpha =
        topology.name == "triple_alpha" && !topo_cfg.allow_coulomb_escalation;
    let is_dory_local = topology.name == "dory_local";

    let mut tier_models = BTreeMap::new();
    let mut tier_bindings = BTreeMap::new();

    for tier in reachable {
        let binding_cfg = topo_cfg.elements.binding(tier);
        let pool_name = binding_cfg
            .and_then(ElementBinding::pool_name)
            .map(str::to_string);
        let pool_cfg = llm_cfg.resolve_pool(pool_name.as_deref())?;
        let pool_catalog = discovered_by_pool
            .get(&pool_name)
            .or_else(|| discovered_by_pool.get(&None))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let is_mock_discovery = pool_catalog.is_empty()
            || pool_catalog
                .iter()
                .all(|m| m.owned_by.as_deref() == Some("hadron-mock"));
        let enforce_live_catalog = topo_cfg.verify_ignition_models && !is_mock_discovery;

        let slug = resolve_single_tier_slug(
            tier,
            is_pure_triple_alpha,
            is_dory_local,
            llm_cfg,
            topo_cfg,
            pool_name.as_deref(),
            pool_cfg.provider,
            pool_catalog,
            enforce_live_catalog,
        )?;
        let is_dory_local_hydrogen = is_dory_local && tier == ElementTier::Hydrogen;
        let mut merged_extra = pool_cfg.extra_body.clone();
        let (loop_schedule, loop_param, effort_schedule, envelope_format) =
            if let Some(det) = binding_cfg.and_then(ElementBinding::detailed) {
                for (k, v) in &det.extra_body {
                    merged_extra.insert(k.clone(), v.clone());
                }
                let lp = if det.loop_param.trim().is_empty() {
                    default_loop_param()
                } else {
                    det.loop_param.trim().to_string()
                };
                let eff_sched = if is_dory_local_hydrogen
                    && det.effort_schedule.is_empty()
                    && det.loop_schedule.is_empty()
                {
                    DORY_LOCAL_DEFAULT_EFFORT_SCHEDULE
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect()
                } else {
                    det.effort_schedule.clone()
                };
                let env_fmt = if is_dory_local_hydrogen {
                    EnvelopeFormat::FencedFiles
                } else {
                    det.envelope_format
                };
                (det.loop_schedule.clone(), lp, eff_sched, env_fmt)
            } else if is_dory_local_hydrogen {
                (
                    Vec::new(),
                    default_loop_param(),
                    DORY_LOCAL_DEFAULT_EFFORT_SCHEDULE
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                    EnvelopeFormat::FencedFiles,
                )
            } else {
                (
                    Vec::new(),
                    default_loop_param(),
                    Vec::new(),
                    EnvelopeFormat::HadronRfJson,
                )
            };
        let resolved_max_think_chars = binding_cfg
            .and_then(ElementBinding::max_think_chars)
            .or_else(|| {
                is_dory_local_hydrogen.then_some(crate::distill::DEFAULT_LOCAL_MAX_THINK_CHARS)
            });
        let resolved_binding = ResolvedTierBinding {
            tier,
            pool_name: pool_name.clone(),
            provider: pool_cfg.provider,
            locality: pool_cfg.effective_locality(),
            model_id: slug.clone(),
            temperature: binding_cfg
                .and_then(ElementBinding::temperature)
                .or(pool_cfg.default_temperature),
            max_output_tokens: binding_cfg
                .and_then(ElementBinding::max_output_tokens)
                .or(pool_cfg.max_output_tokens),
            reasoning_effort: binding_cfg
                .and_then(ElementBinding::reasoning_effort)
                .map(str::to_string),
            extra_body: merged_extra,
            loop_schedule,
            loop_param,
            effort_schedule,
            max_think_chars: resolved_max_think_chars,
            envelope_format,
            active_num_loops: None,
        }
        .with_spin_index(0);
        tier_models.insert(tier, slug);
        tier_bindings.insert(tier, resolved_binding);
    }

    // Legacy `deep_override` compatibility on `triple_alpha`: when `reaction_override` is NOT set
    // and `llm_cfg.deep_override` IS set, preserve `D5` behavior where `Carbon` maps to `deep_override`!
    if reaction_override.is_none()
        && topology.name == "triple_alpha"
        && let Some(deep) = llm_cfg
            .deep_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let def_pool = llm_cfg.default_pool_config();
        let def_catalog = discovered_by_pool
            .get(&None)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let is_mock_discovery = def_catalog.is_empty()
            || def_catalog
                .iter()
                .all(|m| m.owned_by.as_deref() == Some("hadron-mock"));
        let enforce_live_catalog = topo_cfg.verify_ignition_models && !is_mock_discovery;
        if enforce_live_catalog && !catalog_contains_model(def_catalog, deep) {
            return Err(missing_model_err("deep_override", deep, None, def_catalog));
        }
        topology.linac_spec = ElementTier::Carbon;
        topology.system4 = ElementTier::Carbon;
        topology.lhc_critic = ElementTier::Carbon;
        topology.coulomb_healer = ElementTier::Carbon;
        tier_models.insert(ElementTier::Carbon, deep.to_string());
        tier_bindings.insert(
            ElementTier::Carbon,
            ResolvedTierBinding {
                tier: ElementTier::Carbon,
                pool_name: None,
                provider: def_pool.provider,
                locality: def_pool.effective_locality(),
                model_id: deep.to_string(),
                temperature: def_pool.default_temperature,
                max_output_tokens: def_pool.max_output_tokens,
                reasoning_effort: None,
                extra_body: def_pool.extra_body,
                loop_schedule: Vec::new(),
                loop_param: default_loop_param(),
                effort_schedule: Vec::new(),
                max_think_chars: None,
                envelope_format: EnvelopeFormat::HadronRfJson,
                active_num_loops: None,
            },
        );
    }

    Ok(ResolvedReactionPlan {
        topology,
        tier_models,
        tier_bindings,
        allow_tier_downshift: llm_cfg.allow_tier_downshift,
        coulomb_barrier_attempts: topo_cfg.coulomb_barrier_attempts.max(1),
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_single_tier_slug(
    tier: ElementTier,
    is_pure_triple_alpha: bool,
    is_dory_local: bool,
    llm_cfg: &LlmConfig,
    topo_cfg: &TopologyConfig,
    pool_name: Option<&str>,
    pool_provider: ProviderKind,
    discovered_models: &[ModelDescriptor],
    enforce_live_catalog: bool,
) -> Result<String> {
    // 1. Explicit `[topology.elements]` override always takes top priority.
    if let Some(explicit) = topo_cfg.elements.explicit_slug(tier) {
        if enforce_live_catalog && !catalog_contains_model(discovered_models, explicit) {
            return Err(missing_model_err(
                tier.as_str(),
                explicit,
                pool_name,
                discovered_models,
            ));
        }
        return Ok(explicit.to_string());
    }

    // 2. Legacy `LlmConfig` compatibility mappings (`fast_override` -> Hydrogen, `deep_override` -> Carbon,
    //    `default_model` -> Helium, plus `default_model` -> Hydrogen on non-Gemini `dory_local`) apply
    //    when inheriting the top-level `[llm]` pool.
    if pool_name.is_none() {
        match tier {
            ElementTier::Hydrogen => {
                if let Some(fast) = llm_cfg
                    .fast_override
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if enforce_live_catalog && !catalog_contains_model(discovered_models, fast) {
                        return Err(missing_model_err("hydrogen", fast, None, discovered_models));
                    }
                    return Ok(fast.to_string());
                }
                if is_dory_local && pool_provider != ProviderKind::Gemini {
                    let def = llm_cfg.default_model.trim();
                    if !def.is_empty() {
                        if def == "default" && enforce_live_catalog && !discovered_models.is_empty()
                        {
                            return Ok(discovered_models[0].id.clone());
                        }
                        if def != "default"
                            && enforce_live_catalog
                            && !catalog_contains_model(discovered_models, def)
                        {
                            return Err(missing_model_err(
                                "hydrogen",
                                def,
                                None,
                                discovered_models,
                            ));
                        }
                        return Ok(def.to_string());
                    }
                }
            }
            ElementTier::Carbon => {
                if let Some(deep) = llm_cfg
                    .deep_override
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if enforce_live_catalog && !catalog_contains_model(discovered_models, deep) {
                        return Err(missing_model_err("carbon", deep, None, discovered_models));
                    }
                    return Ok(deep.to_string());
                }
            }
            ElementTier::Helium => {
                let def = llm_cfg.default_model.trim();
                if !def.is_empty() && (is_pure_triple_alpha || def != "default") {
                    if def == "default" && enforce_live_catalog && !discovered_models.is_empty() {
                        return Ok(discovered_models[0].id.clone());
                    }
                    if enforce_live_catalog && !catalog_contains_model(discovered_models, def) {
                        return Err(missing_model_err("helium", def, None, discovered_models));
                    }
                    return Ok(def.to_string());
                }
            }
            ElementTier::Neon | ElementTier::Argon => {}
        }
    }

    // 3. Ordered candidate discovery on `ProviderKind::Gemini`.
    if pool_provider == ProviderKind::Gemini {
        let candidates = tier.gemini_candidates();
        if enforce_live_catalog {
            for &cand in candidates {
                if let Some(found) = find_catalog_id(discovered_models, cand) {
                    return Ok(found);
                }
            }
            let pool_label = pool_name.unwrap_or("default");
            return Err(HadronError::Config(format!(
                "pre-flight ignition failed for element tier '{}' (Z={}) on pool '{}': none of candidate slugs {:?} were found in live Gemini /models ({} models discovered). Run `hadron models` and set `[topology.elements.{}].model = \"<model_id>\"` in hadron.toml.",
                tier.as_str(),
                tier.atomic_number(),
                pool_label,
                candidates,
                discovered_models.len(),
                tier.as_str()
            )));
        }
        return Ok(candidates[0].to_string());
    }

    // 4. Non-Gemini provider without `[topology.elements.<tier>]` mapping:
    if !enforce_live_catalog {
        // Offline unit/mock fallback
        let def = llm_cfg.default_model.trim();
        return Ok(if def.is_empty() || pool_name.is_some() {
            tier.as_str().to_string()
        } else {
            def.to_string()
        });
    }

    let pool_label = pool_name.unwrap_or("default");
    Err(HadronError::Config(format!(
        "pre-flight ignition failed: reaction requires element tier '{}' (Z={}) on pool '{}' (provider '{}'), which has no `model` slug configured. Run `hadron models` and bind `[topology.elements.{}]` in hadron.toml.",
        tier.as_str(),
        tier.atomic_number(),
        pool_label,
        pool_provider.as_str(),
        tier.as_str()
    )))
}

fn normalize_model_slug(s: &str) -> &str {
    s.trim().strip_prefix("models/").unwrap_or(s.trim())
}

fn find_catalog_id(discovered: &[ModelDescriptor], candidate: &str) -> Option<String> {
    let want = normalize_model_slug(candidate);
    discovered
        .iter()
        .find(|m| normalize_model_slug(&m.id).eq_ignore_ascii_case(want))
        .map(|m| m.id.clone())
}

fn catalog_contains_model(discovered: &[ModelDescriptor], candidate: &str) -> bool {
    find_catalog_id(discovered, candidate).is_some()
}

fn missing_model_err(
    tier_label: &str,
    requested: &str,
    pool_name: Option<&str>,
    discovered: &[ModelDescriptor],
) -> HadronError {
    let sample: Vec<&str> = discovered.iter().take(8).map(|m| m.id.as_str()).collect();
    let pool_ctx = pool_name
        .map(|p| format!(" on pool '{p}'"))
        .unwrap_or_default();
    HadronError::Config(format!(
        "pre-flight ignition failed: configured '{}' model '{}'{} was not found in live /models endpoint ({} models discovered; sample: {:?}). Run `hadron models` to inspect valid IDs.",
        tier_label,
        requested,
        pool_ctx,
        discovered.len(),
        sample
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live_gemini_fixture() -> Vec<ModelDescriptor> {
        [
            "gemini-4-hydrogen",
            "gemini-helium",
            "gemini-4-helium",
            "gemini-4-carbon",
            "gemini-4-neon",
            "gemini-4-argon",
        ]
        .into_iter()
        .map(|id| ModelDescriptor {
            id: id.to_string(),
            display_name: None,
            provider: ProviderKind::Gemini,
            owned_by: Some("google".to_string()),
        })
        .collect()
    }

    fn gemini_llm_cfg() -> LlmConfig {
        LlmConfig {
            provider: ProviderKind::Gemini,
            base_url: "https://generativelanguage.googleapis.com".to_string(),
            api_key_env: "GEMINI_API_KEY".to_string(),
            default_model: "gemini-helium".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn all_five_builtin_presets_satisfy_nuclear_stability_and_resolve_against_live_gemini_catalog()
    {
        let catalog = live_gemini_fixture();
        let llm = gemini_llm_cfg();
        let topo = TopologyConfig::default();

        for name in ReactionTopology::BUILTIN_NAMES {
            let preset = ReactionTopology::builtin(name).expect(name);
            preset
                .validate_nuclear_stability()
                .expect("builtin preset must satisfy Z(Linac) >= Z(Antimatter)");

            let plan =
                resolve_and_validate_reaction_plan(&llm, &topo, Some(name), &catalog).unwrap();
            assert_eq!(plan.topology.name, name);
        }

        let ox = resolve_and_validate_reaction_plan(&llm, &topo, Some("oxygen"), &catalog).unwrap();
        assert_eq!(
            ox.select_role_tier_and_model(ModelRole::SpecArchitect, false, false, false),
            (ElementTier::Carbon, "gemini-4-carbon")
        );
        assert_eq!(
            ox.select_role_tier_and_model(ModelRole::MatterCoder, false, false, false),
            (ElementTier::Helium, "gemini-helium")
        );
        assert_eq!(
            ox.select_role_tier_and_model(ModelRole::Healer, false, false, false),
            (ElementTier::Helium, "gemini-helium")
        );
        assert_eq!(
            ox.select_role_tier_and_model(ModelRole::Healer, false, true, false),
            (ElementTier::Carbon, "gemini-4-carbon")
        );

        let mg =
            resolve_and_validate_reaction_plan(&llm, &topo, Some("magnesium"), &catalog).unwrap();
        assert_eq!(
            mg.select_role_tier_and_model(ModelRole::SpecArchitect, false, false, false),
            (ElementTier::Neon, "gemini-4-neon")
        );
        assert_eq!(
            mg.select_role_tier_and_model(ModelRole::AntimatterFalsifier, true, false, false),
            (ElementTier::Carbon, "gemini-4-carbon")
        );
    }

    #[test]
    fn preflight_ignition_gate_fails_fast_when_reachable_heavy_tier_is_missing_from_catalog() {
        let partial_catalog = vec![ModelDescriptor {
            id: "gemini-helium".to_string(),
            display_name: None,
            provider: ProviderKind::Gemini,
            owned_by: Some("google".to_string()),
        }];
        let llm = gemini_llm_cfg();
        let topo = TopologyConfig::default();

        // `triple_alpha` only needs Helium -> passes!
        assert!(
            resolve_and_validate_reaction_plan(&llm, &topo, Some("triple_alpha"), &partial_catalog)
                .is_ok()
        );

        // `oxygen` reaches Carbon (`Linac` + `coulomb_healer` + `System4`) -> fails fast at t=0!
        let err = resolve_and_validate_reaction_plan(&llm, &topo, Some("oxygen"), &partial_catalog)
            .unwrap_err();
        assert!(
            err.to_string().contains("carbon"),
            "expected actionable missing carbon error, got: {err}"
        );
    }

    #[test]
    fn coulomb_upshift_strictly_overrides_s3_downshift_and_hydrogen_polish_works_when_enabled() {
        let catalog = live_gemini_fixture();
        let mut llm = gemini_llm_cfg();
        llm.allow_tier_downshift = true;
        let topo = TopologyConfig::default();

        let ox = resolve_and_validate_reaction_plan(&llm, &topo, Some("oxygen"), &catalog).unwrap();

        // Compiling focus-polish orbit (`coulomb_ignited=false, polish_downshift_eligible=true`) -> Hydrogen!
        assert_eq!(
            ox.select_role_tier_and_model(ModelRole::MatterCoder, false, false, true),
            (ElementTier::Hydrogen, "gemini-4-hydrogen")
        );

        // Broken code with Coulomb ignition (`coulomb_ignited=true, polish_downshift_eligible=true`) -> Carbon wins!
        assert_eq!(
            ox.select_role_tier_and_model(ModelRole::MatterCoder, false, true, true),
            (ElementTier::Carbon, "gemini-4-carbon")
        );
    }

    #[test]
    fn custom_unstable_reaction_with_antimatter_heavier_than_linac_is_rejected() {
        let unstable = ReactionTopology {
            name: "unstable_test".to_string(),
            formula: "bad".to_string(),
            linac_spec: ElementTier::Carbon,
            ps_matter: ElementTier::Helium,
            ps_antimatter: ElementTier::Neon, // Z(10) > Z(6) -> violates stability!
            base_healer: ElementTier::Helium,
            coulomb_healer: ElementTier::Carbon,
            system4: ElementTier::Neon,
            lhc_critic: ElementTier::Carbon,
        };
        assert!(unstable.validate_nuclear_stability().is_err());
    }

    #[test]
    fn hybrid_multi_pool_oxygen_routes_local_helium_and_cloud_carbon_with_coulomb_rescue() {
        use crate::config::HadronConfig;

        let toml_src = r#"
            [llm]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            api_key_env = "GEMINI_API_KEY"
            default_model = "gemini-helium"
            allow_tier_downshift = true

            [llm.pools.local_router]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:8888/v1"
            api_key_env = "APEX_ROUTER_KEY"
            locality = "local"
            max_concurrent = 2

            [topology]
            default_reaction = "oxygen"

            [topology.elements.hydrogen]
            pool = "local_router"
            model = "qwen3-coder-30b-a3b"
            temperature = 0.05
            max_output_tokens = 8192
            reasoning_effort = "low"

            [topology.elements.helium]
            pool = "local_router"
            model = "qwen3-coder-30b-a3b"
            temperature = 0.2
            max_output_tokens = 32768
            reasoning_effort = "medium"
        "#;
        let cfg = HadronConfig::from_toml_str(toml_src).unwrap();

        let pools = reachable_reaction_pools(&cfg.llm, &cfg.topology, None).unwrap();
        assert_eq!(
            pools,
            BTreeSet::from([None, Some("local_router".to_string())])
        );

        let mut catalogs = BTreeMap::new();
        catalogs.insert(None, live_gemini_fixture());
        catalogs.insert(
            Some("local_router".to_string()),
            vec![ModelDescriptor {
                id: "qwen3-coder-30b-a3b".to_string(),
                display_name: None,
                provider: ProviderKind::OpenAiCompat,
                owned_by: Some("vllm".to_string()),
            }],
        );

        let plan =
            resolve_and_validate_multi_pool_reaction_plan(&cfg.llm, &cfg.topology, None, &catalogs)
                .unwrap();

        // Ground-state MatterCoder -> local_router `qwen3-coder-30b-a3b`
        let matter_ground = plan.select_role_binding(ModelRole::MatterCoder, false, false, false);
        assert_eq!(matter_ground.tier, ElementTier::Helium);
        assert_eq!(matter_ground.pool_name.as_deref(), Some("local_router"));
        assert_eq!(matter_ground.locality, EndpointLocality::Local);
        assert_eq!(matter_ground.model_id, "qwen3-coder-30b-a3b");
        assert_eq!(matter_ground.max_output_tokens, Some(32768));
        assert_eq!(matter_ground.reasoning_effort.as_deref(), Some("medium"));

        // S3 polish downshift -> same resident GPU model `qwen3-coder-30b-a3b`, low effort!
        let matter_polish = plan.select_role_binding(ModelRole::MatterCoder, false, false, true);
        assert_eq!(matter_polish.tier, ElementTier::Hydrogen);
        assert_eq!(matter_polish.pool_name.as_deref(), Some("local_router"));
        assert_eq!(matter_polish.model_id, "qwen3-coder-30b-a3b");
        assert_eq!(matter_polish.reasoning_effort.as_deref(), Some("low"));

        // Coulomb-ignited repair -> tunnels automatically to Cloud Gemini `gemini-4-carbon`!
        let coulomb_rescue = plan.select_role_binding(ModelRole::Healer, false, true, false);
        assert_eq!(coulomb_rescue.tier, ElementTier::Carbon);
        assert_eq!(coulomb_rescue.pool_name, None);
        assert_eq!(coulomb_rescue.locality, EndpointLocality::Cloud);
        assert_eq!(coulomb_rescue.model_id, "gemini-4-carbon");

        // Missing local model on `local_router` fails fast at `t = 0`!
        catalogs.insert(
            Some("local_router".to_string()),
            vec![ModelDescriptor {
                id: "some-other-local-model".to_string(),
                display_name: None,
                provider: ProviderKind::OpenAiCompat,
                owned_by: Some("vllm".to_string()),
            }],
        );
        let err =
            resolve_and_validate_multi_pool_reaction_plan(&cfg.llm, &cfg.topology, None, &catalogs)
                .unwrap_err();
        assert!(
            err.to_string().contains("local_router"),
            "expected pool name in preflight failure, got: {err}"
        );
    }

    #[test]
    fn cno_cycle_and_hybrid_oxygen_alias_route_local_hydrogen_matter_cloud_helium_antimatter_and_role_overrides()
     {
        use crate::config::HadronConfig;

        let toml_src = r#"
            [llm]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            api_key_env = "GEMINI_API_KEY"
            default_model = "gemini-helium"
            locality = "cloud"
            max_concurrent = 4

            [llm.pools.light_helium]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            api_key_env = "GEMINI_API_KEY"
            locality = "local"
            max_concurrent = 2

            [topology]
            default_reaction = "hybrid_oxygen"

            [topology.elements.hydrogen]
            pool = "light_helium"
            model = "gemma-4-31b-it"
            max_output_tokens = 32768
        "#;
        let mut cfg = HadronConfig::from_toml_str(toml_src).unwrap();

        let mut catalogs = BTreeMap::new();
        catalogs.insert(None, live_gemini_fixture());
        catalogs.insert(
            Some("light_helium".to_string()),
            vec![ModelDescriptor {
                id: "gemma-4-31b-it".to_string(),
                display_name: Some("Gemma 4 31B IT".to_string()),
                provider: ProviderKind::Gemini,
                owned_by: Some("google".to_string()),
            }],
        );

        let pools = reachable_reaction_pools(&cfg.llm, &cfg.topology, None).unwrap();
        assert_eq!(
            pools,
            BTreeSet::from([None, Some("light_helium".to_string())])
        );

        let plan =
            resolve_and_validate_multi_pool_reaction_plan(&cfg.llm, &cfg.topology, None, &catalogs)
                .unwrap();
        assert_eq!(plan.topology.name, "cno_cycle");

        // Linac -> Cloud Carbon
        let linac = plan.select_role_binding(ModelRole::SpecArchitect, false, false, false);
        assert_eq!(linac.tier, ElementTier::Carbon);
        assert_eq!(linac.locality, EndpointLocality::Cloud);
        assert_eq!(linac.model_id, "gemini-4-carbon");

        // PS Matter -> Local Hydrogen (`gemma-4-31b-it` on `light_helium`)
        let ps_m = plan.select_role_binding(ModelRole::MatterCoder, false, false, false);
        assert_eq!(ps_m.tier, ElementTier::Hydrogen);
        assert_eq!(ps_m.pool_name.as_deref(), Some("light_helium"));
        assert_eq!(ps_m.locality, EndpointLocality::Local);
        assert_eq!(ps_m.model_id, "gemma-4-31b-it");

        // PS Antimatter -> Cloud Helium (`gemini-helium` on default pool!)
        let ps_a = plan.select_role_binding(ModelRole::AntimatterFalsifier, true, false, false);
        assert_eq!(ps_a.tier, ElementTier::Helium);
        assert_eq!(ps_a.pool_name, None);
        assert_eq!(ps_a.locality, EndpointLocality::Cloud);
        assert_eq!(ps_a.model_id, "gemini-helium");

        // SPS Ground Healer: Matter heals on Local Hydrogen, Antimatter ground-floored to Cloud Helium!
        let heal_m = plan.select_role_binding(ModelRole::Healer, false, false, false);
        assert_eq!(heal_m.tier, ElementTier::Hydrogen);
        assert_eq!(heal_m.locality, EndpointLocality::Local);
        assert_eq!(heal_m.model_id, "gemma-4-31b-it");

        let heal_a = plan.select_role_binding(ModelRole::Healer, true, false, false);
        assert_eq!(heal_a.tier, ElementTier::Helium);
        assert_eq!(heal_a.locality, EndpointLocality::Cloud);
        assert_eq!(heal_a.model_id, "gemini-helium");

        // Coulomb-excited Healer on either polarity -> Cloud Carbon!
        let coulomb_m = plan.select_role_binding(ModelRole::Healer, false, true, false);
        let coulomb_a = plan.select_role_binding(ModelRole::Healer, true, true, false);
        assert_eq!(coulomb_m.tier, ElementTier::Carbon);
        assert_eq!(coulomb_a.tier, ElementTier::Carbon);

        // `[topology.roles]` override (`linac` + `system4_critic` -> Neon)
        cfg.topology.roles.linac_spec = Some(ElementTier::Neon);
        cfg.topology.roles.system4_critic = Some(ElementTier::Neon);
        let neon_plan =
            resolve_and_validate_multi_pool_reaction_plan(&cfg.llm, &cfg.topology, None, &catalogs)
                .unwrap();
        assert_eq!(
            neon_plan
                .select_role_binding(ModelRole::SpecArchitect, false, false, false)
                .tier,
            ElementTier::Neon
        );
        assert_eq!(
            neon_plan
                .select_role_binding(ModelRole::System4Architect, false, false, false)
                .tier,
            ElementTier::Neon
        );
        assert_eq!(
            neon_plan
                .select_role_binding(ModelRole::CoherenceCritic, false, false, false)
                .tier,
            ElementTier::Neon
        );

        // Unstable `[topology.roles]` override (`ps_antimatter = Argon > linac = Neon`) fails fast!
        cfg.topology.roles.ps_antimatter = Some(ElementTier::Argon);
        assert!(
            resolve_and_validate_multi_pool_reaction_plan(&cfg.llm, &cfg.topology, None, &catalogs)
                .is_err()
        );
    }

    #[test]
    fn d25_1_local_student_effort_schedule_disarms_orbit1_and_caps_orbit2_think_at_1400() {
        use crate::config::HadronConfig;

        let toml_src = r#"
            [llm]
            provider = "gemini"
            base_url = "https://generativelanguage.googleapis.com/v1beta"
            api_key_env = "GEMINI_API_KEY"
            default_model = "gemini-helium"

            [llm.pools.local_npu]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:52625/v1"
            locality = "local"
            max_concurrent = 1

            [topology]
            default_reaction = "cno_cycle"

            [topology.elements.hydrogen]
            pool = "local_npu"
            model = "dory2-loopdraft:4b"
            temperature = 0.6
            max_output_tokens = 4096
            envelope_format = "fenced_files"
            effort_schedule = ["none", "low"]
        "#;
        let cfg = HadronConfig::from_toml_str(toml_src).unwrap();
        let mut catalogs = BTreeMap::new();
        catalogs.insert(None, live_gemini_fixture());
        catalogs.insert(
            Some("local_npu".to_string()),
            vec![ModelDescriptor {
                id: "dory2-loopdraft:4b".to_string(),
                display_name: None,
                provider: ProviderKind::OpenAiCompat,
                owned_by: Some("flm".to_string()),
            }],
        );
        let plan =
            resolve_and_validate_multi_pool_reaction_plan(&cfg.llm, &cfg.topology, None, &catalogs)
                .unwrap();
        let ground = plan.select_role_binding(ModelRole::MatterCoder, false, false, false);

        // Orbit 1 (`spin_idx = 0`): `effort = "none"` -> zero `<think>` ceiling (`None`).
        let orb1 = ground.with_spin_index(0);
        assert_eq!(orb1.reasoning_effort.as_deref(), Some("none"));
        assert_eq!(orb1.effective_max_think_chars(), None);

        // Orbit 2+ repair (`spin_idx = 1`): `effort = "low"` -> auto-armed `1,400`-char ceiling!
        let orb2 = ground.with_spin_index(1);
        assert_eq!(orb2.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(orb2.effective_max_think_chars(), Some(1_400));

        // Explicit custom ceiling (`800`) and explicit disable (`0`) survive spin transitions.
        let mut custom = ground.clone();
        custom.max_think_chars = Some(800);
        assert_eq!(custom.with_spin_index(0).effective_max_think_chars(), None);
        assert_eq!(
            custom.with_spin_index(1).effective_max_think_chars(),
            Some(800)
        );
        custom.max_think_chars = Some(0);
        assert_eq!(custom.with_spin_index(1).effective_max_think_chars(), None);
    }

    #[test]
    fn dory_local_preset_binds_3orbit_closed_loop_hydrogen_spin_schedule_and_fenced_files() {
        use crate::config::HadronConfig;

        // 1. Zero-subtable local OpenAI-compat config (`default_reaction = "dory_local"`):
        let toml_src = r#"
            [llm]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:52625/v1"
            default_model = "dory2-loopdraft:4b"
            locality = "local"
            max_output_tokens = 4096

            [topology]
            default_reaction = "dory_local"
        "#;
        let cfg = HadronConfig::from_toml_str(toml_src).unwrap();
        let catalog = vec![ModelDescriptor {
            id: "dory2-loopdraft:4b".to_string(),
            display_name: None,
            provider: ProviderKind::OpenAiCompat,
            owned_by: Some("flm".to_string()),
        }];
        let plan = resolve_and_validate_reaction_plan(&cfg.llm, &cfg.topology, None, &catalog)
            .expect("dory_local must resolve cleanly against single local NPU catalog");
        assert_eq!(plan.topology.name, "dory_local");
        assert_eq!(
            plan.topology.reachable_tiers(false),
            BTreeSet::from([ElementTier::Hydrogen])
        );

        let ground = plan.select_role_binding(ModelRole::MatterCoder, false, false, false);
        assert_eq!(ground.tier, ElementTier::Hydrogen);
        assert_eq!(ground.locality, EndpointLocality::Local);
        assert_eq!(ground.model_id, "dory2-loopdraft:4b");
        assert_eq!(ground.envelope_format, EnvelopeFormat::FencedFiles);
        assert_eq!(ground.max_think_chars, Some(1_400));
        assert_eq!(ground.spin_schedule_len(), 3);
        assert_eq!(
            ground.effort_schedule,
            vec!["none".to_string(), "low".to_string(), "low".to_string()]
        );
        assert_eq!(plan.effective_coulomb_threshold(&ground), 3);

        // Orbit-1 -> Orbit-2 -> Orbit-3 closed-loop progression (`O1: none -> O2: low -> O3: low`):
        let o1 = ground.with_spin_index(0);
        assert_eq!(o1.reasoning_effort.as_deref(), Some("none"));
        assert_eq!(o1.effective_max_think_chars(), None);

        let o2 = ground.with_spin_index(1);
        assert_eq!(o2.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(o2.effective_max_think_chars(), Some(1_400));

        let o3 = ground.with_spin_index(2);
        assert_eq!(o3.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(o3.effective_max_think_chars(), Some(1_400));

        // 2. Named `[llm.pools.local_npu]` + `[topology.elements.hydrogen]` omitting schedule/envelope
        //    also inherits `dory_local`'s 3-orbit `["none", "low", "low"]` + `FencedFiles` + `1400` cap!
        let pooled_toml = r#"
            [llm.pools.local_npu]
            provider = "openai_compat"
            base_url = "http://127.0.0.1:52625/v1"
            locality = "local"
            max_concurrent = 1

            [topology]
            default_reaction = "pp_chain"

            [topology.elements.hydrogen]
            pool = "local_npu"
            model = "dory2:4b"
        "#;
        let pooled_cfg = HadronConfig::from_toml_str(pooled_toml).unwrap();
        let mut by_pool = BTreeMap::new();
        by_pool.insert(
            Some("local_npu".to_string()),
            vec![ModelDescriptor {
                id: "dory2:4b".to_string(),
                display_name: None,
                provider: ProviderKind::OpenAiCompat,
                owned_by: Some("flm".to_string()),
            }],
        );
        let pooled_plan = resolve_and_validate_multi_pool_reaction_plan(
            &pooled_cfg.llm,
            &pooled_cfg.topology,
            None,
            &by_pool,
        )
        .unwrap();
        assert_eq!(pooled_plan.topology.name, "dory_local");
        let h_bind = pooled_plan.select_role_binding(ModelRole::Healer, false, false, false);
        assert_eq!(h_bind.spin_schedule_len(), 3);
        assert_eq!(h_bind.envelope_format, EnvelopeFormat::FencedFiles);
        assert_eq!(h_bind.max_think_chars, Some(1_400));
    }
}
