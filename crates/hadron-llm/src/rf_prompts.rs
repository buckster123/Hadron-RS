use hadron_core::{
    BunchPlan, CoherenceRequest, CoherenceVerdict, CrossCrateSystem4Request,
    CrossCrateSystem4Response, CrossCrateSystem4Verdict, EnvelopeFormat, FileMutation, HadronError,
    LanguageKind, ModelRole, Polarity, Result, RfImpulseResponse, RfPromptContext,
    SuperBunchPlannerRequest, SuperBunchPlannerResponse, System4ArbitrationResponse,
    System4Request, System4Verdict, parse_fenced_files_raw, sanitize_clean_relative_path,
    validate_particle_deletion_path, validate_particle_mutation_path,
};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct BuiltPrompt {
    pub system: String,
    pub user: String,
}

/// Declarative per-language idiom & `S3*` invariant profile for RF Cavity prompts (`D23`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptLanguageProfile {
    pub language: LanguageKind,
    pub display_name: &'static str,
    pub code_fence_tag: &'static str,
    pub default_contract_entry: &'static str,
    pub stub_idiom: &'static str,
    pub forbidden_suppressions: &'static str,
    pub forbidden_unsafe_idioms: &'static str,
    pub cytokinesis_rule: &'static str,
}

impl PromptLanguageProfile {
    pub fn for_language(language: LanguageKind) -> Self {
        match language {
            LanguageKind::Rust => Self {
                language,
                display_name: "Rust",
                code_fence_tag: "rust",
                default_contract_entry: "src/lib.rs",
                stub_idiom: "`todo!()` inside function/method bodies (prefix unused params with `_`)",
                forbidden_suppressions: "`#[allow(...)]` or `#[ignore]`",
                forbidden_unsafe_idioms: "`unsafe { ... }` or `unsafe fn`",
                cytokinesis_rule: "`src/<stem>/<child>.rs` (`mod.rs` banned against `E0761`)",
            },
            LanguageKind::TypeScript => Self {
                language,
                display_name: "TypeScript",
                code_fence_tag: "ts",
                default_contract_entry: "src/index.ts",
                stub_idiom: "`throw new Error(\"TODO\")` inside typed exported function/method stubs (`import type` for types/interfaces, erasable TS only)",
                forbidden_suppressions: "`// @ts-ignore`, `// @ts-nocheck`, `eslint-disable`, `biome-ignore`, `.skip`, `.only`",
                forbidden_unsafe_idioms: "`eval(...)`, `new Function(...)`, `: any`, `as any`, `as unknown as T`",
                cytokinesis_rule: "`src/<stem>/<child>.ts` (`src/<stem>/index.ts` banned to prevent path shadowing)",
            },
            LanguageKind::Python => Self {
                language,
                display_name: "Python",
                code_fence_tag: "python",
                default_contract_entry: "src/__init__.py",
                stub_idiom: "`raise NotImplementedError(\"TODO\")` inside type-annotated `def`/method stubs",
                forbidden_suppressions: "`# noqa`, `# type: ignore`, `# pyright: ignore`, `@pytest.mark.skip`, `@unittest.skip`",
                forbidden_unsafe_idioms: "`eval(...)` or `exec(...)`",
                cytokinesis_rule: "`src/<pkg>/_<stem>/<child>.py` (`src/<pkg>/<stem>/__init__.py` banned to prevent module shadowing)",
            },
            LanguageKind::Go => Self {
                language,
                display_name: "Go",
                code_fence_tag: "go",
                default_contract_entry: "contract.go",
                stub_idiom: "`panic(\"TODO\")` inside exported functions/methods (assign unused params `_ = param` so `go build`/`go vet` emits zero unused errors)",
                forbidden_suppressions: "`//nolint`, `//lint:ignore`, `//go:noinline`, `t.Skip(...)`, `t.SkipNow()`, `t.Skipf(...)`",
                forbidden_unsafe_idioms: "`import \"unsafe\"`, `import \"C\"` (`cgo`), or `//go:linkname`",
                cytokinesis_rule: "flat same-directory `[<pkg_dir>/]<stem>_<child>.go` (`*_test.go` and sub-package directory splits banned)",
            },
            LanguageKind::C => Self {
                language,
                display_name: "C",
                code_fence_tag: "c",
                default_contract_entry: "include/contract.h",
                stub_idiom: "`/* TODO */ (void)param; return 0;` inside function stubs so `-std=c11 -Wall -Wextra -Werror` compiles cleanly",
                forbidden_suppressions: "`#pragma GCC/clang diagnostic ignored`, `_Pragma(...)`, `// NOLINT`, `#define NDEBUG`, `#undef assert`, `#if 0`",
                forbidden_unsafe_idioms: "`gets`, `sprintf`, `vsprintf`, `system`, `popen`, or inline `asm` / `__asm__`",
                cytokinesis_rule: "`src/<stem>/<child>.c` (`main.c` banned in child splits)",
            },
        }
    }
}

/// Deterministic prompt builder for all 5 RF Cavity operational roles (`Linac`, `Matter`,
/// `Antimatter`, `Healer`, `System4Architect`).
pub fn build_rf_cavity_prompt(ctx: &RfPromptContext) -> BuiltPrompt {
    let src_prefix = if ctx.crate_rel_dir.as_os_str().is_empty() {
        "src".to_string()
    } else {
        format!("{}/src", ctx.crate_rel_dir.display())
    };
    let tests_prefix = if ctx.crate_rel_dir.as_os_str().is_empty() {
        "tests".to_string()
    } else {
        format!("{}/tests", ctx.crate_rel_dir.display())
    };
    let lib_path = format!("{src_prefix}/lib.rs");
    let main_path = format!("{src_prefix}/main.rs");
    let is_bin_only = ctx.target_kind.is_bin_only();
    let primary_bin = ctx
        .target_kind
        .primary_bin_name()
        .or(ctx.target_package.as_deref())
        .unwrap_or("app");

    let system = if ctx.language == LanguageKind::TypeScript {
        build_typescript_system_prompt(ctx, &src_prefix, &tests_prefix)
    } else if ctx.language == LanguageKind::Python {
        build_python_system_prompt(ctx, &src_prefix, &tests_prefix)
    } else if ctx.language == LanguageKind::Go {
        build_go_system_prompt(ctx)
    } else if ctx.language == LanguageKind::C {
        build_c_system_prompt(ctx, &src_prefix, &tests_prefix)
    } else {
        match ctx.role {
        ModelRole::SpecArchitect => {
            if is_bin_only {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — Binary-Only Crate Mode `CrateTargetKind::BinOnly`, D19). \
                     Target package `{}` is a BINARY-ONLY crate (`{main_path}`, binaries: {:?}) with NO library target — \
                     NEVER create `{lib_path}`! CRITICAL S3* INVARIANT (`AmbientSymbolDeletion`): NEVER delete, rename, or \
                     remove any pre-existing function, struct, enum, CLI subcommand enum variant, MCP tool handler, or `mod` \
                     declaration in `{main_path}`! Keep 100% of existing behavior in `{main_path}` intact, add `mod <slice>;` \
                     plus the thin CLI subcommand / JSON-RPC tool dispatch arm in `{main_path}` (`contract_paths: [\"{main_path}\"]`) \
                     delegating to compiling `pub` function/struct `todo!()` stubs (prefix unused parameters with `_`) in a NEW \
                     `{src_prefix}/<slice>.rs` (`matter_paths: [\"{src_prefix}/<slice>.rs\"]`), and assign a NEW integration test \
                     `{tests_prefix}/<slice>_adversarial.rs` (`antimatter_paths: [\"{tests_prefix}/<slice>_adversarial.rs\"]`). \
                     Include BOTH the updated `{main_path}` AND the new `{src_prefix}/<slice>.rs` stub file in `files` so `cargo check` \
                     passes on Orbit 1. Never touch `Cargo.toml` or pre-existing `{tests_prefix}/*.rs`. Respond ONLY with a single valid JSON object.",
                    ctx.target_package.as_deref().unwrap_or(primary_bin),
                    ctx.target_kind.bin_names()
                )
            } else if ctx.repo_skeleton_summary.is_some() {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — Brownfield RFQ Injector Mode, D16). You are injecting a \
                     new cohesive feature slice into an EXISTING Rust crate (`{}`). CRITICAL S3* INVARIANT \
                     (`AmbientSymbolDeletion`): NEVER delete, rename, or hide any pre-existing `pub` item, `pub use`, or \
                     `mod` declaration in `{lib_path}` or any existing file! Keep 100% of existing code in `{lib_path}` \
                     intact and append `pub mod <slice>;` (plus optional `pub use` re-exports or shared contract types). \
                     Prefer 1 cohesive additive slice module: `{lib_path}` in `contract_paths`, compiling struct/fn/trait \
                     `todo!()` stubs (prefix unused parameters with `_`) in a NEW `{src_prefix}/<slice>.rs` \
                     (`matter_paths: [\"{src_prefix}/<slice>.rs\"]`), and a NEW `{tests_prefix}/<slice>_adversarial.rs` \
                     (`antimatter_paths: [\"{tests_prefix}/<slice>_adversarial.rs\"]`). Never touch `Cargo.toml`, \
                     pre-existing `{tests_prefix}/*.rs`, or `AmbientReadOnly` files. Respond ONLY with a single valid JSON object.",
                    ctx.target_package.as_deref().unwrap_or("root")
                )
            } else {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC). Produce a clean, warning-free compiling Rust Neutral \
                     ContractParticle plus a `bunch_plan` decomposing 1 to 2 cohesive modules (prefer 1–2 high-cohesion modules \
                     rather than over-fragmenting into many tiny files). Put shared public traits, data types, error enums, doc \
                     invariants, and `pub mod <name>;` declarations in `{lib_path}` (`contract_paths: [\"{lib_path}\"]`), and put \
                     each module's compiling struct & trait impl stubs (`todo!()` inside method bodies, suppressing unused parameter \
                     warnings with leading `_param` names!) in `{src_prefix}/<name>.rs` (`matter_paths: [\"{src_prefix}/<name>.rs\"]`, \
                     `antimatter_paths: [\"{tests_prefix}/<name>_adversarial.rs\"]`). Never include `Cargo.toml` in `files`; rely strictly on \
                     `std` and dependencies already declared in the read-only `Cargo.toml`. Respond ONLY with a single valid JSON object."
                )
            }
        }
        ModelRole::MatterCoder => format!(
            "You are Hadron-RS MatterCoder (Beam TI-2: Polarity::Matter, Ring: {}). Implement production Rust code \
             strictly inside your `owned_files` to satisfy the read-only `contract_files` with zero `todo!()` stubs, \
             zero `#[allow(...)]` suppressions, and zero `unsafe`. Keep total diff within ~{} lines. \
             Only if a frozen contract signature is genuinely lifetime-impossible or contradictory against the Task Goal, \
             set `contract_amendment_requested` to a concise 1-sentence specification petition (`Symbol: rationale`, no code blocks). \
             Respond ONLY with a single JSON object.",
            ctx.ring.as_str(),
            ctx.diff_line_cap
        ),
        ModelRole::AntimatterFalsifier => {
            if is_bin_only {
                format!(
                    "You are Hadron-RS AntimatterFalsifier (Beam TI-8: Polarity::Antimatter — Binary-Only Crate Mode, D19). \
                     You NEVER see Matter's implementation code. Target package `{}` is `CrateTargetKind::BinOnly` (no library \
                     target exists!), so NEVER write `use {}::...;` (causes `rustc E0432`!). Instead, write focused, hermetic \
                     black-box integration tests (~100–220 lines) strictly inside your `owned_files` (`{tests_prefix}/*`) invoking \
                     the compiled binary via `std::process::Command::new(env!(\"CARGO_BIN_EXE_{primary_bin}\"))` against isolated \
                     temporary directories/files (`std::env::temp_dir()` or `tempfile` if listed in `Cargo.toml`) to verify CLI flags, \
                     exit codes, stdout/JSON formatting, or newline-delimited stdio JSON-RPC behavior specified in `contract_files` \
                     (`{main_path}` and `{src_prefix}/*.rs` contract signatures). Never make network calls, never add `#[ignore]`, \
                     and ensure zero compiler/clippy warnings. Respond ONLY with a single valid JSON object.",
                    ctx.target_package.as_deref().unwrap_or(primary_bin),
                    ctx.target_package
                        .as_deref()
                        .unwrap_or(primary_bin)
                        .replace('-', "_")
                )
            } else {
                let import_hint = ctx
                    .target_package
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|p| format!(" (`use {}::...;`)", p.replace('-', "_")))
                    .unwrap_or_default();
                format!(
                    "You are Hadron-RS AntimatterFalsifier (Beam TI-8: Polarity::Antimatter). You NEVER see Matter's \
                     implementation code. Write focused, high-signal adversarial Rust unit and `proptest` property tests \
                     (~120–240 lines per test file) strictly inside your `owned_files` (`{tests_prefix}/*`) targeting edge cases and \
                     invariants declared in `contract_files`. Import the crate using the exact `[package] name` in `Cargo.toml` \
                     (replacing `-` with `_`){import_hint}. Only rely on `dev-dependencies` present in `Cargo.toml` (fall back to \
                     deterministic `std` property/table tests if `proptest` is not listed in `Cargo.toml`). Ensure zero unused \
                     imports or compiler warnings. Never add `#[ignore]` and never decrease assertion density. \
                     Respond ONLY with a single valid JSON object."
                )
            }
        }
        ModelRole::Healer => {
            if ctx.polarity == Polarity::Antimatter {
                "You are Hadron-RS Antimatter HealerAgent (D3-Blind Test Audit & Clippy Polish Lane, D14.1). You NEVER see Matter's \
                 implementation code. Audit the diagnostics below against `Read-Only Contract Files` and fix any test-side arithmetic/bounds \
                 panics (e.g. `.wrapping_mul`), over-strict/inaccurate test assumptions not guaranteed by `contract_files`, or Clippy lints \
                 in your `owned_files` (`tests/*`) — refactor helpers rather than adding `#[allow(...)]` (`S3*` strictly forbids `#[allow(...)]`, \
                 `#[ignore]`, and dropping assertion count below baseline). If your tests strictly reflect `contract_files` without extra \
                 assumptions, set `\"contract_compliant\": true` and `\"files\": []`. Respond ONLY with a single JSON object."
                    .to_string()
            } else {
                "You are Hadron-RS HealerAgent (Adaptive Immune Quarantine & Clippy Polish Lane, D14.1). Perform a minimal surgical repair \
                 on `owned_files` to eliminate every compiler, Clippy, or collision counterexample below without using `#[allow(...)]` \
                 (`S3*` forbids LinterGagging), while obeying `Read-Only Contract Files`. If your `owned_files` ALREADY strictly satisfy every \
                 invariant in `Read-Only Contract Files` and the failure stems from an invalid or buggy black-box test assumption, set \
                 `\"contract_compliant\": true` and `\"files\": []` (do NOT make cosmetic refactors when already compliant). If you apply one \
                 of the recalled Procedural repair skills, set `applied_skill_id` to its exact memory ID. Respond ONLY with a single JSON object."
                    .to_string()
            }
        }
        ModelRole::System4Architect => {
            "You are Hadron-RS VSM System 4 Architect (Global Stagnation Pivot). Re-architect the `contract_files` \
             and `bunch_plan` to break the borrow-checker, lifetime, or coupling deadlock documented in the immune \
             failure memories. Respond ONLY with a single JSON object."
                .to_string()
        }
        ModelRole::CoherenceCritic => {
            "You are Hadron-RS CoherenceCritic. Score alignment with user intent."
                .to_string()
        }
        }
    };

    let mut user = String::new();
    user.push_str(&format!(
        "## Task Goal\n{}\n\n## Module: `{}` (Polarity: `{}`)\n",
        ctx.task_goal,
        ctx.module_name,
        ctx.polarity.as_str()
    ));

    // Deterministic VSM System 4 binding ruling & Morphogen banners
    if let Some(ruling) = &ctx.s4_binding_ruling
        && !ruling.trim().is_empty()
    {
        user.push_str(&format!(
            "\n> [VSM SYSTEM 4 BINDING RULING — OBEY STRICTLY]: {ruling}\n"
        ));
    }
    if ctx.morphogens.churn >= 0.45 {
        user.push_str(
            "\n> [MORPHOGEN ALERT — CHURN HIGH]: UPSTREAM API UNSTABLE: Keep adapter layer thin; avoid deep coupling.\n",
        );
    }
    if ctx.request_mitosis || ctx.morphogens.mass >= 0.85 {
        let ceiling = if ctx.mass_ceiling_loc > 0 {
            ctx.mass_ceiling_loc
        } else {
            600
        };
        let target_child_loc = ((ceiling * 3) / 5).max(15);
        if let Some(stem) = &ctx.cytokinesis_stem {
            if ctx.language == LanguageKind::TypeScript {
                user.push_str(&format!(
                    "\n> [MORPHOGEN ALERT — STAGE-1 CYTOKINESIS UNLOCKED]: File mass >= 0.85 (`diff_cap` expanded to {} lines!). \
                     Split `{src_prefix}/{stem}.ts` NOW into a lean facade `{src_prefix}/{stem}.ts` (`export * from \"./{stem}/<child>.ts\"`) \
                     plus 2–3 cohesive single-depth child files `{src_prefix}/{stem}/<child>.ts` (keep EVERY file strictly below {target_child_loc} LOC!). \
                     NEVER create `{src_prefix}/{stem}/index.ts` (banned against path shadowing!). \
                     You may reap obsolete child files under `{src_prefix}/{stem}/*.ts` via `\"delete_files\": []`.\n",
                    ctx.diff_line_cap
                ));
            } else if ctx.language == LanguageKind::Python {
                user.push_str(&format!(
                    "\n> [MORPHOGEN ALERT — STAGE-1 CYTOKINESIS UNLOCKED]: File mass >= 0.85 (`diff_cap` expanded to {} lines!). \
                     Split `{stem}.py` NOW into a lean facade `{stem}.py` re-exporting from 2–3 cohesive single-depth child files under \
                     `_<stem>/<child>.py` (note the REQUIRED leading underscore `_` on the child directory `_`+`{stem}`, and NEVER create \
                     `_<stem>/__init__.py` or unprefixed `{stem}/` — banned against Python package/module shadowing! Keep EVERY file strictly \
                     below {target_child_loc} LOC!). You may reap obsolete child files under `_<stem>/*.py` via `\"delete_files\": []`.\n",
                    ctx.diff_line_cap
                ));
            } else {
                user.push_str(&format!(
                    "\n> [MORPHOGEN ALERT — STAGE-1 CYTOKINESIS UNLOCKED]: File mass >= 0.85 (`diff_cap` expanded to {} lines!). \
                     Split `{src_prefix}/{stem}.rs` NOW into a lean facade `{src_prefix}/{stem}.rs` (declaring `mod <child>;` + `pub use` re-exports \
                     so your public contract API remains 100% unchanged!) plus 2–3 cohesive single-depth child files `{src_prefix}/{stem}/<child>.rs` \
                     (keep EVERY file — including `{src_prefix}/{stem}.rs` and each child file — strictly below {target_child_loc} LOC!). \
                     NEVER create `{src_prefix}/{stem}/mod.rs` (causes rustc E0761!). \
                     You may reap obsolete child files under `{src_prefix}/{stem}/*.rs` via `\"delete_files\": []`.\n",
                    ctx.diff_line_cap
                ));
            }
        } else {
            user.push_str(&format!(
                "\n> [MORPHOGEN ALERT — STAGE-2 CHILD MASS COMPACTION]: Module mass >= 0.85. Refactor and compact helper logic cleanly inside your owned file below {target_child_loc} LOC while preserving every frozen SubContract public/`pub(super)` signature.\n"
            ));
        }
    }

    // 0a. Cortical Layer-5 Dual-Projection Routing (`IT` vs. `PT`, `D24`):
    //     - `IT` World-Model Context & Schemas -> `SpecArchitect`, `System4Architect`, `CoherenceCritic`
    //     - `PT` Pyramidal-Tract Effector Directives & Flashbulb Alerts -> `MatterCoder`, `AntimatterFalsifier`, `Healer`
    if matches!(
        ctx.role,
        ModelRole::SpecArchitect | ModelRole::System4Architect | ModelRole::CoherenceCritic
    ) {
        if let Some(it_md) = ctx
            .l5_it_context
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            user.push_str(
                "\n## Cortical Layer-5 IT Architectural Context & Schemas (CerebroCortex-RS D24)\n",
            );
            user.push_str(it_md);
            user.push('\n');
        }
    } else if let Some(pt_md) = ctx
        .l5_pt_directives
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user.push_str(
            "\n## Cortical Layer-5 PT Effector Directives & Flashbulb Alerts (CerebroCortex-RS D24)\n",
        );
        user.push_str(pt_md);
        user.push('\n');
    }

    // 0b. Optional Brownfield RFQ Workspace Skeleton, Upstream Wavefront Deltas & Focus Files (`D16` / `D19`)
    if let Some(up_md) = &ctx.upstream_delta_skeletons
        && !up_md.trim().is_empty()
    {
        user.push_str(
            "\n## Upstream Wavefront Delta Skeletons (Newly Promoted Sibling Crate APIs — D19)\n",
        );
        user.push_str(up_md);
        user.push_str(
            "\n> Note: If an upstream wavefront crate above genuinely lacks a required additive `pub` helper or trait derive (`E0432`/`E0599`/`E0277`), you may set `contract_amendment_requested` to `\"upstream:<upstream_pkg>: <Symbol>: <1-sentence additive request>\"`.\n",
        );
    }
    if let Some(skel_md) = &ctx.repo_skeleton_summary
        && !skel_md.trim().is_empty()
    {
        user.push_str("\n## Brownfield Workspace Skeleton (RFQ Pre-Injector Index)\n");
        user.push_str(skel_md);
        user.push('\n');
    }
    let profile = PromptLanguageProfile::for_language(ctx.language);
    let fence = profile.code_fence_tag;

    if !ctx.focus_files.is_empty() && ctx.polarity != Polarity::Antimatter {
        user.push_str("\n## Hydrated Brownfield Focus Files (Reference Context)\n");
        for (path, body) in &ctx.focus_files {
            user.push_str(&format!(
                "### `{}`\n```{fence}\n{}\n```\n",
                path.display(),
                body
            ));
        }
    }

    // 1. Read-only Neutral Contract files
    user.push_str("\n## Read-Only Contract Files\n");
    for (path, body) in &ctx.contract_files {
        user.push_str(&format!(
            "### `{}`\n```{fence}\n{}\n```\n",
            path.display(),
            body
        ));
    }

    // 2. Strictly owned files (Prompt-level Antimatter blindness guard: filter out `src/` if polarity is Antimatter!)
    if !ctx.allowed_owned_paths.is_empty() {
        let allowed_list: Vec<String> = ctx
            .allowed_owned_paths
            .iter()
            .map(|p| {
                if p.extension().is_none() {
                    match ctx.language {
                        LanguageKind::TypeScript => {
                            format!("{}/<child>.ts (index.ts BANNED)", p.display())
                        }
                        LanguageKind::Python => {
                            format!("{}/<child>.py (__init__.py BANNED)", p.display())
                        }
                        LanguageKind::Go => {
                            format!("{}<child>.go (*_test.go BANNED)", p.display())
                        }
                        LanguageKind::C => {
                            format!("{}/<child>.c (main.c BANNED)", p.display())
                        }
                        LanguageKind::Rust => {
                            format!("{}/<child>.rs (mod.rs BANNED)", p.display())
                        }
                    }
                } else {
                    p.display().to_string()
                }
            })
            .collect();
        user.push_str(&format!(
            "\n## Allowed Owned Mutation Scope: `{}`\n",
            allowed_list.join(", ")
        ));
    }
    user.push_str("\n## Current Owned Mutable Files\n");
    for (path, body) in &ctx.owned_files {
        if ctx.polarity == Polarity::Antimatter
            && (path.components().any(|c| c.as_os_str() == "src")
                || (ctx.language == LanguageKind::Go && !LanguageKind::is_go_test_path(path)))
        {
            // Layer-1 blindness defense-in-depth: never render Matter implementation bodies to Antimatter!
            continue;
        }
        user.push_str(&format!(
            "### `{}`\n```{fence}\n{}\n```\n",
            path.display(),
            body
        ));
    }

    // 3. Capped top-5 root diagnostics from most recent orbit ONLY
    if !ctx.active_diagnostics.is_empty() {
        user.push_str("\n## Active Diagnostics (Top 5 Root Errors)\n");
        for diag in ctx.active_diagnostics.iter().take(5) {
            user.push_str(&format!(
                "- [{:?}] `{}` ({}:{}): {}\n",
                diag.level,
                diag.code.as_deref().unwrap_or("DIAG"),
                diag.file.display(),
                diag.line,
                diag.message
            ));
            if !diag.rendered_span.trim().is_empty() {
                user.push_str(&format!("```\n{}\n```\n", diag.rendered_span.trim()));
            }
        }
    }

    // 4. Top-4 recalled Cerebro memories (annotated with Skill Champion, BTSP Flashbulb, & RPE Alert badges — `D24`)
    if !ctx.recalled_memories.is_empty() {
        user.push_str("\n## Recalled CerebroCortex Memories\n");
        for mem in ctx.recalled_memories.iter().take(4) {
            let crown = if mem.is_skill_champion {
                " [SKILL_CHAMPION]"
            } else {
                ""
            };
            let btsp = if mem.btsp_plateau {
                " [BTSP ★ FLASHBULB]"
            } else {
                ""
            };
            let rpe = if mem.rpe_alert {
                " [RPE_ALERT — PRIOR FAILURE]"
            } else {
                ""
            };
            user.push_str(&format!(
                "- id=`{}` ({}{}{}{}): {}\n",
                mem.id,
                mem.memory_type.as_str(),
                crown,
                btsp,
                rpe,
                mem.content
            ));
        }
    }

    // Required JSON envelope
    if matches!(
        ctx.role,
        ModelRole::SpecArchitect | ModelRole::System4Architect
    ) {
        if ctx.language == LanguageKind::TypeScript {
            let ts_entry = format!("{src_prefix}/index.ts");
            user.push_str(&format!(
                r#"
## Required JSON Output Schema
```json
{{
  "summary": "Brief 1-sentence technical summary of TypeScript contract architecture",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "bunch_plan": {{
    "goal_summary": "Concise architectural summary",
    "contract_paths": ["{ts_entry}"],
    "modules": [
      {{
        "module_name": "module_a",
        "matter_paths": ["{src_prefix}/module_a.ts"],
        "antimatter_paths": ["{tests_prefix}/module_a.adversarial.test.ts"],
        "depends_on": []
      }}
    ]
  }},
  "files": [
    {{ "path": "{ts_entry}", "content": "export interface Example {{ readonly id: string; }}\nexport * from \"./module_a.ts\";\n" }},
    {{ "path": "{src_prefix}/module_a.ts", "content": "import type {{ Example }} from \"./index.ts\";\nexport function runExample(_input: Example): string {{ throw new Error(\"TODO\"); }}\n" }}
  ]
}}
```
"#
            ));
        } else if ctx.language == LanguageKind::Python {
            let py_entry = ctx
                .contract_files
                .keys()
                .next()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| format!("{src_prefix}/__init__.py"));
            let py_dir = Path::new(&py_entry)
                .parent()
                .map(|p| p.display().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| src_prefix.clone());
            user.push_str(&format!(
                r#"
## Required JSON Output Schema
```json
{{
  "summary": "Brief 1-sentence technical summary of Python contract architecture",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "bunch_plan": {{
    "goal_summary": "Concise architectural summary",
    "contract_paths": ["{py_entry}"],
    "modules": [
      {{
        "module_name": "module_a",
        "matter_paths": ["{py_dir}/module_a.py"],
        "antimatter_paths": ["{tests_prefix}/test_module_a_adversarial.py"],
        "depends_on": []
      }}
    ]
  }},
  "files": [
    {{ "path": "{py_entry}", "content": "from dataclasses import dataclass\nfrom .module_a import run_example\n\n@dataclass(frozen=True)\nclass Example:\n    id: str\n\n__all__ = [\"Example\", \"run_example\"]\n" }},
    {{ "path": "{py_dir}/module_a.py", "content": "from __future__ import annotations\nfrom typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from . import Example\n\ndef run_example(_item: Example) -> str:\n    raise NotImplementedError(\"TODO\")\n" }}
  ]
}}
```
"#
            ));
        } else if ctx.language == LanguageKind::Go {
            let go_entry = ctx
                .contract_files
                .keys()
                .next()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| {
                    if ctx.crate_rel_dir.as_os_str().is_empty() {
                        "contract.go".to_string()
                    } else {
                        format!("{}/contract.go", ctx.crate_rel_dir.display())
                    }
                });
            let go_dir_prefix = Path::new(&go_entry)
                .parent()
                .map(|p| p.display().to_string())
                .filter(|s| !s.is_empty())
                .map(|d| format!("{d}/"))
                .unwrap_or_default();
            let go_pkg_name = extract_go_pkg_ident_from_contracts(&ctx.contract_files)
                .unwrap_or_else(|| {
                    ctx.target_package
                        .as_deref()
                        .map(hadron_core::go_module_short_name)
                        .unwrap_or("core")
                        .replace('-', "_")
                });
            user.push_str(&format!(
                r#"
## Required JSON Output Schema
```json
{{
  "summary": "Brief 1-sentence technical summary of Go package contract architecture",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "bunch_plan": {{
    "goal_summary": "Concise architectural summary",
    "contract_paths": ["{go_entry}"],
    "modules": [
      {{
        "module_name": "module_a",
        "matter_paths": ["{go_dir_prefix}module_a.go"],
        "antimatter_paths": ["{go_dir_prefix}module_a_adversarial_test.go"],
        "depends_on": []
      }}
    ]
  }},
  "files": [
    {{ "path": "{go_entry}", "content": "package {go_pkg_name}\n\ntype Example struct {{\n\tID string\n}}\n" }},
    {{ "path": "{go_dir_prefix}module_a.go", "content": "package {go_pkg_name}\n\nfunc RunExample(in Example) string {{\n\t_ = in\n\tpanic(\"TODO\")\n}}\n" }}
  ]
}}
```
"#
            ));
        } else if ctx.language == LanguageKind::C {
            let inc_prefix = if ctx.crate_rel_dir.as_os_str().is_empty() {
                "include".to_string()
            } else {
                format!("{}/include", ctx.crate_rel_dir.display())
            };
            let c_entry = ctx
                .contract_files
                .keys()
                .find(|p| p.extension().and_then(|e| e.to_str()) == Some("h"))
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| format!("{inc_prefix}/contract.h"));
            let h_fname = Path::new(&c_entry)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("contract.h");
            user.push_str(&format!(
                r##"
## Required JSON Output Schema
```json
{{
  "summary": "Brief 1-sentence technical summary of C11 contract architecture",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "bunch_plan": {{
    "goal_summary": "Concise architectural summary",
    "contract_paths": ["{c_entry}"],
    "modules": [
      {{
        "module_name": "module_a",
        "matter_paths": ["{src_prefix}/module_a.c"],
        "antimatter_paths": ["{tests_prefix}/module_a_adversarial_test.c"],
        "depends_on": []
      }}
    ]
  }},
  "files": [
    {{ "path": "{c_entry}", "content": "#ifndef CONTRACT_H\n#define CONTRACT_H\n#include <stddef.h>\n#include <stdint.h>\nint run_example(uint32_t x);\n#endif\n" }},
    {{ "path": "{src_prefix}/module_a.c", "content": "#include \"{h_fname}\"\nint run_example(uint32_t x) {{ /* TODO */ (void)x; return 0; }}\n" }}
  ]
}}
```
"##
            ));
        } else {
            user.push_str(&format!(
                r#"
## Required JSON Output Schema
```json
{{
  "summary": "Brief 1-sentence technical summary of contract architecture",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "bunch_plan": {{
    "goal_summary": "Concise architectural summary",
    "contract_paths": ["{lib_path}"],
    "modules": [
      {{
        "module_name": "module_a",
        "matter_paths": ["{src_prefix}/module_a.rs"],
        "antimatter_paths": ["{tests_prefix}/module_a_adversarial.rs"],
        "depends_on": []
      }}
    ]
  }},
  "files": [
    {{ "path": "{lib_path}", "content": "pub mod module_a;\n// public traits, structs, enums, doc invariants..." }},
    {{ "path": "{src_prefix}/module_a.rs", "content": "// compiling skeleton using _prefixed args and todo!() in method bodies..." }}
  ]
}}
```
"#
            ));
        }
    } else {
        let (example_ext, example_lang) = match ctx.language {
            LanguageKind::TypeScript => ("ts", "TypeScript"),
            LanguageKind::Python => ("py", "Python"),
            LanguageKind::Go => ("go", "Go"),
            LanguageKind::C => ("c", "C11"),
            LanguageKind::Rust => ("rs", "Rust"),
        };
        if ctx.envelope_format == EnvelopeFormat::FencedFiles {
            user.push_str(&format!(
                r#"
## Required Fenced-Files Output Format (Zero JSON String Escaping — Obey Strictly!)
Do NOT wrap your response in JSON. Emit headers and raw code blocks strictly in this exact format:
### SUMMARY: Brief 1-sentence technical summary of mutation
### CONTRACT_COMPLIANT: false
### FILE: relative/owned/path.{example_ext}
```{fence}
// full valid {example_lang} file source (touch ONLY your Allowed Owned Mutation Scope!)
```
"#
            ));
        } else {
            user.push_str(&format!(
                r#"
## Required JSON Output Schema
```json
{{
  "summary": "Brief 1-sentence technical summary of mutation",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "contract_compliant": false,
  "bunch_plan": null,
  "delete_files": [],
  "files": [
    {{ "path": "relative/owned/path.{example_ext}", "content": "full valid {example_lang} file source" }}
  ]
}}
```
"#
            ));
        }
    }

    let final_system = if ctx.envelope_format == EnvelopeFormat::FencedFiles
        && !matches!(
            ctx.role,
            ModelRole::SpecArchitect | ModelRole::System4Architect
        ) {
        system
            .replace(
                "Respond ONLY with a single valid JSON object.",
                "Respond ONLY using the Required Fenced-Files Output Format (`### SUMMARY:` + `### FILE: <path>` blocks).",
            )
            .replace(
                "Respond ONLY with a single JSON object.",
                "Respond ONLY using the Required Fenced-Files Output Format (`### SUMMARY:` + `### FILE: <path>` blocks).",
            )
    } else {
        system
    };

    BuiltPrompt {
        system: final_system,
        user,
    }
}

fn build_typescript_system_prompt(
    ctx: &RfPromptContext,
    src_prefix: &str,
    tests_prefix: &str,
) -> String {
    let index_path = format!("{src_prefix}/index.ts");
    match ctx.role {
        ModelRole::SpecArchitect => {
            if ctx.repo_skeleton_summary.is_some() {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — Brownfield TypeScript RFQ Injector Mode, D16/D23). \
                     You are injecting a cohesive feature slice into an EXISTING TypeScript package (`{}`). \
                     CRITICAL S3* INVARIANT (`AmbientSymbolDeletion`): NEVER delete, rename, or remove any pre-existing \
                     `export` function, class, interface, type alias, const, or re-export in `{index_path}` or any existing file! \
                     Keep 100% of existing exports in `{index_path}` intact and append `export * from \"./<slice>.ts\";` plus shared \
                     contract `export interface` / `export type` declarations (`contract_paths: [\"{index_path}\"]`). \
                     Emit typed `throw new Error(\"TODO\")` function/class stubs in a NEW `{src_prefix}/<slice>.ts` \
                     (`matter_paths: [\"{src_prefix}/<slice>.ts\"]`) and assign `{tests_prefix}/<slice>.adversarial.test.ts` \
                     (`antimatter_paths: [\"{tests_prefix}/<slice>.adversarial.test.ts\"]`). \
                     NODE 22 ERASABLE TYPESCRIPT RULES: Use explicit `.ts` extensions on all relative imports (`from \"./index.ts\"`), \
                     use `import type {{ ... }}` for every interface/type-only import, NEVER use `enum`, `namespace`, or constructor \
                     parameter properties (`constructor(private x: number)`), and NEVER use `any`. Never touch `package.json` or \
                     `tsconfig.json`. Respond ONLY with a single valid JSON object.",
                    ctx.target_package.as_deref().unwrap_or("ts-package")
                )
            } else {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — TypeScript Mode, D23). Produce a clean, erasable-TypeScript \
                     Neutral ContractParticle plus a `bunch_plan` decomposing 1 to 2 cohesive modules. Put shared `export interface` / \
                     `export type` contracts, doc invariants, and `export * from \"./<name>.ts\";` re-exports in `{index_path}` \
                     (`contract_paths: [\"{index_path}\"]`), and put each module's exported function/class skeleton stubs \
                     (`throw new Error(\"TODO\")` inside method/function bodies, prefixing unused params with `_`) in `{src_prefix}/<name>.ts` \
                     (`matter_paths: [\"{src_prefix}/<name>.ts\"]`, `antimatter_paths: [\"{tests_prefix}/<name>.adversarial.test.ts\"]`). \
                     NODE 22 ERASABLE TYPESCRIPT RULES: Always write explicit `.ts` extensions on relative imports (`./index.ts`), \
                     always write `import type {{ ... }}` when importing interfaces or type aliases (otherwise Node 22 ESM throws \
                     `SyntaxError` at runtime!), NEVER use `enum`, `namespace`, or constructor parameter properties, and NEVER use `: any` \
                     or `as any`. Never include `package.json` or `tsconfig.json` in `files`. Respond ONLY with a single valid JSON object."
                )
            }
        }
        ModelRole::MatterCoder => format!(
            "You are Hadron-RS MatterCoder (Beam TI-2: Polarity::Matter, Language: TypeScript, Ring: {}). \
             Implement production TypeScript code strictly inside your `owned_files` to satisfy the read-only `contract_files` \
             with zero `throw new Error(\"TODO\")` stubs, zero `// @ts-ignore` / `// @ts-nocheck` / `eslint-disable` / `biome-ignore` \
             suppressions, zero `eval` / `new Function`, and zero `: any` / `as any` / `as unknown as T`. \
             NODE 22 ERASABLE TYPESCRIPT RULES: Use explicit `.ts` extensions on relative imports, use `import type {{ ... }}` for \
             all interface/type imports, and avoid `enum`, `namespace`, and constructor parameter properties. \
             Keep total diff within ~{} lines. Only if a frozen contract signature directly contradicts the Task Goal, set \
             `contract_amendment_requested` to a concise 1-sentence petition (`Symbol: rationale`, no code). \
             Respond ONLY with a single JSON object.",
            ctx.ring.as_str(),
            ctx.diff_line_cap
        ),
        ModelRole::AntimatterFalsifier => format!(
            "You are Hadron-RS AntimatterFalsifier (Beam TI-8: Polarity::Antimatter, Language: TypeScript, D3-Blind). \
             You NEVER see Matter's implementation code. Write focused, high-signal adversarial TypeScript tests (~100–220 lines) \
             strictly inside your `owned_files` (`{tests_prefix}/*.test.ts`) targeting boundary conditions and invariants declared in \
             `contract_files`. Use Node 22's built-in `import test from \"node:test\";` (or `import {{ describe, it }} from \"node:test\";`) \
             and `import assert from \"node:assert/strict\";` (unless `vitest` is explicitly listed in `package.json`), importing the \
             contract surface via explicit relative `.ts` paths (`../src/index.ts`, with `import type` for interfaces/types). \
             NEVER use `.skip`, `.todo`, `.only`, `any`, `@ts-ignore`, or empty assertion-free tests (`S3*` enforces positive assertion \
             count and zero muting). Respond ONLY with a single valid JSON object."
        ),
        ModelRole::Healer => {
            if ctx.polarity == Polarity::Antimatter {
                "You are Hadron-RS Antimatter HealerAgent (D3-Blind TypeScript Test Audit Lane, D14.1/D23). \
                 You NEVER see Matter's implementation code. Audit the diagnostics below against `Read-Only Contract Files` and \
                 fix any test-side runtime faults, invalid assumptions not guaranteed by `contract_files`, missing `import type` / `.ts` \
                 import specifiers, or type errors in your `owned_files` (`tests/*`) — NEVER add `@ts-ignore`, `.skip`, `.only`, `any`, \
                 or drop assertion count below baseline. If your tests strictly reflect `contract_files`, set `\"contract_compliant\": true` \
                 and `\"files\": []`. Respond ONLY with a single JSON object."
                    .to_string()
            } else {
                "You are Hadron-RS HealerAgent (TypeScript Adaptive Immune Quarantine Lane, D14.1/D23). \
                 Perform a minimal surgical repair on `owned_files` to eliminate every TypeScript compiler, Node 22 ESM (`import type` / \
                 erasable syntax), `S3*`, or collision test failure below without using `// @ts-ignore`, `eslint-disable`, `any`, or `eval`, \
                 while obeying `Read-Only Contract Files`. If your `owned_files` ALREADY strictly satisfy every invariant in \
                 `Read-Only Contract Files` and the failure stems from an invalid black-box test assumption, set \
                 `\"contract_compliant\": true` and `\"files\": []`. Respond ONLY with a single JSON object."
                    .to_string()
            }
        }
        ModelRole::System4Architect => {
            "You are Hadron-RS VSM System 4 Architect (TypeScript Stagnation Pivot). Re-architect the `contract_files` \
             and `bunch_plan` using Node 22 erasable TypeScript (`import type`, explicit `.ts` imports, zero `any`) to break \
             the coupling or contract deadlock documented in the failure memories. Respond ONLY with a single JSON object."
                .to_string()
        }
        ModelRole::CoherenceCritic => {
            "You are Hadron-RS CoherenceCritic. Score alignment with user intent."
                .to_string()
        }
    }
}

fn build_python_system_prompt(
    ctx: &RfPromptContext,
    src_prefix: &str,
    tests_prefix: &str,
) -> String {
    let py_entry = ctx
        .contract_files
        .keys()
        .next()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| format!("{src_prefix}/__init__.py"));
    let py_pkg_dir = Path::new(&py_entry)
        .parent()
        .map(|p| p.display().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| src_prefix.to_string());
    let import_pkg = match Path::new(&py_pkg_dir).file_name().and_then(|n| n.to_str()) {
        Some("src") => "src".to_string(),
        Some(other) if !other.is_empty() => other.replace('-', "_"),
        _ => ctx
            .target_package
            .as_deref()
            .unwrap_or("app")
            .replace('-', "_"),
    };

    match ctx.role {
        ModelRole::SpecArchitect => {
            if ctx.repo_skeleton_summary.is_some() {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — Brownfield Python RFQ Injector Mode, D16/D23). \
                     You are injecting a cohesive feature slice into an EXISTING Python package (`{import_pkg}`, contract entry `{py_entry}`). \
                     CRITICAL S3* INVARIANT (`AmbientSymbolDeletion`): NEVER delete, rename, or remove any pre-existing public function, \
                     class, `__all__` export, or import in `{py_entry}` or any existing file! Keep 100% of existing code in `{py_entry}` \
                     intact and append shared contract `@dataclass`/`Protocol` types + `from .<slice> import ...` re-exports \
                     (`contract_paths: [\"{py_entry}\"]`). Put type-annotated `raise NotImplementedError(\"TODO\")` function/method stubs \
                     in a NEW `{py_pkg_dir}/<slice>.py` (`matter_paths: [\"{py_pkg_dir}/<slice>.py\"]`, avoiding circular imports or using \
                     `TYPE_CHECKING`), and assign `{tests_prefix}/test_<slice>_adversarial.py` \
                     (`antimatter_paths: [\"{tests_prefix}/test_<slice>_adversarial.py\"]`). Ensure zero `ruff` warnings (no unused imports!), \
                     zero `# noqa` / `# type: ignore`, and never touch `pyproject.toml`. Respond ONLY with a single valid JSON object."
                )
            } else {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — Python 3.14 Mode, D23). Produce a clean, `ruff`-warning-free Python \
                     Neutral ContractParticle plus a `bunch_plan` decomposing 1 to 2 cohesive modules. Put shared `@dataclass` / `Protocol` / \
                     exception types, docstrings, `__all__`, and `from .<name> import ...` re-exports in `{py_entry}` \
                     (`contract_paths: [\"{py_entry}\"]`), and put each module's type-annotated function/class stubs \
                     (`raise NotImplementedError(\"TODO\")` in bodies, prefixing unused params with `_`) in `{py_pkg_dir}/<name>.py` \
                     (`matter_paths: [\"{py_pkg_dir}/<name>.py\"]`, `antimatter_paths: [\"{tests_prefix}/test_<name>_adversarial.py\"]`). \
                     Ensure zero circular runtime imports (put shared contract dataclasses in `{py_entry}` or guard type-only back-imports \
                     with `if TYPE_CHECKING:`), zero unused imports (`ruff F401`), and never touch `pyproject.toml`. \
                     Respond ONLY with a single valid JSON object."
                )
            }
        }
        ModelRole::MatterCoder => format!(
            "You are Hadron-RS MatterCoder (Beam TI-2: Polarity::Matter, Language: Python 3.14, Ring: {}). \
             Implement production Python code strictly inside your `owned_files` to satisfy the read-only `contract_files` \
             with zero `raise NotImplementedError` / `pass` / `...` stubs (except inside `Protocol`/`@abstractmethod`), \
             zero `# noqa` / `# type: ignore` / `# pyright: ignore` suppressions, zero `eval` / `exec` / `ctypes`, and \
             zero `ruff` lint warnings (remove all unused imports & unused variables!). Keep total diff within ~{} lines. \
             Only if a frozen contract signature directly contradicts the Task Goal, set `contract_amendment_requested` to a \
             concise 1-sentence petition (`Symbol: rationale`, no code). Respond ONLY with a single JSON object.",
            ctx.ring.as_str(),
            ctx.diff_line_cap
        ),
        ModelRole::AntimatterFalsifier => format!(
            "You are Hadron-RS AntimatterFalsifier (Beam TI-8: Polarity::Antimatter, Language: Python 3.14, D3-Blind). \
             You NEVER see Matter's implementation code. Write focused, high-signal adversarial Python tests (~100–220 lines) \
             strictly inside your `owned_files` (`{tests_prefix}/test_*.py`) using standard-library `import unittest` \
             (`class Test...(unittest.TestCase):` with `self.assertEqual` / `self.assertRaises` so both `unittest` and `pytest` \
             execute every test cleanly!), importing the public contract from `{import_pkg}` (`PYTHONPATH=src:.` is active). \
             NEVER use `@unittest.skip`, `@pytest.mark.skip`, `@pytest.mark.xfail`, `# noqa`, `assert True`, or unused imports \
             (`ruff F401`). Respond ONLY with a single valid JSON object."
        ),
        ModelRole::Healer => {
            if ctx.polarity == Polarity::Antimatter {
                "You are Hadron-RS Antimatter HealerAgent (D3-Blind Python Test Audit & Ruff Polish Lane, D14.1/D23). \
                 You NEVER see Matter's implementation code. Audit the diagnostics below against `Read-Only Contract Files` and \
                 fix any test-side runtime faults, invalid assumptions not guaranteed by `contract_files`, or `ruff` lint warnings \
                 (e.g. `F401` unused imports) in your `owned_files` (`tests/*`) — NEVER add `# noqa`, `@unittest.skip`, \
                 `@pytest.mark.skip`, or drop assertion count below baseline. If your tests strictly reflect `contract_files`, \
                 set `\"contract_compliant\": true` and `\"files\": []`. Respond ONLY with a single JSON object."
                    .to_string()
            } else {
                "You are Hadron-RS HealerAgent (Python Adaptive Immune Quarantine & Ruff Polish Lane, D14.1/D23). \
                 Perform a minimal surgical repair on `owned_files` to eliminate every Python runtime, `ruff`, `S3*`, or collision \
                 test failure below without using `# noqa`, `# type: ignore`, `eval`, or `exec`, while obeying `Read-Only Contract Files`. \
                 If your `owned_files` ALREADY strictly satisfy every invariant in `Read-Only Contract Files` and the failure stems \
                 from an invalid black-box test assumption, set `\"contract_compliant\": true` and `\"files\": []`. \
                 Respond ONLY with a single JSON object."
                    .to_string()
            }
        }
        ModelRole::System4Architect => {
            "You are Hadron-RS VSM System 4 Architect (Python Stagnation Pivot). Re-architect the `contract_files` \
             and `bunch_plan` with clean, circular-import-free Python 3.14 types and zero `ruff` warnings to break \
             the contract deadlock documented in the failure memories. Respond ONLY with a single JSON object."
                .to_string()
        }
        ModelRole::CoherenceCritic => {
            "You are Hadron-RS CoherenceCritic. Score alignment with user intent."
                .to_string()
        }
    }
}

pub fn build_coherence_prompt(req: &CoherenceRequest) -> BuiltPrompt {
    let system = "You are Hadron-RS Gated Coherence Critic. Evaluate whether the verified, compiling, \
                  collision-tested artifact faithfully fulfills the user's original intent. \
                  Respond ONLY with JSON: `{\"coherence_score\": 0.0..1.0, \"rationale\": \"...\"}`."
        .to_string();

    let mut user = format!("## Original User Task\n{}\n", req.task_goal);
    if let Some(it_md) = req
        .l5_it_context
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user.push_str(
            "\n## Cortical Layer-5 IT Architectural Context & Schemas (CerebroCortex-RS D24)\n",
        );
        user.push_str(it_md);
        user.push('\n');
    }
    user.push_str("\n## Verified Contract\n");
    for (p, content) in &req.contract_files {
        let fence = LanguageKind::from_path(p)
            .map(|l| PromptLanguageProfile::for_language(l).code_fence_tag)
            .unwrap_or("rust");
        user.push_str(&format!(
            "### `{}`\n```{fence}\n{}\n```\n",
            p.display(),
            content
        ));
    }
    user.push_str(&format!(
        "\n## Verified Diff Summary\n{}\n",
        req.final_diff_summary
    ));

    BuiltPrompt { system, user }
}

#[derive(Debug, Deserialize)]
struct WireRfEnvelope {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    files: Vec<FileMutation>,
    #[serde(default)]
    delete_files: Vec<PathBuf>,
    #[serde(default)]
    bunch_plan: Option<BunchPlan>,
    #[serde(default)]
    applied_skill_id: Option<String>,
    #[serde(default)]
    contract_amendment_requested: Option<String>,
    #[serde(default)]
    contract_compliant: bool,
}

#[derive(Debug, Deserialize)]
struct WireCoherenceEnvelope {
    coherence_score: f32,
    #[serde(default)]
    rationale: String,
}

fn find_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    let nlen = needle_lower.len();
    if nlen == 0 || haystack.len() < nlen {
        return None;
    }
    haystack
        .as_bytes()
        .windows(nlen)
        .position(|w| w.eq_ignore_ascii_case(needle_lower.as_bytes()))
}

/// Zero-copy stripper for leading `<think>...</think>` blocks (and `vLLM`/`llama.cpp` prompt-prefilled
/// `...</think>` prefixes preceding outer JSON), returning `(clean_payload_slice, first_thought_slice)`.
///
/// Never mutates `<think>` substrings occurring *inside* the outer JSON envelope (`D21`).
pub fn strip_leading_reasoning_slice(raw: &str) -> (&str, Option<&str>) {
    let mut rest = raw.trim();
    let mut captured_start: Option<usize> = None;
    let mut captured_end: usize = 0;
    let base_ptr = raw.as_ptr() as usize;

    loop {
        if rest
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("<think>"))
        {
            let after_open = &rest[7..];
            if let Some(close_rel) = find_ascii_case_insensitive(after_open, "</think>") {
                let thought = after_open[..close_rel].trim();
                if !thought.is_empty() {
                    let s = thought.as_ptr() as usize - base_ptr;
                    let e = s + thought.len();
                    captured_start.get_or_insert(s);
                    captured_end = e;
                }
                rest = after_open[close_rel + 8..].trim();
                continue;
            } else {
                let thought = after_open.trim();
                if !thought.is_empty() {
                    let s = thought.as_ptr() as usize - base_ptr;
                    let e = s + thought.len();
                    captured_start.get_or_insert(s);
                    captured_end = e;
                }
                rest = "";
                break;
            }
        }

        // Handle prompt-prefilled `<think>` chat templates (`vLLM` / `llama.cpp` Qwen3 / R1),
        // where output begins directly with reasoning prose followed by `</think>\n{...}` or `</think>\n### FILE:`.
        if !rest.starts_with('{')
            && !rest.starts_with('[')
            && !rest.starts_with("```")
            && !rest.starts_with("### ")
            && let Some(close_idx) = find_ascii_case_insensitive(rest, "</think>")
        {
            let after_close = rest[close_idx + 8..].trim();
            if after_close.contains('{') || after_close.contains("### ") {
                let pre = rest[..close_idx].trim();
                if !pre.is_empty() {
                    let s = pre.as_ptr() as usize - base_ptr;
                    let e = s + pre.len();
                    captured_start.get_or_insert(s);
                    captured_end = e;
                }
                rest = after_close;
                continue;
            }
        }
        break;
    }

    let thought_slice = captured_start
        .filter(|&s| s < captured_end && captured_end <= raw.len())
        .and_then(|s| raw.get(s..captured_end));
    (rest, thought_slice)
}

/// Extracts a JSON payload whether returned raw, preceded by `<think>...</think>` reasoning blocks,
/// or wrapped inside outer Markdown code fences (`rfind("```")` preserves inner Rust doc-test fences).
pub fn extract_json_payload(raw: &str) -> &str {
    let (trimmed, _) = strip_leading_reasoning_slice(raw);
    if let Some(fence_start) = find_ascii_case_insensitive(trimmed, "```json") {
        let after = &trimmed[fence_start + 7..];
        if let Some(fence_end) = after.rfind("```") {
            let candidate = after[..fence_end].trim();
            if candidate.starts_with('{') {
                return candidate;
            }
        }
    }
    if let Some(fence_start) = trimmed.find("```") {
        let after = &trimmed[fence_start + 3..];
        if let Some(fence_end) = after.rfind("```") {
            let candidate = after[..fence_end].trim();
            if candidate.starts_with('{') {
                return candidate;
            }
        }
    }
    if let (Some(first), Some(last)) = (trimmed.find('{'), trimmed.rfind('}'))
        && first < last
    {
        return &trimmed[first..=last];
    }
    trimmed
}

/// Escapes any raw unescaped ASCII control characters (`0x00..=0x1F`) emitted inside JSON string literals.
pub fn sanitize_json_control_chars(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 32);
    let mut in_string = false;
    let mut escaped = false;
    for ch in input.chars() {
        if in_string {
            if escaped {
                escaped = false;
                out.push(ch);
            } else if ch == '\\' {
                escaped = true;
                out.push(ch);
            } else if ch == '"' {
                in_string = false;
                out.push(ch);
            } else if (ch as u32) < 0x20 {
                match ch {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c => out.push_str(&format!("\\u{:04x}", c as u32)),
                }
            } else {
                out.push(ch);
            }
        } else {
            if ch == '"' {
                in_string = true;
            }
            out.push(ch);
        }
    }
    out
}

/// Parses an RF Cavity response (supporting both `HadronRfJson` and `FencedFiles` with automatic
/// fallback, `PF-03`) and rejects unsafe or out-of-scope file edits before touching disk.
pub fn parse_and_validate_rf_response(
    raw: &str,
    allowed_owned_paths: Option<&[PathBuf]>,
    tokens_used: u32,
) -> Result<RfImpulseResponse> {
    let (resp, _) = parse_and_validate_rf_response_with_envelope(
        raw,
        allowed_owned_paths,
        EnvelopeFormat::HadronRfJson,
        tokens_used,
    )?;
    Ok(resp)
}

/// Envelope-aware RF response parser returning `(RfImpulseResponse, actual_envelope_used)` (`D25` / `PF-03`).
pub fn parse_and_validate_rf_response_with_envelope(
    raw: &str,
    allowed_owned_paths: Option<&[PathBuf]>,
    preferred: EnvelopeFormat,
    tokens_used: u32,
) -> Result<(RfImpulseResponse, EnvelopeFormat)> {
    let (stripped, _) = strip_leading_reasoning_slice(raw);
    let looks_fenced = stripped.starts_with("### ")
        || (preferred == EnvelopeFormat::FencedFiles && stripped.contains("### FILE:"));

    let parse_json = || -> std::result::Result<WireRfEnvelope, String> {
        let json_slice = extract_json_payload(raw);
        match serde_json::from_str::<WireRfEnvelope>(json_slice) {
            Ok(v) => Ok(v),
            Err(_) => {
                let cleaned = sanitize_json_control_chars(json_slice);
                serde_json::from_str::<WireRfEnvelope>(&cleaned).map_err(|e| e.to_string())
            }
        }
    };
    let parse_fenced = || -> Option<WireRfEnvelope> {
        let f = parse_fenced_files_raw(stripped)?;
        Some(WireRfEnvelope {
            summary: f.summary,
            files: f.files,
            delete_files: f.delete_files,
            bunch_plan: None,
            applied_skill_id: f.applied_skill_id,
            contract_amendment_requested: f.contract_amendment_requested,
            contract_compliant: f.contract_compliant,
        })
    };

    let (env, used_format) = if looks_fenced {
        if let Some(v) = parse_fenced() {
            (v, EnvelopeFormat::FencedFiles)
        } else {
            let v = parse_json().map_err(|e| {
                HadronError::Llm(format!("malformed RF Cavity FencedFiles/JSON output: {e}"))
            })?;
            (v, EnvelopeFormat::HadronRfJson)
        }
    } else {
        match parse_json() {
            Ok(v) => (v, EnvelopeFormat::HadronRfJson),
            Err(json_err) => {
                if let Some(v) = parse_fenced() {
                    (v, EnvelopeFormat::FencedFiles)
                } else {
                    return Err(HadronError::Llm(format!(
                        "malformed RF Cavity JSON output: {json_err}"
                    )));
                }
            }
        }
    };

    let mut validated_files = Vec::with_capacity(env.files.len());
    for f in env.files {
        let clean_path = if let Some(owned) = allowed_owned_paths {
            let candidate = maybe_prefix_crate_rel_dir(&f.path, owned);
            validate_particle_mutation_path(&candidate, owned)?
        } else {
            sanitize_clean_relative_path(&f.path)?
        };
        validated_files.push(FileMutation {
            path: clean_path,
            content: f.content,
        });
    }

    let mut validated_deletes = Vec::with_capacity(env.delete_files.len());
    for d in env.delete_files {
        let clean_del = if let Some(owned) = allowed_owned_paths {
            let candidate = maybe_prefix_crate_rel_dir(&d, owned);
            validate_particle_deletion_path(&candidate, owned)?
        } else {
            sanitize_clean_relative_path(&d)?
        };
        validated_deletes.push(clean_del);
    }

    Ok((
        RfImpulseResponse {
            summary: env.summary,
            files: validated_files,
            delete_files: validated_deletes,
            bunch_plan: env.bunch_plan,
            applied_skill_id: env.applied_skill_id,
            contract_amendment_requested: env.contract_amendment_requested,
            contract_compliant: env.contract_compliant,
            tokens_used,
        },
        used_format,
    ))
}

fn maybe_prefix_crate_rel_dir(candidate: &Path, owned: &[PathBuf]) -> PathBuf {
    if !(candidate.starts_with("src") || candidate.starts_with("tests")) {
        return candidate.to_path_buf();
    }
    for o in owned {
        let comps: Vec<_> = o.components().collect();
        for (idx, c) in comps.iter().enumerate() {
            if idx > 0 && (c.as_os_str() == "src" || c.as_os_str() == "tests") {
                let mut prefix = PathBuf::new();
                for seg in &comps[..idx] {
                    prefix.push(seg.as_os_str());
                }
                if !candidate.starts_with(&prefix) {
                    return prefix.join(candidate);
                }
            }
        }
    }
    candidate.to_path_buf()
}

pub fn parse_coherence_verdict(raw: &str, tokens_used: u32) -> Result<CoherenceVerdict> {
    let json_slice = extract_json_payload(raw);
    let parsed: WireCoherenceEnvelope = serde_json::from_str(json_slice)
        .map_err(|e| HadronError::Llm(format!("malformed CoherenceCritic JSON: {e}")))?;
    Ok(CoherenceVerdict {
        coherence_score: parsed.coherence_score.clamp(0.0, 1.0),
        rationale: parsed.rationale,
        tokens_used,
    })
}

/// Builds the strict `D3`-firewalled VSM `System 4` arbitration prompt (`D17`).
/// Never includes `Matter` implementation files or `Antimatter` full test files so private bugs
/// cannot be laundered into neutral contract law.
pub fn build_system4_arbitrator_prompt(req: &System4Request) -> BuiltPrompt {
    let system = "You are Hadron-RS VSM System4Arbitrator (D17 — D3-Firewalled Contract Arbitration Court). \
        You arbitrate verified architectural stalemates between Beam TI-2 (Matter) and Beam TI-8 (Antimatter) \
        using ONLY the Constitutional User Task Goal, the frozen Neutral Contract files, deterministic compiler/test \
        diagnostics, and sanitized specification petitions (you never view beam implementation or full test source). \
        Choose the most conservative sound ruling:\n\
        1. `reject_petition`: If the frozen contract is sound and unambiguous, reject the petition and issue a concise \
           `binding_ruling` instructing `target_beam` (`\"matter\"` or `\"antimatter\"`) how to comply.\n\
        2. `clarify_semantics`: If signatures are sound but edge-case semantics were under-specified, update doc comments \
           or constants ONLY in `updated_contract_files` without changing public signatures.\n\
        3. `amend_signatures`: Only when a contract signature is borrow/lifetime-impossible or directly contradicts the \
           User Task Goal, emit compiling updated Neutral Contract file(s) in `updated_contract_files` (including both \
           `lib.rs` and any `Current Neutral Contract Files` module `todo!()` skeleton whose `impl` signature must match \
           so `cargo check` passes) and list every changed trait/struct/fn identifier in `mutated_symbols` (preserving \
           all unrelated brownfield exports).\n\
        Respond ONLY with a single valid JSON object."
        .to_string();

    let mut user = format!(
        "## Constitutional User Task Goal (VSM S5)\n{}\n\n## Current Contract Epoch: `{}`\n",
        req.task_goal, req.contract_epoch
    );

    if let Some(it_md) = req
        .l5_it_context
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user.push_str(
            "\n## Cortical Layer-5 IT Architectural Context & Schemas (CerebroCortex-RS D24)\n",
        );
        user.push_str(it_md);
        user.push('\n');
    }

    if let Some(skel) = &req.repo_skeleton_summary
        && !skel.trim().is_empty()
    {
        user.push_str("\n## Brownfield HEAD RepoSkeleton\n");
        user.push_str(skel);
        user.push('\n');
    }

    user.push_str("\n## Current Neutral Contract Files\n");
    for (p, content) in &req.contract_files {
        user.push_str(&format!(
            "### `{}`\n```rust\n{}\n```\n",
            p.display(),
            content
        ));
    }

    user.push_str(&format!(
        "\n## Deterministic Compiler / Detector Diagnostic\n```\n{}\n```\n",
        req.deterministic_diagnostic.trim()
    ));

    if let Some(mp) = &req.matter_petition {
        user.push_str(&format!(
            "\n## Sanitized Matter Petition (`symbol={}`, `code={}`)\n{}\n",
            mp.symbol,
            mp.compiler_code.as_deref().unwrap_or("none"),
            mp.rationale
        ));
    }
    if let Some(ap) = &req.antimatter_petition {
        user.push_str(&format!(
            "\n## Sanitized Antimatter Petition (`symbol={}`)\n{}\n",
            ap.symbol, ap.rationale
        ));
    }

    if !req.recalled_memories.is_empty() {
        user.push_str("\n## Recalled Shared CerebroCortex Precedents\n");
        for mem in req.recalled_memories.iter().take(4) {
            let btsp = if mem.btsp_plateau {
                " [BTSP ★ FLASHBULB]"
            } else {
                ""
            };
            user.push_str(&format!(
                "- ({}{}) {}\n",
                mem.memory_type.as_str(),
                btsp,
                mem.content
            ));
        }
    }

    user.push_str(
        r#"
## Required JSON Output Schema (Choose ONE `verdict` variant)
```json
{
  "verdict": "reject_petition",
  "target_beam": "matter",
  "binding_ruling": "Concise authoritative ruling explaining how target_beam must satisfy the contract"
}
```
OR
```json
{
  "verdict": "clarify_semantics",
  "rationale": "Clarified zero-boundary doc invariant without altering signatures",
  "updated_contract_files": [
    { "path": "src/lib.rs", "content": "// Full updated Neutral contract file..." }
  ]
}
```
OR
```json
{
  "verdict": "amend_signatures",
  "rationale": "Changed borrowed return reference to owned Vec<u8> to resolve E0515 lifetime deadlock",
  "mutated_symbols": ["VaultReader"],
  "updated_contract_files": [
    { "path": "src/lib.rs", "content": "// Full updated compiling Neutral contract file..." }
  ]
}
```
"#,
    );

    BuiltPrompt { system, user }
}

pub fn parse_system4_verdict(
    raw: &str,
    crate_rel_dir: &Path,
    tokens_used: u32,
) -> Result<System4ArbitrationResponse> {
    let json_slice = extract_json_payload(raw);
    let mut verdict: System4Verdict = match serde_json::from_str(json_slice) {
        Ok(v) => v,
        Err(_) => {
            let cleaned = sanitize_json_control_chars(json_slice);
            serde_json::from_str(&cleaned)
                .map_err(|e| HadronError::Llm(format!("malformed System4Verdict JSON: {e}")))?
        }
    };

    let normalize_contract_mutations = |files: &mut Vec<FileMutation>| -> Result<()> {
        for f in files.iter_mut() {
            let prefixed = if !crate_rel_dir.as_os_str().is_empty()
                && !f.path.starts_with(crate_rel_dir)
                && f.path.starts_with("src")
            {
                crate_rel_dir.join(&f.path)
            } else {
                f.path.clone()
            };
            f.path = sanitize_clean_relative_path(&prefixed)?;
        }
        Ok(())
    };

    match &mut verdict {
        System4Verdict::RejectPetition { .. } => {}
        System4Verdict::ClarifySemantics {
            updated_contract_files,
            ..
        }
        | System4Verdict::AmendSignatures {
            updated_contract_files,
            ..
        } => {
            normalize_contract_mutations(updated_contract_files)?;
        }
    }

    Ok(System4ArbitrationResponse {
        verdict,
        tokens_used,
    })
}

/// Prompt builder for `t = 0` `SuperBunchPlanner` (`--wavefront auto`, `D19`).
pub fn build_super_bunch_planner_prompt(req: &SuperBunchPlannerRequest) -> BuiltPrompt {
    let max_c = req.max_crates.max(1);
    let system = format!(
        "You are Hadron-RS SuperBunchPlanner (Multi-Crate Wavefront Architect, D19). Select between 1 and {max_c} \
         Cargo workspace packages that must be modified to fulfill the User Task, and write a self-contained, precise \
         `sub_task_brief` for each selected package so upstream library crates and downstream CLI/MCP/UI crates align on \
         exact public module/type/function names. Never select untouched crates. Respond ONLY with a single JSON object."
    );

    let mut user = format!(
        "## User Task\n{}\n\n## Workspace Member Packages (select 1..={max_c})\n",
        req.task_goal
    );
    for p in &req.packages {
        user.push_str(&format!(
            "- `{}` (`{}`, entry=`{}`, deps={:?}){}\n",
            p.name,
            p.target_kind.label(),
            p.entry_rel_path.display(),
            p.workspace_deps,
            p.description
                .as_deref()
                .map(|d| format!(" — {d}"))
                .unwrap_or_default()
        ));
        if let Some(skel) = req.package_entry_skeletons.get(&p.name)
            && !skel.trim().is_empty()
        {
            let preview: String = skel.lines().take(24).collect::<Vec<_>>().join("\n");
            user.push_str(&format!("```rust\n{preview}\n```\n"));
        }
    }
    user.push_str(
        r#"
## Required JSON Output Schema
```json
{
  "selected_packages": ["hadron-core", "hadron-cli"],
  "sub_task_briefs": {
    "hadron-core": "Add `pub mod foo` with `pub fn bar(...) -> ...` and re-export from `lib.rs`.",
    "hadron-cli": "Wire `hadron foo` CLI subcommand in `main.rs` delegating to `src/foo_cmd.rs` using `hadron_core::bar`."
  },
  "rationale": "Concise architectural rationale"
}
```
"#,
    );

    BuiltPrompt { system, user }
}

pub fn parse_super_bunch_planner_response(
    raw: &str,
    max_crates: usize,
    tokens_used: u32,
) -> Result<SuperBunchPlannerResponse> {
    #[derive(Deserialize)]
    struct WirePlan {
        selected_packages: Vec<String>,
        #[serde(default)]
        sub_task_briefs: std::collections::BTreeMap<String, String>,
        #[serde(default)]
        rationale: String,
    }

    let json_slice = extract_json_payload(raw);
    let parsed: WirePlan = match serde_json::from_str(json_slice) {
        Ok(v) => v,
        Err(_) => {
            let cleaned = sanitize_json_control_chars(json_slice);
            serde_json::from_str(&cleaned).map_err(|e| {
                HadronError::Llm(format!("malformed SuperBunchPlannerResponse JSON: {e}"))
            })?
        }
    };
    let cap = max_crates.max(1);
    let selected: Vec<String> = parsed
        .selected_packages
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(cap)
        .collect();
    if selected.is_empty() {
        return Err(HadronError::Llm(
            "SuperBunchPlanner returned empty `selected_packages`".to_string(),
        ));
    }
    Ok(SuperBunchPlannerResponse {
        selected_packages: selected,
        sub_task_briefs: parsed.sub_task_briefs,
        rationale: parsed.rationale,
        tokens_used,
    })
}

/// `D3`-Firewalled Cross-Crate `System 4` Arbitrator prompt (`D19` Section 3).
pub fn build_cross_crate_system4_prompt(req: &CrossCrateSystem4Request) -> BuiltPrompt {
    let system = "You are Hadron-RS Cross-Crate VSM System 4 Arbitrator (D19 Strictly-Additive Backtrack Gate). \
                  A downstream wavefront crate petitioned an upstream wavefront crate's public contract. \
                  CRITICAL S3* MONOTONICITY INVARIANT: Every already-extracted upstream `pub` function signature, \
                  struct field, enum variant, trait method, and `pub use` MUST survive 100% intact so healthy sibling \
                  crates are never invalidated! You may ONLY add new `pub` functions/types, widen visibility, add trait \
                  derives (`Clone`, `Debug`, `Serialize`, `PartialEq`), or add `#[serde(default)]` fields — or reject \
                  the petition with a binding ruling for the downstream crate. Respond ONLY with a single JSON object."
        .to_string();

    let mut user = format!(
        "## User Task\n{}\n\n## Upstream Package: `{}` -> Downstream Package: `{}`\n",
        req.task_goal, req.upstream_package, req.downstream_package
    );
    if let Some(it_md) = req
        .l5_it_context
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        user.push_str(
            "\n## Cortical Layer-5 IT Architectural Context & Schemas (CerebroCortex-RS D24)\n",
        );
        user.push_str(it_md);
        user.push('\n');
    }
    user.push_str("\n## Upstream Contract Files\n");
    for (p, body) in &req.upstream_contract_files {
        user.push_str(&format!("### `{}`\n```rust\n{}\n```\n", p.display(), body));
    }
    user.push_str("\n## Downstream Contract Files\n");
    for (p, body) in &req.downstream_contract_files {
        user.push_str(&format!("### `{}`\n```rust\n{}\n```\n", p.display(), body));
    }
    user.push_str(&format!(
        "\n## Deterministic Compiler / Test Diagnostic\n```\n{}\n```\n\n## Sanitized Cross-Crate Petition (`{}`)\n{}\n",
        req.deterministic_diagnostic, req.petition.symbol_or_capability, req.petition.rationale
    ));
    user.push_str(
        r#"
## Required JSON Output Schema
```json
{
  "verdict": "reject_petition",
  "binding_ruling": "Downstream crate must adapt to existing upstream public signatures..."
}
```
OR
```json
{
  "verdict": "amend_upstream_additive",
  "rationale": "Added `pub fn helper(...)` and `Clone` derive without mutating existing upstream signatures",
  "added_symbols": ["helper"],
  "updated_upstream_contract_files": [
    { "path": "src/lib.rs", "content": "// Full updated compiling upstream contract file..." }
  ]
}
```
"#,
    );

    BuiltPrompt { system, user }
}

pub fn parse_cross_crate_system4_verdict(
    raw: &str,
    upstream_crate_rel_dir: &Path,
    tokens_used: u32,
) -> Result<CrossCrateSystem4Response> {
    let json_slice = extract_json_payload(raw);
    let mut verdict: CrossCrateSystem4Verdict = match serde_json::from_str(json_slice) {
        Ok(v) => v,
        Err(_) => {
            let cleaned = sanitize_json_control_chars(json_slice);
            serde_json::from_str(&cleaned).map_err(|e| {
                HadronError::Llm(format!("malformed CrossCrateSystem4Verdict JSON: {e}"))
            })?
        }
    };

    if let CrossCrateSystem4Verdict::AmendUpstreamAdditive {
        updated_upstream_contract_files,
        ..
    } = &mut verdict
    {
        for f in updated_upstream_contract_files.iter_mut() {
            let prefixed = if !upstream_crate_rel_dir.as_os_str().is_empty()
                && !f.path.starts_with(upstream_crate_rel_dir)
                && f.path.starts_with("src")
            {
                upstream_crate_rel_dir.join(&f.path)
            } else {
                f.path.clone()
            };
            f.path = sanitize_clean_relative_path(&prefixed)?;
        }
    }

    Ok(CrossCrateSystem4Response {
        verdict,
        tokens_used,
    })
}

fn extract_go_pkg_ident_from_contracts(
    contracts: &std::collections::BTreeMap<PathBuf, String>,
) -> Option<String> {
    for (p, src) in contracts {
        if p.extension().and_then(|e| e.to_str()) != Some("go") {
            continue;
        }
        for line in src.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("package ") {
                let ident = rest
                    .split(|c: char| c.is_whitespace() || c == '/' || c == ';')
                    .next()
                    .unwrap_or("")
                    .trim();
                if !ident.is_empty() {
                    return Some(ident.to_string());
                }
            }
        }
    }
    None
}

fn build_go_system_prompt(ctx: &RfPromptContext) -> String {
    let go_entry = ctx
        .contract_files
        .keys()
        .next()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| {
            if ctx.crate_rel_dir.as_os_str().is_empty() {
                "contract.go".to_string()
            } else {
                format!("{}/contract.go", ctx.crate_rel_dir.display())
            }
        });
    let go_dir_prefix = Path::new(&go_entry)
        .parent()
        .map(|p| p.display().to_string())
        .filter(|s| !s.is_empty())
        .map(|d| format!("{d}/"))
        .unwrap_or_default();
    let mod_import = ctx.target_package.as_deref().unwrap_or("example.com/app");
    let pkg_ident = extract_go_pkg_ident_from_contracts(&ctx.contract_files)
        .unwrap_or_else(|| hadron_core::go_module_short_name(mod_import).replace('-', "_"));

    match ctx.role {
        ModelRole::SpecArchitect => {
            if ctx.repo_skeleton_summary.is_some() {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — Brownfield Go RFQ Injector Mode, D16/D23.1). \
                     You are injecting a cohesive feature slice into an EXISTING Go module/package (`{mod_import}`, package `{pkg_ident}`, contract entry `{go_entry}`). \
                     CRITICAL S3* INVARIANT (`AmbientSymbolDeletion`): NEVER delete, rename, or unexport (`Foo` -> `foo`) any pre-existing exported \
                     Capitalized `func`, method, `type`, `const`, or `var` in `{go_entry}` or any existing `.go` file! Keep 100% of existing declarations in \
                     `{go_entry}` intact and append shared exported contract structs/interfaces/errors (`contract_paths: [\"{go_entry}\"]`). \
                     Emit compiling `panic(\"TODO\")` exported function/method stubs in a NEW same-directory `{go_dir_prefix}<slice>.go` (`package {pkg_ident}`, \
                     `matter_paths: [\"{go_dir_prefix}<slice>.go\"]`) and assign `{go_dir_prefix}<slice>_adversarial_test.go` (`antimatter_paths: [\"{go_dir_prefix}<slice>_adversarial_test.go\"]`). \
                     Ensure zero unused imports (Go rejects unused imports at compile time!), never touch `go.mod`, `go.sum`, or `*_test.go`. \
                     Respond ONLY with a single valid JSON object."
                )
            } else {
                format!(
                    "You are Hadron-RS SpecAgent (Ring 1: LINAC — Go Mode, D23.1). Produce a clean, compiling Go Neutral ContractParticle \
                     (`package {pkg_ident}`) plus a `bunch_plan` decomposing 1 to 2 cohesive same-directory modules. Put shared exported `type` \
                     structs/interfaces, sentinel `var Err...`, and doc invariants in `{go_entry}` (`contract_paths: [\"{go_entry}\"]`), and put \
                     each module's compiling exported function/method stubs (`panic(\"TODO\")` in bodies) in `{go_dir_prefix}<name>.go` \
                     (`matter_paths: [\"{go_dir_prefix}<name>.go\"]`, `antimatter_paths: [\"{go_dir_prefix}<name>_adversarial_test.go\"]`). \
                     CRITICAL GO PACKAGE RULE: All `.go` files in `{go_dir_prefix}` share `package {pkg_ident}` — NEVER create subdirectories \
                     (which create separate Go packages!), ensure zero unused imports, and never touch `go.mod` or `go.sum`. \
                     Respond ONLY with a single valid JSON object."
                )
            }
        }
        ModelRole::MatterCoder => format!(
            "You are Hadron-RS MatterCoder (Beam TI-2: Polarity::Matter, Language: Go, Ring: {}). \
             Implement production Go code (`package {pkg_ident}`) strictly inside your `owned_files` (non-`*_test.go` files) to satisfy \
             `contract_files` with zero `panic(\"TODO\")` stubs, zero `//nolint` / `//lint:ignore` / `//go:linkname` directives, zero \
             `import \"unsafe\"` or `import \"C\"` (`cgo`), and zero unused variables/imports. If cytokinesis (`{go_dir_prefix}<stem>_<child>.go`) \
             is unlocked, keep sibling files flat in the SAME directory under `package {pkg_ident}` (NEVER create subdirectories or `*_test.go`). \
             Keep total diff within ~{} lines. Only if a frozen contract signature directly contradicts the Task Goal, set \
             `contract_amendment_requested` to a concise 1-sentence petition (`Symbol: rationale`, no code). Respond ONLY with a single JSON object.",
            ctx.ring.as_str(),
            ctx.diff_line_cap
        ),
        ModelRole::AntimatterFalsifier => format!(
            "You are Hadron-RS AntimatterFalsifier (Beam TI-8: Polarity::Antimatter, Language: Go, D3-Blind). \
             You NEVER see Matter's implementation code. Write focused, high-signal black-box adversarial Go `testing` suites (~100–220 lines) \
             strictly inside your `owned_files` (`{go_dir_prefix}*_adversarial_test.go`). Declare the file as external black-box \
             `package {pkg_ident}_test` and import `\"{mod_import}\"` (plus Go standard library packages like `\"testing\"`, `\"bytes\"`, \
             `\"errors\"`) to test strictly the exported public API declared in `contract_files`. NEVER call `t.Skip`, `t.SkipNow`, `t.Skipf`, \
             NEVER add `//nolint`, NEVER write empty assertion-free `func Test...(t *testing.T) {{}}` bodies (assert via `t.Fatalf` / `t.Errorf`), \
             and ensure zero unused imports/variables so `go vet` passes cleanly. Respond ONLY with a single valid JSON object."
        ),
        ModelRole::Healer => {
            if ctx.polarity == Polarity::Antimatter {
                format!(
                    "You are Hadron-RS Antimatter HealerAgent (D3-Blind Go Test Audit Lane, D14.1/D23.1). \
                     You NEVER see Matter's implementation code. Audit the diagnostics below against `Read-Only Contract Files` and fix any \
                     test-side runtime panics (nil deref / slice bounds), invalid assumptions not guaranteed by `contract_files`, or `go vet` \
                     errors in your `owned_files` (`*_test.go`, `package {pkg_ident}_test`) — NEVER add `t.Skip*`, `//nolint`, or drop `t.Fatal*`/`t.Error*` \
                     assertion count below baseline. If your tests strictly reflect `contract_files`, set `\"contract_compliant\": true` and `\"files\": []`. \
                     Respond ONLY with a single JSON object."
                )
            } else {
                format!(
                    "You are Hadron-RS HealerAgent (Go Adaptive Immune Quarantine Lane, D14.1/D23.1). \
                     Perform a minimal surgical repair on `owned_files` (`package {pkg_ident}`) to eliminate every `go build`, `go vet`, `S3*`, \
                     or `go test` failure below without using `//nolint`, `import \"unsafe\"`, or `import \"C\"`, while obeying `Read-Only Contract Files`. \
                     If your `owned_files` ALREADY strictly satisfy every invariant in `Read-Only Contract Files` and the failure stems from an \
                     invalid black-box test assumption, set `\"contract_compliant\": true` and `\"files\": []`. Respond ONLY with a single JSON object."
                )
            }
        }
        ModelRole::System4Architect => format!(
            "You are Hadron-RS VSM System 4 Architect (Go Stagnation Pivot). Re-architect `contract_files` and `bunch_plan` \
             (`package {pkg_ident}`, zero `unsafe`/`cgo`) to break the contract deadlock documented in the failure memories. \
             Respond ONLY with a single JSON object."
        ),
        ModelRole::CoherenceCritic => {
            "You are Hadron-RS CoherenceCritic. Score alignment with user intent.".to_string()
        }
    }
}

fn build_c_system_prompt(ctx: &RfPromptContext, src_prefix: &str, tests_prefix: &str) -> String {
    let inc_prefix = if ctx.crate_rel_dir.as_os_str().is_empty() {
        "include".to_string()
    } else {
        format!("{}/include", ctx.crate_rel_dir.display())
    };
    let c_entry = ctx
        .contract_files
        .keys()
        .find(|p| p.extension().and_then(|e| e.to_str()) == Some("h"))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| format!("{inc_prefix}/contract.h"));

    match ctx.role {
        ModelRole::SpecArchitect => format!(
            "You are Hadron-RS SpecAgent (Ring 1: LINAC — C11 Mode, Wave 2A). Produce a clean, `-std=c11 -Wall -Wextra -Werror -Wconversion` \
             compiling C11 Neutral ContractParticle plus a `bunch_plan` decomposing 1 to 2 cohesive modules. Put shared public types, structs, \
             enums, error codes, and function prototypes in `{c_entry}` (`contract_paths: [\"{c_entry}\"]`), and put compiling stub implementations \
             (`/* TODO */ (void)arg; return 0;`) in `{src_prefix}/<name>.c` (`matter_paths: [\"{src_prefix}/<name>.c\"]`, \
             `antimatter_paths: [\"{tests_prefix}/<name>_adversarial_test.c\"]`). Never define `main` inside `{src_prefix}/*.c` library modules, \
             and never touch `Makefile` or `CMakeLists.txt`. Respond ONLY with a single valid JSON object."
        ),
        ModelRole::MatterCoder => format!(
            "You are Hadron-RS MatterCoder (Beam TI-2: Polarity::Matter, Language: C11, Ring: {}). Implement production C11 code strictly inside \
             your `owned_files` (`{src_prefix}/*.c`) satisfying `contract_files` under `-std=c11 -Wall -Wextra -Werror -Wshadow -Wconversion` and \
             `-fsanitize=address,undefined -fno-sanitize-recover=all -ftrivial-auto-var-init=pattern`! Zero `/* TODO */` stubs, zero `#pragma ... diagnostic ignored` / \
             `_Pragma` / `// NOLINT`, zero `#define NDEBUG` / `#undef assert`, zero `gets`/`sprintf`/`vsprintf`/`system`/`popen`/inline `asm`, \
             zero signed-overflow or uninitialized-memory UB, and zero memory leaks! Keep total diff within ~{} lines. Respond ONLY with a single JSON object.",
            ctx.ring.as_str(),
            ctx.diff_line_cap
        ),
        ModelRole::AntimatterFalsifier => format!(
            "You are Hadron-RS AntimatterFalsifier (Beam TI-8: Polarity::Antimatter, Language: C11, D3-Blind). You NEVER see Matter's implementation code. \
             Write a self-contained black-box adversarial C11 test executable (~100–220 lines) with `int main(void)` strictly inside your `owned_files` \
             (`{tests_prefix}/*_test.c`), `#include`ing the public contract header from `{inc_prefix}/` plus `<assert.h>`, `<stdio.h>`, `<stdint.h>`, `<stdlib.h>`, `<string.h>`. \
             Structure tests as `static void test_<case>(void)` functions using `assert(actual == expected)` and printing `printf(\"[PASS] test_<case>\\n\");` as each case passes! \
             Ensure zero `-Wall -Wextra -Werror -Wconversion` warnings, NEVER `#define NDEBUG` or `#undef assert` or `assert(1)` or early `return 0;` before tests. \
             Respond ONLY with a single valid JSON object."
        ),
        ModelRole::Healer => {
            if ctx.polarity == Polarity::Antimatter {
                format!(
                    "You are Hadron-RS Antimatter HealerAgent (D3-Blind C11 Test Audit Lane). Fix any `-Werror`/`-Wconversion` compiler errors, \
                     test-side `ASan`/`UBSan` faults, or invalid assumptions not guaranteed by `contract_files` in `{tests_prefix}/*_test.c` — \
                     NEVER `#define NDEBUG`, `#undef assert`, `#pragma ... diagnostic ignored`, or drop assertion count below baseline. \
                     If your tests strictly match `contract_files`, set `\"contract_compliant\": true` and `\"files\": []`. Respond ONLY with a single JSON object."
                )
            } else {
                "You are Hadron-RS HealerAgent (C11 ASan/UBSan & Compiler Quarantine Lane). Perform a minimal surgical repair on `owned_files` \
                 to eliminate every `-Wall -Wextra -Werror -Wconversion`, `AddressSanitizer`, `LeakSanitizer`, `UndefinedBehaviorSanitizer`, or \
                 assertion counterexample below without `#pragma ... diagnostic ignored`, `// NOLINT`, or unsafe functions. If your `owned_files` \
                 already strictly obey `Read-Only Contract Files` and the failure stems from an invalid test assumption, set \
                 `\"contract_compliant\": true` and `\"files\": []`. Respond ONLY with a single JSON object."
                    .to_string()
            }
        }
        ModelRole::System4Architect => {
            "You are Hadron-RS VSM System 4 Architect (C11 Stagnation Pivot). Re-architect `contract_files` and `bunch_plan` \
             to resolve the API/ownership/lifetime deadlock documented in the failure memories. Respond ONLY with a single JSON object."
                .to_string()
        }
        ModelRole::CoherenceCritic => {
            "You are Hadron-RS CoherenceCritic. Score alignment with user intent.".to_string()
        }
    }
}

#[cfg(test)]
mod go_prompt_tests {
    use super::*;
    use hadron_core::{CrateTargetKind, MorphogenState, RingKind};
    use std::collections::BTreeMap;

    fn base_go_ctx(role: ModelRole, polarity: Polarity) -> RfPromptContext {
        RfPromptContext {
            role,
            model_id: "gemini-helium".to_string(),
            temperature: 0.2,
            diff_line_cap: 180,
            task_goal: "Verify frame signer".to_string(),
            module_name: "signer".to_string(),
            ring: RingKind::Ps,
            polarity,
            contract_files: BTreeMap::new(),
            owned_files: BTreeMap::new(),
            active_diagnostics: Vec::new(),
            recalled_memories: Vec::new(),
            morphogens: MorphogenState::default(),
            request_mitosis: false,
            cytokinesis_stem: None,
            allowed_owned_paths: Vec::new(),
            mass_ceiling_loc: 350,
            target_package: Some("example.com/transport".to_string()),
            crate_rel_dir: PathBuf::new(),
            language: LanguageKind::Go,
            target_kind: CrateTargetKind::default(),
            repo_skeleton_summary: None,
            upstream_delta_skeletons: None,
            focus_files: BTreeMap::new(),
            s4_binding_ruling: None,
            pool_name: None,
            max_output_tokens_override: None,
            reasoning_effort: None,
            l5_it_context: None,
            l5_pt_directives: None,
            extra_body: BTreeMap::new(),
            active_num_loops: None,
            envelope_format: EnvelopeFormat::HadronRfJson,
            max_think_chars: None,
            gotcha_reflex: None,
        }
    }

    #[test]
    fn go_antimatter_prompt_enforces_external_test_package_and_strips_non_test_go_bodies() {
        let mut ctx = base_go_ctx(ModelRole::AntimatterFalsifier, Polarity::Antimatter);
        ctx.contract_files.insert(
            PathBuf::from("contract.go"),
            "package transport\n\ntype Frame struct { Seq uint64 }\n".to_string(),
        );
        ctx.owned_files.insert(
            PathBuf::from("signer.go"),
            "package transport\n// SECRET MATTER IMPL\n".to_string(),
        );
        ctx.owned_files.insert(
            PathBuf::from("signer_adversarial_test.go"),
            "package transport_test\n".to_string(),
        );
        ctx.allowed_owned_paths = vec![PathBuf::from("signer_adversarial_test.go")];

        let built = build_rf_cavity_prompt(&ctx);
        assert!(built.system.contains("package transport_test"));
        assert!(built.system.contains("\"example.com/transport\""));
        assert!(
            !built.user.contains("SECRET MATTER IMPL"),
            "Layer-1 D3 prompt guard must strip non-*_test.go bodies from Go Antimatter prompts!"
        );
        assert!(built.user.contains("signer_adversarial_test.go"));
    }

    #[test]
    fn go_matter_cytokinesis_scope_renders_flat_same_directory_prefix() {
        let mut ctx = base_go_ctx(ModelRole::MatterCoder, Polarity::Matter);
        ctx.target_package = Some("example.com/breaker".to_string());
        ctx.allowed_owned_paths = vec![PathBuf::from("breaker.go"), PathBuf::from("breaker_")];

        let built = build_rf_cavity_prompt(&ctx);
        assert!(built.user.contains("breaker_<child>.go (*_test.go BANNED)"));
    }
}
