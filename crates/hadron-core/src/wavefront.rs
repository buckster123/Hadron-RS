//! Multi-Bunch Cross-Crate Wavefront DAG Partitioning & Binary-Crate Target Models (`D19`).
//!
//! Computes deterministic Kahn topological level-sets (`Wavefront 0 .. Wavefront W-1`) over a
//! Cargo workspace's normal/build package dependency graph (`cargo metadata --no-deps`), handling
//! transitive intermediate crates cleanly, rejecting dependency cycles, and distinguishing
//! [`CrateTargetKind::Lib`] from [`CrateTargetKind::BinOnly`].

use crate::error::{HadronError, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePackageMeta {
    pub name: String,
    pub manifest_rel_path: PathBuf,
    pub crate_rel_dir: PathBuf,
    pub entry_rel_path: PathBuf,
    pub target_kind: CrateTargetKind,
    #[serde(default)]
    pub description: Option<String>,
    /// Direct normal/build dependencies on sibling workspace member packages (sorted, deduplicated).
    #[serde(default)]
    pub workspace_deps: Vec<String>,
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

/// Planned multi-bunch execution DAG across `1..=W` topological wavefronts (`D19`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuperBunchPlan {
    pub wavefronts: Vec<WavefrontLevel>,
    /// Directed `(upstream_pkg, downstream_pkg)` edges across selected packages (sorted).
    pub edges: Vec<(String, String)>,
    /// Optional per-package focused sub-task briefs emitted by `SuperBunchPlanner` (`--wavefront auto`).
    #[serde(default)]
    pub sub_task_briefs: BTreeMap<String, String>,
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
    })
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
}
