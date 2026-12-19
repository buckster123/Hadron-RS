//! `hadron-tui` — 4-pane `ratatui` Synchrotron HUD (`hadron top` attach/replay + `hadron run --tui`).
//!
//! Consumes `hadron_core::hud::HudState` and `hadron_core::flight::FlightTailReader` so terminal
//! observability and future 3D GPU collider HUDs share one deterministic telemetry reducer.

pub mod runner;
pub mod ui;

pub use runner::{run_inline_tui, run_static_snapshot_tui, run_top_attach, run_top_replay};
pub use ui::{FocusedPane, HudModeKind, HudViewState, ReplayUiInfo, render_hud};

/// Renders a single headless 4-pane Synchrotron HUD frame to a plain text string (`width × height`)
/// without requiring a raw-mode TTY — ideal for `--dump-frame`, SSH summaries, and CI checks.
pub fn render_hud_snapshot_string(
    state: &hadron_core::HudState,
    view: &HudViewState,
    width: u16,
    height: u16,
) -> anyhow::Result<String> {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let backend = TestBackend::new(width.max(60), height.max(20));
    let mut terminal = Terminal::new(backend)?;
    terminal.draw(|f| render_hud(f, state, view))?;
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut row = String::new();
        for x in 0..buf.area.width {
            row.push_str(buf[(x, y)].symbol());
        }
        out.push_str(row.trim_end());
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use hadron_core::{
        ElementTier, EnergyVector, FlightRecordEnvelope, HadronEvent, HudState, ModelRole,
        MorphogenState, Octant, Polarity, RingKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn buffer_to_text(terminal: &Terminal<TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn renders_all_four_synchrotron_panes_cytokinesis_s3_sparkline_and_handles_small_terminals() {
        let run_id = Uuid::new_v4();
        let bunch_id = Uuid::new_v4();
        let p_matter = Uuid::new_v4();
        let p_anti = Uuid::new_v4();
        let now = Utc::now();

        let events = vec![
            HadronEvent::RunStarted {
                run_id,
                task: "Build circuit_ledger rate limiter and breaker".into(),
                target_ring: RingKind::Lhc,
                workspace_path: Some(PathBuf::from("/tmp/hadron-v03-beam")),
                reaction: Some("oxygen".into()),
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: p_matter,
                module_name: "breaker".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("src/breaker.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::ParticleSpawned {
                run_id,
                bunch_id,
                particle_id: p_anti,
                module_name: "breaker".into(),
                polarity: Polarity::Antimatter,
                ring: RingKind::Ps,
                owned_paths: vec![PathBuf::from("tests/breaker_adversarial.rs")],
                initial_energy: None,
                initial_morphogens: None,
                initial_loc: None,
            },
            HadronEvent::RingTransition {
                run_id,
                bunch_id,
                from: RingKind::Linac,
                to: RingKind::Ps,
            },
            HadronEvent::OctantEntered {
                run_id,
                particle_id: p_matter,
                module_name: "breaker".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                octant: Octant::RfCavity,
                orbit: 2,
                detail: "role=MatterCoder tier=He model=gemini-helium diff_cap=624".into(),
            },
            HadronEvent::CoulombBarrierIgnited {
                run_id,
                bunch_id,
                particle_id: p_anti,
                module_name: "breaker".into(),
                polarity: Polarity::Antimatter,
                ring: RingKind::Ps,
                orbit: 2,
                from_tier: ElementTier::Helium,
                to_tier: ElementTier::Carbon,
                model_id: "gemini-4-carbon".into(),
                trigger: "2 consecutive PS failures".into(),
            },
            HadronEvent::RfImpulseCompleted {
                run_id,
                ring: RingKind::Ps,
                role: ModelRole::Healer,
                particle_id: Some(p_anti),
                module_name: "breaker".into(),
                polarity: Polarity::Antimatter,
                model_id: "gemini-4-carbon".into(),
                element_tier: ElementTier::Carbon,
                coulomb_ignited: true,
                tokens_used: 412,
            },
            HadronEvent::OrbitCompleted {
                run_id,
                bunch_id,
                particle_id: p_matter,
                module_name: "breaker".into(),
                polarity: Polarity::Matter,
                ring: RingKind::Ps,
                orbit: 2,
                energy: EnergyVector {
                    kinetic: 1.0,
                    focus: 1.0,
                    luminosity: 0.8,
                    coherence: 0.8,
                },
                composite: 0.93,
                morphogens: MorphogenState {
                    churn: 0.60,
                    inflammation: 0.0,
                    mass: 0.49,
                    atp_pressure: 0.40,
                },
            },
            HadronEvent::ParticleFission {
                run_id,
                parent_id: p_matter,
                children: vec![],
                mass: 0.87,
                unlocked_subtree: Some("src/breaker/*.rs".into()),
                max_file_loc: 312,
            },
            HadronEvent::S3HomeostatWave {
                run_id,
                ring: RingKind::Ps,
                wave: 3,
                u_output: -0.129,
                ema_failure: 0.043,
                active_permits: 4,
                diff_line_cap: 150,
                consecutive_green_waves: 2,
            },
            HadronEvent::DetectorCompleted {
                run_id,
                ring: RingKind::Lhc,
                passed: true,
                passed_tests: 16,
                total_tests: 16,
                failed_tests: 0,
                timed_out: false,
                top_failure: None,
            },
            HadronEvent::CerebroActivity {
                run_id,
                op: "recall".into(),
                scope_label: "matter:breaker".into(),
                count: 2,
                has_champion: true,
                detail: "Beam-isolated recall surfaced 2 memories [SKILL_CHAMPION]".into(),
            },
            HadronEvent::RunCompleted {
                run_id,
                extracted: true,
                branch_or_patch: Some(format!("hadron/{run_id}")),
                total_orbits: 8,
                total_tokens: 315_388,
                final_energy: None,
                final_particles: Vec::new(),
            },
        ];

        let mut hud = HudState::new();
        let total_evs = events.len();
        let mut mid_burn_rendered = String::new();
        for (idx, ev) in events.into_iter().enumerate() {
            let is_rf_done = matches!(ev, HadronEvent::RfImpulseCompleted { .. });
            hud.apply_envelope(&FlightRecordEnvelope {
                seq: (idx + 1) as u64,
                timestamp: now,
                run_id,
                event: ev,
            });
            if is_rf_done {
                let mid_view =
                    HudViewState::new(HudModeKind::Replay, "/tmp/hadron-v03-beam/events.jsonl");
                mid_burn_rendered = render_hud_snapshot_string(&hud, &mid_view, 130, 38).unwrap();
            }
        }
        assert!(
            mid_burn_rendered.contains("C↯"),
            "active Coulomb tunneling must light up C↯ badge mid-run"
        );

        let mut view = HudViewState::new(HudModeKind::Replay, "/tmp/hadron-v03-beam/events.jsonl");
        view.replay = Some(ReplayUiInfo {
            paused: true,
            speed: 4,
            cursor: total_evs,
            total: total_evs,
        });

        let backend = TestBackend::new(130, 38);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_hud(f, &hud, &view)).unwrap();

        let rendered = buffer_to_text(&terminal);
        assert!(rendered.contains("HADRON-RS SYNCHROTRON"));
        assert!(rendered.contains("EXTRACTED"));
        assert!(rendered.contains("1 · COLLIDER BEAMLINE & OCTANTS"));
        assert!(rendered.contains("2 · PARTICLE BUNCH"));
        assert!(rendered.contains("3 · VSM S3 HOMEOSTAT"));
        assert!(rendered.contains("4 · LIVE DETECTOR, COLLIMATOR & CEREBRO FEED"));
        assert!(rendered.contains("src/breaker/*.rs"));
        assert!(rendered.contains("315,388"));
        assert!(rendered.contains("ANNIHILATION CLEAN"));
        assert!(rendered.contains("rxn:oxygen ↯1"));
        assert!(rendered.contains("ELEM"));
        assert!(
            !rendered.contains("C↯"),
            "extracted particle row must relax C↯ back to ground-state C"
        );

        // Small 60x18 terminal resize stress check (must never panic!)
        let tiny_backend = TestBackend::new(60, 18);
        let mut tiny_term = Terminal::new(tiny_backend).unwrap();
        tiny_term.draw(|f| render_hud(f, &hud, &view)).unwrap();
    }
}
