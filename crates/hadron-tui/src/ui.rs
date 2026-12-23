use hadron_core::{
    ActiveBeamStation, ElementTier, HudFeedKind, HudParticleRow, HudRunPhase, HudState, Octant,
    Polarity, RingKind, short_package_badge,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Sparkline, Table, TableState};

const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusedPane {
    Beamline,
    Particles,
    Homeostat,
    Feed,
}

impl FocusedPane {
    pub fn next(self) -> Self {
        match self {
            Self::Beamline => Self::Particles,
            Self::Particles => Self::Homeostat,
            Self::Homeostat => Self::Feed,
            Self::Feed => Self::Beamline,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Beamline => Self::Feed,
            Self::Particles => Self::Beamline,
            Self::Homeostat => Self::Particles,
            Self::Feed => Self::Homeostat,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudModeKind {
    LiveAttach,
    InlineRun,
    Replay,
}

#[derive(Debug, Clone)]
pub struct ReplayUiInfo {
    pub paused: bool,
    pub speed: u32,
    pub cursor: usize,
    pub total: usize,
}

#[derive(Debug, Clone)]
pub struct HudViewState {
    pub mode: HudModeKind,
    pub source_label: String,
    pub focused: FocusedPane,
    pub selected_particle: usize,
    pub package_filter: Option<String>,
    pub feed_scroll_from_bottom: usize,
    pub tick: u64,
    pub replay: Option<ReplayUiInfo>,
}

impl HudViewState {
    pub fn new(mode: HudModeKind, source_label: impl Into<String>) -> Self {
        Self {
            mode,
            source_label: source_label.into(),
            focused: FocusedPane::Particles,
            selected_particle: 0,
            package_filter: None,
            feed_scroll_from_bottom: 0,
            tick: 0,
            replay: None,
        }
    }

    pub fn visible_particles<'a>(&self, state: &'a HudState) -> Vec<&'a HudParticleRow> {
        match &self.package_filter {
            Some(pkg) => state
                .particles
                .iter()
                .filter(|p| p.package_name.as_deref() == Some(pkg.as_str()))
                .collect(),
            None => state.particles.iter().collect(),
        }
    }

    /// Cycles the active multi-bunch package filter (`ALL -> pkg_0 -> ... -> pkg_n -> ALL`) via `[` / `]`.
    pub fn cycle_package_filter(&mut self, state: &HudState, forward: bool) {
        let pkgs = state.distinct_packages();
        if pkgs.len() <= 1 {
            self.package_filter = None;
            self.selected_particle = 0;
            return;
        }
        let cur_pos = match &self.package_filter {
            None => 0usize,
            Some(cur) => pkgs
                .iter()
                .position(|p| p == cur)
                .map(|i| i + 1)
                .unwrap_or(0),
        };
        let slot_count = pkgs.len() + 1;
        let next_pos = if forward {
            (cur_pos + 1) % slot_count
        } else {
            (cur_pos + slot_count - 1) % slot_count
        };
        self.package_filter = if next_pos == 0 {
            None
        } else {
            Some(pkgs[next_pos - 1].clone())
        };
        self.selected_particle = 0;
        self.clamp_selections(state);
    }

    pub fn clamp_selections(&mut self, state: &HudState) {
        if let Some(pkg) = &self.package_filter
            && !state.distinct_packages().contains(pkg)
        {
            self.package_filter = None;
        }
        let visible_len = self.visible_particles(state).len();
        if visible_len == 0 {
            self.selected_particle = 0;
        } else if self.selected_particle >= visible_len {
            self.selected_particle = visible_len - 1;
        }
        let max_scroll = state.feed.len().saturating_sub(1);
        if self.feed_scroll_from_bottom > max_scroll {
            self.feed_scroll_from_bottom = max_scroll;
        }
    }

    pub fn spinner(&self, active: bool) -> &'static str {
        if active {
            SPINNER_FRAMES[(self.tick as usize) % SPINNER_FRAMES.len()]
        } else {
            "•"
        }
    }
}

/// Pure deterministic frame renderer for the 4-pane Hadron-RS Synchrotron HUD.
pub fn render_hud(frame: &mut Frame, state: &HudState, view: &HudViewState) {
    let area = frame.area();
    let beamline_height = if state.is_multi_crate() { 7 } else { 6 };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),               // Header & 4-Ring Pipeline
            Constraint::Length(beamline_height), // Pane 1: Collider Beamline, Octants & TT10 Wavefronts
            Constraint::Min(8),                  // Pane 2: Particle Bunch Table + Inspector
            Constraint::Length(5),               // Pane 3: VSM S3 Homeostat + Sparkline
            Constraint::Min(7),                  // Pane 4: Detector, Collimator & Cerebro Feed
            Constraint::Length(1),               // Footer Controls
        ])
        .split(area);

    render_header(frame, chunks[0], state, view);
    render_beamline_pane(frame, chunks[1], state, view);
    render_particles_pane(frame, chunks[2], state, view);
    render_s3_homeostat_pane(frame, chunks[3], state, view);
    render_live_feed_pane(frame, chunks[4], state, view);
    render_footer(frame, chunks[5], state, view);
}

fn pane_border_style(focused: bool) -> Style {
    if focused {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray)
    }
}

fn render_header(frame: &mut Frame, area: Rect, state: &HudState, view: &HudViewState) {
    let mode_span = match view.mode {
        HudModeKind::LiveAttach => Span::styled(
            " ● LIVE ATTACH ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        HudModeKind::InlineRun => Span::styled(
            " ▶ INLINE RUN ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::LightBlue)
                .add_modifier(Modifier::BOLD),
        ),
        HudModeKind::Replay => {
            let label = if let Some(rep) = &view.replay {
                format!(
                    " ↺ REPLAY {} {}x [{}/{}] ",
                    if rep.paused { "⏸" } else { "▶" },
                    rep.speed,
                    rep.cursor,
                    rep.total
                )
            } else {
                " ↺ REPLAY ".to_string()
            };
            Span::styled(
                label,
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
            )
        }
    };

    let (phase_bg, phase_fg) = match state.phase {
        HudRunPhase::Waiting => (Color::DarkGray, Color::White),
        HudRunPhase::Circulating => (Color::Blue, Color::White),
        HudRunPhase::Extracted => (Color::Green, Color::Black),
        HudRunPhase::BeamDumped => (Color::Red, Color::White),
    };
    let spin = view.spinner(state.phase == HudRunPhase::Circulating);
    let phase_span = Span::styled(
        format!(" {} {} ", spin, state.phase.label()),
        Style::default()
            .fg(phase_fg)
            .bg(phase_bg)
            .add_modifier(Modifier::BOLD),
    );

    let short_run = state
        .run_id
        .map(|id| id.to_string()[..8].to_string())
        .unwrap_or_else(|| "--------".to_string());
    let elapsed = state.elapsed_secs();
    let mins = elapsed / 60;
    let secs = elapsed % 60;

    let ring_line = build_ring_pipeline_spans(state);

    let rxn_str = match (&state.reaction, state.coulomb_ignitions) {
        (Some(rxn), c) if c > 0 => format!("  rxn:{rxn} ↯{c}"),
        (Some(rxn), _) => format!("  rxn:{rxn}"),
        (None, c) if c > 0 => format!("  ↯{c}"),
        (None, _) => String::new(),
    };

    let cog_str = if state.btsp_plateaus > 0 || state.rpe_alerts > 0 || state.jepa_steps > 0 {
        let mut badges = Vec::new();
        if state.btsp_plateaus > 0 {
            badges.push(format!("[BTSP ★{}]", state.btsp_plateaus));
        }
        if state.rpe_alerts > 0 {
            badges.push(format!("[RPE !{}]", state.rpe_alerts));
        }
        if state.jepa_steps > 0 {
            badges.push(format!(
                "JEPA:s{}/γ{:.2}",
                state.jepa_steps, state.jepa_maturity_gamma
            ));
        }
        format!("  {}", badges.join(" "))
    } else {
        String::new()
    };

    let line1 = Line::from(vec![
        Span::styled(
            "⚛ HADRON-RS SYNCHROTRON ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        mode_span,
        Span::raw(" "),
        phase_span,
        Span::styled(
            rxn_str,
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            cog_str,
            Style::default()
                .fg(Color::LightMagenta)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "  run:{short_run}  seq:#{}  orbits:{}  t:{mins:02}:{secs:02}",
                state.last_seq, state.total_orbits
            ),
            Style::default().fg(Color::Gray),
        ),
    ]);

    let mut line2_spans = vec![Span::styled(
        "  Rings: ",
        Style::default().fg(Color::DarkGray),
    )];
    line2_spans.extend(ring_line);
    line2_spans.push(Span::styled(
        format!("  │ {}", truncate_str(&state.task, 54)),
        Style::default().fg(Color::White),
    ));

    let block = Block::default()
        .borders(Borders::BOTTOM)
        .border_style(Style::default().fg(Color::DarkGray));
    let para = Paragraph::new(vec![line1, Line::from(line2_spans)]).block(block);
    frame.render_widget(para, area);
}

fn build_ring_pipeline_spans(state: &HudState) -> Vec<Span<'static>> {
    let rings = [
        (RingKind::Linac, "LINAC"),
        (RingKind::Ps, "PS ↻↺"),
        (RingKind::Sps, "SPS ✕"),
        (RingKind::Lhc, "LHC ★"),
    ];
    let mut spans = Vec::new();
    for (idx, (rk, title)) in rings.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::styled(" ──▶ ", Style::default().fg(Color::DarkGray)));
        }
        let style = if state.phase == HudRunPhase::Extracted && *rk <= state.current_ring {
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD)
        } else if *rk == state.current_ring && state.phase != HudRunPhase::Waiting {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if *rk < state.current_ring {
            Style::default().fg(Color::Green)
        } else if *rk > state.target_ring {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default().fg(Color::Gray)
        };
        let marker = if *rk < state.current_ring
            || (state.phase == HudRunPhase::Extracted && *rk == state.current_ring)
        {
            "✓"
        } else if *rk == state.current_ring && state.phase == HudRunPhase::Circulating {
            "◉"
        } else {
            "○"
        };
        spans.push(Span::styled(format!("[{marker} {title}]"), style));
    }
    spans
}

fn render_beamline_pane(frame: &mut Frame, area: Rect, state: &HudState, view: &HudViewState) {
    let active_octants = [
        state.active_neutral.as_ref().map(|a| a.octant),
        state.active_matter.as_ref().map(|a| a.octant),
        state.active_antimatter.as_ref().map(|a| a.octant),
    ];

    let stations = [
        (Octant::RfCavity, "P4 RF CAVITY"),
        (Octant::Collimator, "P3/P7 COLLIMATOR"),
        (Octant::Detector, "P1/P5 DETECTOR"),
        (Octant::Quadrupole, "QUADRUPOLE"),
        (Octant::BeamDumpCheck, "P6 DUMP GATE"),
    ];

    let mut st_spans = vec![Span::raw(" ")];
    for (i, (oct, name)) in stations.iter().enumerate() {
        if i > 0 {
            st_spans.push(Span::styled(" ══▶ ", Style::default().fg(Color::DarkGray)));
        }
        let is_lit = active_octants.contains(&Some(*oct))
            || (matches!(state.current_ring, RingKind::Sps | RingKind::Lhc)
                && *oct == Octant::Detector
                && state.phase == HudRunPhase::Circulating);
        let style = if is_lit {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        st_spans.push(Span::styled(format!(" [{name}] "), style));
    }

    let matter_line = format_beam_station_line(
        "  TI-2 Matter ↻    ",
        Color::Cyan,
        state
            .active_matter
            .as_ref()
            .or(state.active_neutral.as_ref()),
        state.phase,
    );
    let anti_line = format_beam_station_line(
        "  TI-8 Antimatter ↺",
        Color::LightMagenta,
        state.active_antimatter.as_ref(),
        state.phase,
    );

    let det_status = match state.last_collision_passed {
        Some(true) => Span::styled(
            format!(
                "CLEAN ({}/{} passed)",
                state.collision_passed_tests, state.collision_total_tests
            ),
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Some(false) => Span::styled(
            format!(
                "COUNTEREXAMPLE ({}/{} passed)",
                state.collision_passed_tests, state.collision_total_tests
            ),
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        None => Span::styled(
            "awaiting SPS/LHC chamber",
            Style::default().fg(Color::DarkGray),
        ),
    };

    let lock_style = if state.phase_locked_ids.is_empty() {
        Style::default().fg(Color::Gray)
    } else {
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    };
    let s2_line = Line::from(vec![
        Span::styled("  S2 & Detector    : ", Style::default().fg(Color::Gray)),
        Span::styled(
            format!(
                "Spread ΔE={:.2}  Phase-Locked={}  │  Collisions: ",
                state.bunch_spread,
                state.phase_locked_ids.len()
            ),
            lock_style,
        ),
        det_status,
    ]);

    let block = Block::default()
        .title(" 1 · COLLIDER BEAMLINE & OCTANTS ")
        .borders(Borders::ALL)
        .border_style(pane_border_style(view.focused == FocusedPane::Beamline));
    let mut lines = vec![Line::from(st_spans)];
    if state.is_multi_crate() {
        lines.push(build_tt10_wavefront_line(state));
    }
    lines.extend([matter_line, anti_line, s2_line]);
    let para = Paragraph::new(lines).block(block);
    frame.render_widget(para, area);
}

fn build_tt10_wavefront_line(state: &HudState) -> Line<'static> {
    let wfs: Vec<Vec<String>> = if !state.wavefronts.is_empty() {
        state.wavefronts.clone()
    } else {
        vec![state.distinct_packages()]
    };
    let total_w = state.total_wavefronts.max(wfs.len()).max(1);
    let display_idx = (state.active_wavefront_idx + 1).min(total_w);
    let at_super_lhc = state.phase == HudRunPhase::Extracted || state.current_ring == RingKind::Lhc;

    let mut spans = vec![Span::styled(
        format!("  Wavefronts [{display_idx}/{total_w}]: "),
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )];

    for (wf_idx, pkgs) in wfs.iter().enumerate() {
        if wf_idx > 0 {
            spans.push(Span::styled(
                " ══TT10══▶ ",
                Style::default().fg(Color::DarkGray),
            ));
        }
        let level_done = state.phase == HudRunPhase::Extracted
            || at_super_lhc
            || wf_idx < state.active_wavefront_idx;
        let level_active = !level_done
            && wf_idx == state.active_wavefront_idx
            && state.phase == HudRunPhase::Circulating;
        let marker = if level_done {
            "✓"
        } else if level_active {
            "◉"
        } else {
            "○"
        };
        let style = if level_done {
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD)
        } else if level_active {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        let inner = pkgs
            .iter()
            .map(|p| format!("{marker} {p}"))
            .collect::<Vec<_>>()
            .join(" │ ");
        spans.push(Span::styled(format!("[{inner}]"), style));
    }

    spans.push(Span::styled(" ══▶ ", Style::default().fg(Color::DarkGray)));
    let (slhc_marker, slhc_style) = if state.phase == HudRunPhase::Extracted {
        (
            "✓",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )
    } else if state.current_ring == RingKind::Lhc && state.phase == HudRunPhase::Circulating {
        (
            "◉",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        ("○", Style::default().fg(Color::Gray))
    };
    spans.push(Span::styled(
        format!("[{slhc_marker} SUPER-LHC]"),
        slhc_style,
    ));

    if state.cross_crate_backtracks > 0 {
        spans.push(Span::styled(
            format!("  ↺{}", state.cross_crate_backtracks),
            Style::default()
                .fg(Color::LightMagenta)
                .add_modifier(Modifier::BOLD),
        ));
    }

    Line::from(spans)
}

fn format_beam_station_line(
    prefix: &'static str,
    accent: Color,
    active: Option<&ActiveBeamStation>,
    phase: HudRunPhase,
) -> Line<'static> {
    let body = if let Some(st) = active {
        Span::styled(
            format!(
                "`{}` @ {} (orbit {}) — {}",
                st.module_name,
                st.octant.short_badge(),
                st.orbit,
                truncate_str(&st.detail, 64)
            ),
            Style::default().fg(Color::White),
        )
    } else if phase == HudRunPhase::Extracted {
        Span::styled(
            "Extracted to target workspace ✓",
            Style::default().fg(Color::Green),
        )
    } else {
        Span::styled(
            "Standby / Phase-Synced",
            Style::default().fg(Color::DarkGray),
        )
    };

    Line::from(vec![
        Span::styled(
            format!("{prefix}: "),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
        body,
    ])
}

fn render_particles_pane(frame: &mut Frame, area: Rect, state: &HudState, view: &HudViewState) {
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(2)])
        .split(area);

    let multi_crate = state.is_multi_crate();
    let visible = view.visible_particles(state);

    let header_labels: Vec<&'static str> = if multi_crate {
        vec![
            "POL",
            "ELEM",
            "PKG",
            "MODULE",
            "RING",
            "STN",
            "ORB",
            "E_COMP",
            "K / F / L / C",
            "MASS CHRN INFL",
            "LOC(max/tot)",
            "CYTOKINESIS / SCOPE",
        ]
    } else {
        vec![
            "POL",
            "ELEM",
            "MODULE",
            "RING",
            "STN",
            "ORB",
            "E_COMP",
            "K / F / L / C",
            "MASS CHRN INFL",
            "LOC(max/tot)",
            "CYTOKINESIS / SCOPE",
        ]
    };
    let header_cells = header_labels.into_iter().map(|h| {
        Cell::from(h).style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    });
    let header = Row::new(header_cells).height(1);

    let rows: Vec<Row> = visible
        .iter()
        .map(|p| build_particle_table_row(p, multi_crate))
        .collect();

    let widths: Vec<Constraint> = if multi_crate {
        vec![
            Constraint::Length(6),
            Constraint::Length(5),
            Constraint::Length(6),
            Constraint::Length(15),
            Constraint::Length(6),
            Constraint::Length(6),
            Constraint::Length(4),
            Constraint::Length(14),
            Constraint::Length(19),
            Constraint::Length(15),
            Constraint::Length(12),
            Constraint::Min(16),
        ]
    } else {
        vec![
            Constraint::Length(6),
            Constraint::Length(5),
            Constraint::Length(15),
            Constraint::Length(6),
            Constraint::Length(6),
            Constraint::Length(4),
            Constraint::Length(14),
            Constraint::Length(19),
            Constraint::Length(15),
            Constraint::Length(12),
            Constraint::Min(18),
        ]
    };

    let title = if multi_crate {
        let filter_label = view.package_filter.as_deref().unwrap_or("ALL");
        format!(
            " 2 · PARTICLE BUNCH ({}/{} particles · pkg:{filter_label} — [/] filter · j/k inspect) ",
            visible.len(),
            state.particles.len()
        )
    } else {
        format!(
            " 2 · PARTICLE BUNCH ({} particles — j/k inspect) ",
            state.particles.len()
        )
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(pane_border_style(view.focused == FocusedPane::Particles));

    let mut table_state = TableState::default();
    if !visible.is_empty() {
        table_state.select(Some(view.selected_particle.min(visible.len() - 1)));
    }

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(
            Style::default()
                .bg(Color::Rgb(28, 42, 62))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    frame.render_stateful_widget(table, sections[0], &mut table_state);

    // Selected Particle Inspector Strip
    let inspector_lines = if let Some(sel) = visible.get(view.selected_particle).copied() {
        let paths_str = sel
            .owned_paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let diag_or_note = sel
            .last_diagnostic
            .as_deref()
            .or(sel.last_detail.as_deref())
            .unwrap_or("clean");
        let diag_color = if sel.last_diagnostic.is_some() {
            Color::LightRed
        } else {
            Color::Gray
        };
        let elem_note = match (sel.element_tier, sel.coulomb_active) {
            (Some(t), true) => format!(" · {}↯", t.symbol()),
            (Some(t), false) => format!(" · {}", t.symbol()),
            (None, _) => String::new(),
        };
        let pkg_note = sel
            .package_name
            .as_deref()
            .map(|pkg| format!(" · {pkg}"))
            .unwrap_or_default();
        vec![
            Line::from(vec![
                Span::styled(
                    format!(
                        "  Inspector `{}` ({}{pkg_note}{elem_note}): ",
                        sel.module_name,
                        sel.polarity.as_str()
                    ),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("owned=[{paths_str}]"),
                    Style::default().fg(Color::White),
                ),
            ]),
            Line::from(vec![
                Span::styled("  Status/Diag: ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    truncate_str(diag_or_note, 105),
                    Style::default().fg(diag_color),
                ),
            ]),
        ]
    } else {
        vec![Line::from(Span::styled(
            "  No particles injected yet.",
            Style::default().fg(Color::DarkGray),
        ))]
    };
    frame.render_widget(Paragraph::new(inspector_lines), sections[1]);
}

fn build_particle_table_row(p: &HudParticleRow, multi_crate: bool) -> Row<'static> {
    let (pol_txt, pol_color) = match p.polarity {
        Polarity::Neutral => ("○ NEU", Color::Gray),
        Polarity::Matter => ("↻ MAT", Color::Cyan),
        Polarity::Antimatter => ("↺ ANT", Color::LightMagenta),
    };

    let (elem_txt, elem_color) = match p.element_tier {
        Some(t) => {
            let color = match t {
                ElementTier::Hydrogen => Color::Gray,
                ElementTier::Helium => Color::LightCyan,
                ElementTier::Carbon => Color::Yellow,
                ElementTier::Neon => Color::LightMagenta,
                ElementTier::Argon => Color::LightRed,
            };
            let label = if p.coulomb_active {
                format!("{}↯", t.symbol())
            } else {
                t.symbol().to_string()
            };
            (label, color)
        }
        None => ("—".to_string(), Color::DarkGray),
    };

    let stn_color = match p.station_badge.as_str() {
        "EXTR" => Color::Green,
        "FISS" => Color::LightMagenta,
        "DUMP" => Color::Red,
        "HEAL" | "RETRY" => Color::LightRed,
        "LOCK" => Color::Yellow,
        "RF" => Color::LightCyan,
        _ => Color::White,
    };

    let comp_bar = ascii_bar(p.composite, 7);
    let comp_color = if p.composite >= 0.90 {
        Color::Green
    } else if p.composite >= 0.50 {
        Color::Yellow
    } else if p.composite > 0.0 {
        Color::LightRed
    } else {
        Color::DarkGray
    };

    let mass_color = if p.morphogens.mass >= 0.85 {
        Color::LightMagenta
    } else {
        Color::Gray
    };

    let scope_cell = if let Some(sub) = &p.cytokinesis_subtree {
        Cell::from(format!("✂ {sub}")).style(
            Style::default()
                .fg(Color::LightMagenta)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        let first_path = p
            .owned_paths
            .first()
            .map(|x| x.display().to_string())
            .unwrap_or_else(|| "—".to_string());
        Cell::from(first_path).style(Style::default().fg(Color::Gray))
    };

    let mut cells = vec![
        Cell::from(pol_txt).style(Style::default().fg(pol_color).add_modifier(Modifier::BOLD)),
        Cell::from(elem_txt).style(if p.coulomb_active {
            Style::default()
                .fg(elem_color)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(elem_color).add_modifier(Modifier::BOLD)
        }),
    ];
    if multi_crate {
        let pkg_badge = p
            .package_name
            .as_deref()
            .map(short_package_badge)
            .unwrap_or_else(|| "—".to_string());
        cells.push(Cell::from(pkg_badge).style(Style::default().fg(Color::LightCyan)));
    }
    cells.extend([
        Cell::from(p.module_name.clone()).style(Style::default().fg(Color::White)),
        Cell::from(p.ring.as_str().to_uppercase()).style(Style::default().fg(Color::Gray)),
        Cell::from(p.station_badge.clone())
            .style(Style::default().fg(stn_color).add_modifier(Modifier::BOLD)),
        Cell::from(p.orbit.to_string()),
        Cell::from(format!("{comp_bar} {:.2}", p.composite)).style(Style::default().fg(comp_color)),
        Cell::from(format!(
            "{:.2} {:.2} {:.2} {:.2}",
            p.energy.kinetic, p.energy.focus, p.energy.luminosity, p.energy.coherence
        )),
        Cell::from(format!(
            "{:.2} {:.2} {:.2}",
            p.morphogens.mass, p.morphogens.churn, p.morphogens.inflammation
        ))
        .style(Style::default().fg(mass_color)),
        Cell::from(format!("{}/{}", p.max_file_loc, p.loc)),
        scope_cell,
    ]);
    Row::new(cells)
}

fn render_s3_homeostat_pane(frame: &mut Frame, area: Rect, state: &HudState, view: &HudViewState) {
    let block = Block::default()
        .title(" 3 · VSM S3 HOMEOSTAT (ASYMMETRIC WAVE-EMA & AIMD PERMITS) ")
        .borders(Borders::ALL)
        .border_style(pane_border_style(view.focused == FocusedPane::Homeostat));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(inner);

    let u_color = if state.s3_u > 0.35 {
        Color::Red
    } else if state.s3_u > 0.12 {
        Color::Yellow
    } else {
        Color::Green
    };

    let max_p = state.s3_max_permits.max(1);
    let filled = state.s3_permits.min(max_p);
    let permit_pips = format!(
        "{}{}",
        "■".repeat(filled),
        "□".repeat(max_p.saturating_sub(filled))
    );

    let stats_lines = vec![
        Line::from(vec![
            Span::styled(
                format!(" Wave #{:<2}  ", state.s3_wave),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("PID u: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("{:+.3}  ", state.s3_u),
                Style::default().fg(u_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled("EMA Fail: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("{:.3}", state.s3_ema_failure),
                Style::default().fg(u_color),
            ),
            Span::styled(
                format!(" (setpoint {:.2})  ", state.s3_setpoint),
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                format!("Green Waves: {}", state.s3_green_waves),
                Style::default().fg(Color::Green),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Permits: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("[{permit_pips}] {}/{}  ", state.s3_permits, max_p),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("Diff Cap: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("{} lines  ", state.s3_diff_cap),
                Style::default().fg(Color::White),
            ),
            Span::styled("Tokens: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format_thousands(state.total_tokens),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        if state.l5_it_tokens > 0
            || state.l5_pt_tokens > 0
            || state.btsp_plateaus > 0
            || state.rpe_alerts > 0
            || state.jepa_steps > 0
        {
            Line::from(vec![
                Span::styled(" Cortex : ", Style::default().fg(Color::Gray)),
                Span::styled(
                    format!("L5 IT:{}t/PT:{}t  ", state.l5_it_tokens, state.l5_pt_tokens),
                    Style::default().fg(Color::LightCyan),
                ),
                Span::styled(
                    format!("[BTSP ★]:{}  ", state.btsp_plateaus),
                    Style::default()
                        .fg(if state.btsp_plateaus > 0 {
                            Color::Yellow
                        } else {
                            Color::DarkGray
                        })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("[RPE !]:{}  ", state.rpe_alerts),
                    Style::default()
                        .fg(if state.rpe_alerts > 0 {
                            Color::LightRed
                        } else {
                            Color::DarkGray
                        })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "JEPA s={} γ={:.3}",
                        state.jepa_steps, state.jepa_maturity_gamma
                    ),
                    Style::default().fg(Color::LightMagenta),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(" Flight : ", Style::default().fg(Color::DarkGray)),
                Span::styled(
                    truncate_str(&view.source_label, 68),
                    Style::default().fg(Color::DarkGray),
                ),
            ])
        },
    ];
    frame.render_widget(Paragraph::new(stats_lines), cols[0]);

    let spark_block = Block::default()
        .title(" EMA Fail Waveform (0..1.0) ")
        .borders(Borders::LEFT)
        .border_style(Style::default().fg(Color::DarkGray));
    let spark = Sparkline::default()
        .block(spark_block)
        .data(&state.s3_ema_sparkline)
        .max(1000)
        .style(Style::default().fg(u_color));
    frame.render_widget(spark, cols[1]);
}

fn render_live_feed_pane(frame: &mut Frame, area: Rect, state: &HudState, view: &HudViewState) {
    let visible_rows = area.height.saturating_sub(2) as usize;
    let max_summary_chars = area.width.saturating_sub(24) as usize;
    let total = state.feed.len();
    let end = total.saturating_sub(view.feed_scroll_from_bottom);
    let start = end.saturating_sub(visible_rows);

    let lines: Vec<Line> = state
        .feed
        .iter()
        .skip(start)
        .take(end.saturating_sub(start))
        .map(|entry| {
            let tag_color = match entry.kind {
                HudFeedKind::Ring => Color::Cyan,
                HudFeedKind::RfCavity => Color::LightBlue,
                HudFeedKind::Collimator => {
                    if entry.ok {
                        Color::Green
                    } else {
                        Color::LightRed
                    }
                }
                HudFeedKind::Detector => {
                    if entry.ok {
                        Color::LightGreen
                    } else {
                        Color::Red
                    }
                }
                HudFeedKind::S3Homeostat => Color::Yellow,
                HudFeedKind::Cytokinesis => Color::LightMagenta,
                HudFeedKind::Cerebro => Color::Magenta,
                HudFeedKind::Quarantine | HudFeedKind::Alert => Color::Red,
            };
            let ts = entry.timestamp.format("%H:%M:%S").to_string();
            Line::from(vec![
                Span::styled(
                    format!(" #{:<3} {ts} ", entry.seq),
                    Style::default().fg(Color::DarkGray),
                ),
                Span::styled(
                    format!("[{}] ", entry.kind.tag()),
                    Style::default().fg(tag_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    truncate_str(&entry.summary, max_summary_chars.max(24)),
                    Style::default().fg(if entry.ok {
                        Color::White
                    } else {
                        Color::LightRed
                    }),
                ),
            ])
        })
        .collect();

    let scroll_badge = if view.feed_scroll_from_bottom > 0 {
        format!(" (+{} older ↑) ", view.feed_scroll_from_bottom)
    } else {
        " (LIVE TAIL) ".to_string()
    };

    let block = Block::default()
        .title(format!(
            " 4 · LIVE DETECTOR, COLLIMATOR & CEREBRO FEED{scroll_badge}"
        ))
        .borders(Borders::ALL)
        .border_style(pane_border_style(view.focused == FocusedPane::Feed));
    let para = Paragraph::new(lines).block(block);
    frame.render_widget(para, area);
}

fn render_footer(frame: &mut Frame, area: Rect, state: &HudState, view: &HudViewState) {
    let text = match (view.mode, state.is_multi_crate()) {
        (HudModeKind::Replay, true) => {
            " q: quit │ Space: pause/play │ n/→: +1 │ p/←: -1 │ +/-: speed │ [/]: pkg filter │ r: restart │ e: end │ Tab: pane │ j/k: inspect "
        }
        (HudModeKind::Replay, false) => {
            " q: quit  │  Space: pause/play  │  n/→: step +1  │  p/←: step -1 (time-travel)  │  +/-: speed  │  r: restart  │  e: jump end  │  Tab: pane  │  j/k: inspect "
        }
        (HudModeKind::LiveAttach, true) => {
            " q: detach safely │ [/]: pkg filter │ Tab: focus pane │ j/k or ↑/↓: select particle / scroll feed │ PgUp/PgDn: scroll feed │ End: snap live "
        }
        (HudModeKind::LiveAttach, false) => {
            " q: detach safely (run keeps circulating)  │  Tab: focus pane  │  j/k or ↑/↓: select particle / scroll feed  │  PgUp/PgDn: scroll feed  │  End: snap live "
        }
        (HudModeKind::InlineRun, true) => {
            " Ctrl+C: VSM S5 Algedonic abort │ [/]: pkg filter │ q: exit (once finished) │ Tab: focus pane │ j/k or ↑/↓: select particle / scroll feed "
        }
        (HudModeKind::InlineRun, false) => {
            " Ctrl+C: VSM S5 Algedonic abort  │  q: exit (once finished)  │  Tab: focus pane  │  j/k or ↑/↓: select particle / scroll feed  │  PgUp/PgDn: scroll feed "
        }
    };
    let bar = Paragraph::new(Line::from(Span::styled(
        text,
        Style::default()
            .fg(Color::Black)
            .bg(Color::Rgb(110, 200, 230))
            .add_modifier(Modifier::BOLD),
    )));
    frame.render_widget(bar, area);
}

fn ascii_bar(value: f32, width: usize) -> String {
    let clamped = value.clamp(0.0, 1.0);
    let filled = ((clamped * (width as f32)).round() as usize).min(width);
    format!(
        "{}{}",
        "█".repeat(filled),
        "░".repeat(width.saturating_sub(filled))
    )
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let single = s.lines().next().unwrap_or("").trim();
    if single.chars().count() <= max_chars {
        single.to_string()
    } else {
        let mut out: String = single.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}
