use crate::config::{ModelRole, ProviderKind};
use crate::distill::EnvelopeFormat;
use crate::error::Result;
use crate::model::{
    AstAuditReport, BetrayalFinding, BunchPlan, CollimatorReport, DetectorReport, FileMutation,
    HadronEvent, HeadFileBaseline, LanguageKind, MorphogenState, Polarity, RepoSkeleton, RingKind,
    StructuredDiagnostic,
};
use crate::vsm::{AmendmentPetition, System4ArbitrationResponse, System4Verdict};
use crate::wavefront::{CrateTargetKind, WorkspaceDag, WorkspacePackageMeta};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// MemoryPort (CerebroCortex-RS companion boundary — D4 & D24)
// ---------------------------------------------------------------------------

/// Unified `Visibility::Shared` executive & cerebellar trajectory identity (`D24`).
/// Never owns `Visibility::Private` beam memories (`D3`).
pub const HADRON_CORTEX_AGENT_ID: &str = "hadron:cortex";

/// Mandatory `Visibility::Shared` Dream consolidator identity (`D24`).
/// Ensures `dream_run` never runs under `VisibilityScope::global()` (`agent_id: None`),
/// keeping `Private` `hadron:matter:*` / `hadron:antimatter:*` drafts out of JEPA training & REM.
pub const HADRON_DREAM_AGENT_ID: &str = "hadron:dream";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CerebroMemoryType {
    Episodic,
    #[default]
    Semantic,
    Procedural,
    Affective,
    Prospective,
    Schematic,
}

impl CerebroMemoryType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Episodic => "episodic",
            Self::Semantic => "semantic",
            Self::Procedural => "procedural",
            Self::Affective => "affective",
            Self::Prospective => "prospective",
            Self::Schematic => "schematic",
        }
    }
}

/// Fail-closed memory visibility mapping onto CerebroCortex-RS SQLite scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MemoryScope {
    /// Visible across all beams (`visibility = "shared"`).
    Shared { role_agent_id: String },
    /// Strictly isolated to a single beam (`visibility = "private"`, `agent_id = "hadron:{matter|antimatter}:{bunch_id}"`).
    BeamIsolated { bunch_id: Uuid, polarity: Polarity },
}

impl MemoryScope {
    pub fn shared_cortex() -> Self {
        Self::Shared {
            role_agent_id: HADRON_CORTEX_AGENT_ID.to_string(),
        }
    }

    pub fn wire_agent_and_visibility(&self) -> (String, &'static str) {
        match self {
            Self::Shared { role_agent_id } => (role_agent_id.clone(), "shared"),
            Self::BeamIsolated { bunch_id, polarity } => (
                format!("hadron:{}:{bunch_id}", polarity.as_str()),
                "private",
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RememberRequest {
    pub content: String,
    pub memory_type: CerebroMemoryType,
    pub salience: Option<f32>,
    pub tags: Vec<String>,
    pub scope: MemoryScope,
    pub link_to_ids: Vec<String>,
}

/// Store-time cognitive telemetry returned by `CerebroCortex-RS` `remember` (`D24`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RememberOutcome {
    pub id: String,
    #[serde(default)]
    pub layer: String,
    #[serde(default)]
    pub salience: f32,
    #[serde(default)]
    pub jepa_prediction_error: Option<f32>,
    #[serde(default)]
    pub jepa_surprise_z: Option<f32>,
    #[serde(default)]
    pub btsp_plateau: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallQuery {
    pub query: String,
    pub scope: MemoryScope,
    pub shared_only: bool,
    pub memory_types: Option<Vec<CerebroMemoryType>>,
    pub tags_filter: Vec<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecalledMemory {
    pub id: String,
    pub content: String,
    pub memory_type: CerebroMemoryType,
    pub score: f32,
    pub tags: Vec<String>,
    pub is_skill_champion: bool,
    #[serde(default)]
    pub btsp_plateau: bool,
    #[serde(default)]
    pub rpe_alert: bool,
    #[serde(default)]
    pub last_rpe: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreSkillRequest {
    pub content: String,
    pub tags: Vec<String>,
    pub derived_from: Vec<String>,
}

/// Query payload for two-stage `ProceduralEngine::find_relevant_procedures` (`D24`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProcedureQuery {
    pub query: String,
    pub tags: Vec<String>,
    pub concepts: Vec<String>,
    pub target_language: Option<LanguageKind>,
    pub limit: usize,
}

/// Request payload for `SchemaEngine::create_schema` (`D24`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateSchemaRequest {
    pub content: String,
    pub tags: Vec<String>,
    pub source_ids: Vec<String>,
    pub salience: Option<f32>,
}

/// Query payload for `SchemaEngine::find_matching_schemas` (`D24`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SchemaQuery {
    pub tags: Vec<String>,
    pub concepts: Vec<String>,
    pub target_language: Option<LanguageKind>,
    pub limit: usize,
}

/// Structured Cortical Layer-5 dual-projection `cognitive_bootstrap` payload (`D24`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapPayload {
    pub assembled_block: String,
    /// `IT` World-Model stream (`## Skills`, `## Relevant memories`, `## Where you left off`).
    pub it_context_block: String,
    /// `PT` Pyramidal-Tract Effector stream (`## Critical alerts (BTSP / RPE)`, `## Open intentions`, `## Relevant procedures`).
    pub pt_directives_block: String,
    pub pt_ids: Vec<String>,
    pub it_ids: Vec<String>,
    pub pt_tokens: usize,
    pub it_tokens: usize,
    pub apical_active: bool,
}

impl BootstrapPayload {
    /// Parses a `CerebroCortex-RS` `cognitive_bootstrap` JSON response into `IT` and `PT` streams.
    pub fn from_wire_json(val: &serde_json::Value) -> Self {
        let assembled_block = val["assembled_block"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| {
                if let Some(s) = val.as_str() {
                    s.to_string()
                } else {
                    val.to_string()
                }
            });
        let (it_context_block, pt_directives_block) =
            split_bootstrap_assembled_sections(&assembled_block);

        let l5 = &val["l5_routing"];
        let pt_ids = l5["pt_directives"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let it_ids = l5["it_context"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let pt_tokens = l5["pt_tokens"]
            .as_u64()
            .map(|n| n as usize)
            .unwrap_or_else(|| pt_directives_block.len().div_ceil(4));
        let it_tokens = l5["it_tokens"]
            .as_u64()
            .map(|n| n as usize)
            .unwrap_or_else(|| it_context_block.len().div_ceil(4));
        let apical_active = l5["apical_active"].as_bool().unwrap_or(false);

        Self {
            assembled_block,
            it_context_block,
            pt_directives_block,
            pt_ids,
            it_ids,
            pt_tokens,
            it_tokens,
            apical_active,
        }
    }

    /// Returns `pt_directives_block` with any bullet line carrying a *foreign* concrete
    /// `[lang:<other>]` / `lang:<other>` marker stripped (`D24` Polyglot `PT` Firewall).
    pub fn pt_directives_for_language(&self, target_lang: LanguageKind) -> String {
        filter_markdown_sections_for_language(&self.pt_directives_block, target_lang)
    }
}

/// Splits `CerebroCortex-RS` `assembled_block` markdown sections (`## <Heading>`) into
/// `(it_context_block, pt_directives_block)`.
pub fn split_bootstrap_assembled_sections(assembled_block: &str) -> (String, String) {
    let mut it_sections: Vec<String> = Vec::new();
    let mut pt_sections: Vec<String> = Vec::new();

    let mut cur_heading: Option<String> = None;
    let mut cur_lines: Vec<&str> = Vec::new();

    let flush = |heading: Option<String>,
                 lines: &mut Vec<&str>,
                 it_out: &mut Vec<String>,
                 pt_out: &mut Vec<String>| {
        let Some(h) = heading else {
            lines.clear();
            return;
        };
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        if lines.is_empty() {
            return;
        }
        let section = format!("{h}\n{}", lines.join("\n"));
        let h_lc = h.to_ascii_lowercase();
        if h_lc.starts_with("## open intentions")
            || h_lc.starts_with("## critical alerts")
            || h_lc.starts_with("## relevant procedures")
        {
            pt_out.push(section);
        } else {
            it_out.push(section);
        }
        lines.clear();
    };

    for line in assembled_block.lines() {
        if line.starts_with("## ") {
            let prev = cur_heading.take();
            flush(prev, &mut cur_lines, &mut it_sections, &mut pt_sections);
            cur_heading = Some(line.trim_end().to_string());
        } else if cur_heading.is_some() {
            if cur_lines.is_empty() && line.trim().is_empty() {
                continue;
            }
            cur_lines.push(line);
        }
    }
    flush(
        cur_heading,
        &mut cur_lines,
        &mut it_sections,
        &mut pt_sections,
    );

    (it_sections.join("\n\n"), pt_sections.join("\n\n"))
}

const KNOWN_CONCRETE_LANG_SLUGS: &[&str] = &["rust", "typescript", "python", "go"];

/// Canonical lookup-side tag normalization mirroring `CerebroCortex-RS` `ProceduralEngine::norm_tag`.
pub fn norm_cerebro_tag(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace(['_', ' '], "-")
}

/// Evaluates whether a memory's `tags` and `content` pass the `D24` Polyglot Firewall for `target_lang`.
/// Returns `(allowed, exact_target_lang_match)`.
pub fn item_matches_language_firewall(
    tags: &[String],
    content: &str,
    target_lang: Option<LanguageKind>,
) -> (bool, bool) {
    let Some(target) = target_lang else {
        return (true, false);
    };
    let target_slug = target.as_str();
    let content_lc = content.to_ascii_lowercase();

    let mut concrete_found: Vec<&'static str> = Vec::new();
    for &slug in KNOWN_CONCRETE_LANG_SLUGS {
        let want_tag = format!("lang:{slug}");
        let want_bracket = format!("[lang:{slug}]");
        let has_tag = tags.iter().any(|t| norm_cerebro_tag(t) == want_tag);
        let has_inline = content_lc.contains(&want_bracket);
        if (has_tag || has_inline) && !concrete_found.contains(&slug) {
            concrete_found.push(slug);
        }
    }

    if concrete_found.is_empty() {
        return (true, false);
    }
    if concrete_found.contains(&target_slug) {
        (true, true)
    } else {
        (false, false)
    }
}

fn filter_markdown_sections_for_language(markdown: &str, target_lang: LanguageKind) -> String {
    if markdown.trim().is_empty() {
        return String::new();
    }
    let mut kept_sections: Vec<String> = Vec::new();
    let mut cur_heading: Option<&str> = None;
    let mut cur_bullets: Vec<&str> = Vec::new();

    let flush = |heading: Option<&str>, bullets: &mut Vec<&str>, out: &mut Vec<String>| {
        if let Some(h) = heading
            && !bullets.is_empty()
        {
            out.push(format!("{h}\n{}", bullets.join("\n")));
        }
        bullets.clear();
    };

    for line in markdown.lines() {
        if line.starts_with("## ") {
            let prev = cur_heading.take();
            flush(prev, &mut cur_bullets, &mut kept_sections);
            cur_heading = Some(line.trim_end());
        } else if cur_heading.is_some() {
            if line.trim().is_empty() {
                continue;
            }
            let (allowed, _) = item_matches_language_firewall(&[], line, Some(target_lang));
            if allowed {
                cur_bullets.push(line);
            }
        }
    }
    flush(cur_heading, &mut cur_bullets, &mut kept_sections);
    kept_sections.join("\n\n")
}

/// Filters out foreign-language `PT` procedures (`lang:<other>` where `other != target_lang && other != "polyglot"`),
/// boosts exact `lang:<target_lang>` matches (`+0.10`), demotes `rpe_alert` (`-0.12`), and truncates to `limit` (`D24`).
pub fn filter_and_rank_procedures_for_language(
    items: Vec<RecalledMemory>,
    target_lang: Option<LanguageKind>,
    limit: usize,
) -> Vec<RecalledMemory> {
    let cap = limit.max(1);
    let mut scored: Vec<(usize, RecalledMemory)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(idx, mut m)| {
            let (allowed, exact_lang) =
                item_matches_language_firewall(&m.tags, &m.content, target_lang);
            if !allowed {
                return None;
            }
            if exact_lang {
                m.score += 0.10;
            }
            if m.rpe_alert {
                m.score -= 0.12;
            }
            Some((idx, m))
        })
        .collect();
    scored.sort_by(|a, b| b.1.score.total_cmp(&a.1.score).then_with(|| a.0.cmp(&b.0)));
    scored.into_iter().take(cap).map(|(_, m)| m).collect()
}

/// Filters `IT` architectural schemas for `target_lang`, allowing exact `lang:<target_lang>`,
/// `lang:polyglot`, and untagged schemas while excluding foreign-only `lang:<other>` schemas (`D24`).
pub fn filter_schemas_for_language(
    items: Vec<RecalledMemory>,
    target_lang: Option<LanguageKind>,
    limit: usize,
) -> Vec<RecalledMemory> {
    let cap = limit.max(1);
    let mut scored: Vec<(usize, RecalledMemory)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(idx, mut m)| {
            let (allowed, exact_lang) =
                item_matches_language_firewall(&m.tags, &m.content, target_lang);
            if !allowed {
                return None;
            }
            let is_poly = m
                .tags
                .iter()
                .any(|t| norm_cerebro_tag(t) == "lang:polyglot");
            if exact_lang || is_poly {
                m.score += 0.08;
            }
            Some((idx, m))
        })
        .collect();
    scored.sort_by(|a, b| b.1.score.total_cmp(&a.1.score).then_with(|| a.0.cmp(&b.0)));
    scored.into_iter().take(cap).map(|(_, m)| m).collect()
}

/// Summary of one `jepa_models` row exposed by `CerebroCortex-RS` `cortex_stats` / `GET /stats` (`D24`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JepaModelSummary {
    pub model_key: String,
    pub step_count: u64,
    pub ema_loss: f32,
    pub ema_surprise: f32,
    pub var_surprise: f32,
}

/// Snapshot of `CerebroCortex-RS` cognitive, Micro-JEPA, Layer-5, and `D17` flag-complex topology counters (`D24`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CortexStatsSnapshot {
    pub total_memories: u64,
    pub total_links: u64,
    pub procedure_outcomes: u64,
    pub jepa_models: Vec<JepaModelSummary>,
    pub maturity_gamma: f32,
    pub btsp_memories: u64,
    pub rpe_alerts: u64,
    pub nascent_spines: u64,
    pub mature_rem_spines: u64,
    #[serde(default)]
    pub topology_simplices: Vec<u64>,
    #[serde(default)]
    pub topology_3_cycles: u64,
    #[serde(default)]
    pub topology_unconed_cavities: u64,
    #[serde(default)]
    pub topology_euler_char: i64,
}

/// Exact mirror of `CerebroCortex-RS` `jepa::maturity_gamma(step_count, ema_loss, eff_batch_size)` (`[0.0, 0.85]`)
/// used when MCP `cortex_stats` returns raw `jepa_models` rows without HTTP `/stats`'s computed `maturity_gamma`.
pub fn estimate_jepa_maturity_gamma(step_count: u64, ema_loss: f32, eff_batch_size: usize) -> f32 {
    if step_count == 0 {
        return 0.0;
    }
    let step_term = 1.0 - (-(step_count as f32) / 250.0).exp();
    let denom = (eff_batch_size.max(8) as f32).ln().max(1.0);
    let loss_clean = if ema_loss.is_finite() {
        ema_loss.max(0.0)
    } else {
        denom
    };
    let loss_term = (1.0 - loss_clean / denom).clamp(0.2, 1.0);
    (0.85 * step_term * loss_term).clamp(0.0, 0.85)
}

impl CortexStatsSnapshot {
    pub fn from_wire_json(val: &serde_json::Value) -> Self {
        let total_memories = val["total_memories"].as_u64().unwrap_or(0);
        let total_links = val["total_links"].as_u64().unwrap_or(0);
        let jepa = &val["jepa"];
        let procedure_outcomes = jepa["procedure_outcomes"].as_u64().unwrap_or(0);
        let jepa_models: Vec<JepaModelSummary> = jepa["models"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|m| JepaModelSummary {
                        model_key: m["model_key"].as_str().unwrap_or_default().to_string(),
                        step_count: m["step_count"].as_u64().unwrap_or(0),
                        ema_loss: m["ema_loss"].as_f64().unwrap_or(0.0) as f32,
                        ema_surprise: m["ema_surprise"].as_f64().unwrap_or(0.0) as f32,
                        var_surprise: m["var_surprise"].as_f64().unwrap_or(0.0) as f32,
                    })
                    .collect()
            })
            .unwrap_or_default();

        let maturity_gamma = jepa["maturity_gamma"]
            .as_f64()
            .map(|g| g as f32)
            .unwrap_or_else(|| {
                jepa_models
                    .iter()
                    .find(|m| m.model_key == "associative_v1")
                    .map(|m| estimate_jepa_maturity_gamma(m.step_count, m.ema_loss, 64))
                    .unwrap_or(0.0)
            });

        let l5 = &val["l5"];
        let topo = &val["topology"];
        let topology_simplices = topo["simplex_counts"]
            .as_array()
            .map(|arr| arr.iter().filter_map(|v| v.as_u64()).collect())
            .unwrap_or_default();
        Self {
            total_memories,
            total_links,
            procedure_outcomes,
            jepa_models,
            maturity_gamma,
            btsp_memories: l5["btsp_memories"].as_u64().unwrap_or(0),
            rpe_alerts: l5["rpe_alerts"].as_u64().unwrap_or(0),
            nascent_spines: l5["nascent_spines"].as_u64().unwrap_or(0),
            mature_rem_spines: l5["mature_rem_spines"].as_u64().unwrap_or(0),
            topology_simplices,
            topology_3_cycles: topo["directed_3_cycles"].as_u64().unwrap_or(0),
            topology_unconed_cavities: topo["unconed_cavities"].as_u64().unwrap_or(0),
            topology_euler_char: topo["euler_char"].as_i64().unwrap_or(0),
        }
    }

    pub fn associative_steps(&self) -> u64 {
        self.jepa_models
            .iter()
            .find(|m| m.model_key == "associative_v1")
            .map_or(0, |m| m.step_count)
    }

    pub fn cerebellum_steps(&self) -> u64 {
        self.jepa_models
            .iter()
            .find(|m| m.model_key == "cerebellum_v1")
            .map_or(0, |m| m.step_count)
    }

    pub fn associative_ema_loss(&self) -> Option<f32> {
        self.jepa_models
            .iter()
            .find(|m| m.model_key == "associative_v1")
            .map(|m| m.ema_loss)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DreamReport {
    pub summary: String,
    pub consolidated_count: usize,
    #[serde(default)]
    pub jepa_steps: u64,
    #[serde(default)]
    pub jepa_pairs_trained: usize,
    #[serde(default)]
    pub jepa_loss: Option<f32>,
    #[serde(default)]
    pub cerebellum_steps: u64,
}

impl DreamReport {
    pub fn from_wire_json(val: &serde_json::Value) -> Self {
        let mut consolidated_count = val["consolidated"]
            .as_u64()
            .or_else(|| val["schemas_created"].as_u64())
            .unwrap_or(0) as usize;
        let mut jepa_steps = 0u64;
        let mut jepa_pairs_trained = 0usize;
        let mut jepa_loss = None;
        let mut cerebellum_steps = 0u64;

        if let Some(phases) = val["phases"].as_array() {
            for p in phases {
                let phase_name = p["phase"].as_str().unwrap_or("");
                let created = p["memories_created"].as_u64().unwrap_or(0) as usize;
                let updated = p["memories_updated"].as_u64().unwrap_or(0) as usize;
                let links = p["links_created"].as_u64().unwrap_or(0) as usize;
                consolidated_count = consolidated_count
                    .saturating_add(created)
                    .saturating_add(updated)
                    .saturating_add(links);
                match phase_name {
                    "sws_replay" => {
                        jepa_steps = p["jepa_steps"].as_u64().unwrap_or(0);
                        jepa_pairs_trained = p["jepa_pairs_trained"].as_u64().unwrap_or(0) as usize;
                        jepa_loss = p["jepa_loss"].as_f64().map(|x| x as f32);
                    }
                    "skill_competition" => {
                        cerebellum_steps = p["jepa_steps"].as_u64().unwrap_or(0);
                    }
                    _ => {}
                }
            }
        }

        Self {
            summary: val.to_string(),
            consolidated_count,
            jepa_steps,
            jepa_pairs_trained,
            jepa_loss,
            cerebellum_steps,
        }
    }
}

#[async_trait]
pub trait MemoryPort: Send + Sync {
    async fn bootstrap_session(&self, query: &str, agent_id: &str) -> Result<String>;
    async fn remember(&self, req: RememberRequest) -> Result<String>;
    async fn recall(&self, query: RecallQuery) -> Result<Vec<RecalledMemory>>;
    async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String>;
    async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()>;
    async fn ingest_reference_file(&self, path: &Path, tags: Vec<String>) -> Result<usize>;
    async fn trigger_dream(&self, agent_id: Option<&str>) -> Result<DreamReport>;

    /// Cortical Layer-5 dual-projection `cognitive_bootstrap` (`IT` World Context vs. `PT` Directives, `D24`).
    async fn bootstrap_l5(&self, query: &str, agent_id: &str) -> Result<BootstrapPayload> {
        let block = self.bootstrap_session(query, agent_id).await?;
        let (it_context_block, pt_directives_block) = split_bootstrap_assembled_sections(&block);
        Ok(BootstrapPayload {
            it_tokens: it_context_block.len().div_ceil(4),
            pt_tokens: pt_directives_block.len().div_ceil(4),
            assembled_block: block,
            it_context_block,
            pt_directives_block,
            pt_ids: Vec::new(),
            it_ids: Vec::new(),
            apical_active: false,
        })
    }

    /// `remember` returning store-time Micro-JEPA surprise and Layer-5 BTSP telemetry (`D24`).
    async fn remember_with_outcome(&self, req: RememberRequest) -> Result<RememberOutcome> {
        let salience = req.salience.unwrap_or(0.5);
        let id = self.remember(req).await?;
        Ok(RememberOutcome {
            id,
            layer: "working".to_string(),
            salience,
            jepa_prediction_error: None,
            jepa_surprise_z: None,
            btsp_plateau: false,
        })
    }

    /// Creates a typed associative graph edge (`causal`, `temporal`, `supports`, `derived_from`, `contextual`, `semantic`, `D24`).
    async fn associate_memories(
        &self,
        _source_id: &str,
        _target_id: &str,
        _link_type: &str,
        _weight: f32,
        _agent_id: &str,
    ) -> Result<()> {
        Ok(())
    }

    /// Starts a sequential `Episode` under `agent_id` (`"hadron:cortex"`, `D24`).
    async fn episode_start(&self, _title: &str, _agent_id: &str) -> Result<String> {
        Ok(format!("ep_{}", Uuid::new_v4().simple()))
    }

    /// Appends a `D3`-clean `Shared` memory step to `episode_id` so Dream Phase 1 harvests
    /// consecutive `TemporalNext` transitions for `associative_v1` (`D24`).
    async fn episode_add_step(
        &self,
        _episode_id: &str,
        _description: &str,
        _memory_id: Option<&str>,
        _agent_id: &str,
    ) -> Result<u32> {
        Ok(0)
    }

    /// Closes an active `Episode` with an optional summary (`D24`).
    async fn episode_end(
        &self,
        _episode_id: &str,
        _summary: Option<&str>,
        _agent_id: &str,
    ) -> Result<()> {
        Ok(())
    }

    /// Two-stage `ProceduralEngine::find_relevant_procedures` (`cerebellum_v1` + Wilson LB − `l5_rpe_alert`)
    /// guarded by the `D24` Polyglot `PT` Firewall.
    async fn find_relevant_procedures(&self, query: ProcedureQuery) -> Result<Vec<RecalledMemory>> {
        let items = self
            .recall(RecallQuery {
                query: if query.query.trim().is_empty() {
                    query.tags.join(" ")
                } else {
                    query.query
                },
                scope: MemoryScope::shared_cortex(),
                shared_only: true,
                memory_types: Some(vec![CerebroMemoryType::Procedural]),
                tags_filter: Vec::new(),
                limit: query.limit.max(1).saturating_mul(3),
            })
            .await?;
        Ok(filter_and_rank_procedures_for_language(
            items,
            query.target_language,
            query.limit.max(1),
        ))
    }

    /// Stores a distilled `Schematic` architectural principle via `SchemaEngine::create_schema` (`D24`).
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
            salience: req.salience.or(Some(0.75)),
            tags,
            scope: MemoryScope::shared_cortex(),
            link_to_ids: req.source_ids,
        })
        .await
    }

    /// Queries matching `IT` `Schematic` memories via `SchemaEngine::find_matching_schemas` (`D24`).
    async fn find_matching_schemas(&self, query: SchemaQuery) -> Result<Vec<RecalledMemory>> {
        let qtext = query
            .tags
            .iter()
            .chain(query.concepts.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let items = self
            .recall(RecallQuery {
                query: qtext,
                scope: MemoryScope::shared_cortex(),
                shared_only: true,
                memory_types: Some(vec![CerebroMemoryType::Schematic]),
                tags_filter: Vec::new(),
                limit: query.limit.max(1).saturating_mul(3),
            })
            .await?;
        Ok(filter_schemas_for_language(
            items,
            query.target_language,
            query.limit.max(1),
        ))
    }

    /// Exact SQL `AND` tag intersection lookup (`D24`).
    async fn find_by_tags(
        &self,
        tags: &[String],
        scope: MemoryScope,
        limit: usize,
    ) -> Result<Vec<RecalledMemory>> {
        self.recall(RecallQuery {
            query: tags.join(" "),
            scope,
            shared_only: false,
            memory_types: None,
            tags_filter: tags.to_vec(),
            limit: limit.max(1),
        })
        .await
    }

    /// Fetches live Micro-JEPA (`associative_v1`, `cerebellum_v1`) & Layer-5 (`btsp_memories`, `rpe_alerts`) stats (`D24`).
    async fn cortex_stats(&self) -> Result<CortexStatsSnapshot> {
        Ok(CortexStatsSnapshot::default())
    }

    /// Runs `DreamEngine` consolidation under a mandatory non-global `agent_id` (defaulting to `"hadron:dream"`)
    /// with an explicit LLM budget (`max_llm_calls = 0` runs fast `$0` pure-Rust Micro-JEPA + Wilson consolidation, `D24`).
    async fn trigger_dream_with_budget(
        &self,
        agent_id: Option<&str>,
        _max_llm_calls: usize,
    ) -> Result<DreamReport> {
        let safe_agent = agent_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(HADRON_DREAM_AGENT_ID);
        self.trigger_dream(Some(safe_agent)).await
    }
}

// ---------------------------------------------------------------------------
// SandboxPort (Git Worktrees, Collimator, S3* AST Auditor, Landlock Runner)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LandlockStatus {
    Enforced { abi_version: i32 },
    DisabledByConfig,
    Unsupported { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BunchWorktrees {
    pub bunch_id: Uuid,
    pub matter_dir: PathBuf,
    pub antimatter_dir: PathBuf,
    pub collider_dir: PathBuf,
    pub shared_target_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageDoctorRow {
    pub language: LanguageKind,
    pub ast_status: String,
    pub ast_ready: bool,
    pub runtime_status: String,
    pub runtime_ready: bool,
}

/// Package & brownfield baseline scope passed into `SandboxPort` verification calls (`D16` / `D23`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SandboxPackageScope {
    pub target_package: Option<String>,
    pub crate_rel_dir: PathBuf,
    #[serde(default)]
    pub language: LanguageKind,
    #[serde(default)]
    pub target_kind: CrateTargetKind,
    pub is_brownfield: bool,
    pub is_multi_crate_workspace: bool,
    pub head_files: BTreeMap<PathBuf, HeadFileBaseline>,
}

impl SandboxPackageScope {
    pub fn from_skeleton(skel: &RepoSkeleton) -> Self {
        Self {
            target_package: (!skel.target_package.is_empty()).then(|| skel.target_package.clone()),
            crate_rel_dir: skel.crate_rel_dir.clone(),
            language: skel.language,
            target_kind: skel.target_kind.clone(),
            is_brownfield: skel.is_brownfield,
            is_multi_crate_workspace: skel.is_multi_crate_workspace,
            head_files: skel.head_files.clone(),
        }
    }
}

#[async_trait]
pub trait SandboxPort: Send + Sync {
    fn landlock_status(&self) -> LandlockStatus;

    async fn prepare_bunch_worktrees(
        &self,
        source_repo: &Path,
        run_id: Uuid,
        bunch_id: Uuid,
    ) -> Result<BunchWorktrees>;

    /// Applies file replacements and optional child-file deletions strictly restricted to `owned_paths`.
    async fn apply_owned_mutations(
        &self,
        worktree_dir: &Path,
        owned_paths: &[PathBuf],
        mutations: &[FileMutation],
        deletions: &[PathBuf],
    ) -> Result<()>;

    /// Copies neutral contract files into both `matter` and `antimatter` worktrees.
    async fn seed_contract_files(
        &self,
        worktrees: &BunchWorktrees,
        contract_files: &[FileMutation],
    ) -> Result<()>;

    /// Merges `matter` (`src/`) and `antimatter` (`tests/`) into `collider_dir` for SPS/LHC collisions.
    async fn sync_collider_worktree(
        &self,
        worktrees: &BunchWorktrees,
        matter_paths: &[PathBuf],
        antimatter_paths: &[PathBuf],
    ) -> Result<()>;

    async fn run_collimator(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
    ) -> Result<CollimatorReport>;

    async fn run_detector(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        ring: RingKind,
    ) -> Result<DetectorReport>;

    fn audit_paths(
        &self,
        worktree_dir: &Path,
        paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
    ) -> Result<AstAuditReport>;

    /// Extracts `pub` / `pub(super)` / `pub(crate)` item signature stubs from Rust source files
    /// for Stage-2 Inter-Particle Fission `SubContract` freezing (`D14`).
    fn extract_subcontract_signatures(
        &self,
        source_files: &BTreeMap<PathBuf, String>,
    ) -> Result<BTreeMap<PathBuf, String>> {
        Ok(source_files
            .iter()
            .map(|(p, src)| {
                let sigs = src
                    .lines()
                    .filter(|l| l.trim_start().starts_with("pub"))
                    .collect::<Vec<_>>()
                    .join("\n");
                (p.clone(), sigs)
            })
            .collect())
    }

    /// Materializes an isolated per-orbit scratch worktree at `overlay_dir` hydrated from
    /// `base_worktree` + `lkg_files` (`rel_path -> bytes`), wiping `managed_roots` before
    /// writing `lkg_files` so uncommitted sibling drafts never poison `cargo check` (`D14`).
    async fn prepare_lkg_overlay(
        &self,
        base_worktree: &Path,
        overlay_dir: &Path,
        managed_roots: &[&str],
        lkg_files: &BTreeMap<PathBuf, Vec<u8>>,
    ) -> Result<()> {
        materialize_lkg_overlay_default(base_worktree, overlay_dir, managed_roots, lkg_files)
    }

    /// Deterministic zero-token `RFQ` workspace & brownfield indexer (`< 100 ms`, `D16`).
    async fn index_workspace(
        &self,
        workspace_path: &Path,
        _task: &str,
        target_package: Option<&str>,
        focus_paths: &[PathBuf],
    ) -> Result<RepoSkeleton> {
        Ok(RepoSkeleton {
            workspace_root: workspace_path.to_path_buf(),
            target_package: target_package.unwrap_or_default().to_string(),
            crate_rel_dir: PathBuf::new(),
            language: LanguageKind::Rust,
            target_kind: CrateTargetKind::default(),
            is_brownfield: false,
            is_multi_crate_workspace: false,
            entry_rel_path: PathBuf::from("src/lib.rs"),
            manifest_rel_path: PathBuf::from("Cargo.toml"),
            head_files: BTreeMap::new(),
            focus_files: focus_paths.to_vec(),
            rendered_summary: String::new(),
        })
    }

    /// Deterministic Cargo workspace member DAG discovery (`cargo metadata --no-deps`, `D19`).
    async fn index_workspace_dag(&self, workspace_path: &Path) -> Result<WorkspaceDag> {
        Ok(WorkspaceDag {
            workspace_root: workspace_path.to_path_buf(),
            packages: Vec::new(),
        })
    }

    /// Pre-Linac brownfield baseline sanity check (`cargo check -p <target_package> --tests`, `D16`).
    async fn verify_baseline_package(
        &self,
        _worktree_dir: &Path,
        _shared_target_dir: &Path,
        _scope: &SandboxPackageScope,
    ) -> Result<()> {
        Ok(())
    }

    async fn run_collimator_scoped(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        polarity: Polarity,
        baseline_assertions: usize,
        _scope: &SandboxPackageScope,
    ) -> Result<CollimatorReport> {
        self.run_collimator(
            worktree_dir,
            shared_target_dir,
            audited_paths,
            polarity,
            baseline_assertions,
        )
        .await
    }

    async fn run_detector_scoped(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        ring: RingKind,
        _scope: &SandboxPackageScope,
    ) -> Result<DetectorReport> {
        self.run_detector(worktree_dir, shared_target_dir, ring)
            .await
    }

    /// Final `LHC` workspace-wide compilation gate (`cargo check --workspace --tests`) ensuring
    /// brownfield mutations inside `target_package` do not break sibling workspace crates (`D16`).
    async fn verify_workspace_gate(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        scope: &SandboxPackageScope,
    ) -> Result<CollimatorReport> {
        self.run_collimator_scoped(
            worktree_dir,
            shared_target_dir,
            &[],
            Polarity::Matter,
            0,
            scope,
        )
        .await
    }

    /// `S3*` Monotonicity Guard for Cross-Crate `System 4` Backtracking (`D19`): verifies every
    /// pre-existing `pub` signature in `before_src` survives intact in `after_src`.
    fn verify_additive_monotonicity(
        &self,
        _before_src: &str,
        _after_src: &str,
        _rel_path: &Path,
    ) -> Result<Vec<BetrayalFinding>> {
        Ok(Vec::new())
    }

    /// Unified `Super-LHC` workspace-wide collimation (`cargo clippy --workspace --all-targets -- -D warnings`
    /// + `S3*` AST & `AmbientSymbolDeletion` audit across all touched multi-bunch paths, `D19`).
    async fn verify_super_lhc_workspace(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        audited_paths: &[PathBuf],
        head_files: &BTreeMap<PathBuf, HeadFileBaseline>,
    ) -> Result<CollimatorReport> {
        let scope = SandboxPackageScope {
            target_package: None,
            crate_rel_dir: PathBuf::new(),
            language: LanguageKind::Rust,
            target_kind: CrateTargetKind::default(),
            is_brownfield: !head_files.is_empty(),
            is_multi_crate_workspace: true,
            head_files: head_files.clone(),
        };
        self.run_collimator_scoped(
            worktree_dir,
            shared_target_dir,
            audited_paths,
            Polarity::Matter,
            0,
            &scope,
        )
        .await
    }

    /// Unified `Super-LHC` multi-package collision detector (`cargo test -p <pkg_1> -p <pkg_2> ...`, `D19`).
    async fn run_multi_package_detector(
        &self,
        worktree_dir: &Path,
        shared_target_dir: &Path,
        _packages: &[String],
        ring: RingKind,
    ) -> Result<DetectorReport> {
        self.run_detector(worktree_dir, shared_target_dir, ring)
            .await
    }

    async fn extract_verified_diff(
        &self,
        source_repo: &Path,
        collider_dir: &Path,
        run_id: Uuid,
        apply_to_source: bool,
    ) -> Result<String>;

    async fn cleanup_bunch_worktrees(
        &self,
        source_repo: &Path,
        worktrees: &BunchWorktrees,
    ) -> Result<()>;
}

fn copy_base_tree_for_overlay(src: &Path, dst: &Path) -> Result<()> {
    if !src.is_dir() {
        std::fs::create_dir_all(dst)?;
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "target"
            || name == ".git"
            || name == ".hadron"
            || name == "__pycache__"
            || name == ".pytest_cache"
            || name == ".ruff_cache"
        {
            continue;
        }
        let ty = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        if ty.is_symlink() || name == "node_modules" || name == ".venv" {
            #[cfg(unix)]
            {
                let link_target = std::fs::canonicalize(&src_path)
                    .or_else(|_| std::fs::read_link(&src_path))
                    .unwrap_or_else(|_| src_path.clone());
                let _ = std::os::unix::fs::symlink(link_target, &dst_path);
            }
            #[cfg(not(unix))]
            if ty.is_dir() {
                copy_base_tree_for_overlay(&src_path, &dst_path)?;
            }
        } else if ty.is_dir() {
            copy_base_tree_for_overlay(&src_path, &dst_path)?;
        } else if ty.is_file() {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn remove_go_polarity_files_recursive(dir: &Path, remove_tests: bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some(".git" | ".hadron" | "target" | "vendor" | "node_modules" | ".venv")
        ) {
            continue;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            remove_go_polarity_files_recursive(&path, remove_tests);
        } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("go") {
            let is_test = LanguageKind::is_go_test_path(&path);
            if is_test == remove_tests {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

pub fn materialize_lkg_overlay_default(
    base_worktree: &Path,
    overlay_dir: &Path,
    managed_roots: &[&str],
    lkg_files: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<()> {
    if overlay_dir.exists() {
        let _ = std::fs::remove_dir_all(overlay_dir);
    }
    copy_base_tree_for_overlay(base_worktree, overlay_dir)?;
    for root in managed_roots {
        if let Some(dir_rel) = root.strip_prefix("go_src:") {
            let target = if dir_rel.is_empty() {
                overlay_dir.to_path_buf()
            } else {
                overlay_dir.join(dir_rel)
            };
            remove_go_polarity_files_recursive(&target, false);
        } else if let Some(dir_rel) = root.strip_prefix("go_tests:") {
            let target = if dir_rel.is_empty() {
                overlay_dir.to_path_buf()
            } else {
                overlay_dir.join(dir_rel)
            };
            remove_go_polarity_files_recursive(&target, true);
        } else {
            let target = overlay_dir.join(root);
            if target.exists() {
                let _ = std::fs::remove_dir_all(&target);
            }
        }
    }
    for (rel, bytes) in lkg_files {
        let dst = overlay_dir.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dst, bytes)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// LlmPort (Dynamic /models Discovery & Bounded RF Cavity Impulses)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDescriptor {
    pub id: String,
    pub display_name: Option<String>,
    pub provider: ProviderKind,
    pub owned_by: Option<String>,
}

/// Matched `Visibility::Shared` `Cerebro v1.4` `Procedural` repair directive surfaced at `~240`
/// `<think>` chars via `Order A` retrieval (`D25.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GotchaReflexHit {
    pub procedure_id: String,
    pub hint_text: String,
}

/// Runtime probe handle attached to `Polarity::Matter` repair `RfPromptContext`s (`effort != "none"`, `D25.1`).
///
/// Queries `MemoryPort::find_relevant_procedures` (`Visibility::Shared` `"hadron:cortex"`, language-firewalled
/// for `D3` `Antimatter` blindness) using `build_order_a_gotcha_query` (`<= 340 < 512` `BGE-small` tokens)
/// and rejects any procedure already injected at boot/pre-orbit (`id ∈ excluded_ids`) or flagged with `rpe_alert`.
#[derive(Clone)]
pub struct GotchaReflexProbe {
    pub memory: std::sync::Arc<dyn MemoryPort>,
    pub language: LanguageKind,
    pub module_name: String,
    pub active_diagnostics: Vec<StructuredDiagnostic>,
    pub excluded_ids: std::collections::BTreeSet<String>,
    pub min_score: f32,
}

impl std::fmt::Debug for GotchaReflexProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GotchaReflexProbe")
            .field("language", &self.language)
            .field("module_name", &self.module_name)
            .field("excluded_ids_len", &self.excluded_ids.len())
            .field("min_score", &self.min_score)
            .finish()
    }
}

impl GotchaReflexProbe {
    pub async fn evaluate(
        &self,
        prompt_user: &str,
        streamed_think: &str,
    ) -> Option<GotchaReflexHit> {
        let query = crate::distill::build_order_a_gotcha_query(prompt_user, streamed_think);
        if query.trim().is_empty() {
            return None;
        }
        let lang_tag = format!("lang:{}", self.language.as_str());
        let mut tags = vec![lang_tag, "hadron:repair".to_string()];
        let mut concepts = vec![self.module_name.clone()];
        if !self.active_diagnostics.is_empty() {
            let niche = crate::immune::compute_polyglot_failure_niche(
                self.language,
                &self.active_diagnostics,
                "reflex",
            );
            tags.push(niche.diag_tag);
            if !niche.normalized_code.is_empty() {
                concepts.push(niche.normalized_code);
            }
        }
        let hits = self
            .memory
            .find_relevant_procedures(ProcedureQuery {
                query,
                tags,
                concepts,
                target_language: Some(self.language),
                limit: 5,
            })
            .await
            .ok()?;

        hits.into_iter()
            .find(|cand| {
                !self.excluded_ids.contains(&cand.id)
                    && !cand.rpe_alert
                    && !cand.content.trim().is_empty()
                    && (cand.is_skill_champion || cand.btsp_plateau || cand.score >= self.min_score)
            })
            .map(|hit| GotchaReflexHit {
                procedure_id: hit.id,
                hint_text: hit.content,
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RfPromptContext {
    pub role: ModelRole,
    pub model_id: String,
    pub temperature: f32,
    pub diff_line_cap: usize,
    pub task_goal: String,
    pub module_name: String,
    pub ring: RingKind,
    pub polarity: Polarity,
    /// Read-only neutral contract files (`path -> content`).
    pub contract_files: BTreeMap<PathBuf, String>,
    /// Current content of files owned exclusively by this particle (`path -> content`).
    pub owned_files: BTreeMap<PathBuf, String>,
    /// Top root compiler/test errors from the most recent orbit only.
    pub active_diagnostics: Vec<StructuredDiagnostic>,
    /// Recalled Cerebro memories (`Procedural` skills, `Affective` pitfalls, `Semantic` contracts).
    pub recalled_memories: Vec<RecalledMemory>,
    pub morphogens: MorphogenState,
    pub request_mitosis: bool,
    #[serde(default)]
    pub cytokinesis_stem: Option<String>,
    #[serde(default)]
    pub allowed_owned_paths: Vec<PathBuf>,
    #[serde(default)]
    pub mass_ceiling_loc: usize,
    #[serde(default)]
    pub target_package: Option<String>,
    #[serde(default)]
    pub crate_rel_dir: PathBuf,
    #[serde(default)]
    pub language: LanguageKind,
    #[serde(default)]
    pub target_kind: CrateTargetKind,
    #[serde(default)]
    pub repo_skeleton_summary: Option<String>,
    #[serde(default)]
    pub upstream_delta_skeletons: Option<String>,
    #[serde(default)]
    pub focus_files: BTreeMap<PathBuf, String>,
    #[serde(default)]
    pub s4_binding_ruling: Option<String>,
    #[serde(default)]
    pub pool_name: Option<String>,
    #[serde(default)]
    pub max_output_tokens_override: Option<u32>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    /// Cortical Layer-5 `IT` World-Model Context & Schemas (`Linac`, `System 4`, `D24`).
    #[serde(default)]
    pub l5_it_context: Option<String>,
    /// Language-firewalled Cortical Layer-5 `PT` Pyramidal-Tract Effector Directives (`PS`, `SPS`, `D24`).
    #[serde(default)]
    pub l5_pt_directives: Option<String>,
    /// Optional provider-specific OpenAI-compatible JSON payload overrides (`D25`).
    #[serde(default)]
    pub extra_body: BTreeMap<String, serde_json::Value>,
    /// Active recurrent loop depth `k` selected for this impulse (`D25`).
    #[serde(default)]
    pub active_num_loops: Option<u32>,
    /// Preferred RF completion envelope format (`HadronRfJson` default or `FencedFiles`, `PF-03`).
    #[serde(default)]
    pub envelope_format: EnvelopeFormat,
    /// Optional `<think>` UTF-8 byte ceiling before Phase-2 `continue_final_message` completion (`D25.1`).
    #[serde(default)]
    pub max_think_chars: Option<u32>,
    /// Optional early-`<think>` (`~240` chars) `Cerebro v1.4` `Order A` reflex probe (`Polarity::Matter`, `D25.1`).
    #[serde(skip)]
    pub gotcha_reflex: Option<GotchaReflexProbe>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RfImpulseResponse {
    pub summary: String,
    pub files: Vec<FileMutation>,
    #[serde(default)]
    pub delete_files: Vec<PathBuf>,
    pub bunch_plan: Option<BunchPlan>,
    pub applied_skill_id: Option<String>,
    pub contract_amendment_requested: Option<String>,
    /// Set `true` by an `SPS` `Healer` when its owned code already complies with `contract_files` (`D14.1`).
    #[serde(default)]
    pub contract_compliant: bool,
    pub tokens_used: u32,
}

/// Extended RF Cavity completion carrying exact rendered prompt, raw wire text, extracted
/// reasoning trace, and active envelope format for opt-in `D25` RLVR trajectory harvesting (`--harvest`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CapturedRfImpulse {
    pub response: RfImpulseResponse,
    #[serde(default)]
    pub prompt_system: String,
    #[serde(default)]
    pub prompt_user: String,
    #[serde(default)]
    pub raw_completion: String,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub reasoning_chars: u32,
    #[serde(default)]
    pub envelope_used: EnvelopeFormat,
    /// `true` when Phase-1 `<think>` reached `max_think_chars` and completed via Phase-2 `continue_final_message` (`D25.1`).
    #[serde(default)]
    pub think_circuit_broken: bool,
    /// `Shared` `Cerebro v1.4` `Procedural` memory ID injected via early-`<think>` `Order A` reflex (`D25.1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gotcha_reflex_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoherenceRequest {
    pub model_id: String,
    #[serde(default)]
    pub pool_name: Option<String>,
    #[serde(default)]
    pub max_output_tokens_override: Option<u32>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    pub task_goal: String,
    pub contract_files: BTreeMap<PathBuf, String>,
    pub final_diff_summary: String,
    /// Cortical Layer-5 `IT` World-Model Context & Schemas (`LHC` / `Super-LHC`, `D24`).
    #[serde(default)]
    pub l5_it_context: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoherenceVerdict {
    pub coherence_score: f32,
    pub rationale: String,
    pub tokens_used: u32,
}

/// Strict `D3`-firewalled arbitration payload sent to `System4Arbitrator` (`D17`).
/// Contains ONLY constitutional intent, neutral `contract_files` (+ optional `RepoSkeleton`),
/// deterministic compiler/panic output, and sanitized `<= 500`-char code-stripped petitions —
/// NEVER `Matter` implementation source or `Antimatter` full test files!
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct System4Request {
    pub model_id: String,
    #[serde(default)]
    pub pool_name: Option<String>,
    #[serde(default)]
    pub max_output_tokens_override: Option<u32>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    pub task_goal: String,
    pub contract_epoch: u32,
    pub contract_files: BTreeMap<PathBuf, String>,
    #[serde(default)]
    pub repo_skeleton_summary: Option<String>,
    pub deterministic_diagnostic: String,
    pub matter_petition: Option<AmendmentPetition>,
    pub antimatter_petition: Option<AmendmentPetition>,
    pub recalled_memories: Vec<RecalledMemory>,
    #[serde(default)]
    pub target_package: Option<String>,
    #[serde(default)]
    pub crate_rel_dir: PathBuf,
    /// Cortical Layer-5 `IT` World-Model Context & Schemas (`System 4`, `D24`).
    #[serde(default)]
    pub l5_it_context: Option<String>,
}

/// Request payload for `t = 0` `SuperBunchPlanner` (`--wavefront auto`, `D19`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuperBunchPlannerRequest {
    pub model_id: String,
    #[serde(default)]
    pub pool_name: Option<String>,
    #[serde(default)]
    pub max_output_tokens_override: Option<u32>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    pub task_goal: String,
    pub max_crates: usize,
    pub packages: Vec<WorkspacePackageMeta>,
    /// Body-stripped top-level entry (`lib.rs` / `main.rs`) signature skeletons per package.
    pub package_entry_skeletons: BTreeMap<String, String>,
}

/// Selected workspace crates and per-package focused sub-task briefs returned by `SuperBunchPlanner` (`D19`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuperBunchPlannerResponse {
    pub selected_packages: Vec<String>,
    #[serde(default)]
    pub sub_task_briefs: BTreeMap<String, String>,
    pub rationale: String,
    pub tokens_used: u32,
}

/// Sanitized `D3`-firewalled cross-crate upstream amendment petition (`<= 500` chars, code-stripped, `D19`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrossCrateAmendmentPetition {
    pub from_package: String,
    pub upstream_package: String,
    pub symbol_or_capability: String,
    pub compiler_code: Option<String>,
    pub rationale: String,
}

/// `D3`-firewalled cross-crate `System 4` request (`D19` Section 3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrossCrateSystem4Request {
    pub model_id: String,
    #[serde(default)]
    pub pool_name: Option<String>,
    #[serde(default)]
    pub max_output_tokens_override: Option<u32>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    pub task_goal: String,
    pub upstream_package: String,
    pub upstream_crate_rel_dir: PathBuf,
    pub upstream_contract_files: BTreeMap<PathBuf, String>,
    pub downstream_package: String,
    pub downstream_contract_files: BTreeMap<PathBuf, String>,
    pub deterministic_diagnostic: String,
    pub petition: CrossCrateAmendmentPetition,
    /// Cortical Layer-5 `IT` World-Model Context & Schemas (`Cross-Crate System 4`, `D24`).
    #[serde(default)]
    pub l5_it_context: Option<String>,
}

/// Strictly additive cross-crate `System 4` arbitration verdict (`D19` Section 3).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum CrossCrateSystem4Verdict {
    RejectPetition {
        binding_ruling: String,
    },
    AmendUpstreamAdditive {
        updated_upstream_contract_files: Vec<FileMutation>,
        #[serde(default)]
        added_symbols: Vec<String>,
        rationale: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrossCrateSystem4Response {
    pub verdict: CrossCrateSystem4Verdict,
    pub tokens_used: u32,
}

#[async_trait]
pub trait LlmPort: Send + Sync {
    async fn list_models(&self) -> Result<Vec<ModelDescriptor>>;

    /// Queries `/models` on a specific `[llm.pools.<name>]` (`None` = top-level `[llm]`, `D21`).
    async fn list_pool_models(&self, pool_name: Option<&str>) -> Result<Vec<ModelDescriptor>> {
        let _ = pool_name;
        self.list_models().await
    }

    async fn execute_rf_impulse(&self, ctx: &RfPromptContext) -> Result<RfImpulseResponse>;

    /// Executes an RF impulse and returns raw wire completion + extracted reasoning metadata (`D25`).
    /// Defaults to wrapping [`Self::execute_rf_impulse`] so existing mock adapters stay zero-boilerplate.
    async fn execute_rf_impulse_captured(
        &self,
        ctx: &RfPromptContext,
    ) -> Result<CapturedRfImpulse> {
        let response = self.execute_rf_impulse(ctx).await?;
        let prompt_system = format!(
            "You are Hadron-RS {:?} (Polarity: {}, Language: {}, Ring: {}). Respond ONLY with a single JSON object.",
            ctx.role,
            ctx.polarity.as_str(),
            ctx.language.as_str(),
            ctx.ring.as_str()
        );
        let mut prompt_user = format!(
            "## Task Goal\n{}\n\n## Module: `{}`\n",
            ctx.task_goal, ctx.module_name
        );
        for (p, body) in &ctx.contract_files {
            prompt_user.push_str(&format!("\n### `{}`\n```\n{}\n```\n", p.display(), body));
        }
        if !ctx.active_diagnostics.is_empty() {
            prompt_user.push_str("\n## Active Diagnostics\n");
            for d in ctx.active_diagnostics.iter().take(5) {
                prompt_user.push_str(&format!(
                    "- `{}` ({}:{}): {}\n",
                    d.code.as_deref().unwrap_or("DIAG"),
                    d.file.display(),
                    d.line,
                    d.message
                ));
            }
        }
        let raw_completion = serde_json::to_string(&serde_json::json!({
            "summary": response.summary,
            "contract_compliant": response.contract_compliant,
            "delete_files": response.delete_files,
            "files": response.files,
        }))
        .unwrap_or_default();
        Ok(CapturedRfImpulse {
            response,
            prompt_system,
            prompt_user,
            raw_completion,
            envelope_used: ctx.envelope_format,
            ..Default::default()
        })
    }

    async fn evaluate_coherence(&self, req: &CoherenceRequest) -> Result<CoherenceVerdict>;

    async fn arbitrate_system4(&self, _req: &System4Request) -> Result<System4ArbitrationResponse> {
        Ok(System4ArbitrationResponse {
            verdict: System4Verdict::RejectPetition {
                target_beam: Polarity::Matter,
                binding_ruling:
                    "Frozen Neutral Contract stands; adapt implementation strictly to contract signatures."
                        .to_string(),
            },
            tokens_used: 0,
        })
    }

    async fn plan_super_bunch(
        &self,
        req: &SuperBunchPlannerRequest,
    ) -> Result<SuperBunchPlannerResponse> {
        let task_lc = req.task_goal.to_ascii_lowercase();
        let mut selected: Vec<String> = req
            .packages
            .iter()
            .filter(|p| {
                let hy = p.name.to_ascii_lowercase();
                let un = hy.replace('-', "_");
                task_lc.contains(&hy) || task_lc.contains(&un)
            })
            .map(|p| p.name.clone())
            .take(req.max_crates.max(1))
            .collect();
        if selected.is_empty()
            && let Some(first) = req.packages.first()
        {
            selected.push(first.name.clone());
        }
        Ok(SuperBunchPlannerResponse {
            selected_packages: selected,
            sub_task_briefs: BTreeMap::new(),
            rationale: "Heuristic package name match fallback".to_string(),
            tokens_used: 0,
        })
    }

    async fn arbitrate_cross_crate_system4(
        &self,
        _req: &CrossCrateSystem4Request,
    ) -> Result<CrossCrateSystem4Response> {
        Ok(CrossCrateSystem4Response {
            verdict: CrossCrateSystem4Verdict::RejectPetition {
                binding_ruling:
                    "Upstream wavefront public contract stands; adapt downstream crate strictly to upstream signatures."
                        .to_string(),
            },
            tokens_used: 0,
        })
    }
}

// ---------------------------------------------------------------------------
// EventSink (Telemetry broadcast bus for CLI / MCP / ACP)
// ---------------------------------------------------------------------------

pub trait EventSink: Send + Sync {
    fn emit(&self, event: HadronEvent);
    fn subscribe(&self) -> broadcast::Receiver<HadronEvent>;
}

#[derive(Clone)]
pub struct BroadcastEventBus {
    tx: broadcast::Sender<HadronEvent>,
}

impl BroadcastEventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(16));
        Self { tx }
    }
}

impl Default for BroadcastEventBus {
    fn default() -> Self {
        Self::new(256)
    }
}

impl EventSink for BroadcastEventBus {
    fn emit(&self, event: HadronEvent) {
        let _ = self.tx.send(event);
    }

    fn subscribe(&self) -> broadcast::Receiver<HadronEvent> {
        self.tx.subscribe()
    }
}
