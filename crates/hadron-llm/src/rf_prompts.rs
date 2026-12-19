use hadron_core::{
    BunchPlan, CoherenceRequest, CoherenceVerdict, FileMutation, HadronError, ModelRole, Polarity,
    Result, RfImpulseResponse, RfPromptContext, sanitize_clean_relative_path,
    validate_particle_deletion_path, validate_particle_mutation_path,
};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct BuiltPrompt {
    pub system: String,
    pub user: String,
}

/// Deterministic prompt builder for all 5 RF Cavity operational roles (`Linac`, `Matter`,
/// `Antimatter`, `Healer`, `System4Architect`).
pub fn build_rf_cavity_prompt(ctx: &RfPromptContext) -> BuiltPrompt {
    let system = match ctx.role {
        ModelRole::SpecArchitect => {
            "You are Hadron-RS SpecAgent (Ring 1: LINAC). Produce a clean, warning-free compiling Rust Neutral \
             ContractParticle plus a `bunch_plan` decomposing 1 to 2 cohesive modules (prefer 1–2 high-cohesion modules \
             rather than over-fragmenting into many tiny files). Put shared public traits, data types, error enums, doc \
             invariants, and `pub mod <name>;` declarations in `src/lib.rs` (`contract_paths: [\"src/lib.rs\"]`), and put \
             each module's compiling struct & trait impl stubs (`todo!()` inside method bodies, suppressing unused parameter \
             warnings with leading `_param` names!) in `src/<name>.rs` (`matter_paths: [\"src/<name>.rs\"]`, \
             `antimatter_paths: [\"tests/<name>_adversarial.rs\"]`). Never include `Cargo.toml` in `files`; rely strictly on \
             `std` and dependencies already declared in the read-only `Cargo.toml`. Respond ONLY with a single valid JSON object."
                .to_string()
        }
        ModelRole::MatterCoder => format!(
            "You are Hadron-RS MatterCoder (Beam TI-2: Polarity::Matter, Ring: {}). Implement production Rust code \
             strictly inside your `owned_files` to satisfy the read-only `contract_files` with zero `todo!()` stubs, \
             zero `#[allow(...)]` suppressions, and zero `unsafe`. Keep total diff within ~{} lines. \
             Respond ONLY with a single JSON object.",
            ctx.ring.as_str(),
            ctx.diff_line_cap
        ),
        ModelRole::AntimatterFalsifier => {
            "You are Hadron-RS AntimatterFalsifier (Beam TI-8: Polarity::Antimatter). You NEVER see Matter's \
             implementation code. Write focused, high-signal adversarial Rust unit and `proptest` property tests \
             (~120–240 lines per test file) strictly inside your `owned_files` (`tests/*`) targeting edge cases and \
             invariants declared in `contract_files`. Import the crate using the exact `[package] name` in `Cargo.toml` \
             (replacing `-` with `_`). Ensure zero unused imports or compiler warnings. Never add `#[ignore]` and never \
             decrease assertion density. Respond ONLY with a single valid JSON object."
                .to_string()
        }
        ModelRole::Healer => {
            if ctx.polarity == Polarity::Antimatter {
                "You are Hadron-RS Antimatter HealerAgent (D3-Blind Test Audit Lane). You NEVER see Matter's \
                 implementation code. Matter's implementation has verified strict compliance with the frozen \
                 `Read-Only Contract Files` (`src/lib.rs`), indicating that one or more failing assertions in your \
                 `owned_files` (`tests/*`) over-constrain, misread, or contradict `src/lib.rs` edge-case semantics. \
                 Audit the failing test lines below against `src/lib.rs` and fix inaccurate test assumptions while \
                 strictly preserving total assertion density (`S3*` blocks `#[ignore]` and blocks dropping assertion \
                 count below baseline). Respond ONLY with a single JSON object."
                    .to_string()
            } else {
                "You are Hadron-RS HealerAgent (Adaptive Immune Quarantine Lane). Perform a minimal surgical repair \
                 on `owned_files` to eliminate the exact compiler/collision counterexamples below while obeying \
                 `Read-Only Contract Files`. If you apply one of the recalled Procedural repair skills, set \
                 `applied_skill_id` to its exact memory ID. Respond ONLY with a single JSON object."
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
    };

    let mut user = String::new();
    user.push_str(&format!(
        "## Task Goal\n{}\n\n## Module: `{}` (Polarity: `{}`)\n",
        ctx.task_goal,
        ctx.module_name,
        ctx.polarity.as_str()
    ));

    // Deterministic Morphogen banners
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
            user.push_str(&format!(
                "\n> [MORPHOGEN ALERT — STAGE-1 CYTOKINESIS UNLOCKED]: File mass >= 0.85 (`diff_cap` expanded to {} lines!). \
                 Split `src/{stem}.rs` NOW into a lean facade `src/{stem}.rs` (declaring `mod <child>;` + `pub use` re-exports \
                 so your public contract API remains 100% unchanged!) plus 2–3 cohesive single-depth child files `src/{stem}/<child>.rs` \
                 (keep EVERY file — including `src/{stem}.rs` and each child file — strictly below {target_child_loc} LOC!). \
                 NEVER create `src/{stem}/mod.rs` (causes rustc E0761!). \
                 You may reap obsolete child files under `src/{stem}/*.rs` via `\"delete_files\": []`.\n",
                ctx.diff_line_cap
            ));
        } else {
            user.push_str(&format!(
                "\n> [MORPHOGEN ALERT — STAGE-2 CHILD MASS COMPACTION]: Module mass >= 0.85. Refactor and compact helper logic cleanly inside your owned file below {target_child_loc} LOC while preserving every frozen SubContract public/`pub(super)` signature.\n"
            ));
        }
    }

    // 1. Read-only Neutral Contract files
    user.push_str("\n## Read-Only Contract Files\n");
    for (path, body) in &ctx.contract_files {
        user.push_str(&format!(
            "### `{}`\n```rust\n{}\n```\n",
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
                    format!("{}/<child>.rs (mod.rs BANNED)", p.display())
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
        if ctx.polarity == Polarity::Antimatter && path.starts_with("src") {
            // Layer-1 blindness defense-in-depth: never render Matter `src/` bodies to Antimatter!
            continue;
        }
        user.push_str(&format!(
            "### `{}`\n```rust\n{}\n```\n",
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

    // 4. Top-3 recalled Cerebro memories
    if !ctx.recalled_memories.is_empty() {
        user.push_str("\n## Recalled CerebroCortex Memories\n");
        for mem in ctx.recalled_memories.iter().take(3) {
            let crown = if mem.is_skill_champion {
                " [SKILL_CHAMPION]"
            } else {
                ""
            };
            user.push_str(&format!(
                "- id=`{}` ({}{}): {}\n",
                mem.id,
                mem.memory_type.as_str(),
                crown,
                mem.content
            ));
        }
    }

    // Required JSON envelope
    if matches!(
        ctx.role,
        ModelRole::SpecArchitect | ModelRole::System4Architect
    ) {
        user.push_str(
            r#"
## Required JSON Output Schema
```json
{
  "summary": "Brief 1-sentence technical summary of contract architecture",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "bunch_plan": {
    "goal_summary": "Concise architectural summary",
    "contract_paths": ["src/lib.rs"],
    "modules": [
      {
        "module_name": "module_a",
        "matter_paths": ["src/module_a.rs"],
        "antimatter_paths": ["tests/module_a_adversarial.rs"],
        "depends_on": []
      }
    ]
  },
  "files": [
    { "path": "src/lib.rs", "content": "pub mod module_a;\n// public traits, structs, enums, doc invariants..." },
    { "path": "src/module_a.rs", "content": "// compiling skeleton using _prefixed args and todo!() in method bodies..." }
  ]
}
```
"#,
        );
    } else {
        user.push_str(
            r#"
## Required JSON Output Schema
```json
{
  "summary": "Brief 1-sentence technical summary of mutation",
  "applied_skill_id": null,
  "contract_amendment_requested": null,
  "bunch_plan": null,
  "delete_files": [],
  "files": [
    { "path": "relative/owned/path.rs", "content": "full valid Rust file source" }
  ]
}
```
"#,
        );
    }

    BuiltPrompt { system, user }
}

pub fn build_coherence_prompt(req: &CoherenceRequest) -> BuiltPrompt {
    let system = "You are Hadron-RS Gated Coherence Critic. Evaluate whether the verified, compiling, \
                  collision-tested artifact faithfully fulfills the user's original intent. \
                  Respond ONLY with JSON: `{\"coherence_score\": 0.0..1.0, \"rationale\": \"...\"}`."
        .to_string();

    let mut user = format!(
        "## Original User Task\n{}\n\n## Verified Contract\n",
        req.task_goal
    );
    for (p, content) in &req.contract_files {
        user.push_str(&format!(
            "### `{}`\n```rust\n{}\n```\n",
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
}

#[derive(Debug, Deserialize)]
struct WireCoherenceEnvelope {
    coherence_score: f32,
    #[serde(default)]
    rationale: String,
}

/// Extracts a JSON payload whether returned raw or wrapped inside markdown code fences.
pub fn extract_json_payload(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(fence_start) = trimmed.find("```json") {
        let after = &trimmed[fence_start + 7..];
        if let Some(fence_end) = after.find("```") {
            return after[..fence_end].trim();
        }
    }
    if let Some(fence_start) = trimmed.find("```") {
        let after = &trimmed[fence_start + 3..];
        if let Some(fence_end) = after.find("```") {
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

/// Parses an RF Cavity response and rejects unsafe or out-of-scope file edits before touching disk.
pub fn parse_and_validate_rf_response(
    raw: &str,
    allowed_owned_paths: Option<&[PathBuf]>,
    tokens_used: u32,
) -> Result<RfImpulseResponse> {
    let json_slice = extract_json_payload(raw);
    let env: WireRfEnvelope = match serde_json::from_str(json_slice) {
        Ok(v) => v,
        Err(_) => {
            let cleaned = sanitize_json_control_chars(json_slice);
            serde_json::from_str(&cleaned)
                .map_err(|e| HadronError::Llm(format!("malformed RF Cavity JSON output: {e}")))?
        }
    };

    let mut validated_files = Vec::with_capacity(env.files.len());
    for f in env.files {
        let clean_path = if let Some(owned) = allowed_owned_paths {
            validate_particle_mutation_path(&f.path, owned)?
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
            validate_particle_deletion_path(&d, owned)?
        } else {
            sanitize_clean_relative_path(&d)?
        };
        validated_deletes.push(clean_del);
    }

    Ok(RfImpulseResponse {
        summary: env.summary,
        files: validated_files,
        delete_files: validated_deletes,
        bunch_plan: env.bunch_plan,
        applied_skill_id: env.applied_skill_id,
        contract_amendment_requested: env.contract_amendment_requested,
        tokens_used,
    })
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
