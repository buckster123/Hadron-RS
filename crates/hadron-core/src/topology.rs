//! VSM Nucleosynthesis Reaction Topologies, Elemental Mass Tiers & `t = 0` Pre-Flight Ignition (`D18`).
//!
//! Models RF Cavity routing as calibrated nuclear reaction topologies across five provider-agnostic
//! [`ElementTier`]s (`Hydrogen` $Z=1$, `Helium` $Z=2$, `Carbon` $Z=6$, `Neon` $Z=10$, `Argon` $Z=18$),
//! enforcing `Z(Linac) >= Z(Antimatter)` nuclear stability, ordered `/models` candidate matching,
//! and `t = 0` pre-flight ignition validation before `Linac` Orbit 1 executes.

use crate::config::{LlmConfig, ModelRole, ProviderKind};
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

/// Optional explicit model slug bindings per [`ElementTier`] (`[topology.elements]` in `hadron.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ElementsConfig {
    pub hydrogen: Option<String>,
    pub helium: Option<String>,
    pub carbon: Option<String>,
    pub neon: Option<String>,
    pub argon: Option<String>,
}

impl ElementsConfig {
    pub fn explicit_slug(&self, tier: ElementTier) -> Option<&str> {
        let opt = match tier {
            ElementTier::Hydrogen => self.hydrogen.as_deref(),
            ElementTier::Helium => self.helium.as_deref(),
            ElementTier::Carbon => self.carbon.as_deref(),
            ElementTier::Neon => self.neon.as_deref(),
            ElementTier::Argon => self.argon.as_deref(),
        };
        opt.map(str::trim).filter(|s| !s.is_empty())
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

/// `[topology]` section in `hadron.toml` (`D18`).
/// Manual `Default` implementation per `docs/gotchas.md` invariant #2.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TopologyConfig {
    pub default_reaction: String,
    pub allow_coulomb_escalation: bool,
    pub coulomb_barrier_attempts: u32,
    pub verify_ignition_models: bool,
    pub elements: ElementsConfig,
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

impl ReactionTopology {
    pub const BUILTIN_NAMES: [&'static str; 5] = [
        "triple_alpha",
        "oxygen",
        "magnesium",
        "heavy_ion",
        "argon_forge",
    ];

    /// Resolves one of the five calibrated built-in reaction topologies (`D18`).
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

/// Concrete `t = 0` validated reaction execution plan binding every reachable [`ElementTier`]
/// to a verified provider `model_id` (`D18`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedReactionPlan {
    pub topology: ReactionTopology,
    pub tier_models: BTreeMap<ElementTier, String>,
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
        let tier = match role {
            ModelRole::SpecArchitect => self.topology.linac_spec,
            ModelRole::System4Architect => self.topology.system4,
            ModelRole::CoherenceCritic => self.topology.lhc_critic,
            ModelRole::Healer => {
                if coulomb_ignited {
                    self.topology.coulomb_healer
                } else {
                    self.topology.base_healer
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
        };
        (tier, self.model_for_tier(tier))
    }
}

/// Resolves the active [`ReactionTopology`] and validates every reachable [`ElementTier`] against
/// `discovered_models` at `t = 0` before `Linac` Orbit 1 executes (`D18`).
pub fn resolve_and_validate_reaction_plan(
    llm_cfg: &LlmConfig,
    topo_cfg: &TopologyConfig,
    reaction_override: Option<&str>,
    discovered_models: &[ModelDescriptor],
) -> Result<ResolvedReactionPlan> {
    let raw_name = reaction_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(topo_cfg.default_reaction.as_str());
    let norm_name = raw_name.trim().to_ascii_lowercase().replace('-', "_");

    let mut topology = if let Some(custom) = topo_cfg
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
        if custom.enforce_stability {
            t.validate_nuclear_stability()?;
        }
        t
    } else if let Some(builtin) = ReactionTopology::builtin(&norm_name) {
        builtin.validate_nuclear_stability()?;
        builtin
    } else {
        return Err(HadronError::Config(format!(
            "unknown reaction preset '{}'; built-in presets: {}",
            raw_name,
            ReactionTopology::BUILTIN_NAMES.join(", ")
        )));
    };

    // Opt-in Coulomb escalation on `triple_alpha` when `allow_coulomb_escalation = true`
    if topology.name == "triple_alpha"
        && topo_cfg.allow_coulomb_escalation
        && topology.coulomb_healer == ElementTier::Helium
    {
        topology.coulomb_healer = ElementTier::Carbon;
    }

    let is_mock_discovery = discovered_models.is_empty()
        || discovered_models
            .iter()
            .all(|m| m.owned_by.as_deref() == Some("hadron-mock"));
    let enforce_live_catalog = topo_cfg.verify_ignition_models && !is_mock_discovery;

    let reachable = topology.reachable_tiers(llm_cfg.allow_tier_downshift);
    let is_pure_triple_alpha =
        topology.name == "triple_alpha" && !topo_cfg.allow_coulomb_escalation;

    let mut tier_models = BTreeMap::new();
    for tier in reachable {
        let slug = resolve_single_tier_slug(
            tier,
            is_pure_triple_alpha,
            llm_cfg,
            topo_cfg,
            discovered_models,
            enforce_live_catalog,
        )?;
        tier_models.insert(tier, slug);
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
        if enforce_live_catalog && !catalog_contains_model(discovered_models, deep) {
            return Err(missing_model_err("deep_override", deep, discovered_models));
        }
        topology.linac_spec = ElementTier::Carbon;
        topology.system4 = ElementTier::Carbon;
        topology.lhc_critic = ElementTier::Carbon;
        topology.coulomb_healer = ElementTier::Carbon;
        tier_models.insert(ElementTier::Carbon, deep.to_string());
    }

    Ok(ResolvedReactionPlan {
        topology,
        tier_models,
        allow_tier_downshift: llm_cfg.allow_tier_downshift,
        coulomb_barrier_attempts: topo_cfg.coulomb_barrier_attempts.max(1),
    })
}

fn resolve_single_tier_slug(
    tier: ElementTier,
    is_pure_triple_alpha: bool,
    llm_cfg: &LlmConfig,
    topo_cfg: &TopologyConfig,
    discovered_models: &[ModelDescriptor],
    enforce_live_catalog: bool,
) -> Result<String> {
    // 1. Explicit `[topology.elements]` override always takes top priority.
    if let Some(explicit) = topo_cfg.elements.explicit_slug(tier) {
        if enforce_live_catalog && !catalog_contains_model(discovered_models, explicit) {
            return Err(missing_model_err(
                tier.as_str(),
                explicit,
                discovered_models,
            ));
        }
        return Ok(explicit.to_string());
    }

    // 2. Legacy `LlmConfig` compatibility mappings (`fast_override` -> Hydrogen, `deep_override` -> Carbon,
    //    `default_model` -> Helium).
    match tier {
        ElementTier::Hydrogen => {
            if let Some(fast) = llm_cfg
                .fast_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if enforce_live_catalog && !catalog_contains_model(discovered_models, fast) {
                    return Err(missing_model_err("hydrogen", fast, discovered_models));
                }
                return Ok(fast.to_string());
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
                    return Err(missing_model_err("carbon", deep, discovered_models));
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
                    return Err(missing_model_err("helium", def, discovered_models));
                }
                return Ok(def.to_string());
            }
        }
        ElementTier::Neon | ElementTier::Argon => {}
    }

    // 3. Ordered candidate discovery on `ProviderKind::Gemini`.
    if llm_cfg.provider == ProviderKind::Gemini {
        let candidates = tier.gemini_candidates();
        if enforce_live_catalog {
            for &cand in candidates {
                if let Some(found) = find_catalog_id(discovered_models, cand) {
                    return Ok(found);
                }
            }
            return Err(HadronError::Config(format!(
                "pre-flight ignition failed for element tier '{}' (Z={}): none of candidate slugs {:?} were found in live Gemini /models ({} models discovered). Run `hadron models` and set `[topology.elements].{} = \"<model_id>\"` in hadron.toml.",
                tier.as_str(),
                tier.atomic_number(),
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
        return Ok(if def.is_empty() {
            tier.as_str().to_string()
        } else {
            def.to_string()
        });
    }

    Err(HadronError::Config(format!(
        "pre-flight ignition failed: reaction requires element tier '{}' (Z={}), which has no slug configured for provider '{}'. Run `hadron models` and bind `[topology.elements].{} = \"<model_id>\"` in hadron.toml.",
        tier.as_str(),
        tier.atomic_number(),
        llm_cfg.provider.as_str(),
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
    discovered: &[ModelDescriptor],
) -> HadronError {
    let sample: Vec<&str> = discovered.iter().take(8).map(|m| m.id.as_str()).collect();
    HadronError::Config(format!(
        "pre-flight ignition failed: configured '{}' model '{}' was not found in live /models endpoint ({} models discovered; sample: {:?}). Run `hadron models` to inspect valid IDs.",
        tier_label,
        requested,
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
}
