//! Multi-Bunch Cross-Crate Wavefront DAG Partitioning & Binary-Crate Target Models (`D19`).
//!
//! Computes deterministic Kahn topological level-sets (`Wavefront 0 .. Wavefront W-1`) over a
//! Cargo workspace's normal/build package dependency graph (`cargo metadata --no-deps`), handling
//! transitive intermediate crates cleanly, rejecting dependency cycles, and distinguishing
//! [`CrateTargetKind::Lib`] from [`CrateTargetKind::BinOnly`].

use crate::config::{PolyglotOrder, PolyglotWorkspaceConfig};
use crate::error::{HadronError, Result};
use crate::model::{LanguageKind, go_module_short_name};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

/// Cargo package target classification derived from `cargo metadata` (`D19`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CrateTargetKind {
    /// Package exposes a `"lib"` or `"proc-macro"` target (with optional companion `"bin"` targets).
    Lib {
        #[serde(default)]
        bin_names: Vec<String>,
    },
    /// Package exposes only `"bin"` targets (e.g., `hadron-cli`, `hadron-mcp`) — no `use <pkg>::...` library target exists.
    BinOnly { bin_names: Vec<String> },
}

impl Default for CrateTargetKind {
    fn default() -> Self {
        Self::Lib {
            bin_names: Vec::new(),
        }
    }
}

impl CrateTargetKind {
    pub fn is_bin_only(&self) -> bool {
        matches!(self, Self::BinOnly { .. })
    }

    pub fn bin_names(&self) -> &[String] {
        match self {
            Self::Lib { bin_names } | Self::BinOnly { bin_names } => bin_names,
        }
    }

    pub fn primary_bin_name(&self) -> Option<&str> {
        self.bin_names().first().map(String::as_str)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Lib { .. } => "lib",
            Self::BinOnly { .. } => "bin",
        }
    }
}

/// Deterministic workspace member metadata extracted from `cargo metadata --no-deps`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePackageMeta {
    pub name: String,
    #[serde(default)]
    pub language: LanguageKind,
    pub manifest_rel_path: PathBuf,
    pub crate_rel_dir: PathBuf,
    pub entry_rel_path: PathBuf,
    pub target_kind: CrateTargetKind,
    #[serde(default)]
    pub description: Option<String>,
    /// Direct normal/build dependencies on sibling workspace member packages (sorted, deduplicated).
    #[serde(default)]
    pub workspace_deps: Vec<String>,
    /// Exported `pub` identifiers and `BinOnly` `main.rs` command/handler identifiers (`D19.1`).
    #[serde(default)]
    pub exported_symbols: Vec<String>,
    /// Module file stems (`src/**/*.rs` excluding `lib`/`main`/`mod`) and `mod` declarations (`D19.1`).
    #[serde(default)]
    pub module_stems: Vec<String>,
    /// Top-level `//!` crate doc-comments harvested from `entry_rel_path` (`D19.1`).
    #[serde(default)]
    pub crate_doc: Option<String>,
    /// Cached body-stripped signature stub for `entry_rel_path` (`D19.1`).
    #[serde(default)]
    pub entry_signature_stub: Option<String>,
}

/// Full Cargo workspace member dependency graph (`D19`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDag {
    pub workspace_root: PathBuf,
    pub packages: Vec<WorkspacePackageMeta>,
}

impl WorkspaceDag {
    /// Resolves a user-supplied package identifier (supporting `-` vs. `_` normalization)
    /// to the canonical `[package].name` in the workspace.
    pub fn resolve_package_name(&self, raw: &str) -> Result<String> {
        let wanted = raw.trim();
        let wanted_norm = wanted.replace('_', "-");
        if let Some(pkg) = self
            .packages
            .iter()
            .find(|p| p.name == wanted || p.name.replace('_', "-") == wanted_norm)
        {
            return Ok(pkg.name.clone());
        }
        // Fallback for Go modules (`module example.com/acme/beacon-wire` matched by `--package beacon-wire`)
        let leaf_matches: Vec<&WorkspacePackageMeta> = self
            .packages
            .iter()
            .filter(|p| {
                let leaf = go_module_short_name(&p.name);
                let dir_leaf = p
                    .crate_rel_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                leaf == wanted
                    || leaf.replace('_', "-") == wanted_norm
                    || (!dir_leaf.is_empty()
                        && (dir_leaf == wanted || dir_leaf.replace('_', "-") == wanted_norm))
            })
            .collect();
        if leaf_matches.len() == 1 {
            return Ok(leaf_matches[0].name.clone());
        }
        let available: Vec<&str> = self.packages.iter().map(|p| p.name.as_str()).collect();
        Err(HadronError::Config(format!(
            "target package '{wanted}' not found in workspace; available packages: [{}]",
            available.join(", ")
        )))
    }

    pub fn get_package(&self, canonical_name: &str) -> Option<&WorkspacePackageMeta> {
        self.packages.iter().find(|p| p.name == canonical_name)
    }
}

/// A single concurrent topological wavefront level-set (`Wavefront k`).
///
/// Every package inside `packages` has zero dependencies on any other package in the same level
/// or in later levels (`> k`), so sibling packages in `Wavefront k` may execute `Linac -> PS -> SPS`
/// concurrently over a shared `SuperBunchOverlay`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WavefrontLevel {
    pub wavefront_idx: usize,
    pub packages: Vec<WorkspacePackageMeta>,
}

/// Planned multi-bunch execution DAG across `1..=W` topological wavefronts (`D19`, `D19.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuperBunchPlan {
    pub wavefronts: Vec<WavefrontLevel>,
    /// Directed `(upstream_pkg, downstream_pkg)` edges across selected packages (sorted).
    pub edges: Vec<(String, String)>,
    /// Optional per-package focused sub-task briefs emitted by `SuperBunchPlanner` (`--wavefront auto`).
    #[serde(default)]
    pub sub_task_briefs: BTreeMap<String, String>,
    /// Deterministic per-package selection scores when planned via `D19.1` BM25 (`--wavefront auto`).
    #[serde(default)]
    pub package_scores: BTreeMap<String, f32>,
    /// Selection provenance (`"explicit"`, `"rfq_bm25"`, or `"llm_fallback"`).
    #[serde(default)]
    pub planner_source: Option<String>,
}

impl SuperBunchPlan {
    pub fn wavefront_names(&self) -> Vec<Vec<String>> {
        self.wavefronts
            .iter()
            .map(|wf| wf.packages.iter().map(|p| p.name.clone()).collect())
            .collect()
    }

    pub fn total_packages(&self) -> usize {
        self.wavefronts.iter().map(|wf| wf.packages.len()).sum()
    }
}

/// Partitions `selected_raw` workspace packages into deterministic Kahn topological level-sets
/// (`Wavefront 0 .. Wavefront W-1`), accounting for both direct and transitive workspace
/// dependencies while rejecting normal/build dependency cycles.
pub fn plan_kahn_wavefronts(
    dag: &WorkspaceDag,
    selected_raw: &[String],
    sub_task_briefs: BTreeMap<String, String>,
) -> Result<SuperBunchPlan> {
    if selected_raw.is_empty() {
        return Err(HadronError::Config(
            "plan_kahn_wavefronts requires at least 1 target package".to_string(),
        ));
    }

    // 1. Validate full workspace graph is acyclic on normal/build deps & build transitive reachability.
    let all_names: BTreeSet<String> = dag.packages.iter().map(|p| p.name.clone()).collect();
    let mut direct_deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for pkg in &dag.packages {
        let mut set = BTreeSet::new();
        for dep in &pkg.workspace_deps {
            if all_names.contains(dep) {
                if dep == &pkg.name {
                    return Err(HadronError::Config(format!(
                        "workspace dependency cycle detected: package '{}' depends on itself",
                        pkg.name
                    )));
                }
                set.insert(dep.clone());
            }
        }
        direct_deps.insert(pkg.name.clone(), set);
    }
    verify_workspace_acyclic(&all_names, &direct_deps)?;

    // 2. Canonicalize & deduplicate selected packages.
    let mut selected_set: BTreeSet<String> = BTreeSet::new();
    for raw in selected_raw {
        for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let canon = dag.resolve_package_name(part)?;
            selected_set.insert(canon);
        }
    }
    if selected_set.is_empty() {
        return Err(HadronError::Config(
            "no valid target packages specified after parsing package list".to_string(),
        ));
    }

    // 3. Compute transitive upstream dependencies within `selected_set` so `A <- B <- C` orders
    //    `A` before `C` even when `B` is omitted from `selected_set`.
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut downstream_adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for pkg in &selected_set {
        in_degree.insert(pkg.clone(), 0);
        downstream_adj.insert(pkg.clone(), BTreeSet::new());
    }

    let mut edges: Vec<(String, String)> = Vec::new();
    for pkg in &selected_set {
        let reachable_upstreams = compute_reachable_upstreams(pkg, &direct_deps);
        for up in reachable_upstreams {
            if up != *pkg && selected_set.contains(&up) {
                // Edge: `up -> pkg` (`up` must finish SPS before `pkg` enters Linac).
                if downstream_adj
                    .get_mut(&up)
                    .expect("seeded")
                    .insert(pkg.clone())
                {
                    *in_degree.get_mut(pkg).expect("seeded") += 1;
                    edges.push((up, pkg.clone()));
                }
            }
        }
    }
    edges.sort();

    // 4. Level-by-level Kahn topological peel (`Wavefront 0 .. W-1`).
    let mut remaining = selected_set.len();
    let mut current_ready: Vec<String> = in_degree
        .iter()
        .filter(|&(_, &deg)| deg == 0)
        .map(|(k, _)| k.clone())
        .collect();
    current_ready.sort();

    let mut wavefronts = Vec::new();
    let mut wf_idx = 0usize;

    while !current_ready.is_empty() {
        let mut next_ready = Vec::new();
        let mut level_metas = Vec::with_capacity(current_ready.len());

        for pkg_name in &current_ready {
            remaining -= 1;
            let meta = dag
                .get_package(pkg_name)
                .cloned()
                .expect("validated package exists in WorkspaceDag");
            level_metas.push(meta);

            if let Some(children) = downstream_adj.get(pkg_name) {
                for child in children {
                    let deg = in_degree.get_mut(child).expect("child in in_degree");
                    *deg -= 1;
                    if *deg == 0 {
                        next_ready.push(child.clone());
                    }
                }
            }
        }

        next_ready.sort();
        wavefronts.push(WavefrontLevel {
            wavefront_idx: wf_idx,
            packages: level_metas,
        });
        wf_idx += 1;
        current_ready = next_ready;
    }

    if remaining != 0 {
        return Err(HadronError::Config(
            "workspace dependency cycle detected among selected wavefront packages".to_string(),
        ));
    }

    Ok(SuperBunchPlan {
        wavefronts,
        edges,
        sub_task_briefs,
        package_scores: BTreeMap::new(),
        planner_source: None,
    })
}

/// Applies explicit cross-language `[workspace.polyglot] edges = [["upstream", "downstream"]]`
/// (`D23`) into `dag.packages[*].workspace_deps` prior to BM25 closure and Kahn topological sorting.
pub fn apply_polyglot_config_edges(
    dag: &mut WorkspaceDag,
    polyglot: &PolyglotWorkspaceConfig,
) -> Result<()> {
    for [raw_up, raw_down] in &polyglot.edges {
        if raw_up.trim().is_empty() || raw_down.trim().is_empty() {
            continue;
        }
        let up = dag.resolve_package_name(raw_up)?;
        let down = dag.resolve_package_name(raw_down)?;
        if up == down {
            return Err(HadronError::Config(format!(
                "[workspace.polyglot] self-edge on package '{up}' is invalid"
            )));
        }
        if let Some(pkg) = dag.packages.iter_mut().find(|p| p.name == down)
            && !pkg.workspace_deps.contains(&up)
        {
            pkg.workspace_deps.push(up);
            pkg.workspace_deps.sort();
            pkg.workspace_deps.dedup();
        }
    }
    Ok(())
}

/// Under `--wavefront auto` with `polyglot_order = "backend_first"` (`D23`), orders co-selected
/// backend (`Rust` / `Python`) packages in an earlier wavefront than `TypeScript` frontend/SDK
/// packages so backend wire contracts flow across `TT10` as `upstream_delta_skeletons`.
pub fn apply_polyglot_auto_backend_first(
    dag: &mut WorkspaceDag,
    selected_raw: &[String],
    polyglot: &PolyglotWorkspaceConfig,
) {
    if polyglot.polyglot_order != PolyglotOrder::BackendFirst {
        return;
    }
    let mut selected_canon = BTreeSet::new();
    for raw in selected_raw {
        for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(c) = dag.resolve_package_name(part) {
                selected_canon.insert(c);
            }
        }
    }
    let backends: Vec<String> = dag
        .packages
        .iter()
        .filter(|p| {
            selected_canon.contains(&p.name)
                && matches!(
                    p.language,
                    LanguageKind::Rust | LanguageKind::Python | LanguageKind::Go | LanguageKind::C
                )
        })
        .map(|p| p.name.clone())
        .collect();
    let frontends: Vec<String> = dag
        .packages
        .iter()
        .filter(|p| selected_canon.contains(&p.name) && p.language == LanguageKind::TypeScript)
        .map(|p| p.name.clone())
        .collect();
    if backends.is_empty() || frontends.is_empty() {
        return;
    }

    let mut direct_deps: BTreeMap<String, BTreeSet<String>> = dag
        .packages
        .iter()
        .map(|p| {
            (
                p.name.clone(),
                p.workspace_deps.iter().cloned().collect::<BTreeSet<_>>(),
            )
        })
        .collect();

    for fe in &frontends {
        for be in &backends {
            // Never introduce a cycle if an explicit edge already ordered `fe -> be`.
            let be_upstreams = compute_reachable_upstreams(be, &direct_deps);
            if be_upstreams.contains(fe) {
                continue;
            }
            if let Some(pkg) = dag.packages.iter_mut().find(|p| &p.name == fe)
                && !pkg.workspace_deps.contains(be)
            {
                pkg.workspace_deps.push(be.clone());
                pkg.workspace_deps.sort();
                pkg.workspace_deps.dedup();
            }
            if let Some(set) = direct_deps.get_mut(fe) {
                set.insert(be.clone());
            }
        }
    }
}

/// Output of the zero-LLM `D19.1` multi-field BM25 `--wavefront auto` package selector (`< 50 ms`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoWavefrontSelection {
    /// Canonical workspace package names selected for execution (empty strictly when `requires_llm_fallback` is `true`).
    pub selected_packages: Vec<String>,
    /// Weighted BM25F score per workspace package (rounded to 4 decimals for deterministic flight logs).
    pub package_scores: BTreeMap<String, f32>,
    /// `true` strictly when `max_score == 0.0` (zero package, symbol, stem, doc, or `--focus` overlap).
    pub requires_llm_fallback: bool,
}

const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;
const WEIGHT_PKG_IDENTITY: f64 = 3.5;
const WEIGHT_EXPORTED_SYMBOLS: f64 = 2.0;
const WEIGHT_MODULE_STEMS: f64 = 1.5;
const WEIGHT_DOCS_DESC: f64 = 1.0;
const KNEE_THRESHOLD_RATIO: f64 = 0.35;
const SHARED_UPSTREAM_RATIO: f64 = 0.20;

/// Selects workspace member packages deterministically in `< 50 ms` for `--wavefront auto` (`D19.1`)
/// using a 4-field BM25F scorer (`3.5x` package/slug/`--focus`, `2.0x` exported symbols, `1.5x` module
/// stems, `1.0x` manifest `description` + `//!` crate docs), `0.35 * max_score` knee selection,
/// `0.20 * max_score` shared-upstream library closure, and intermediate workspace bridge closure.
pub fn select_wavefront_packages_bm25(
    dag: &WorkspaceDag,
    task: &str,
    focus_paths: &[PathBuf],
    max_crates: usize,
) -> AutoWavefrontSelection {
    let n_pkgs = dag.packages.len();
    if n_pkgs == 0 {
        return AutoWavefrontSelection {
            selected_packages: Vec::new(),
            package_scores: BTreeMap::new(),
            requires_llm_fallback: true,
        };
    }
    if n_pkgs == 1 {
        let name = dag.packages[0].name.clone();
        let mut package_scores = BTreeMap::new();
        package_scores.insert(name.clone(), 1.0);
        return AutoWavefrontSelection {
            selected_packages: vec![name],
            package_scores,
            requires_llm_fallback: false,
        };
    }

    let cap = max_crates.max(1);
    let raw_query_tokens = tokenize_bm25_query(task);

    // Strip exact workspace package mentions (e.g. `hadron-cli`, `hadron_mcp`) case-insensitively
    // WHILE PRESERVING ORIGINAL CAMELCASE so `RunLeaderboard` still splits into `["run", "leaderboard", "runleaderboard"]`,
    // and naming `hadron-mcp` doesn't leak `"mcp"` into `hadron-cerebro`'s `McpStdioAdapter` symbols!
    let mut scrubbed_task = task.to_string();
    for pkg in &dag.packages {
        for alias in package_mention_aliases(pkg, &dag.packages) {
            let hy = alias.to_ascii_lowercase();
            let un = hy.replace('-', "_");
            scrubbed_task = strip_case_insensitive_bounded(&scrubbed_task, &hy);
            if un != hy {
                scrubbed_task = strip_case_insensitive_bounded(&scrubbed_task, &un);
            }
        }
    }
    let raw_content_tokens = tokenize_bm25_query(&scrubbed_task);

    // Identify universal workspace-prefix segments present in ALL package names (e.g., `"hadron"` across
    // `hadron-core`, `hadron-cli`, `hadron-mcp`, ...) so an abstract prompt mentioning only `"Hadron"`
    // yields `max_score == 0.0` rather than scoring every crate identically.
    let mut pkg_name_seg_df: BTreeMap<String, usize> = BTreeMap::new();
    for pkg in &dag.packages {
        let mut segs: BTreeSet<String> = pkg
            .name
            .split(['-', '_', '/', '.', '@'])
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| {
                s.len() >= 2
                    && !matches!(
                        s.as_str(),
                        "com" | "org" | "net" | "io" | "dev" | "example" | "github"
                    )
            })
            .collect();
        if let Some(dir_name) = pkg.crate_rel_dir.file_name().and_then(|n| n.to_str()) {
            for s in dir_name.split(['-', '_']) {
                let low = s.to_ascii_lowercase();
                if low.len() >= 2 {
                    segs.insert(low);
                }
            }
        }
        for s in segs {
            *pkg_name_seg_df.entry(s).or_insert(0) += 1;
        }
    }
    let universal_prefixes: BTreeSet<String> = pkg_name_seg_df
        .into_iter()
        .filter_map(|(seg, df)| (df == n_pkgs).then_some(seg))
        .collect();
    let slug_query_tokens: Vec<String> = raw_query_tokens
        .into_iter()
        .filter(|t| !universal_prefixes.contains(t))
        .collect();
    let content_query_tokens: Vec<String> = raw_content_tokens
        .into_iter()
        .filter(|t| !universal_prefixes.contains(t))
        .collect();

    // Detect `--focus` path pins inside specific member crates.
    let pinned_packages = detect_focus_pinned_packages(dag, focus_paths);

    // Build per-package token frequency bags across the 4 weighted fields.
    let mut slug_bags = Vec::with_capacity(n_pkgs);
    let mut symbol_bags = Vec::with_capacity(n_pkgs);
    let mut stem_bags = Vec::with_capacity(n_pkgs);
    let mut doc_bags = Vec::with_capacity(n_pkgs);

    for pkg in &dag.packages {
        let mut slugs: BTreeMap<String, usize> = BTreeMap::new();
        for seg in pkg.name.split(['-', '_', '/', '.', '@']) {
            let low = seg.to_ascii_lowercase();
            if low.len() >= 2
                && !matches!(
                    low.as_str(),
                    "com" | "org" | "net" | "io" | "dev" | "example" | "github"
                )
                && !universal_prefixes.contains(&low)
            {
                *slugs.entry(low).or_insert(0) += 1;
            }
        }
        if let Some(dir_name) = pkg.crate_rel_dir.file_name().and_then(|n| n.to_str()) {
            for seg in dir_name.split(['-', '_']) {
                let low = seg.to_ascii_lowercase();
                if low.len() >= 2 && !universal_prefixes.contains(&low) {
                    *slugs.entry(low).or_insert(0) += 1;
                }
            }
        }
        for bin in pkg.target_kind.bin_names() {
            for seg in bin.split(['-', '_']) {
                let low = seg.to_ascii_lowercase();
                if low.len() >= 2 && !universal_prefixes.contains(&low) {
                    *slugs.entry(low).or_insert(0) += 1;
                }
            }
        }
        slug_bags.push(slugs);

        let mut syms: BTreeMap<String, usize> = BTreeMap::new();
        for sym in &pkg.exported_symbols {
            for tok in split_identifier_tokens(sym) {
                *syms.entry(tok).or_insert(0) += 1;
            }
        }
        symbol_bags.push(syms);

        let mut stems: BTreeMap<String, usize> = BTreeMap::new();
        for stem in &pkg.module_stems {
            for tok in split_identifier_tokens(stem) {
                *stems.entry(tok).or_insert(0) += 1;
            }
        }
        stem_bags.push(stems);

        let mut docs: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(desc) = &pkg.description {
            for tok in tokenize_bm25_text(desc) {
                *docs.entry(tok).or_insert(0) += 1;
            }
        }
        if let Some(cdoc) = &pkg.crate_doc {
            for tok in tokenize_bm25_text(cdoc) {
                *docs.entry(tok).or_insert(0) += 1;
            }
        }
        doc_bags.push(docs);
    }

    let slug_scores = score_bm25_field(&slug_bags, &slug_query_tokens);
    let symbol_scores = score_bm25_field(&symbol_bags, &content_query_tokens);
    let stem_scores = score_bm25_field(&stem_bags, &content_query_tokens);
    let doc_scores = score_bm25_field(&doc_bags, &content_query_tokens);

    let unique_pkg_idf = positive_bm25_idf(n_pkgs, 1);
    let task_lower = task.to_ascii_lowercase();

    let mut raw_scores: BTreeMap<String, f64> = BTreeMap::new();
    let mut explicit_mentions: BTreeSet<String> = BTreeSet::new();
    let mut max_score = 0.0f64;

    for (idx, pkg) in dag.packages.iter().enumerate() {
        let is_mentioned = package_mention_aliases(pkg, &dag.packages)
            .iter()
            .any(|alias| contains_exact_package_mention(&task_lower, alias));
        if is_mentioned {
            explicit_mentions.insert(pkg.name.clone());
        }
        let exact_pkg_idf = if is_mentioned { unique_pkg_idf } else { 0.0 };
        let pkg_identity_score = slug_scores[idx].max(exact_pkg_idf);
        let mut total = WEIGHT_PKG_IDENTITY * pkg_identity_score
            + WEIGHT_EXPORTED_SYMBOLS * symbol_scores[idx]
            + WEIGHT_MODULE_STEMS * stem_scores[idx]
            + WEIGHT_DOCS_DESC * doc_scores[idx];

        if pinned_packages.contains(&pkg.name) {
            total += WEIGHT_PKG_IDENTITY * unique_pkg_idf * 1.5;
        }

        if total > max_score {
            max_score = total;
        }
        raw_scores.insert(pkg.name.clone(), total);
    }

    let package_scores: BTreeMap<String, f32> = raw_scores
        .iter()
        .map(|(k, &v)| (k.clone(), ((v * 10_000.0).round() / 10_000.0) as f32))
        .collect();

    if max_score <= f64::EPSILON && pinned_packages.is_empty() {
        return AutoWavefrontSelection {
            selected_packages: Vec::new(),
            package_scores,
            requires_llm_fallback: true,
        };
    }

    // Build workspace dependency lookup maps for upstream & bridge closure.
    let all_names: BTreeSet<String> = dag.packages.iter().map(|p| p.name.clone()).collect();
    let mut direct_deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for pkg in &dag.packages {
        let deps: BTreeSet<String> = pkg
            .workspace_deps
            .iter()
            .filter(|d| all_names.contains(*d) && *d != &pkg.name)
            .cloned()
            .collect();
        direct_deps.insert(pkg.name.clone(), deps);
    }
    let reachable_map: BTreeMap<String, BTreeSet<String>> = dag
        .packages
        .iter()
        .map(|p| {
            (
                p.name.clone(),
                compute_reachable_upstreams(&p.name, &direct_deps),
            )
        })
        .collect();

    // 1. Primary knee threshold (`0.35 * max_score`; tightened to `0.55 * max_score` for unmentioned
    //    tangent crates when the prompt explicitly names target packages) + `--focus` pins.
    let base_knee_floor = KNEE_THRESHOLD_RATIO * max_score;
    let unmentioned_knee_floor = if explicit_mentions.is_empty() {
        base_knee_floor
    } else {
        0.55 * max_score
    };
    let mut candidates: Vec<String> = dag
        .packages
        .iter()
        .filter(|p| {
            let sc = raw_scores.get(&p.name).copied().unwrap_or(0.0);
            pinned_packages.contains(&p.name)
                || (explicit_mentions.contains(&p.name) && sc >= base_knee_floor)
                || sc >= unmentioned_knee_floor
        })
        .map(|p| p.name.clone())
        .collect();

    candidates.sort_by(|a, b| {
        pinned_packages
            .contains(b)
            .cmp(&pinned_packages.contains(a))
            .then_with(|| {
                let sa = raw_scores.get(a).copied().unwrap_or(0.0);
                let sb = raw_scores.get(b).copied().unwrap_or(0.0);
                sb.total_cmp(&sa)
            })
            .then_with(|| a.cmp(b))
    });
    candidates.truncate(cap);

    let mut selected: BTreeSet<String> = candidates.into_iter().collect();
    let mut bridge_required: BTreeSet<String> = BTreeSet::new();

    // 2. Shared upstream library closure (`score >= 0.20 * max_score` when `>= 2` selected crates
    //    depend on an upstream `Lib` AND `selected` does not already include a shared upstream `Lib`).
    let shared_floor = SHARED_UPSTREAM_RATIO * max_score;
    let snapshot_selected: Vec<String> = selected.iter().cloned().collect();
    let already_has_shared_upstream = dag
        .packages
        .iter()
        .filter(|pkg| !pkg.target_kind.is_bin_only() && selected.contains(&pkg.name))
        .any(|pkg| {
            snapshot_selected
                .iter()
                .filter(|down| {
                    *down != &pkg.name
                        && reachable_map
                            .get(*down)
                            .is_some_and(|ups| ups.contains(&pkg.name))
                })
                .count()
                >= 2
        });

    if snapshot_selected.len() >= 2 && !already_has_shared_upstream && selected.len() < cap {
        let mut shared_upstreams: Vec<String> = dag
            .packages
            .iter()
            .filter(|pkg| !pkg.target_kind.is_bin_only() && !selected.contains(&pkg.name))
            .filter(|pkg| raw_scores.get(&pkg.name).copied().unwrap_or(0.0) >= shared_floor)
            .filter(|pkg| {
                let dep_count = snapshot_selected
                    .iter()
                    .filter(|down| {
                        reachable_map
                            .get(*down)
                            .is_some_and(|ups| ups.contains(&pkg.name))
                    })
                    .count();
                dep_count >= 2
            })
            .map(|p| p.name.clone())
            .collect();
        shared_upstreams.sort_by(|a, b| {
            let sa = raw_scores.get(a).copied().unwrap_or(0.0);
            let sb = raw_scores.get(b).copied().unwrap_or(0.0);
            sb.total_cmp(&sa).then_with(|| a.cmp(b))
        });
        if let Some(best_up) = shared_upstreams.into_iter().next() {
            selected.insert(best_up);
        }
    }

    // 3. Intermediate workspace bridge closure: if selected `down` transitively depends on selected `up`
    //    AND `down` has NO direct dependency edge to `up`, insert the highest-scoring shortest bridge chain.
    let pairs_snapshot: Vec<String> = selected.iter().cloned().collect();
    for down in &pairs_snapshot {
        let Some(reach_down) = reachable_map.get(down) else {
            continue;
        };
        let Some(direct_down) = direct_deps.get(down) else {
            continue;
        };
        for up in &pairs_snapshot {
            if down == up || !reach_down.contains(up) || direct_down.contains(up) {
                continue;
            }
            // Check whether `down` already reaches `up` purely through currently selected packages!
            if has_selected_dep_path(down, up, &selected, &direct_deps) {
                continue;
            }
            if let Some(bridges) = find_best_bridge_chain(down, up, &direct_deps, &raw_scores) {
                for b in bridges {
                    bridge_required.insert(b.clone());
                    selected.insert(b);
                }
            }
        }
    }

    // 4. Enforce `max_crates` ceiling while strictly preserving `--focus` pins & explicit package mentions
    //    ahead of bridge closure and lower-scoring candidates.
    if selected.len() > cap {
        let mut ordered: Vec<String> = selected.into_iter().collect();
        ordered.sort_by(|a, b| {
            pinned_packages
                .contains(b)
                .cmp(&pinned_packages.contains(a))
                .then_with(|| {
                    explicit_mentions
                        .contains(b)
                        .cmp(&explicit_mentions.contains(a))
                })
                .then_with(|| {
                    bridge_required
                        .contains(b)
                        .cmp(&bridge_required.contains(a))
                })
                .then_with(|| {
                    let sa = raw_scores.get(a).copied().unwrap_or(0.0);
                    let sb = raw_scores.get(b).copied().unwrap_or(0.0);
                    sb.total_cmp(&sa)
                })
                .then_with(|| a.cmp(b))
        });
        ordered.truncate(cap);
        ordered.sort();
        return AutoWavefrontSelection {
            selected_packages: ordered,
            package_scores,
            requires_llm_fallback: false,
        };
    }

    AutoWavefrontSelection {
        selected_packages: selected.into_iter().collect(),
        package_scores,
        requires_llm_fallback: false,
    }
}

fn positive_bm25_idf(n_docs: usize, doc_freq: usize) -> f64 {
    let n = n_docs as f64;
    let df = doc_freq as f64;
    (1.0 + ((n - df + 0.5) / (df + 0.5)).max(0.0)).ln()
}

fn score_bm25_field(bags: &[BTreeMap<String, usize>], query_tokens: &[String]) -> Vec<f64> {
    let n_docs = bags.len();
    let mut scores = vec![0.0f64; n_docs];
    if n_docs == 0 || query_tokens.is_empty() {
        return scores;
    }

    let doc_lens: Vec<usize> = bags.iter().map(|b| b.values().sum()).collect();
    let non_empty: Vec<usize> = doc_lens.iter().copied().filter(|&l| l > 0).collect();
    if non_empty.is_empty() {
        return scores;
    }
    let avgdl = (non_empty.iter().sum::<usize>() as f64 / non_empty.len() as f64).max(1.0);

    for term in query_tokens {
        let df = bags.iter().filter(|b| b.contains_key(term)).count();
        if df == 0 {
            continue;
        }
        let idf = positive_bm25_idf(n_docs, df);
        for (idx, bag) in bags.iter().enumerate() {
            let Some(&tf_raw) = bag.get(term) else {
                continue;
            };
            if tf_raw == 0 {
                continue;
            }
            let tf = tf_raw as f64;
            let dl = doc_lens[idx] as f64;
            let norm_denom = tf + BM25_K1 * (1.0 - BM25_B + BM25_B * (dl / avgdl));
            scores[idx] += idf * ((tf * (BM25_K1 + 1.0)) / norm_denom);
        }
    }
    scores
}

fn detect_focus_pinned_packages(dag: &WorkspaceDag, focus_paths: &[PathBuf]) -> BTreeSet<String> {
    let mut pinned = BTreeSet::new();
    for raw_focus in focus_paths {
        let s = raw_focus.to_string_lossy();
        let trimmed = s.trim().trim_start_matches("./");
        if trimmed.is_empty() {
            continue;
        }
        let norm = if let Ok(rel) = Path::new(trimmed).strip_prefix(&dag.workspace_root) {
            rel.to_path_buf()
        } else {
            PathBuf::from(trimmed)
        };

        // Prefer longest matching `crate_rel_dir` prefix so nested member dirs win over workspace root.
        let mut best_match: Option<(&str, usize)> = None;
        for pkg in &dag.packages {
            if !pkg.crate_rel_dir.as_os_str().is_empty() && norm.starts_with(&pkg.crate_rel_dir) {
                let len = pkg.crate_rel_dir.as_os_str().len();
                if best_match.is_none_or(|(_, best_len)| len > best_len) {
                    best_match = Some((&pkg.name, len));
                }
            } else if norm == pkg.entry_rel_path || norm == pkg.manifest_rel_path {
                best_match = Some((&pkg.name, usize::MAX));
            }
        }
        if let Some((pkg_name, _)) = best_match {
            pinned.insert(pkg_name.to_string());
        }
    }
    pinned
}

fn package_mention_aliases(
    pkg: &WorkspacePackageMeta,
    all_pkgs: &[WorkspacePackageMeta],
) -> Vec<String> {
    let mut aliases = vec![pkg.name.clone()];
    if !pkg.crate_rel_dir.as_os_str().is_empty() {
        let rel_s = pkg.crate_rel_dir.to_string_lossy().into_owned();
        if !aliases.contains(&rel_s) {
            aliases.push(rel_s);
        }
        if let Some(dir_leaf) = pkg.crate_rel_dir.file_name().and_then(|n| n.to_str())
            && dir_leaf.len() >= 3
            && !matches!(
                dir_leaf,
                "src"
                    | "pkg"
                    | "cmd"
                    | "app"
                    | "lib"
                    | "web"
                    | "internal"
                    | "services"
                    | "packages"
            )
            && all_pkgs
                .iter()
                .filter(|other| {
                    other.crate_rel_dir.file_name().and_then(|n| n.to_str()) == Some(dir_leaf)
                })
                .count()
                == 1
        {
            let dl = dir_leaf.to_string();
            if !aliases.contains(&dl) {
                aliases.push(dl);
            }
        }
    }
    if pkg.name.contains('/') {
        let leaf = go_module_short_name(&pkg.name);
        if leaf.len() >= 4
            && !matches!(leaf, "core" | "wire" | "main" | "common" | "util" | "types")
            && all_pkgs
                .iter()
                .filter(|other| go_module_short_name(&other.name) == leaf)
                .count()
                == 1
        {
            let lf = leaf.to_string();
            if !aliases.contains(&lf) {
                aliases.push(lf);
            }
        }
    }
    aliases
}

fn contains_exact_package_mention(task_lower: &str, pkg_name: &str) -> bool {
    let hy = pkg_name.to_ascii_lowercase();
    let un = hy.replace('-', "_");
    contains_token_bounded(task_lower, &hy) || (un != hy && contains_token_bounded(task_lower, &un))
}

fn strip_case_insensitive_bounded(text: &str, needle_lower: &str) -> String {
    if needle_lower.is_empty() || text.len() < needle_lower.len() {
        return text.to_string();
    }
    let low = text.to_ascii_lowercase();
    let bytes = low.as_bytes();
    let mut out = text.as_bytes().to_vec();
    let mut start = 0usize;
    while let Some(rel_pos) = low[start..].find(needle_lower) {
        let idx = start + rel_pos;
        let end = idx + needle_lower.len();
        let before_ok = idx == 0 || !is_ident_boundary_byte(bytes[idx - 1]);
        let after_ok = end == bytes.len() || !is_ident_boundary_byte(bytes[end]);
        if before_ok && after_ok {
            for b in &mut out[idx..end] {
                *b = b' ';
            }
            start = end;
        } else {
            start = idx + 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

fn contains_token_bounded(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0usize;
    while let Some(rel_pos) = haystack[start..].find(needle) {
        let idx = start + rel_pos;
        let end = idx + needle.len();
        let before_ok = idx == 0 || !is_ident_boundary_byte(bytes[idx - 1]);
        let after_ok = end == bytes.len() || !is_ident_boundary_byte(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn is_ident_boundary_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn has_selected_dep_path(
    start_down: &str,
    target_up: &str,
    selected: &BTreeSet<String>,
    direct_deps: &BTreeMap<String, BTreeSet<String>>,
) -> bool {
    let mut visited = BTreeSet::new();
    let mut q = VecDeque::new();
    q.push_back(start_down);
    visited.insert(start_down);

    while let Some(cur) = q.pop_front() {
        let Some(deps) = direct_deps.get(cur) else {
            continue;
        };
        for dep in deps {
            if dep == target_up {
                return true;
            }
            if selected.contains(dep) && visited.insert(dep.as_str()) {
                q.push_back(dep.as_str());
            }
        }
    }
    false
}

fn find_best_bridge_chain(
    start_down: &str,
    target_up: &str,
    direct_deps: &BTreeMap<String, BTreeSet<String>>,
    raw_scores: &BTreeMap<String, f64>,
) -> Option<Vec<String>> {
    // BFS over `down -> ... -> up` tracking all shortest paths and choosing highest aggregate BM25 score.
    let mut q: VecDeque<Vec<String>> = VecDeque::new();
    q.push_back(vec![start_down.to_string()]);
    let mut shortest_len: Option<usize> = None;
    let mut best_interiors: Option<(f64, Vec<String>)> = None;

    while let Some(path) = q.pop_front() {
        if let Some(limit) = shortest_len
            && path.len() > limit
        {
            continue;
        }
        let cur = path.last().expect("non-empty path");
        let Some(deps) = direct_deps.get(cur) else {
            continue;
        };
        for dep in deps {
            if path.contains(dep) {
                continue;
            }
            let mut next_path = path.clone();
            next_path.push(dep.clone());
            if dep == target_up {
                shortest_len = Some(next_path.len());
                let interiors: Vec<String> = next_path[1..next_path.len() - 1].to_vec();
                let score_sum: f64 = interiors
                    .iter()
                    .map(|p| raw_scores.get(p).copied().unwrap_or(0.0))
                    .sum();
                let replace = match &best_interiors {
                    None => true,
                    Some((best_s, best_p)) => {
                        score_sum > *best_s
                            || ((score_sum - *best_s).abs() <= 1e-9 && interiors < *best_p)
                    }
                };
                if replace {
                    best_interiors = Some((score_sum, interiors));
                }
            } else if shortest_len.is_none() {
                q.push_back(next_path);
            }
        }
    }
    best_interiors.map(|(_, v)| v)
}

fn tokenize_bm25_query(text: &str) -> Vec<String> {
    let mut out = tokenize_bm25_text(text);
    out.sort();
    out.dedup();
    out
}

fn tokenize_bm25_text(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw_word in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        if raw_word.is_empty() {
            continue;
        }
        for tok in split_identifier_tokens(raw_word) {
            tokens.push(tok);
        }
    }
    tokens
}

fn split_identifier_tokens(raw: &str) -> Vec<String> {
    // Strip leading `fn `, `struct `, `variant `, etc. if passed directly from ambient symbol markers.
    let ident = raw
        .split_whitespace()
        .last()
        .unwrap_or(raw)
        .trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if ident.is_empty() {
        return Vec::new();
    }

    let mut tokens = Vec::new();
    let collapsed: String = ident
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if is_informative_bm25_token(&collapsed) {
        tokens.push(collapsed);
    }

    for part in ident.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let part_low = part.to_ascii_lowercase();
        if is_informative_bm25_token(&part_low) {
            tokens.push(part_low);
        }
        for camel in split_camel_case(part) {
            let low = camel.to_ascii_lowercase();
            if is_informative_bm25_token(&low) {
                tokens.push(low);
            }
        }
    }
    tokens.sort();
    tokens.dedup();
    tokens
}

fn split_camel_case(segment: &str) -> Vec<&str> {
    let bytes = segment.as_bytes();
    if bytes.len() <= 1 {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let mut start = 0usize;
    for i in 1..bytes.len() {
        let prev = bytes[i - 1];
        let cur = bytes[i];
        let next_is_lower = i + 1 < bytes.len() && bytes[i + 1].is_ascii_lowercase();
        let boundary = (prev.is_ascii_lowercase() && cur.is_ascii_uppercase())
            || (prev.is_ascii_uppercase() && cur.is_ascii_uppercase() && next_is_lower)
            || is_digit_alpha_boundary(prev, cur);
        if boundary {
            parts.push(&segment[start..i]);
            start = i;
        }
    }
    if start > 0 && start < bytes.len() {
        parts.push(&segment[start..]);
    }
    parts
}

fn is_digit_alpha_boundary(prev: u8, next: u8) -> bool {
    (prev.is_ascii_digit() && next.is_ascii_alphabetic())
        || (prev.is_ascii_alphabetic() && next.is_ascii_digit())
}

fn is_informative_bm25_token(tok: &str) -> bool {
    const DOMAIN_TWO_CHAR: &[&str] = &[
        "ui", "ps", "s1", "s2", "s3", "s4", "s5", "rf", "io", "db", "3d",
    ];
    const STOPWORDS: &[&str] = &[
        "the",
        "and",
        "for",
        "with",
        "that",
        "this",
        "from",
        "into",
        "onto",
        "over",
        "under",
        "across",
        "between",
        "when",
        "where",
        "while",
        "should",
        "must",
        "will",
        "have",
        "has",
        "are",
        "was",
        "were",
        "not",
        "all",
        "any",
        "each",
        "both",
        "add",
        "implement",
        "build",
        "create",
        "update",
        "wire",
        "make",
        "new",
        "use",
        "using",
        "support",
        "clean",
        "zero",
        "pure",
        "rust",
        "crate",
        "crates",
        "package",
        "packages",
        "workspace",
        "module",
        "modules",
        "file",
        "files",
        "function",
        "functions",
        "struct",
        "structs",
        "enum",
        "enums",
        "trait",
        "traits",
        "type",
        "types",
        "test",
        "tests",
        "pub",
        "mod",
        "src",
        "lib",
        "main",
    ];
    if tok.len() < 2 {
        return false;
    }
    if tok.len() == 2 {
        return DOMAIN_TWO_CHAR.contains(&tok);
    }
    !STOPWORDS.contains(&tok)
}

fn verify_workspace_acyclic(
    all_names: &BTreeSet<String>,
    direct_deps: &BTreeMap<String, BTreeSet<String>>,
) -> Result<()> {
    // Kahn check over `up -> down`:
    let mut in_deg: BTreeMap<&str, usize> =
        all_names.iter().map(|s| (s.as_str(), 0usize)).collect();
    let mut down_map: BTreeMap<&str, Vec<&str>> =
        all_names.iter().map(|s| (s.as_str(), Vec::new())).collect();

    for (pkg, deps) in direct_deps {
        for up in deps {
            if let Some(slot) = in_deg.get_mut(pkg.as_str()) {
                *slot += 1;
            }
            if let Some(list) = down_map.get_mut(up.as_str()) {
                list.push(pkg.as_str());
            }
        }
    }

    let mut q: VecDeque<&str> = in_deg
        .iter()
        .filter_map(|(&k, &d)| (d == 0).then_some(k))
        .collect();
    let mut visited = 0usize;
    while let Some(u) = q.pop_front() {
        visited += 1;
        if let Some(children) = down_map.get(u) {
            for &v in children {
                let d = in_deg.get_mut(v).expect("in_deg slot");
                *d -= 1;
                if *d == 0 {
                    q.push_back(v);
                }
            }
        }
    }

    if visited != all_names.len() {
        let cyclic: Vec<&str> = in_deg
            .into_iter()
            .filter_map(|(k, d)| (d > 0).then_some(k))
            .collect();
        return Err(HadronError::Config(format!(
            "workspace dependency cycle detected involving packages: [{}]",
            cyclic.join(", ")
        )));
    }
    Ok(())
}

fn compute_reachable_upstreams(
    start: &str,
    direct_deps: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut visited = BTreeSet::new();
    let mut q = VecDeque::new();
    if let Some(initial) = direct_deps.get(start) {
        for dep in initial {
            if visited.insert(dep.clone()) {
                q.push_back(dep.clone());
            }
        }
    }
    while let Some(cur) = q.pop_front() {
        if let Some(nexts) = direct_deps.get(&cur) {
            for dep in nexts {
                if visited.insert(dep.clone()) {
                    q.push_back(dep.clone());
                }
            }
        }
    }
    visited
}

/// Abbreviates a Cargo package name for compact `hadron top` `PKG` badges
/// (e.g., `"hadron-core"` -> `"core"`, `"hadron-mcp"` -> `"mcp"`).
pub fn short_package_badge(package_name: &str) -> String {
    let stripped = package_name
        .strip_prefix("hadron-")
        .or_else(|| package_name.strip_prefix("hadron_"))
        .unwrap_or(package_name);
    if stripped.chars().count() <= 8 {
        stripped.to_string()
    } else {
        stripped.chars().take(8).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, bin_only: bool, deps: &[&str]) -> WorkspacePackageMeta {
        let rel_dir = PathBuf::from(format!("crates/{name}"));
        let entry = if bin_only {
            rel_dir.join("src/main.rs")
        } else {
            rel_dir.join("src/lib.rs")
        };
        let target_kind = if bin_only {
            CrateTargetKind::BinOnly {
                bin_names: vec![name.to_string()],
            }
        } else {
            CrateTargetKind::Lib {
                bin_names: Vec::new(),
            }
        };
        WorkspacePackageMeta {
            name: name.to_string(),
            manifest_rel_path: rel_dir.join("Cargo.toml"),
            crate_rel_dir: rel_dir,
            entry_rel_path: entry,
            target_kind,
            description: None,
            workspace_deps: deps.iter().map(|s| (*s).to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn kahn_wavefronts_partition_hadron_topology_and_preserve_transitive_order() {
        let dag = WorkspaceDag {
            workspace_root: PathBuf::from("/ws"),
            packages: vec![
                pkg("hadron-core", false, &[]),
                pkg("hadron-sandbox", false, &["hadron-core"]),
                pkg("hadron-tui", false, &["hadron-core"]),
                pkg(
                    "hadron-cli",
                    true,
                    &["hadron-core", "hadron-sandbox", "hadron-tui"],
                ),
                pkg("hadron-mcp", true, &["hadron-core", "hadron-sandbox"]),
            ],
        };

        // 1. Direct 2-wavefront split: `hadron-core` -> `{hadron-cli, hadron-mcp}`
        let plan = plan_kahn_wavefronts(
            &dag,
            &["hadron_mcp,hadron-core".into(), "hadron-cli".into()],
            BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(
            plan.wavefront_names(),
            vec![
                vec!["hadron-core".to_string()],
                vec!["hadron-cli".to_string(), "hadron-mcp".to_string()],
            ]
        );
        assert!(plan.wavefronts[1].packages[0].target_kind.is_bin_only());
        assert_eq!(
            plan.edges,
            vec![
                ("hadron-core".into(), "hadron-cli".into()),
                ("hadron-core".into(), "hadron-mcp".into()),
            ]
        );

        // 2. Transitive intermediate skip (`core <- mid <- leaf`, selecting only `core` + `leaf`):
        let trans_dag = WorkspaceDag {
            workspace_root: PathBuf::from("/ws"),
            packages: vec![
                pkg("core", false, &[]),
                pkg("mid", false, &["core"]),
                pkg("leaf", true, &["mid"]),
            ],
        };
        let trans_plan =
            plan_kahn_wavefronts(&trans_dag, &["leaf".into(), "core".into()], BTreeMap::new())
                .unwrap();
        assert_eq!(
            trans_plan.wavefront_names(),
            vec![vec!["core".to_string()], vec!["leaf".to_string()]]
        );
    }

    #[test]
    fn kahn_wavefronts_reject_dependency_cycles_and_unknown_packages() {
        let cyclic_dag = WorkspaceDag {
            workspace_root: PathBuf::from("/ws"),
            packages: vec![
                pkg("alpha", false, &["beta"]),
                pkg("beta", false, &["alpha"]),
            ],
        };
        let err =
            plan_kahn_wavefronts(&cyclic_dag, &["alpha".into()], BTreeMap::new()).unwrap_err();
        assert!(err.to_string().contains("cycle"));

        let ok_dag = WorkspaceDag {
            workspace_root: PathBuf::from("/ws"),
            packages: vec![pkg("hadron-core", false, &[])],
        };
        let missing =
            plan_kahn_wavefronts(&ok_dag, &["nonexistent".into()], BTreeMap::new()).unwrap_err();
        assert!(missing.to_string().contains("hadron-core"));
    }

    #[test]
    fn d19_1_bm25_selector_handles_shared_upstream_bridge_closure_focus_pins_and_abstract_fallback()
    {
        let mut p_core = pkg("hadron-core", false, &[]);
        p_core.exported_symbols = vec![
            "RunDossier".into(),
            "RunLeaderboard".into(),
            "LeaderboardRow".into(),
            "HudState".into(),
        ];
        p_core.module_stems = vec!["dossier".into(), "leaderboard".into(), "hud".into()];
        p_core.description = Some("Pure domain models, RunDossier, and VSM loops".into());

        let mut p_sandbox = pkg("hadron-sandbox", false, &["hadron-core"]);
        p_sandbox.exported_symbols = vec!["RfqIndexer".into(), "LandlockRunner".into()];
        p_sandbox.module_stems = vec!["rfq".into(), "ast_audit".into()];
        p_sandbox.description = Some("Git worktrees, Cargo Collimator, and Landlock".into());

        let mut p_tui = pkg("hadron-tui", false, &["hadron-core"]);
        p_tui.exported_symbols = vec!["render_synchrotron_hud".into(), "TuiRunner".into()];
        p_tui.module_stems = vec!["ui".into(), "runner".into()];
        p_tui.description = Some("4-pane ratatui Synchrotron HUD".into());

        let mut p_cli = pkg(
            "hadron-cli",
            true,
            &["hadron-core", "hadron-sandbox", "hadron-tui"],
        );
        p_cli.exported_symbols = vec!["Commands::Leaderboard".into(), "Commands::Dossier".into()];
        p_cli.module_stems = vec!["leaderboard_cmd".into()];
        p_cli.description = Some("Interactive and scriptable CLI".into());

        let mut p_mcp = pkg("hadron-mcp", true, &["hadron-core", "hadron-sandbox"]);
        p_mcp.exported_symbols = vec!["handle_leaderboard_status".into(), "hadron_poll".into()];
        p_mcp.module_stems = vec!["leaderboard_tool".into()];
        p_mcp.description = Some("JSON-RPC 2.0 MCP stdio server".into());

        let mut p_acp = pkg("hadron-acp", true, &["hadron-core", "hadron-sandbox"]);
        p_acp.exported_symbols = vec!["AcpServer".into()];
        p_acp.description = Some("Agent Client Protocol stdio server for Zed".into());

        let dag = WorkspaceDag {
            workspace_root: PathBuf::from("/ws"),
            packages: vec![p_core, p_sandbox, p_tui, p_cli, p_mcp, p_acp],
        };

        // 1. Multi-crate prompt naming `hadron-cli` + `hadron-mcp` alongside shared `RunLeaderboard` symbol
        //    pulls in `hadron-core` via `0.20 * max_score` shared-upstream closure, WITHOUT pulling in
        //    `hadron-sandbox` or `hadron-tui` (since both `hadron-cli` and `hadron-mcp` depend directly on `hadron-core`)!
        let t0 = std::time::Instant::now();
        let sel = select_wavefront_packages_bm25(
            &dag,
            "Add CSV export option to RunLeaderboard across hadron-cli and hadron-mcp",
            &[],
            4,
        );
        assert!(t0.elapsed() < std::time::Duration::from_millis(50));
        assert!(!sel.requires_llm_fallback);
        assert_eq!(
            sel.selected_packages,
            vec![
                "hadron-cli".to_string(),
                "hadron-core".to_string(),
                "hadron-mcp".to_string()
            ]
        );

        // 2. Single-crate prompt stays surgical (`hadron-tui` only) rather than fanning out unnecessarily.
        let single_sel = select_wavefront_packages_bm25(
            &dag,
            "Add compact sparkline border toggle to ratatui TuiRunner in hadron-tui",
            &[],
            4,
        );
        assert!(!single_sel.requires_llm_fallback);
        assert_eq!(single_sel.selected_packages, vec!["hadron-tui".to_string()]);

        // 3. `--focus` inside a crate pins it directly even when the prompt is generic!
        let pinned_sel = select_wavefront_packages_bm25(
            &dag,
            "Synthesize mysterious quantum widget",
            &[PathBuf::from("crates/hadron-acp/src/main.rs")],
            4,
        );
        assert!(!pinned_sel.requires_llm_fallback);
        assert_eq!(pinned_sel.selected_packages, vec!["hadron-acp".to_string()]);

        // 4. Completely abstract prompt (mentioning only shared workspace prefix `"Hadron"`) triggers
        //    `requires_llm_fallback = true` (`max_score == 0.0`).
        let abstract_sel = select_wavefront_packages_bm25(
            &dag,
            "Synthesize mysterious quantum widget in Hadron",
            &[],
            4,
        );
        assert!(abstract_sel.requires_llm_fallback);
        assert!(abstract_sel.selected_packages.is_empty());

        // 5. 3-tier bridge closure (`db-core <- service-mid <- api-bin` with NO direct `api-bin -> db-core` edge)
        //    automatically includes `service-mid`!
        let bridge_dag = WorkspaceDag {
            workspace_root: PathBuf::from("/ws"),
            packages: vec![
                pkg("db-core", false, &[]),
                pkg("service-mid", false, &["db-core"]),
                pkg("api-bin", true, &["service-mid"]),
            ],
        };
        let bridge_sel = select_wavefront_packages_bm25(
            &bridge_dag,
            "Expose quota record from db-core in api-bin",
            &[],
            4,
        );
        assert!(!bridge_sel.requires_llm_fallback);
        assert_eq!(
            bridge_sel.selected_packages,
            vec![
                "api-bin".to_string(),
                "db-core".to_string(),
                "service-mid".to_string()
            ]
        );

        // 6. Go URL module path (`example.com/pulse/wire` in `services/pulse-wire`) + TypeScript SDK
        //    (`pulse-sdk` in `packages/pulse-sdk`) matched by directory alias `pulse-wire`, skipping decoy!
        let mut go_wire = pkg("example.com/pulse/wire", false, &[]);
        go_wire.language = LanguageKind::Go;
        go_wire.crate_rel_dir = PathBuf::from("services/pulse-wire");
        go_wire.exported_symbols = vec!["WireMagic".into(), "WireVersion".into()];

        let mut ts_sdk = pkg("pulse-sdk", false, &[]);
        ts_sdk.language = LanguageKind::TypeScript;
        ts_sdk.crate_rel_dir = PathBuf::from("packages/pulse-sdk");
        ts_sdk.exported_symbols = vec!["WIRE_MAGIC".into()];

        let mut go_decoy = pkg("example.com/billing/decoy", false, &[]);
        go_decoy.language = LanguageKind::Go;
        go_decoy.crate_rel_dir = PathBuf::from("services/billing-decoy");
        go_decoy.exported_symbols = vec!["FormatCents".into()];

        let mixed_dag = WorkspaceDag {
            workspace_root: PathBuf::from("/ws"),
            packages: vec![go_decoy, go_wire, ts_sdk],
        };
        let mixed_sel = select_wavefront_packages_bm25(
            &mixed_dag,
            "Across pulse-wire (Go backend wire codec in services/pulse-wire) and pulse-sdk (Node 22 client SDK), implement binary PulseEnvelope codec",
            &[],
            4,
        );
        assert!(!mixed_sel.requires_llm_fallback);
        assert_eq!(
            mixed_sel.selected_packages,
            vec![
                "example.com/pulse/wire".to_string(),
                "pulse-sdk".to_string()
            ]
        );
    }
}
