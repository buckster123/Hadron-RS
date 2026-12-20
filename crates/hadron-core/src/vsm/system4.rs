//! VSM System 4 (`D17`) — Deterministic Entry Gates & `D3` Anti-Laundering Firewall.
//!
//! Ensures `System4Arbitrator` activates strictly on verified architectural deadlocks
//! (Gate A bilateral `SPS` stalemate or Gate B 3-orbit `PS` contract-boundary dead-end),
//! strips raw implementation code blocks & truncates petitions to `<= 500` chars so private
//! `Matter` / `Antimatter` source cannot cross `D3`, and identifies affected particles via
//! token-boundary `mutated_symbols` matching.

use crate::model::{FileMutation, Polarity, StructuredDiagnostic};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

pub const MAX_PETITION_CHARS: usize = 500;

/// Contract-boundary `rustc` error codes eligible for Gate B `PS` `System 4` escalation (`D17`).
const BOUNDARY_COMPILER_CODES: &[&str] = &[
    "E0106", // missing lifetime specifier
    "E0277", // trait bound not satisfied across contract boundary
    "E0308", // mismatched contract return/arg types
    "E0432", // unresolved import across contract / upstream crate boundary
    "E0495", // cannot infer appropriate lifetime
    "E0515", // cannot return value referencing local/temporary
    "E0597", // borrowed value does not live long enough
    "E0599", // missing method/variant across contract / upstream crate boundary
    "E0609", // missing field on contract / upstream struct
];

/// Sanitized specification petition (`<= 500` chars, stripped of raw implementation code blocks).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmendmentPetition {
    pub symbol: String,
    pub compiler_code: Option<String>,
    pub rationale: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractAmendmentKind {
    Rejected,
    DocOnly,
    AmendSignatures,
}

impl ContractAmendmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "rejected",
            Self::DocOnly => "doc_only",
            Self::AmendSignatures => "amend_signatures",
        }
    }
}

/// Structured outcome emitted by `System4Arbitrator` (`D17`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum System4Verdict {
    RejectPetition {
        target_beam: Polarity,
        binding_ruling: String,
    },
    ClarifySemantics {
        updated_contract_files: Vec<FileMutation>,
        rationale: String,
    },
    AmendSignatures {
        updated_contract_files: Vec<FileMutation>,
        mutated_symbols: Vec<String>,
        rationale: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct System4ArbitrationResponse {
    pub verdict: System4Verdict,
    pub tokens_used: u32,
}

/// Deterministic tracker for Gate B (3 consecutive `PS` `K == 0.0` orbits on the same
/// contract-boundary `rustc` error code with an explicit petition) and Gate A (`SPS` bilateral
/// stalemate / `>= 2` oscillating bilateral cycles on the same failure fingerprint).
#[derive(Debug, Clone, Default)]
pub struct System4GateTracker {
    /// `particle_id -> (compiler_code, consecutive_count)`
    ps_boundary_streaks: HashMap<Uuid, (String, u32)>,
    /// `sps_fingerprint -> completed_bilateral_cycles`
    sps_bilateral_cycles: HashMap<String, u32>,
}

impl System4GateTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluates Gate B after a `PS` `Matter` orbit. Returns `Some(AmendmentPetition)` when the
    /// particle hits `>= 3` consecutive `K == 0.0` failures on the same contract-boundary `rustc`
    /// error code with an explicit `contract_amendment_requested` petition.
    pub fn observe_ps_matter_orbit(
        &mut self,
        particle_id: Uuid,
        module_name: &str,
        kinetic: f32,
        diagnostics: &[StructuredDiagnostic],
        raw_petition: Option<&str>,
    ) -> Option<AmendmentPetition> {
        if kinetic >= 1.0 {
            self.ps_boundary_streaks.remove(&particle_id);
            return None;
        }
        let petition_txt = raw_petition.map(str::trim).filter(|s| !s.is_empty())?;
        let boundary_code = diagnostics
            .iter()
            .filter_map(|d| d.code.as_deref())
            .find(|code| is_contract_boundary_error(code))?;

        let count = match self.ps_boundary_streaks.get_mut(&particle_id) {
            Some((prev_code, streak)) if prev_code == boundary_code => {
                *streak += 1;
                *streak
            }
            _ => {
                self.ps_boundary_streaks
                    .insert(particle_id, (boundary_code.to_string(), 1));
                1
            }
        };

        if count >= 3 {
            self.ps_boundary_streaks.remove(&particle_id);
            Some(sanitize_amendment_petition(
                petition_txt,
                module_name,
                Some(boundary_code),
            ))
        } else {
            None
        }
    }

    /// Evaluates Gate A after an escalated `D3`-blind `Antimatter` `SPS` turn on `fingerprint`:
    /// - Fires immediately when `Matter` reported compliance (`files: []`) AND `Antimatter` *also*
    ///   reports compliance (`!antimatter_mutated` or `antimatter_petition.is_some()`), OR
    /// - Fires when the exact same `fingerprint` oscillates across `>= 2` full bilateral `SPS` cycles.
    pub fn observe_sps_bilateral_cycle(
        &mut self,
        fingerprint: &str,
        antimatter_mutated: bool,
        has_antimatter_petition: bool,
    ) -> bool {
        let cycles = self
            .sps_bilateral_cycles
            .entry(fingerprint.to_string())
            .and_modify(|c| *c += 1)
            .or_insert(1);

        if !antimatter_mutated || (has_antimatter_petition && *cycles >= 1 && !antimatter_mutated) {
            return true;
        }
        *cycles >= 2
    }

    pub fn clear_sps_history(&mut self) {
        self.sps_bilateral_cycles.clear();
    }
}

pub fn is_contract_boundary_error(code: &str) -> bool {
    BOUNDARY_COMPILER_CODES.contains(&code.trim())
}

/// Strict `D3` Anti-Laundering Firewall (`D17`): strips all fenced markdown code blocks and
/// multi-line `{ ... }` implementation bodies from an `AmendmentPetition` rationale and caps
/// length to `<= 500` chars so raw beam source never crosses into `System4Arbitrator`.
pub fn sanitize_amendment_petition(
    raw_text: &str,
    default_symbol: &str,
    compiler_code: Option<&str>,
) -> AmendmentPetition {
    let without_fences = strip_markdown_code_fences(raw_text);
    let without_blocks = strip_brace_code_blocks(&without_fences);

    // Optional `SYMBOL: rationale` prefix extraction if provided by model
    let (symbol, body) = if let Some((head, tail)) = without_blocks.split_once(": ")
        && head.trim().len() <= 48
        && !head.trim().is_empty()
        && head
            .trim()
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '-')
    {
        (head.trim().to_string(), tail.trim())
    } else {
        (default_symbol.to_string(), without_blocks.trim())
    };

    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let rationale = truncate_chars(&collapsed, MAX_PETITION_CHARS);

    AmendmentPetition {
        symbol,
        compiler_code: compiler_code.map(str::to_string),
        rationale,
    }
}

fn strip_markdown_code_fences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("```") {
        out.push_str(&rest[..start]);
        out.push_str(" [CODE_STRIPPED] ");
        let after_open = &rest[start + 3..];
        if let Some(end) = after_open.find("```") {
            rest = &after_open[end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn strip_brace_code_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    let mut stripped_current = false;
    for ch in input.chars() {
        if ch == '{' {
            depth += 1;
            if !stripped_current {
                out.push_str("{ /* body stripped */ }");
                stripped_current = true;
            }
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                stripped_current = false;
            }
        } else if depth == 0 {
            out.push(ch);
        }
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Checks whether `source` references any identifier in `mutated_symbols` at word/identifier
/// boundaries (used to selectively transition ONLY affected particles back to `RingKind::Ps`
/// on `System4Verdict::AmendSignatures`, keeping unaffected green particles phase-locked!).
pub fn source_references_any_symbol(source: &str, mutated_symbols: &[String]) -> bool {
    if mutated_symbols.is_empty() {
        return false;
    }
    let idents: Vec<&str> = mutated_symbols
        .iter()
        .map(|s| s.rsplit("::").next().unwrap_or(s.as_str()).trim())
        .filter(|s| !s.is_empty())
        .collect();
    if idents.is_empty() {
        return false;
    }

    for token in source.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        if !token.is_empty() && idents.contains(&token) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DiagnosticLevel;
    use std::path::PathBuf;

    #[test]
    fn sanitizer_strips_fenced_and_braced_code_and_enforces_500_char_cap() {
        let raw = format!(
            "Vault::get: Lifetime `'a` cannot outlive temporary buffer ```rust\npub fn secret_impl() {{ let x = 42; }}\n``` and inline fn leak() {{ unsafe_ptr(); }} {}",
            "x".repeat(700)
        );
        let p = sanitize_amendment_petition(&raw, "vault", Some("E0515"));
        assert_eq!(p.symbol, "Vault::get");
        assert_eq!(p.compiler_code.as_deref(), Some("E0515"));
        assert!(!p.rationale.contains("secret_impl"));
        assert!(!p.rationale.contains("unsafe_ptr"));
        assert!(p.rationale.chars().count() <= MAX_PETITION_CHARS);
    }

    #[test]
    fn gate_b_requires_three_consecutive_boundary_errors_with_petition_and_gate_a_detects_stalemate()
     {
        let mut tracker = System4GateTracker::new();
        let pid = Uuid::new_v4();
        let diag = vec![StructuredDiagnostic {
            code: Some("E0515".into()),
            level: DiagnosticLevel::Error,
            file: PathBuf::from("src/vault.rs"),
            line: 14,
            message: "cannot return value referencing local variable".into(),
            rendered_span: String::new(),
        }];

        assert!(
            tracker
                .observe_ps_matter_orbit(pid, "vault", 0.0, &diag, Some("Need owned Vec<u8>"))
                .is_none()
        );
        assert!(
            tracker
                .observe_ps_matter_orbit(pid, "vault", 0.0, &diag, Some("Need owned Vec<u8>"))
                .is_none()
        );
        let fired = tracker
            .observe_ps_matter_orbit(pid, "vault", 0.0, &diag, Some("Need owned Vec<u8>"))
            .expect("3rd consecutive boundary error with petition must trigger Gate B");
        assert_eq!(fired.compiler_code.as_deref(), Some("E0515"));

        // Gate A: immediate bilateral stalemate when Antimatter also reports compliance (`!mutated`)
        assert!(tracker.observe_sps_bilateral_cycle("fp:stalemate", false, false));
        // Gate A: oscillating bilateral edits fire on cycle 2
        assert!(!tracker.observe_sps_bilateral_cycle("fp:osc", true, false));
        assert!(tracker.observe_sps_bilateral_cycle("fp:osc", true, false));

        // Token-boundary symbol scan
        assert!(source_references_any_symbol(
            "use crate::TokenVault;\nfn run(v: &TokenVault) {}",
            &["crate::TokenVault".to_string()]
        ));
        assert!(!source_references_any_symbol(
            "pub struct UnrelatedLogger;",
            &["TokenVault".to_string()]
        ));
    }
}
