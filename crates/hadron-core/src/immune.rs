use crate::error::Result;
use crate::model::{DiagnosticLevel, LanguageKind, StructuredDiagnostic};
use crate::ports::{
    CerebroMemoryType, MemoryPort, MemoryScope, ProcedureQuery, RecallQuery, RecalledMemory,
    RememberOutcome, RememberRequest, StoreSkillRequest, item_matches_language_firewall,
    norm_cerebro_tag,
};
use crate::topology::ElementTier;

/// Path-independent polyglot diagnostic niche (`D24` §1.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolyglotFailureNiche {
    pub language: LanguageKind,
    pub level_slug: &'static str,
    pub normalized_code: String,
    /// Canonical `diag:<level>:<code_lc>` tag (e.g., `diag:error:e0308`, `diag:test:test-fail`).
    pub diag_tag: String,
    /// Canonical `lang:<slug>` tag (`lang:rust`, `lang:typescript`, `lang:python`, `lang:go`).
    pub lang_tag: String,
}

/// Telemetry returned by `record_polyglot_healing_remodeling` (`D24` §1.4).
#[derive(Debug, Clone, Default)]
pub struct HealingRemodelingReport {
    pub minted_skill_id: Option<String>,
    pub graded_procedure_id: Option<String>,
    pub graded_won: Option<bool>,
    pub anomaly_outcome: Option<RememberOutcome>,
    pub diag_tag: String,
    pub lang_tag: String,
}

pub fn diagnostic_level_slug(level: DiagnosticLevel) -> &'static str {
    match level {
        DiagnosticLevel::BetrayalViolation => "betrayal",
        DiagnosticLevel::Error => "error",
        DiagnosticLevel::TestFailure => "test",
        DiagnosticLevel::Warning => "warning",
    }
}

/// Normalizes a compiler/linter/test diagnostic code into a canonical lowercase hyphenated slug
/// matching `CerebroCortex-RS` `ProceduralEngine::norm_tag` (`D24`).
pub fn normalize_diagnostic_code(level: DiagnosticLevel, raw_code: Option<&str>) -> String {
    if let Some(code) = raw_code.map(str::trim).filter(|s| !s.is_empty()) {
        let cleaned = norm_cerebro_tag(code)
            .replace([':', '/', '\\', '(', ')', '[', ']'], "-")
            .trim_matches('-')
            .to_string();
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    match level {
        DiagnosticLevel::BetrayalViolation => "betrayal".to_string(),
        DiagnosticLevel::Error => "err".to_string(),
        DiagnosticLevel::TestFailure => "test-fail".to_string(),
        DiagnosticLevel::Warning => "warn".to_string(),
    }
}

/// Computes a path-independent `(LanguageKind, DiagnosticLevel, normalized_code)` niche so repair
/// skills transfer cleanly across files, modules, and episodes without cross-language pollution (`D24`).
pub fn compute_polyglot_failure_niche(
    language: LanguageKind,
    diagnostics: &[StructuredDiagnostic],
    fallback_fingerprint: &str,
) -> PolyglotFailureNiche {
    let lang_tag = format!("lang:{}", language.as_str());
    if let Some(primary) = diagnostics
        .iter()
        .find(|d| {
            matches!(
                d.level,
                DiagnosticLevel::BetrayalViolation
                    | DiagnosticLevel::Error
                    | DiagnosticLevel::TestFailure
            )
        })
        .or_else(|| diagnostics.first())
    {
        let level_slug = diagnostic_level_slug(primary.level);
        let normalized_code = normalize_diagnostic_code(primary.level, primary.code.as_deref());
        let diag_tag = format!("diag:{level_slug}:{normalized_code}");
        return PolyglotFailureNiche {
            language,
            level_slug,
            normalized_code,
            diag_tag,
            lang_tag,
        };
    }

    let mut parts = fallback_fingerprint.split(':');
    let first = parts.next().unwrap_or("error").to_ascii_lowercase();
    let second = parts.next().unwrap_or("collision-mismatch");
    let level = if first.contains("betrayal") {
        DiagnosticLevel::BetrayalViolation
    } else if first.contains("test") || first == "sps" {
        DiagnosticLevel::TestFailure
    } else if first.contains("warn") {
        DiagnosticLevel::Warning
    } else {
        DiagnosticLevel::Error
    };
    let level_slug = diagnostic_level_slug(level);
    let normalized_code = normalize_diagnostic_code(level, Some(second));
    let diag_tag = format!("diag:{level_slug}:{normalized_code}");
    PolyglotFailureNiche {
        language,
        level_slug,
        normalized_code,
        diag_tag,
        lang_tag,
    }
}

/// Computes a stable diagnostic fingerprint (e.g., `rustc:E0308:src/lib.rs` or `test:TEST_FAIL`)
/// so repeated identical traumas divert the particle into the Adaptive Immune Quarantine lane.
pub fn compute_failure_fingerprint(diagnostics: &[StructuredDiagnostic]) -> Option<String> {
    let primary = diagnostics.iter().find(|d| {
        matches!(
            d.level,
            DiagnosticLevel::BetrayalViolation
                | DiagnosticLevel::Error
                | DiagnosticLevel::TestFailure
        )
    })?;

    let code = primary.code.as_deref().unwrap_or("ERR");
    Some(format!(
        "{:?}:{}:{}",
        primary.level,
        code,
        primary.file.display()
    ))
}

/// Stage 2 (Diagnosis, `D24`): Queries `CerebroCortex-RS` via two-stage `find_relevant_procedures`
/// (`cerebellum_v1` + Wilson LB − `l5_rpe_alert` + Polyglot `PT` Firewall) plus `Affective` BTSP
/// flashbulb hazard recalls under `"hadron:cortex"`.
pub async fn recall_immune_remedies_for_language(
    memory: &dyn MemoryPort,
    language: LanguageKind,
    module_name: &str,
    failure_fingerprint: &str,
    diagnostics: &[StructuredDiagnostic],
) -> Result<Vec<RecalledMemory>> {
    let niche = compute_polyglot_failure_niche(language, diagnostics, failure_fingerprint);
    let mut procedures = memory
        .find_relevant_procedures(ProcedureQuery {
            query: format!(
                "[{}] {} {module_name} {failure_fingerprint}",
                niche.lang_tag, niche.diag_tag
            ),
            tags: vec![
                niche.lang_tag.clone(),
                niche.diag_tag.clone(),
                "hadron:repair".to_string(),
            ],
            concepts: vec![niche.normalized_code.clone(), module_name.to_string()],
            target_language: Some(language),
            limit: 3,
        })
        .await
        .unwrap_or_default();

    let warnings = memory
        .recall(RecallQuery {
            query: format!(
                "[{}] {} {module_name} {failure_fingerprint}",
                niche.lang_tag, niche.diag_tag
            ),
            scope: MemoryScope::shared_cortex(),
            shared_only: true,
            memory_types: Some(vec![CerebroMemoryType::Affective]),
            tags_filter: Vec::new(),
            limit: 4,
        })
        .await
        .unwrap_or_default();

    let mut combined: Vec<RecalledMemory> = Vec::with_capacity(4);
    for w in warnings {
        let (allowed, _) = item_matches_language_firewall(&w.tags, &w.content, Some(language));
        if allowed && !combined.iter().any(|existing| existing.id == w.id) {
            combined.push(w);
            if combined.len() >= 2 {
                break;
            }
        }
    }
    for p in procedures.drain(..) {
        if !combined.iter().any(|existing| existing.id == p.id) {
            combined.push(p);
            if combined.len() >= 4 {
                break;
            }
        }
    }
    Ok(combined)
}

/// Legacy Rust-defaulted Stage 2 recall wrapper preserved for source compatibility.
pub async fn recall_immune_remedies(
    memory: &dyn MemoryPort,
    module_name: &str,
    failure_fingerprint: &str,
) -> Result<Vec<RecalledMemory>> {
    recall_immune_remedies_for_language(
        memory,
        LanguageKind::Rust,
        module_name,
        failure_fingerprint,
        &[],
    )
    .await
}

/// Stage 4 (Bidirectional `cerebellum_v1` RPE Supervision & BTSP Anomaly Remodeling, `D24`):
/// - On `healed_successfully == true`: reinforces `applied_skill_id` with `record_skill_outcome(id, true)`
///   (`actual = 1.0`), or mints a path-independent `[lang:<slug>] [diag:<level>:<code>]` `Procedural`
///   repair skill and records its initial `true` outcome sample toward `MIN_OUTCOME_SAMPLES = 8`.
/// - On `healed_successfully == false`: penalizes `applied_skill_id` (or the top recalled procedure ID)
///   with `record_skill_outcome(id, false)` (`actual = 0.0` -> `-0.65` `l5_rpe_alert`!), and records an
///   auto-salience (`salience: None`) `Affective` anomaly under `"hadron:cortex"` eligible for BTSP plateau.
#[allow(clippy::too_many_arguments)]
pub async fn record_polyglot_healing_remodeling(
    memory: &dyn MemoryPort,
    language: LanguageKind,
    recalled_procedure_ids: &[String],
    applied_skill_id: Option<&str>,
    failure_fingerprint: &str,
    diagnostics: &[StructuredDiagnostic],
    repair_summary: &str,
    healed_successfully: bool,
    element_tier: Option<ElementTier>,
    coulomb_ignited: bool,
    derived_from_ids: Vec<String>,
) -> Result<HealingRemodelingReport> {
    let niche = compute_polyglot_failure_niche(language, diagnostics, failure_fingerprint);
    let clean_applied = applied_skill_id.map(str::trim).filter(|s| !s.is_empty());
    let niche_tag = format!("niche:{failure_fingerprint}");

    let mut report = HealingRemodelingReport {
        diag_tag: niche.diag_tag.clone(),
        lang_tag: niche.lang_tag.clone(),
        ..Default::default()
    };

    if healed_successfully {
        if let Some(proc_id) = clean_applied {
            memory.record_skill_outcome(proc_id, true).await?;
            report.graded_procedure_id = Some(proc_id.to_string());
            report.graded_won = Some(true);
        } else {
            let mut tags = vec![
                "hadron:skill".to_string(),
                "hadron:repair".to_string(),
                niche.lang_tag.clone(),
                niche.diag_tag.clone(),
                niche_tag,
                "outcome:win".to_string(),
                format!("coulomb:{coulomb_ignited}"),
            ];
            if let Some(tier) = element_tier {
                tags.push(format!("element:{}", tier.as_str()));
            }
            let new_proc_id = memory
                .store_repair_skill(StoreSkillRequest {
                    content: format!(
                        "[{}] [{}] Winning repair for `{failure_fingerprint}`: {repair_summary}",
                        niche.lang_tag, niche.diag_tag
                    ),
                    tags,
                    derived_from: derived_from_ids,
                })
                .await?;
            // Populate `procedure_outcomes` immediately on verified mint (`D24` §1.4).
            let _ = memory.record_skill_outcome(&new_proc_id, true).await;
            report.minted_skill_id = Some(new_proc_id.clone());
            report.graded_procedure_id = Some(new_proc_id);
            report.graded_won = Some(true);
        }
    } else {
        if let Some(proc_id) =
            clean_applied.or_else(|| recalled_procedure_ids.first().map(String::as_str))
        {
            let _ = memory.record_skill_outcome(proc_id, false).await;
            report.graded_procedure_id = Some(proc_id.to_string());
            report.graded_won = Some(false);
        }
        let outcome = memory
            .remember_with_outcome(RememberRequest {
                content: format!(
                    "CRITICAL ANOMALY [{}] [{}]: Unsuccessful repair strategy `{repair_summary}` failed to resolve `{failure_fingerprint}`!",
                    niche.lang_tag, niche.diag_tag
                ),
                memory_type: CerebroMemoryType::Affective,
                salience: None,
                tags: vec![
                    "hadron:immune".to_string(),
                    "hadron:warning".to_string(),
                    niche.lang_tag,
                    niche.diag_tag,
                    niche_tag,
                ],
                scope: MemoryScope::shared_cortex(),
                link_to_ids: derived_from_ids,
            })
            .await?;
        report.anomaly_outcome = Some(outcome);
    }

    Ok(report)
}

/// Legacy Stage 4 wrapper delegating to `record_polyglot_healing_remodeling` (`LanguageKind::Rust`).
pub async fn record_healing_remodeling(
    memory: &dyn MemoryPort,
    applied_skill_id: Option<&str>,
    failure_fingerprint: &str,
    repair_summary: &str,
    healed_successfully: bool,
    element_tier: Option<ElementTier>,
    coulomb_ignited: bool,
) -> Result<()> {
    let _ = record_polyglot_healing_remodeling(
        memory,
        LanguageKind::Rust,
        &[],
        applied_skill_id,
        failure_fingerprint,
        &[],
        repair_summary,
        healed_successfully,
        element_tier,
        coulomb_ignited,
        Vec::new(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::DreamReport;
    use async_trait::async_trait;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    #[derive(Default)]
    struct RecordingMemory {
        outcomes: Mutex<Vec<(String, bool)>>,
        stored_skills: Mutex<Vec<StoreSkillRequest>>,
        remembered: Mutex<Vec<RememberRequest>>,
    }

    #[async_trait]
    impl MemoryPort for RecordingMemory {
        async fn bootstrap_session(&self, _q: &str, _a: &str) -> Result<String> {
            Ok(String::new())
        }
        async fn remember(&self, req: RememberRequest) -> Result<String> {
            self.remembered.lock().unwrap().push(req);
            Ok("mem_anomaly_1".to_string())
        }
        async fn recall(&self, _q: RecallQuery) -> Result<Vec<RecalledMemory>> {
            Ok(Vec::new())
        }
        async fn store_repair_skill(&self, req: StoreSkillRequest) -> Result<String> {
            self.stored_skills.lock().unwrap().push(req);
            Ok("proc_minted_1".to_string())
        }
        async fn record_skill_outcome(&self, procedure_id: &str, won: bool) -> Result<()> {
            self.outcomes
                .lock()
                .unwrap()
                .push((procedure_id.to_string(), won));
            Ok(())
        }
        async fn ingest_reference_file(&self, _p: &Path, _t: Vec<String>) -> Result<usize> {
            Ok(0)
        }
        async fn trigger_dream(&self, _a: Option<&str>) -> Result<DreamReport> {
            Ok(DreamReport::default())
        }
    }

    #[test]
    fn polyglot_failure_niche_is_path_independent_and_normalized() {
        let diag_a = StructuredDiagnostic {
            code: Some("TS_IMPORT_TYPE".to_string()),
            level: DiagnosticLevel::BetrayalViolation,
            file: PathBuf::from("packages/web/src/alpha.ts"),
            line: 12,
            message: "type-only import required".to_string(),
            rendered_span: String::new(),
        };
        let diag_b = StructuredDiagnostic {
            code: Some("ts_import_type".to_string()),
            level: DiagnosticLevel::BetrayalViolation,
            file: PathBuf::from("src/deep/beta.ts"),
            line: 88,
            message: "type-only import required".to_string(),
            rendered_span: String::new(),
        };

        let niche_a = compute_polyglot_failure_niche(
            LanguageKind::TypeScript,
            std::slice::from_ref(&diag_a),
            "BetrayalViolation:TS_IMPORT_TYPE:packages/web/src/alpha.ts",
        );
        let niche_b = compute_polyglot_failure_niche(
            LanguageKind::TypeScript,
            std::slice::from_ref(&diag_b),
            "BetrayalViolation:ts_import_type:src/deep/beta.ts",
        );
        assert_eq!(niche_a, niche_b);
        assert_eq!(niche_a.lang_tag, "lang:typescript");
        assert_eq!(niche_a.diag_tag, "diag:betrayal:ts-import-type");
    }

    #[tokio::test]
    async fn bidirectional_rpe_supervision_grades_minted_wins_and_recalled_losses_with_auto_salience_btsp()
     {
        let mem = RecordingMemory::default();
        let diags = vec![StructuredDiagnostic {
            code: Some("F401".to_string()),
            level: DiagnosticLevel::Error,
            file: PathBuf::from("src/pkg/mod_a.py"),
            line: 3,
            message: "unused import".to_string(),
            rendered_span: String::new(),
        }];

        // 1. Failed repair with recalled procedure -> penalizes `proc_recalled_9` with `false`
        //    and stores `salience: None` Affective CRITICAL ANOMALY under `hadron:cortex`!
        let loss_rep = record_polyglot_healing_remodeling(
            &mem,
            LanguageKind::Python,
            &["proc_recalled_9".to_string()],
            None,
            "Error:F401:src/pkg/mod_a.py",
            &diags,
            "Kept unused typing import",
            false,
            Some(ElementTier::Helium),
            false,
            vec!["ep_step_5".to_string()],
        )
        .await
        .unwrap();
        assert_eq!(
            loss_rep.graded_procedure_id.as_deref(),
            Some("proc_recalled_9")
        );
        assert_eq!(loss_rep.graded_won, Some(false));
        {
            let remembered = mem.remembered.lock().unwrap();
            assert_eq!(remembered.len(), 1);
            assert_eq!(
                remembered[0].salience, None,
                "BTSP unlock requires salience: None!"
            );
            assert_eq!(remembered[0].scope, MemoryScope::shared_cortex());
            assert!(remembered[0].content.contains("CRITICAL ANOMALY"));
            assert!(remembered[0].content.contains("[lang:python]"));
            assert!(remembered[0].content.contains("[diag:error:f401]"));
        }

        // 2. Winning new repair -> mints tagged procedure AND records initial `(proc_minted_1, true)` outcome!
        let win_rep = record_polyglot_healing_remodeling(
            &mem,
            LanguageKind::Python,
            &[],
            None,
            "Error:F401:src/pkg/mod_a.py",
            &diags,
            "Pruned unused import and guarded TYPE_CHECKING",
            true,
            Some(ElementTier::Carbon),
            true,
            vec!["mem_anomaly_1".to_string()],
        )
        .await
        .unwrap();
        assert_eq!(win_rep.minted_skill_id.as_deref(), Some("proc_minted_1"));
        assert_eq!(win_rep.graded_won, Some(true));
        let outcomes = mem.outcomes.lock().unwrap().clone();
        assert_eq!(
            outcomes,
            vec![
                ("proc_recalled_9".to_string(), false),
                ("proc_minted_1".to_string(), true),
            ]
        );
        let skills = mem.stored_skills.lock().unwrap();
        assert_eq!(skills.len(), 1);
        assert!(skills[0].tags.contains(&"lang:python".to_string()));
        assert!(skills[0].tags.contains(&"diag:error:f401".to_string()));
        assert!(skills[0].tags.contains(&"element:carbon".to_string()));
        assert!(skills[0].tags.contains(&"coulomb:true".to_string()));
    }
}
