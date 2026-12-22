use crate::config::{ModelRole, ProviderKind};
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
// MemoryPort (CerebroCortex-RS companion boundary)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CerebroMemoryType {
    Episodic,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallQuery {
    pub query: String,
    pub scope: MemoryScope,
    pub shared_only: bool,
    pub memory_types: Option<Vec<CerebroMemoryType>>,
    pub tags_filter: Vec<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecalledMemory {
    pub id: String,
    pub content: String,
    pub memory_type: CerebroMemoryType,
    pub score: f32,
    pub tags: Vec<String>,
    pub is_skill_champion: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreSkillRequest {
    pub content: String,
    pub tags: Vec<String>,
    pub derived_from: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DreamReport {
    pub summary: String,
    pub consolidated_count: usize,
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
        let target = overlay_dir.join(root);
        if target.exists() {
            let _ = std::fs::remove_dir_all(&target);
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
