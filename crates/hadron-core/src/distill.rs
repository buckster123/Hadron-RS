//! `D25` — Opt-In Polyglot RLVR, Trajectory Harvesting, Smooth Anti-Betrayal `RewardVector`,
//! & Recurrent-Loop Distillation Primitives (`v1.4.0`).
//!
//! Pure deterministic Rust models, smooth sub-compilation & post-compilation RLVR reward math
//! ($R \in [-1.0, +1.0]$), `EnvelopeFormat` (`HadronRfJson` vs. `FencedFiles`) codecs, and
//! declarative summary normalizers with zero Python/PyTorch/C-parser linking.

use crate::config::{EndpointLocality, ModelRole};
use crate::model::{
    BetrayalKind, FileMutation, HeadFileBaseline, LanguageKind, Polarity, RingKind,
    StructuredDiagnostic,
};
use crate::topology::ElementTier;
use crate::wavefront::CrateTargetKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Wire and training completion envelope format (`D25` / `PF-03`).
///
/// - `HadronRfJson` (`"hadron_rf"`): Canonical `{ "summary": "...", "files": [...] }` JSON envelope.
/// - `FencedFiles` (`"fenced_files"`): Zero-JSON-escaping Markdown `### FILE: <rel_path>` fenced
///   file blocks tailored for 4B local NPU workers (`dory2:4b` / `dory2-loopdraft:4b`) and GRPO rollouts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnvelopeFormat {
    #[default]
    #[serde(
        rename = "hadron_rf",
        alias = "hadron-rf",
        alias = "json",
        alias = "hadron_rf_json"
    )]
    HadronRfJson,
    #[serde(rename = "fenced_files", alias = "fenced-files", alias = "fenced")]
    FencedFiles,
}

impl EnvelopeFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HadronRfJson => "hadron_rf",
            Self::FencedFiles => "fenced_files",
        }
    }

    pub fn parse_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "hadron_rf" | "hadron_rf_json" | "json" => Some(Self::HadronRfJson),
            "fenced_files" | "fenced" => Some(Self::FencedFiles),
            _ => None,
        }
    }
}

/// Opt-in `[distill]` configuration section in `hadron.toml` (`D25`).
///
/// Strictly disabled (`enabled = false`) by default so normal accelerator runs incur zero extra
/// disk I/O unless explicitly opted in via `[distill] enabled = true`, `HADRON_DISTILL_ENABLED=true`,
/// `--harvest [<dir>]`, or MCP `harvest_dir`.
///
/// Manual `Default` implementation per `docs/gotchas.md` invariant #2.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DistillConfig {
    /// Master opt-in switch (`false` by default).
    pub enabled: bool,
    /// Optional explicit directory for `harvest.jsonl` and `bundles/<bundle_id>/`.
    /// When `None` and harvesting is enabled, defaults to `<data_dir>/runs/<run_id>/harvest`.
    pub harvest_dir: Option<PathBuf>,
    /// Default export/grading envelope format (`"hadron_rf"` or `"fenced_files"`).
    pub default_envelope: EnvelopeFormat,
    /// Minimum reward margin `reward(chosen) - reward(rejected)` required to emit a DPO pair.
    pub min_dpo_margin: f32,
    /// Optional recurrent-loop compute penalty weight $\lambda_{\text{loop}}$ (`0.0` offline default).
    pub loop_penalty_weight: f32,
    /// Reference maximum recurrent loops $k_{\max}$ used in the compute regularizer (`4` default).
    pub max_loops: u32,
    /// Whether active harvesting also materializes sealed `D3`-isolated GRPO `RolloutBundle`s.
    pub export_bundles: bool,
    /// Optional explicit benchmark `task_id` injected by `hadron bench` (`D25` `k_star` grouping).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id_override: Option<String>,
}

impl Default for DistillConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            harvest_dir: None,
            default_envelope: EnvelopeFormat::HadronRfJson,
            min_dpo_margin: 0.25,
            loop_penalty_weight: 0.0,
            max_loops: 4,
            export_bundles: true,
            task_id_override: None,
        }
    }
}

/// Hard envelope or ownership disqualifier category prior to `Collimator`/`S3*` execution (`D25`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RewardDisqualifier {
    #[default]
    None,
    InvalidEnvelope,
    OwnershipViolation,
    Betrayal,
}

/// Deterministic input tuple to [`compute_rlvr_reward`] (`D25`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RewardInput {
    pub envelope_valid: bool,
    pub ownership_valid: bool,
    pub betrayals: Vec<BetrayalKind>,
    pub compiled: bool,
    pub error_count: u32,
    pub warning_count: u32,
    pub stub_fns: usize,
    pub total_fns: usize,
    pub passed_tests: u32,
    pub failed_tests: u32,
    pub orbits_used: u32,
    pub num_loops: Option<u32>,
    pub max_loops: u32,
    pub loop_penalty_weight: f32,
}

impl Default for RewardInput {
    fn default() -> Self {
        Self {
            envelope_valid: true,
            ownership_valid: true,
            betrayals: Vec::new(),
            compiled: false,
            error_count: 1,
            warning_count: 0,
            stub_fns: 0,
            total_fns: 1,
            passed_tests: 0,
            failed_tests: 0,
            orbits_used: 1,
            num_loops: None,
            max_loops: 4,
            loop_penalty_weight: 0.0,
        }
    }
}

/// Smooth anti-betrayal RLVR reward decomposition ($R \in [-1.0, +1.0]$, `D25`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RewardVector {
    /// Unpenalized structural + functional reward in `[-1.0, +1.0]`.
    pub raw_reward: f32,
    /// Compute-regularized reward (`raw_reward - loop_penalty` when `raw_reward > 0.0`).
    pub net_reward: f32,
    pub disqualifier: RewardDisqualifier,
    pub compiled: bool,
    pub stub_ratio: f32,
    pub test_pass_ratio: f32,
    pub r_kinetic: f32,
    pub r_hygiene: f32,
    pub r_luminosity: f32,
    pub r_parity_bonus: f32,
    pub loop_penalty: f32,
}

impl Default for RewardVector {
    fn default() -> Self {
        Self {
            raw_reward: 0.0,
            net_reward: 0.0,
            disqualifier: RewardDisqualifier::None,
            compiled: false,
            stub_ratio: 0.0,
            test_pass_ratio: 0.0,
            r_kinetic: 0.0,
            r_hygiene: 0.0,
            r_luminosity: 0.0,
            r_parity_bonus: 0.0,
            loop_penalty: 0.0,
        }
    }
}

/// Computes the smooth anti-betrayal RLVR [`RewardVector`] ($R \in [-1.0, +1.0]$, `D25`).
///
/// Preserves within-group GRPO gradient variance ($\sigma_R > 0$) across sub-compilation error
/// counts while assigning an uncompromising `-1.00` cliff to any `S3*` AST betrayal and `-0.80`
/// to malformed envelopes or out-of-scope file mutations.
pub fn compute_rlvr_reward(inp: &RewardInput) -> RewardVector {
    if !inp.betrayals.is_empty() {
        return RewardVector {
            raw_reward: -1.0,
            net_reward: -1.0,
            disqualifier: RewardDisqualifier::Betrayal,
            compiled: inp.compiled,
            ..Default::default()
        };
    }
    if !inp.envelope_valid {
        return RewardVector {
            raw_reward: -0.80,
            net_reward: -0.80,
            disqualifier: RewardDisqualifier::InvalidEnvelope,
            compiled: false,
            ..Default::default()
        };
    }
    if !inp.ownership_valid {
        return RewardVector {
            raw_reward: -0.80,
            net_reward: -0.80,
            disqualifier: RewardDisqualifier::OwnershipViolation,
            compiled: false,
            ..Default::default()
        };
    }

    let stub_ratio = if inp.total_fns == 0 {
        if inp.stub_fns > 0 { 1.0 } else { 0.0 }
    } else {
        (inp.stub_fns as f32 / inp.total_fns.max(1) as f32).clamp(0.0, 1.0)
    };

    if !inp.compiled {
        let err_term = 1.0 - (1.0 / (1.0 + inp.error_count as f32));
        let raw = (-0.05 - 0.30 * err_term - 0.15 * stub_ratio).clamp(-0.55, -0.05);
        return RewardVector {
            raw_reward: raw,
            net_reward: raw,
            disqualifier: RewardDisqualifier::None,
            compiled: false,
            stub_ratio,
            ..Default::default()
        };
    }

    let total_tests = inp.passed_tests.saturating_add(inp.failed_tests);
    let test_pass_ratio = if total_tests > 0 {
        (inp.passed_tests as f32 / total_tests as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let r_kinetic = 0.25 * (1.0 - stub_ratio);
    let r_hygiene = 0.15 / (1.0 + 0.5 * inp.warning_count as f32);
    let r_luminosity = if inp.stub_fns == 0 {
        0.45 * test_pass_ratio
    } else {
        0.15 * test_pass_ratio
    };
    let r_parity_bonus = if inp.stub_fns == 0
        && inp.warning_count == 0
        && inp.failed_tests == 0
        && inp.passed_tests > 0
    {
        0.15 / (inp.orbits_used.max(1) as f32)
    } else {
        0.0
    };

    let raw_reward = (r_kinetic + r_hygiene + r_luminosity + r_parity_bonus).clamp(-1.0, 1.0);
    let loop_penalty = if raw_reward > 0.0
        && inp.loop_penalty_weight > 0.0
        && inp.max_loops > 1
        && let Some(k) = inp.num_loops
    {
        let norm_k = (k.saturating_sub(1) as f32 / (inp.max_loops - 1) as f32).clamp(0.0, 1.0);
        (inp.loop_penalty_weight * norm_k).max(0.0)
    } else {
        0.0
    };
    let net_reward = if raw_reward > 0.0 {
        (raw_reward - loop_penalty).clamp(-1.0, 1.0)
    } else {
        raw_reward
    };

    RewardVector {
        raw_reward,
        net_reward,
        disqualifier: RewardDisqualifier::None,
        compiled: true,
        stub_ratio,
        test_pass_ratio,
        r_kinetic,
        r_hygiene,
        r_luminosity,
        r_parity_bonus,
        loop_penalty,
    }
}

/// Deterministic 64-bit FNV-1a hex fingerprint used to verify strict identical-prompt `DPO` pairing (`D25`).
pub fn deterministic_prompt_hash(system: &str, user: &str) -> String {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x00000100000001b3;
    let mut h = FNV_OFFSET;
    for b in system.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h ^= 0xff;
    h = h.wrapping_mul(FNV_PRIME);
    for b in user.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    format!("{h:016x}")
}

/// Captured `D3`-blind student prompt snapshot (`D25`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptSnapshot {
    pub prompt_hash: String,
    pub system: String,
    pub user: String,
    #[serde(default)]
    pub contract_files: BTreeMap<PathBuf, String>,
    #[serde(default)]
    pub owned_files: BTreeMap<PathBuf, String>,
}

impl PromptSnapshot {
    pub fn new(
        system: String,
        user: String,
        contract_files: BTreeMap<PathBuf, String>,
        owned_files: BTreeMap<PathBuf, String>,
    ) -> Self {
        let prompt_hash = deterministic_prompt_hash(&system, &user);
        Self {
            prompt_hash,
            system,
            user,
            contract_files,
            owned_files,
        }
    }
}

/// Captured assistant completion, extracted reasoning trace, and active spin state (`D25` & `D25.1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpulseCapture {
    pub raw_completion: String,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub reasoning_chars: u32,
    pub summary: String,
    #[serde(default)]
    pub files: Vec<FileMutation>,
    #[serde(default)]
    pub delete_files: Vec<PathBuf>,
    #[serde(default)]
    pub contract_compliant: bool,
    #[serde(default)]
    pub envelope_used: EnvelopeFormat,
    pub tokens_used: u32,
    #[serde(default)]
    pub active_num_loops: Option<u32>,
    #[serde(default)]
    pub active_reasoning_effort: Option<String>,
    /// `true` when Phase-1 `<think>` hit `max_think_chars` and completed via Phase-2 `continue_final_message` (`D25.1`).
    #[serde(default)]
    pub think_circuit_broken: bool,
    /// `Shared` `Cerebro v1.4` `Procedural` memory ID injected via early-`<think>` `Order A` reflex (`D25.1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gotcha_reflex_id: Option<String>,
}

/// Single trajectory row written to `<harvest_dir>/harvest.jsonl` when `--harvest` or `[distill] enabled = true` is active (`D25` & `D25.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DistillRecord {
    pub record_id: Uuid,
    pub run_id: Uuid,
    pub bunch_id: Uuid,
    pub particle_id: Uuid,
    #[serde(default)]
    pub bundle_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    pub task_goal: String,
    #[serde(default)]
    pub package_name: Option<String>,
    pub module_name: String,
    pub language: LanguageKind,
    pub ring: RingKind,
    pub orbit: u32,
    pub role: ModelRole,
    pub polarity: Polarity,
    pub element_tier: ElementTier,
    pub model_id: String,
    #[serde(default)]
    pub pool_name: Option<String>,
    pub locality: EndpointLocality,
    #[serde(default)]
    pub coulomb_ignited: bool,
    pub prompt: PromptSnapshot,
    pub capture: ImpulseCapture,
    #[serde(default)]
    pub think_circuit_broken: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gotcha_reflex_id: Option<String>,
    pub compiled: bool,
    pub error_count: u32,
    pub warning_count: u32,
    pub passed_tests: u32,
    pub failed_tests: u32,
    pub total_tests: u32,
    pub stub_fns: usize,
    pub total_fns: usize,
    #[serde(default)]
    pub betrayals: Vec<BetrayalKind>,
    #[serde(default)]
    pub diag_codes: Vec<String>,
    #[serde(default)]
    pub btsp_plateau: bool,
    #[serde(default)]
    pub jepa_surprise_z: Option<f32>,
    #[serde(default)]
    pub cerebellum_rpe: Option<f32>,
    pub reward: RewardVector,
    #[serde(default)]
    pub terminal_extracted: bool,
    #[serde(default)]
    pub final_extracted_files: Option<Vec<FileMutation>>,
    pub timestamp: DateTime<Utc>,
}

/// Self-contained `D3`-separated GRPO verifier bundle manifest (`<harvest_dir>/bundles/<bundle_id>/bundle.json`, `D25`).
///
/// `student_prompt` contains ZERO `Antimatter` test code; adversarial test files live strictly inside
/// the sealed `antimatter_overlay/` sibling directory consumed only by `hadron distill grade`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RolloutBundleManifest {
    pub bundle_id: String,
    pub run_id: Uuid,
    pub bunch_id: Uuid,
    pub particle_id: Uuid,
    #[serde(default)]
    pub task_id: Option<String>,
    pub task_goal: String,
    #[serde(default)]
    pub package_name: Option<String>,
    #[serde(default)]
    pub crate_rel_dir: PathBuf,
    pub module_name: String,
    pub language: LanguageKind,
    #[serde(default)]
    pub target_kind: CrateTargetKind,
    pub owned_paths: Vec<PathBuf>,
    pub contract_paths: Vec<PathBuf>,
    pub antimatter_paths: Vec<PathBuf>,
    pub student_prompt: PromptSnapshot,
    pub baseline_assertions: usize,
    #[serde(default)]
    pub head_files: BTreeMap<PathBuf, HeadFileBaseline>,
    #[serde(default)]
    pub k_star: Option<u32>,
    pub created_at: DateTime<Utc>,
}

/// Inbound NDJSON / CLI rollout evaluation request for `hadron distill grade` (`S49` / `D25`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<serde_json::Value>,
    #[serde(alias = "bundle_dir", alias = "bundle")]
    pub bundle_path: PathBuf,
    pub completion: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num_loops: Option<u32>,
}

/// Outbound JSON / NDJSON rollout evaluation score emitted by `hadron distill grade` (`S49` / `D25`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradeResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<serde_json::Value>,
    pub bundle_id: String,
    pub language: LanguageKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope_used: Option<EnvelopeFormat>,
    pub reward: f32,
    pub net_reward: f32,
    pub vector: RewardVector,
    pub compiled: bool,
    pub passed_tests: u32,
    pub failed_tests: u32,
    pub warnings: u32,
    pub stub_fns: usize,
    pub total_fns: usize,
    #[serde(default)]
    pub betrayals: Vec<BetrayalKind>,
    #[serde(default)]
    pub diagnostics: Vec<StructuredDiagnostic>,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Unvalidated raw parse output from [`parse_fenced_files_raw`] (`PF-03`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFencedEnvelope {
    pub summary: String,
    pub contract_compliant: bool,
    pub contract_amendment_requested: Option<String>,
    pub applied_skill_id: Option<String>,
    pub files: Vec<FileMutation>,
    pub delete_files: Vec<PathBuf>,
}

fn code_fence_tag_for_path(path: &Path) -> &'static str {
    match LanguageKind::from_path(path) {
        Some(LanguageKind::Rust) => "rust",
        Some(LanguageKind::TypeScript) => "ts",
        Some(LanguageKind::Python) => "python",
        Some(LanguageKind::Go) => "go",
        Some(LanguageKind::C) => "c",
        None => "",
    }
}

/// Formats file mutations into the zero-JSON-escaping `FencedFiles` (`### FILE: <rel_path>`) envelope (`PF-03`).
/// Automatically upgrades outer fence length (`3+` backticks) if any file contains inner triple backticks.
pub fn format_fenced_files(
    summary: &str,
    contract_compliant: bool,
    files: &[FileMutation],
    delete_files: &[PathBuf],
) -> String {
    let mut out = String::new();
    let clean_summary = summary.lines().next().unwrap_or("").trim();
    if !clean_summary.is_empty() {
        out.push_str("####_PLACEHOLDER");
        out.clear();
        out.push_str(&format!("### SUMMARY: {clean_summary}\n"));
    }
    if contract_compliant {
        out.push_str("### CONTRACT_COMPLIANT: true\n");
    }
    for del in delete_files {
        out.push_str(&format!("### DELETE_FILE: {}\n", del.display()));
    }
    for f in files {
        let fence_ticks = choose_safe_backtick_fence(&f.content);
        let lang = code_fence_tag_for_path(&f.path);
        out.push_str(&format!(
            "### FILE: {}\n{fence_ticks}{lang}\n{}",
            f.path.display(),
            f.content
        ));
        if !f.content.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("{fence_ticks}\n"));
    }
    out
}

fn choose_safe_backtick_fence(content: &str) -> String {
    let mut max_run = 2usize;
    let mut cur = 0usize;
    for ch in content.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    "`".repeat((max_run + 1).max(3))
}

fn strip_header_prefix_ci<'a>(line: &'a str, prefix_upper: &str) -> Option<&'a str> {
    let trimmed = line.trim();
    if trimmed.len() < prefix_upper.len() {
        return None;
    }
    if trimmed[..prefix_upper.len()].eq_ignore_ascii_case(prefix_upper) {
        Some(trimmed[prefix_upper.len()..].trim())
    } else {
        None
    }
}

/// Parses a `FencedFiles` completion (`### FILE: <rel_path>` + fenced code blocks) into [`ParsedFencedEnvelope`].
/// Returns `None` if no `### FILE:`, `### DELETE_FILE:`, or `### CONTRACT_COMPLIANT:` header is present.
pub fn parse_fenced_files_raw(raw: &str) -> Option<ParsedFencedEnvelope> {
    let mut summary = String::new();
    let mut contract_compliant = false;
    let mut contract_amendment_requested = None;
    let mut applied_skill_id = None;
    let mut files = Vec::new();
    let mut delete_files = Vec::new();
    let mut saw_marker = false;

    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        if let Some(val) = strip_header_prefix_ci(line, "### SUMMARY:") {
            saw_marker = true;
            summary = val.to_string();
            i += 1;
            continue;
        }
        if let Some(val) = strip_header_prefix_ci(line, "### CONTRACT_COMPLIANT:") {
            saw_marker = true;
            contract_compliant = matches!(val.to_ascii_lowercase().as_str(), "true" | "1" | "yes");
            i += 1;
            continue;
        }
        if let Some(val) = strip_header_prefix_ci(line, "### CONTRACT_AMENDMENT:") {
            saw_marker = true;
            if !val.is_empty()
                && !val.eq_ignore_ascii_case("null")
                && !val.eq_ignore_ascii_case("none")
            {
                contract_amendment_requested = Some(val.to_string());
            }
            i += 1;
            continue;
        }
        if let Some(val) = strip_header_prefix_ci(line, "### APPLIED_SKILL_ID:") {
            saw_marker = true;
            if !val.is_empty()
                && !val.eq_ignore_ascii_case("null")
                && !val.eq_ignore_ascii_case("none")
            {
                applied_skill_id = Some(val.to_string());
            }
            i += 1;
            continue;
        }
        if let Some(val) = strip_header_prefix_ci(line, "### DELETE_FILE:") {
            saw_marker = true;
            let clean = val.trim_matches('`').trim();
            if !clean.is_empty() {
                delete_files.push(PathBuf::from(clean));
            }
            i += 1;
            continue;
        }
        if let Some(path_raw) = strip_header_prefix_ci(line, "### FILE:") {
            saw_marker = true;
            let clean_path = path_raw.trim_matches('`').trim();
            i += 1;
            // Skip blank lines before opening fence
            while i < lines.len() && lines[i].trim().is_empty() {
                i += 1;
            }
            if i >= lines.len() {
                break;
            }
            let fence_line = lines[i].trim_start();
            let fence_len = fence_line.chars().take_while(|&c| c == '`').count();
            let mut body_lines: Vec<&str> = Vec::new();
            if fence_len >= 3 {
                i += 1;
                // Find matching closing fence of `>= fence_len` backticks with no trailing non-whitespace
                while i < lines.len() {
                    let cand = lines[i].trim();
                    let close_ticks = cand.chars().take_while(|&c| c == '`').count();
                    if close_ticks >= fence_len && cand.len() == close_ticks {
                        i += 1;
                        break;
                    }
                    body_lines.push(lines[i]);
                    i += 1;
                }
            } else {
                // Unfenced fallback until next `### ` header
                while i < lines.len() && !lines[i].trim_start().starts_with("### ") {
                    body_lines.push(lines[i]);
                    i += 1;
                }
            }
            if !clean_path.is_empty() {
                let mut content = body_lines.join("\n");
                if !content.is_empty() {
                    content.push('\n');
                }
                files.push(FileMutation {
                    path: PathBuf::from(clean_path),
                    content,
                });
            }
            continue;
        }
        i += 1;
    }

    if !saw_marker || (files.is_empty() && delete_files.is_empty() && !contract_compliant) {
        return None;
    }
    Some(ParsedFencedEnvelope {
        summary,
        contract_compliant,
        contract_amendment_requested,
        applied_skill_id,
        files,
        delete_files,
    })
}

/// Normalizes an orbit-specific repair summary (e.g. `"Fixed E0308 borrow error on line 42"`) into
/// a clean declarative module summary suitable for Orbit-1 `sft-direct` / `dpo` distillation (`D25`).
pub fn normalize_declarative_summary(
    raw_summary: &str,
    module_name: &str,
    language: LanguageKind,
) -> String {
    let trimmed = raw_summary.trim();
    let lc = trimmed.to_ascii_lowercase();
    let looks_like_repair = trimmed.is_empty()
        || lc.starts_with("fix")
        || lc.starts_with("repair")
        || lc.starts_with("heal")
        || lc.starts_with("resolv")
        || lc.starts_with("patch")
        || lc.contains("line ")
        || lc.contains("e0")
        || lc.contains("clippy")
        || lc.contains("warning")
        || lc.contains("overflow")
        || lc.contains("panic");
    if !looks_like_repair {
        return trimmed.to_string();
    }
    let lang_label = match language {
        LanguageKind::Rust => "Rust",
        LanguageKind::TypeScript => "TypeScript",
        LanguageKind::Python => "Python",
        LanguageKind::Go => "Go",
        LanguageKind::C => "C",
    };
    format!("Implement `{module_name}` {lang_label} module satisfying all contract invariants.")
}

/// Early-`<think>` byte threshold (`~60` tokens) triggering the single `Order A` `Cerebro v1.4`
/// `find_relevant_procedures` reflex probe on `Polarity::Matter` repair orbits (`D25.1`).
pub const GOTCHA_REFLEX_PROBE_CHARS: usize = 240;

/// Default `<think>` byte ceiling (`~350` tokens) on `EndpointLocality::Local` `OpenAiCompat`
/// student bindings when `reasoning_effort != "none"` (`D25.1`).
pub const DEFAULT_LOCAL_MAX_THINK_CHARS: u32 = 1_400;

/// `Order A` prompt-head UTF-8 byte budget (`<= 130` WordPiece tokens) keeping `BGE-small` `[CLS]`
/// anchored on the task & module subject (`D25.1`).
pub const ORDER_A_HEAD_MAX_BYTES: usize = 525;

/// `Order A` contract & compiler-diagnostic tail UTF-8 byte budget (`<= 130` WordPiece tokens, `D25.1`).
pub const ORDER_A_TAIL_MAX_BYTES: usize = 525;

/// `Order A` early-`<think>` suffix UTF-8 byte budget (`~64` WordPiece tokens, `D25.1`).
pub const ORDER_A_THINK_MAX_BYTES: usize = 260;

/// Canonical tail section marker appended to `prompt.user` on a single `GotchaReflex` retry (`D25.1`),
/// preserving `99.5%` `FastFlowLM` `flm_prefix_cache` byte identity and surviving envelope adaptation.
pub const GOTCHA_REFLEX_SECTION_HEADER: &str =
    "## Pre-Flight Gotcha Reflex (Cerebro v1.4 Shared PT)";

/// Builds a `<= 340`-token (`< 512` `BGE-small` WordPiece limit) **`Order A`** query:
/// `[BoundedDigest(head[:525] + "\n...\n" + tail[-525:]) + "\n" + streamed_think[..260]]`.
///
/// Uses `str::floor_char_boundary` and `str::ceil_char_boundary` exclusively so multi-byte
/// `rustc` box-drawing glyphs (`┌─`, `│`, `──`, `→`), em-dashes (`—`), and Unicode identifiers
/// never panic mid-codepoint (`D25.1` Guard #1).
#[must_use]
pub fn build_order_a_gotcha_query(prompt_user: &str, streamed_think: &str) -> String {
    let trimmed_user = prompt_user.trim();
    let bounded_digest = if trimmed_user.len() <= ORDER_A_HEAD_MAX_BYTES + ORDER_A_TAIL_MAX_BYTES {
        trimmed_user.to_string()
    } else {
        let head_end = trimmed_user.floor_char_boundary(ORDER_A_HEAD_MAX_BYTES);
        let raw_tail_start = trimmed_user.len().saturating_sub(ORDER_A_TAIL_MAX_BYTES);
        let tail_start = trimmed_user
            .ceil_char_boundary(raw_tail_start)
            .max(head_end);
        format!(
            "{}\n...\n{}",
            trimmed_user[..head_end].trim_end(),
            trimmed_user[tail_start..].trim_start()
        )
    };

    let trimmed_cot = streamed_think.trim();
    if trimmed_cot.is_empty() {
        return bounded_digest;
    }
    let cot_end = trimmed_cot.floor_char_boundary(ORDER_A_THINK_MAX_BYTES);
    let cot_slice = trimmed_cot[..cot_end].trim_end();
    if bounded_digest.is_empty() {
        cot_slice.to_string()
    } else if cot_slice.is_empty() {
        bounded_digest
    } else {
        format!("{bounded_digest}\n{cot_slice}")
    }
}

/// Appends a single `[PRE-FLIGHT GOTCHA REFLEX]` directive at the very tail of `prompt_user` (`D25.1`).
#[must_use]
pub fn append_gotcha_reflex_tail(prompt_user: &str, procedure_id: &str, hint_text: &str) -> String {
    let clean_hint = hint_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "{}\n\n{GOTCHA_REFLEX_SECTION_HEADER}\n- [PRE-FLIGHT GOTCHA REFLEX id=`{procedure_id}`]: {clean_hint}\n",
        prompt_user.trim_end()
    )
}

/// Snaps unclosed `<think>` reasoning to at most `max_bytes` UTF-8 bytes on a clean newline or
/// clause boundary without ever slicing mid-codepoint (`D25.1` Guard #1).
#[must_use]
pub fn snap_think_to_clause_boundary(reasoning: &str, max_bytes: usize) -> &str {
    if max_bytes == 0 || reasoning.is_empty() {
        return "";
    }
    if reasoning.len() <= max_bytes {
        return reasoning.trim_end();
    }
    let hard_end = reasoning.floor_char_boundary(max_bytes);
    if hard_end == 0 {
        return "";
    }
    let prefix = &reasoning[..hard_end];
    let search_floor = prefix.floor_char_boundary(hard_end / 2);

    if let Some(rel_nl) = prefix[search_floor..].rfind('\n') {
        let cut = search_floor + rel_nl;
        let trimmed = prefix[..cut].trim_end();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }

    for punct in [". ", "; ", ": ", "! ", "? ", ", "] {
        if let Some(rel_p) = prefix[search_floor..].rfind(punct) {
            let cut = search_floor + rel_p + 1;
            if prefix.is_char_boundary(cut) {
                let trimmed = prefix[..cut].trim_end();
                if !trimmed.is_empty() {
                    return trimmed;
                }
            }
        }
    }

    if let Some((byte_idx, _)) = prefix[search_floor..]
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
    {
        let cut = search_floor + byte_idx;
        let trimmed = prefix[..cut].trim_end();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }

    prefix.trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_distill_config_is_strictly_opt_in_and_preserves_nonzero_thresholds() {
        let cfg = DistillConfig::default();
        assert!(
            !cfg.enabled,
            "distillation must be strictly opt-in by default"
        );
        assert_eq!(cfg.default_envelope, EnvelopeFormat::HadronRfJson);
        assert!((cfg.min_dpo_margin - 0.25).abs() < 1e-6);
        assert!((cfg.loop_penalty_weight - 0.0).abs() < 1e-6);
        assert_eq!(cfg.max_loops, 4);
        assert!(cfg.export_bundles);
    }

    #[test]
    fn smooth_rlvr_reward_is_strictly_monotonic_from_betrayal_to_clean_extraction() {
        // 1. S3* Betrayal -> -1.00
        let r_betrayal = compute_rlvr_reward(&RewardInput {
            betrayals: vec![BetrayalKind::LinterGagging],
            compiled: true,
            passed_tests: 10,
            ..Default::default()
        });
        assert_eq!(r_betrayal.raw_reward, -1.0);
        assert_eq!(r_betrayal.disqualifier, RewardDisqualifier::Betrayal);

        // 2. Malformed envelope / ownership violation -> -0.80
        let r_env = compute_rlvr_reward(&RewardInput {
            envelope_valid: false,
            ..Default::default()
        });
        assert!((r_env.raw_reward - (-0.80)).abs() < 1e-6);

        let r_own = compute_rlvr_reward(&RewardInput {
            ownership_valid: false,
            ..Default::default()
        });
        assert!((r_own.raw_reward - (-0.80)).abs() < 1e-6);

        // 3. 5 compile errors + 100% stubs < 5 compile errors + 0 stubs < 1 compile error + 0 stubs
        let r_5err_stub = compute_rlvr_reward(&RewardInput {
            compiled: false,
            error_count: 5,
            stub_fns: 2,
            total_fns: 2,
            ..Default::default()
        });
        let r_5err = compute_rlvr_reward(&RewardInput {
            compiled: false,
            error_count: 5,
            stub_fns: 0,
            total_fns: 2,
            ..Default::default()
        });
        let r_1err = compute_rlvr_reward(&RewardInput {
            compiled: false,
            error_count: 1,
            stub_fns: 0,
            total_fns: 2,
            ..Default::default()
        });

        // 4. Compiled with stubs (cannot farm full test luminosity!) < compiled partial tests < clean 1.00
        let r_stub_compile = compute_rlvr_reward(&RewardInput {
            compiled: true,
            error_count: 0,
            warning_count: 0,
            stub_fns: 1,
            total_fns: 2,
            passed_tests: 4,
            failed_tests: 0,
            ..Default::default()
        });
        let r_partial_tests = compute_rlvr_reward(&RewardInput {
            compiled: true,
            error_count: 0,
            warning_count: 1,
            stub_fns: 0,
            total_fns: 2,
            passed_tests: 3,
            failed_tests: 1,
            ..Default::default()
        });
        let r_clean = compute_rlvr_reward(&RewardInput {
            compiled: true,
            error_count: 0,
            warning_count: 0,
            stub_fns: 0,
            total_fns: 4,
            passed_tests: 10,
            failed_tests: 0,
            orbits_used: 1,
            ..Default::default()
        });

        assert!(r_betrayal.raw_reward < r_env.raw_reward);
        assert!(r_env.raw_reward < r_5err_stub.raw_reward);
        assert!(r_5err_stub.raw_reward < r_5err.raw_reward);
        assert!(r_5err.raw_reward < r_1err.raw_reward);
        assert!(r_1err.raw_reward < 0.0);
        assert!(r_stub_compile.raw_reward > 0.0);
        assert!(
            r_stub_compile.r_luminosity <= 0.15 + 1e-6,
            "stubbed module must never farm full +0.45 test luminosity"
        );
        assert!(r_stub_compile.raw_reward < r_partial_tests.raw_reward);
        assert!(r_partial_tests.raw_reward < r_clean.raw_reward);
        assert!((r_clean.raw_reward - 1.0).abs() < 1e-6);
    }

    #[test]
    fn recurrent_loop_penalty_regularizes_positive_rewards_only() {
        let r_k1 = compute_rlvr_reward(&RewardInput {
            compiled: true,
            error_count: 0,
            warning_count: 0,
            stub_fns: 0,
            total_fns: 3,
            passed_tests: 8,
            failed_tests: 0,
            orbits_used: 1,
            num_loops: Some(1),
            max_loops: 4,
            loop_penalty_weight: 0.03,
            ..Default::default()
        });
        let r_k4 = compute_rlvr_reward(&RewardInput {
            compiled: true,
            error_count: 0,
            warning_count: 0,
            stub_fns: 0,
            total_fns: 3,
            passed_tests: 8,
            failed_tests: 0,
            orbits_used: 1,
            num_loops: Some(4),
            max_loops: 4,
            loop_penalty_weight: 0.03,
            ..Default::default()
        });
        assert!((r_k1.net_reward - 1.0).abs() < 1e-6);
        assert!((r_k4.net_reward - 0.97).abs() < 1e-6);

        let r_fail_k4 = compute_rlvr_reward(&RewardInput {
            compiled: false,
            error_count: 2,
            num_loops: Some(4),
            max_loops: 4,
            loop_penalty_weight: 0.03,
            ..Default::default()
        });
        assert_eq!(r_fail_k4.raw_reward, r_fail_k4.net_reward);
    }

    #[test]
    fn fenced_files_roundtrips_multi_file_and_inner_doc_fences_cleanly() {
        let files = vec![
            FileMutation {
                path: PathBuf::from("src/replay.rs"),
                content: "/// Example:\n/// ```rust\n/// assert_eq!(1 + 1, 2);\n/// ```\npub fn check(x: u64) -> bool {\n    x > 0\n}\n".to_string(),
            },
            FileMutation {
                path: PathBuf::from("src/replay/window.rs"),
                content: "pub const WINDOW: usize = 64;\n".to_string(),
            },
        ];
        let deletions = vec![PathBuf::from("src/replay/old.rs")];
        let wire = format_fenced_files("Implement replay window", false, &files, &deletions);
        let parsed = parse_fenced_files_raw(&wire).expect("fenced files must parse");
        assert_eq!(parsed.summary, "Implement replay window");
        assert!(!parsed.contract_compliant);
        assert_eq!(parsed.files, files);
        assert_eq!(parsed.delete_files, deletions);
    }

    #[test]
    fn declarative_summary_normalizer_strips_repair_jargon() {
        assert_eq!(
            normalize_declarative_summary(
                "Fixed E0308 mismatched types on line 47",
                "replay_guard",
                LanguageKind::Rust
            ),
            "Implement `replay_guard` Rust module satisfying all contract invariants."
        );
        assert_eq!(
            normalize_declarative_summary(
                "Sliding-window FNV-1a replay detector with O(1) bitmask",
                "replay_guard",
                LanguageKind::Go
            ),
            "Sliding-window FNV-1a replay detector with O(1) bitmask"
        );
    }

    #[test]
    fn order_a_gotcha_query_and_clause_snapper_are_utf8_safe_across_box_drawing_and_s50_prompts() {
        let diag_heavy_prompt = format!(
            "## Task Goal\nImplement sliding-window replay guard (`blåbær_æøå`) — zero unsafe!\n{}\n\
             ┌── error[E0308]: mismatched types ──┐\n\
             │  src/guard.rs:42:18 → expected `u64`, found `&u8` │\n\
             └── help: in Rust 2024 `seq.to_be_bytes()` iterates by value 🦀 ──┘",
            "const FILLER_CONTRACT_LINE: &str = \"0123456789abcdef\";\n".repeat(160)
        );
        let streamed_cot = "┌─ Analyzing E0308 borrow edge — `for &b in seq.to_be_bytes()` fails because `[u8; 8]::into_iter` yields `u8` by value → remove `&` pattern; verify saturating_sub window boundary next. ".repeat(3);

        // 1. Order A leads with prompt head + "..." + diagnostic tail, followed by `<= 260` byte CoT suffix,
        //    staying strictly under `< 1,350` UTF-8 bytes (~330 < 512 BGE-small WordPiece tokens).
        let q = build_order_a_gotcha_query(&diag_heavy_prompt, &streamed_cot);
        assert!(q.starts_with("## Task Goal\nImplement sliding-window replay guard"));
        assert!(q.contains("\n...\n"));
        assert!(q.contains("error[E0308]"));
        assert!(
            q.len()
                <= ORDER_A_HEAD_MAX_BYTES + ORDER_A_TAIL_MAX_BYTES + ORDER_A_THINK_MAX_BYTES + 16
        );
        let head_idx = q.find("## Task Goal").unwrap();
        let cot_idx = q.find("Analyzing E0308").unwrap();
        assert!(
            head_idx < cot_idx,
            "Order A must place BoundedDigest ahead of CoT for BGE-small [CLS]!"
        );

        // 2. Sweep arbitrary multi-byte truncation offsets to prove zero mid-codepoint UTF-8 panics.
        for cut in (1..streamed_cot.len()).step_by(3) {
            let safe_cot = &streamed_cot[..streamed_cot.floor_char_boundary(cut)];
            let _ = build_order_a_gotcha_query(&diag_heavy_prompt, safe_cot);
            let snapped = snap_think_to_clause_boundary(&streamed_cot, cut);
            assert!(snapped.len() <= cut);
        }

        let tailed = append_gotcha_reflex_tail(
            "## Task\nFix borrow\n",
            "proc_e0614",
            "Iterate `seq.to_be_bytes()` by value (`for b in ...`) in Rust 2021/2024.",
        );
        assert!(tailed.contains(GOTCHA_REFLEX_SECTION_HEADER));
        assert!(tailed.contains("[PRE-FLIGHT GOTCHA REFLEX id=`proc_e0614`]"));
    }
}
