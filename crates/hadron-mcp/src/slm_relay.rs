use hadron_core::{
    EnergyVector, FlightRecordEnvelope, HudParticleRow, HudRunPhase, HudState, Polarity,
    RunStateSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const SLM_WATCH_CARD_MAX_CHARS: usize = 780;
pub const SLM_WATCH_DEFAULT_WAIT_SECS: u64 = 15;
pub const SLM_WATCH_MAX_WAIT_SECS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpProfile {
    #[default]
    Full,
    Slm,
}

impl McpProfile {
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "full" | "default" => Some(Self::Full),
            "slm" | "compact" | "3verb" => Some(Self::Slm),
            _ => None,
        }
    }

    pub fn from_args_and_env(args: &[String], env_val: Option<&str>) -> Result<Self, String> {
        let mut cli_raw: Option<String> = None;
        let mut i = 0usize;
        while i < args.len() {
            let a = &args[i];
            if let Some(rest) = a.strip_prefix("--profile=") {
                cli_raw = Some(rest.to_string());
            } else if a == "--profile" {
                let Some(next) = args.get(i + 1) else {
                    return Err("missing value after --profile (expected 'full' or 'slm')".into());
                };
                cli_raw = Some(next.clone());
                i += 1;
            }
            i += 1;
        }

        if let Some(raw) = cli_raw {
            return Self::parse_str(&raw)
                .ok_or_else(|| format!("invalid --profile='{raw}'; expected 'full' or 'slm'"));
        }
        if let Some(raw) = env_val.map(str::trim).filter(|s| !s.is_empty()) {
            return Self::parse_str(raw).ok_or_else(|| {
                format!("invalid HADRON_MCP_PROFILE='{raw}'; expected 'full' or 'slm'")
            });
        }
        Ok(Self::Full)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSlmConfirm {
    pub tool: &'static str,
    pub fingerprint: String,
    pub preview_summary: String,
}

/// Deterministic 12-hex-char FNV-1a-64 confirmation token binding `(tool, canonical_payload)`.
pub fn compute_confirm_id(tool: &str, fingerprint: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in tool
        .as_bytes()
        .iter()
        .chain(b":".iter())
        .chain(fingerprint.as_bytes().iter())
    {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:012x}", h & 0xffff_ffff_ffff)
}

pub fn check_or_issue_confirm(
    pending_map: &mut HashMap<String, PendingSlmConfirm>,
    tool: &'static str,
    fingerprint: String,
    preview_summary: String,
    args: &Value,
) -> Option<Value> {
    let confirm = args["confirm"].as_bool().unwrap_or(false);
    let supplied_id = args["confirm_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if confirm && let Some(cid) = supplied_id {
        if let Some(entry) = pending_map.get(cid)
            && entry.tool == tool
            && entry.fingerprint == fingerprint
        {
            pending_map.remove(cid);
            return None;
        }
        return Some(json!({
            "status": "confirmation_mismatch",
            "answer": format!("Invalid or expired confirm_id '{cid}' for {tool}; re-run dry-run preview first."),
            "pending_confirmation": null
        }));
    }

    // Cap pending map size to prevent unbounded growth in long daemon sessions.
    if pending_map.len() >= 64 {
        pending_map.clear();
    }
    let cid = compute_confirm_id(tool, &fingerprint);
    pending_map.insert(
        cid.clone(),
        PendingSlmConfirm {
            tool,
            fingerprint,
            preview_summary: preview_summary.clone(),
        },
    );
    Some(json!({
        "status": "confirmation_required",
        "answer": format!("Preview: {preview_summary} (requires user approval before execution)."),
        "pending_confirmation": {
            "confirm_id": cid,
            "preview_summary": preview_summary
        }
    }))
}

/// Normalize SLM `hadron_dispatch` arguments into the canonical `launch_async_job` shape.
pub fn normalize_slm_dispatch_args(
    args: &Value,
    default_cwd: Option<&Path>,
) -> Result<Value, String> {
    let goal = args["goal"]
        .as_str()
        .or_else(|| args["task"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing required string parameter 'goal'".to_string())?;

    let ws: PathBuf = if let Some(raw_ws) = args["workspace"]
        .as_str()
        .or_else(|| args["workspace_path"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        hadron_core::config::expand_tilde(Path::new(raw_ws))
    } else if let Some(cwd) = default_cwd {
        cwd.to_path_buf()
    } else {
        return Err("missing 'workspace' path and current directory unavailable".into());
    };

    let apply = args["apply"]
        .as_bool()
        .or_else(|| args["apply_on_extract"].as_bool())
        .unwrap_or(false);
    let harvest = args["harvest"].as_bool().unwrap_or(false);

    let mut norm = json!({
        "task": goal,
        "workspace_path": ws.to_string_lossy(),
        "apply_on_extract": apply,
        "harvest": harvest,
    });

    if let Some(rx) = args["reaction"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        norm["reaction"] = Value::String(rx.to_string());
    }

    if let Some(pkgs_raw) = args["packages"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if pkgs_raw.eq_ignore_ascii_case("auto") {
            norm["wavefront"] = Value::String("auto".into());
        } else {
            let parts: Vec<String> = pkgs_raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if parts.len() == 1 {
                norm["target_package"] = Value::String(parts[0].clone());
            } else if parts.len() > 1 {
                norm["target_packages"] = json!(parts);
            }
        }
    } else if let Some(arr) = args["packages"].as_array() {
        norm["target_packages"] = Value::Array(arr.clone());
    }

    Ok(norm)
}

#[inline]
pub fn clamp_watch_wait_secs(raw: Option<u64>) -> u64 {
    raw.unwrap_or(SLM_WATCH_DEFAULT_WAIT_SECS)
        .min(SLM_WATCH_MAX_WAIT_SECS)
}

/// Truncate a UTF-8 string cleanly at `<= max_chars` bytes on a valid char boundary.
pub fn truncate_utf8_card(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let suffix = "\n...[truncated]";
    let budget = max_bytes.saturating_sub(suffix.len());
    let cut = text.floor_char_boundary(budget);
    let mut out = text[..cut].trim_end().to_string();
    out.push_str(suffix);
    out
}

/// Pure SLM digest builder (`<= 780` bytes) summarizing `HudState` without flooding 4B KV cache.
pub fn format_slm_watch_card(
    run_id: Uuid,
    hud: &HudState,
    status: &str,
    detail: &str,
    terminal_error: Option<&str>,
) -> String {
    let active_particles: Vec<&HudParticleRow> = hud
        .particles
        .iter()
        .filter(|p| p.polarity != Polarity::Neutral && !p.fissioned)
        .collect();
    let sample_rows: Vec<&HudParticleRow> = if active_particles.is_empty() {
        hud.particles.iter().collect()
    } else {
        active_particles
    };

    let (mean_e, min_comp) = if sample_rows.is_empty() {
        (EnergyVector::default(), 0.0f32)
    } else {
        let n = sample_rows.len() as f32;
        let me = EnergyVector {
            kinetic: sample_rows.iter().map(|p| p.energy.kinetic).sum::<f32>() / n,
            focus: sample_rows.iter().map(|p| p.energy.focus).sum::<f32>() / n,
            luminosity: sample_rows.iter().map(|p| p.energy.luminosity).sum::<f32>() / n,
            coherence: sample_rows.iter().map(|p| p.energy.coherence).sum::<f32>() / n,
        };
        let mc = sample_rows
            .iter()
            .map(|p| p.composite)
            .reduce(f32::min)
            .unwrap_or(0.0);
        (me, mc)
    };

    let local_pct = if hud.total_tokens > 0 {
        (hud.local_tokens as f64 / hud.total_tokens as f64) * 100.0
    } else {
        0.0
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "Run {run_id} | status={status} | ring={} | orbits={} | min_E={min_comp:.2} (K={:.2} F={:.2} L={:.2}) | tok={} ({local_pct:.0}% local)",
        hud.current_ring.as_str(),
        hud.total_orbits,
        mean_e.kinetic,
        mean_e.focus,
        mean_e.luminosity,
        hud.total_tokens
    ));

    if hud.collision_total_tests > 0 {
        lines.push(format!(
            "Tests: {}/{} passed (passed={})",
            hud.collision_passed_tests,
            hud.collision_total_tests,
            hud.last_collision_passed.unwrap_or(false)
        ));
    }
    if let Some(ref br) = hud.extracted_branch {
        lines.push(format!("Extracted: {br}"));
    }
    if let Some(err) = terminal_error.filter(|s| !s.is_empty()) {
        lines.push(format!("Error: {err}"));
    }

    match detail {
        "particles" => {
            for p in sample_rows.iter().take(6) {
                let pol = match p.polarity {
                    Polarity::Matter => "M",
                    Polarity::Antimatter => "A",
                    Polarity::Neutral => "N",
                };
                lines.push(format!(
                    "- [{pol}] {} ({}) orb={} E={:.2}{}",
                    p.module_name,
                    p.ring.as_str(),
                    p.orbit,
                    p.composite,
                    p.last_diagnostic
                        .as_deref()
                        .map(|d| format!(" diag={d}"))
                        .unwrap_or_default()
                ));
            }
        }
        "errors" => {
            let mut any_diag = false;
            for p in sample_rows.iter() {
                if let Some(ref diag) = p.last_diagnostic {
                    any_diag = true;
                    let det = p.last_detail.as_deref().unwrap_or("");
                    let det_short = truncate_utf8_card(det, 140);
                    lines.push(format!("- {}: {diag} {det_short}", p.module_name));
                }
            }
            if !any_diag {
                lines.push("No active particle diagnostics.".into());
            }
        }
        _ => {
            if let Some(last_feed) = hud.feed.back() {
                lines.push(format!("Latest: {}", last_feed.summary));
            }
            for p in sample_rows
                .iter()
                .filter(|p| p.last_diagnostic.is_some())
                .take(2)
            {
                lines.push(format!(
                    "Blocker {}: {}",
                    p.module_name,
                    p.last_diagnostic.as_deref().unwrap_or("")
                ));
            }
        }
    }

    truncate_utf8_card(&lines.join("\n"), SLM_WATCH_CARD_MAX_CHARS)
}

pub fn fold_hud_from_envelopes_or_snapshot(
    envelopes: &[FlightRecordEnvelope],
    snapshot_opt: Option<&RunStateSnapshot>,
    is_active: bool,
) -> (HudState, String) {
    let mut hud = if !envelopes.is_empty() {
        let mut h = HudState::new();
        for env in envelopes {
            h.apply_envelope(env);
        }
        h
    } else if let Some(snap) = snapshot_opt {
        HudState::from_snapshot(snap)
    } else {
        HudState::new()
    };

    if !is_active
        && hud.phase == HudRunPhase::Circulating
        && let Some(snap) = snapshot_opt
    {
        hud.phase = match snap.status.as_str() {
            "extracted" => HudRunPhase::Extracted,
            "circulating" => HudRunPhase::Circulating,
            _ => HudRunPhase::BeamDumped,
        };
    }

    let status = if is_active {
        "circulating".to_string()
    } else if let Some(snap) = snapshot_opt {
        snap.status.clone()
    } else {
        match hud.phase {
            HudRunPhase::Extracted => "extracted".to_string(),
            HudRunPhase::BeamDumped => "beam_dumped".to_string(),
            _ => "circulating".to_string(),
        }
    };

    (hud, status)
}

/// Compact 3-verb `--profile=slm` schema (`<= 175` OpenAI tool-schema tokens total).
pub fn advertised_slm_tools() -> Value {
    json!([
        {
            "name": "hadron_dispatch",
            "description": "Start a background multi-file coding & test run in Hadron (returns run_id).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "goal": { "type": "string" },
                    "workspace": { "type": "string" },
                    "packages": { "type": "string", "description": "Pkg, CSV, or 'auto'" },
                    "reaction": { "type": "string" },
                    "apply": { "type": "boolean" },
                    "harvest": { "type": "boolean" },
                    "confirm": { "type": "boolean" },
                    "confirm_id": { "type": "string" }
                },
                "required": ["goal"]
            }
        },
        {
            "name": "hadron_watch",
            "description": "Wait briefly for progress and return a compact status digest of a Hadron run.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string" },
                    "wait_secs": { "type": "integer" },
                    "detail": { "type": "string", "enum": ["summary", "particles", "errors"] }
                }
            }
        },
        {
            "name": "hadron_steer",
            "description": "Abort, steer, or run $0 memory dream consolidation on a Hadron run.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string" },
                    "action": { "type": "string", "enum": ["abort", "amend", "force_extract", "pivot", "dream"] },
                    "note": { "type": "string" },
                    "confirm": { "type": "boolean" },
                    "confirm_id": { "type": "string" }
                },
                "required": ["action"]
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use hadron_core::RingKind;

    #[test]
    fn parses_mcp_profile_cli_and_env_precedence() {
        assert_eq!(
            McpProfile::from_args_and_env(&["hadron-mcp".into()], None).unwrap(),
            McpProfile::Full
        );
        assert_eq!(
            McpProfile::from_args_and_env(&["hadron-mcp".into()], Some("slm")).unwrap(),
            McpProfile::Slm
        );
        assert_eq!(
            McpProfile::from_args_and_env(
                &["hadron-mcp".into(), "--profile=full".into()],
                Some("slm")
            )
            .unwrap(),
            McpProfile::Full
        );
        assert_eq!(
            McpProfile::from_args_and_env(
                &["hadron-mcp".into(), "--profile".into(), "slm".into()],
                None
            )
            .unwrap(),
            McpProfile::Slm
        );
        assert!(
            McpProfile::from_args_and_env(&["hadron-mcp".into(), "--profile=bogus".into()], None)
                .is_err()
        );
        assert!(McpProfile::from_args_and_env(&["hadron-mcp".into()], Some("bogus")).is_err());
    }

    #[test]
    fn slm_schema_stays_within_compact_token_budget_and_confirm_id_binds_payload() {
        let tools = advertised_slm_tools();
        let arr = tools.as_array().unwrap();
        assert_eq!(arr.len(), 3);
        let serialized = serde_json::to_string(&tools).unwrap();
        // ~4 chars/token => 175 tokens ~= 700–1,050 JSON bytes
        assert!(
            serialized.len() <= 1_150,
            "SLM 3-verb schema JSON exceeded compact budget: {} bytes",
            serialized.len()
        );

        let mut pending = HashMap::new();
        let challenge = check_or_issue_confirm(
            &mut pending,
            "hadron_dispatch",
            "ws=/tmp/repo|goal=add parser|apply=true".into(),
            "hadron_dispatch(apply=true, workspace='/tmp/repo')".into(),
            &json!({"goal": "add parser", "apply": true}),
        )
        .expect("must issue dry-run confirm_id challenge");
        let cid = challenge["pending_confirmation"]["confirm_id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(cid.len(), 12);

        // Tampered fingerprint with old confirm_id is rejected:
        let mismatch = check_or_issue_confirm(
            &mut pending,
            "hadron_dispatch",
            "ws=/tmp/other_repo|goal=add parser|apply=true".into(),
            "tampered".into(),
            &json!({"confirm": true, "confirm_id": cid}),
        )
        .expect("tampered payload must fail confirm_id check");
        assert_eq!(mismatch["status"], "confirmation_mismatch");

        // Exact matching payload + confirm_id clears cleanly and consumes the token once:
        let cleared = check_or_issue_confirm(
            &mut pending,
            "hadron_dispatch",
            "ws=/tmp/repo|goal=add parser|apply=true".into(),
            "hadron_dispatch(apply=true, workspace='/tmp/repo')".into(),
            &json!({"confirm": true, "confirm_id": cid}),
        );
        assert!(cleared.is_none());
        assert!(!pending.contains_key(&cid));
    }

    #[test]
    fn watch_card_caps_utf8_cleanly_and_normalizes_dispatch_args() {
        let norm = normalize_slm_dispatch_args(
            &json!({
                "goal": "Implement FNV-1a replay guard",
                "packages": "auto",
                "reaction": "cno_cycle",
                "apply": false,
                "harvest": true
            }),
            Some(Path::new("/tmp/demo-ws")),
        )
        .unwrap();
        assert_eq!(norm["task"], "Implement FNV-1a replay guard");
        assert_eq!(norm["workspace_path"], "/tmp/demo-ws");
        assert_eq!(norm["wavefront"], "auto");
        assert_eq!(norm["reaction"], "cno_cycle");
        assert_eq!(norm["harvest"], true);

        let snap = RunStateSnapshot {
            run_id: Uuid::nil(),
            task: "Build multi-byte UTF-8 box diagnostics ┌──────┐".into(),
            workspace_path: PathBuf::from("/tmp/demo-ws"),
            target_ring: RingKind::Lhc,
            reaction: Some("cno_cycle".into()),
            status: "extracted".into(),
            bunches: Vec::new(),
            particles: Vec::new(),
            pid_output: 0.0,
            active_permits: 2,
            current_diff_cap: 150,
            total_tokens_used: 12_345,
            extracted_branch: Some("hadron/extract-0000".into()),
            algedonic_alerts: Vec::new(),
            updated_at: Utc::now(),
        };
        let (hud, status) = fold_hud_from_envelopes_or_snapshot(&[], Some(&snap), false);
        let long_err = "┌─ error[E0614]: ".repeat(80);
        let card = format_slm_watch_card(Uuid::nil(), &hud, &status, "summary", Some(&long_err));
        assert!(card.len() <= SLM_WATCH_CARD_MAX_CHARS);
        assert!(card.contains("status=extracted"));
    }
}
