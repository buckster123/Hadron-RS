use crate::error::Result;
use crate::model::{DiagnosticLevel, StructuredDiagnostic};
use crate::ports::{
    CerebroMemoryType, MemoryPort, MemoryScope, RecallQuery, RecalledMemory, RememberRequest,
    StoreSkillRequest,
};
use crate::topology::ElementTier;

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

/// Stage 2 (Diagnosis): Queries `CerebroCortex-RS` for winning `Procedural` repair skills and
/// `Affective` dead-end warnings matching `failure_fingerprint`.
pub async fn recall_immune_remedies(
    memory: &dyn MemoryPort,
    module_name: &str,
    failure_fingerprint: &str,
) -> Result<Vec<RecalledMemory>> {
    memory
        .recall(RecallQuery {
            query: format!("{module_name} {failure_fingerprint}"),
            scope: MemoryScope::Shared {
                role_agent_id: "hadron:healer".to_string(),
            },
            shared_only: true,
            memory_types: Some(vec![
                CerebroMemoryType::Procedural,
                CerebroMemoryType::Affective,
            ]),
            tags_filter: Vec::new(),
            limit: 4,
        })
        .await
}

/// Stage 4 (Remodeling): Updates the Darwinian skill win/loss ledger in `CerebroCortex-RS` after a
/// `HealerAgent` orbit completes, attaching `D18` catalytic provenance tags (`element:<tier>`, `coulomb:<bool>`).
pub async fn record_healing_remodeling(
    memory: &dyn MemoryPort,
    applied_skill_id: Option<&str>,
    failure_fingerprint: &str,
    repair_summary: &str,
    healed_successfully: bool,
    element_tier: Option<ElementTier>,
    coulomb_ignited: bool,
) -> Result<()> {
    let niche_tag = format!("niche:{failure_fingerprint}");
    if healed_successfully {
        if let Some(proc_id) = applied_skill_id {
            memory.record_skill_outcome(proc_id, true).await?;
        } else {
            let mut tags = vec![
                "hadron:skill".to_string(),
                "hadron:repair".to_string(),
                niche_tag,
                "outcome:win".to_string(),
                format!("coulomb:{coulomb_ignited}"),
            ];
            if let Some(tier) = element_tier {
                tags.push(format!("element:{}", tier.as_str()));
            }
            let _ = memory
                .store_repair_skill(StoreSkillRequest {
                    content: format!(
                        "Winning repair for `{failure_fingerprint}`: {repair_summary}"
                    ),
                    tags,
                    derived_from: Vec::new(),
                })
                .await?;
        }
    } else {
        if let Some(proc_id) = applied_skill_id {
            let _ = memory.record_skill_outcome(proc_id, false).await;
        }
        let _ = memory
            .remember(RememberRequest {
                content: format!(
                    "Avoid unsuccessful repair strategy `{repair_summary}` for `{failure_fingerprint}`"
                ),
                memory_type: CerebroMemoryType::Affective,
                salience: Some(0.90),
                tags: vec![
                    "hadron:immune".to_string(),
                    "hadron:warning".to_string(),
                    niche_tag,
                ],
                scope: MemoryScope::Shared {
                    role_agent_id: "hadron:immune".to_string(),
                },
                link_to_ids: Vec::new(),
            })
            .await?;
    }
    Ok(())
}
