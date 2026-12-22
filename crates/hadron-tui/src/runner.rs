use crate::ui::{FocusedPane, HudModeKind, HudViewState, ReplayUiInfo, render_hud};
use anyhow::{Context, Result};
use chrono::Utc;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use hadron_core::{
    FlightRecordEnvelope, FlightTailReader, HudRunPhase, HudState, InterventionAction,
    OrganismCoordinator, RunReport, RunRequest,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io::{self, Stdout};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode().context("failed enabling terminal raw mode")?;
        let mut stdout = io::stdout();
        if let Err(e) = execute!(stdout, EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(e).context("failed entering alternate screen");
        }
        let backend = CrosstermBackend::new(stdout);
        match Terminal::new(backend) {
            Ok(terminal) => Ok(Self { terminal }),
            Err(e) => {
                let _ = disable_raw_mode();
                let _ = execute!(io::stdout(), LeaveAlternateScreen);
                Err(e).context("failed initializing ratatui Terminal")
            }
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}

/// Attaches out-of-process to a live or latest `events.jsonl` flight recording.
/// Pressing `q`, `Esc`, or `Ctrl+C` detaches safely without interrupting the running job.
pub async fn run_top_attach(events_path: PathBuf) -> Result<()> {
    run_top_attach_following(events_path, None, None).await
}

/// Attaches out-of-process to `events_path` and, when `follow_data_dir` is provided, automatically
/// pivots onto newly started runs (e.g. multi-cell `hadron bench` transitions) as `latest.json` rotates.
pub async fn run_top_attach_following(
    mut events_path: PathBuf,
    follow_data_dir: Option<PathBuf>,
    follow_workspace: Option<PathBuf>,
) -> Result<()> {
    let mut guard = TerminalGuard::enter()?;
    let mut reader = FlightTailReader::new(events_path.clone());
    let mut state = HudState::new();
    let mut view = HudViewState::new(HudModeKind::LiveAttach, events_path.display().to_string());

    loop {
        if let Some(data_dir) = &follow_data_dir
            && view.tick.is_multiple_of(8)
            && let Ok(latest_path) =
                hadron_core::resolve_flight_jsonl_path(data_dir, follow_workspace.as_deref(), None)
            && latest_path != events_path
            && latest_path.is_file()
        {
            events_path = latest_path;
            reader = FlightTailReader::new(events_path.clone());
            state = HudState::new();
            view = HudViewState::new(HudModeKind::LiveAttach, events_path.display().to_string());
        }

        if let Ok(batch) = reader.poll_next_batch() {
            for env in &batch {
                state.apply_envelope(env);
            }
        }
        view.tick = view.tick.wrapping_add(1);
        view.clamp_selections(&state);

        guard.terminal.draw(|f| render_hud(f, &state, &view))?;

        if event::poll(Duration::from_millis(60))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if is_quit_or_ctrl_c(&key) {
                break;
            }
            handle_common_navigation(&key, &state, &mut view);
        }
    }

    Ok(())
}

/// Deterministic post-mortem flight replay with pause/play, single-step forward, time-travel
/// step-backward (`Left` / `p`), speed multiplier (`1x`..`64x`), and restart (`r`).
pub async fn run_top_replay(events_path: PathBuf, initial_speed: u32) -> Result<()> {
    let mut reader = FlightTailReader::new(events_path.clone());
    let envelopes = reader.poll_next_batch().with_context(|| {
        format!(
            "failed reading flight recording '{}'",
            events_path.display()
        )
    })?;

    let mut guard = TerminalGuard::enter()?;
    let mut state = HudState::new();
    let mut view = HudViewState::new(HudModeKind::Replay, events_path.display().to_string());

    let speed = initial_speed.clamp(1, 64);
    let mut paused = false;
    let mut cursor: usize = 0;

    // Immediately fold event #1 so run metadata & header populate on frame 0
    if let Some(first) = envelopes.first() {
        state.apply_envelope(first);
        cursor = 1;
    }

    let mut last_step_at = Instant::now();

    loop {
        let step_interval = Duration::from_millis((360 / u64::from(speed.max(1))).max(5));
        if !paused && cursor < envelopes.len() && last_step_at.elapsed() >= step_interval {
            let burst = if speed >= 32 { 4 } else { 1 };
            for _ in 0..burst {
                if let Some(env) = envelopes.get(cursor) {
                    state.apply_envelope(env);
                    cursor += 1;
                }
            }
            last_step_at = Instant::now();
        }
        if cursor >= envelopes.len() {
            paused = true;
        }

        view.tick = view.tick.wrapping_add(1);
        view.replay = Some(ReplayUiInfo {
            paused,
            speed,
            cursor,
            total: envelopes.len(),
        });
        view.clamp_selections(&state);

        guard.terminal.draw(|f| render_hud(f, &state, &view))?;

        if event::poll(Duration::from_millis(30))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if is_quit_or_ctrl_c(&key) {
                break;
            }
            match key.code {
                KeyCode::Char(' ') => {
                    if cursor >= envelopes.len() && !envelopes.is_empty() {
                        // Pressing Space at the end restarts playback cleanly
                        state.reset();
                        cursor = 0;
                    }
                    paused = !paused;
                    last_step_at = Instant::now();
                }
                KeyCode::Char('n') | KeyCode::Right => {
                    paused = true;
                    if let Some(env) = envelopes.get(cursor) {
                        state.apply_envelope(env);
                        cursor += 1;
                    }
                }
                KeyCode::Char('p') | KeyCode::Left => {
                    paused = true;
                    if cursor > 1 {
                        cursor -= 1;
                        state.reset();
                        for env in &envelopes[..cursor] {
                            state.apply_envelope(env);
                        }
                    }
                }
                KeyCode::Char('+') | KeyCode::Char('=') => {
                    if let Some(rep) = &mut view.replay {
                        rep.speed = (rep.speed * 2).min(64);
                    }
                    return run_top_replay_continue(
                        guard,
                        events_path,
                        envelopes,
                        state,
                        view,
                        paused,
                        cursor,
                        (speed * 2).min(64),
                    )
                    .await;
                }
                KeyCode::Char('-') => {
                    return run_top_replay_continue(
                        guard,
                        events_path,
                        envelopes,
                        state,
                        view,
                        paused,
                        cursor,
                        (speed / 2).max(1),
                    )
                    .await;
                }
                KeyCode::Char('r') => {
                    state.reset();
                    cursor = 0;
                    if let Some(first) = envelopes.first() {
                        state.apply_envelope(first);
                        cursor = 1;
                    }
                    paused = false;
                    last_step_at = Instant::now();
                }
                KeyCode::Char('e') => {
                    while cursor < envelopes.len() {
                        state.apply_envelope(&envelopes[cursor]);
                        cursor += 1;
                    }
                    paused = true;
                }
                _ => handle_common_navigation(&key, &state, &mut view),
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_top_replay_continue(
    mut guard: TerminalGuard,
    events_path: PathBuf,
    envelopes: Vec<FlightRecordEnvelope>,
    mut state: HudState,
    mut view: HudViewState,
    mut paused: bool,
    mut cursor: usize,
    mut speed: u32,
) -> Result<()> {
    let _ = events_path;
    let mut last_step_at = Instant::now();
    loop {
        let step_interval = Duration::from_millis((360 / u64::from(speed.max(1))).max(5));
        if !paused && cursor < envelopes.len() && last_step_at.elapsed() >= step_interval {
            let burst = if speed >= 32 { 4 } else { 1 };
            for _ in 0..burst {
                if let Some(env) = envelopes.get(cursor) {
                    state.apply_envelope(env);
                    cursor += 1;
                }
            }
            last_step_at = Instant::now();
        }
        if cursor >= envelopes.len() {
            paused = true;
        }

        view.tick = view.tick.wrapping_add(1);
        view.replay = Some(ReplayUiInfo {
            paused,
            speed,
            cursor,
            total: envelopes.len(),
        });
        view.clamp_selections(&state);
        guard.terminal.draw(|f| render_hud(f, &state, &view))?;

        if event::poll(Duration::from_millis(30))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if is_quit_or_ctrl_c(&key) {
                break;
            }
            match key.code {
                KeyCode::Char(' ') => {
                    if cursor >= envelopes.len() && !envelopes.is_empty() {
                        state.reset();
                        cursor = 0;
                    }
                    paused = !paused;
                    last_step_at = Instant::now();
                }
                KeyCode::Char('n') | KeyCode::Right => {
                    paused = true;
                    if let Some(env) = envelopes.get(cursor) {
                        state.apply_envelope(env);
                        cursor += 1;
                    }
                }
                KeyCode::Char('p') | KeyCode::Left => {
                    paused = true;
                    if cursor > 1 {
                        cursor -= 1;
                        state.reset();
                        for env in &envelopes[..cursor] {
                            state.apply_envelope(env);
                        }
                    }
                }
                KeyCode::Char('+') | KeyCode::Char('=') => {
                    speed = (speed * 2).min(64);
                }
                KeyCode::Char('-') => {
                    speed = (speed / 2).max(1);
                }
                KeyCode::Char('r') => {
                    state.reset();
                    cursor = 0;
                    if let Some(first) = envelopes.first() {
                        state.apply_envelope(first);
                        cursor = 1;
                    }
                    paused = false;
                    last_step_at = Instant::now();
                }
                KeyCode::Char('e') => {
                    while cursor < envelopes.len() {
                        state.apply_envelope(&envelopes[cursor]);
                        cursor += 1;
                    }
                    paused = true;
                }
                _ => handle_common_navigation(&key, &state, &mut view),
            }
        }
    }
    Ok(())
}

/// Runs `OrganismCoordinator::inject_and_run` inline inside the 4-pane Ratatui Synchrotron HUD.
/// `Ctrl+C` fires VSM System 5 Algedonic cancellation; once finished, `q` or `Enter` exits and returns `RunReport`.
pub async fn run_inline_tui(
    coord: Arc<OrganismCoordinator>,
    req: RunRequest,
    auto_exit_on_complete: bool,
) -> Result<RunReport> {
    let mut guard = TerminalGuard::enter()?;
    let mut rx = coord.events().subscribe();
    let ws_label = req.workspace_path.display().to_string();

    let coord_runner = coord.clone();
    let mut run_handle = tokio::spawn(async move { coord_runner.inject_and_run(req).await });

    let mut state = HudState::new();
    let mut view = HudViewState::new(HudModeKind::InlineRun, ws_label);
    let mut local_seq = 0u64;
    let mut finished_report: Option<hadron_core::Result<RunReport>> = None;

    loop {
        while let Ok(ev) = rx.try_recv() {
            local_seq += 1;
            let env = FlightRecordEnvelope {
                seq: local_seq,
                timestamp: Utc::now(),
                run_id: ev.run_id(),
                event: ev,
            };
            state.apply_envelope(&env);
        }

        if finished_report.is_none() && run_handle.is_finished() {
            let joined = (&mut run_handle)
                .await
                .context("accelerator task panicked")?;
            while let Ok(ev) = rx.try_recv() {
                local_seq += 1;
                let env = FlightRecordEnvelope {
                    seq: local_seq,
                    timestamp: Utc::now(),
                    run_id: ev.run_id(),
                    event: ev,
                };
                state.apply_envelope(&env);
            }
            finished_report = Some(joined);
            if auto_exit_on_complete {
                break;
            }
        }

        view.tick = view.tick.wrapping_add(1);
        view.clamp_selections(&state);
        guard.terminal.draw(|f| render_hud(f, &state, &view))?;

        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                if let Some(run_id) = state.run_id {
                    coord.intervene(
                        run_id,
                        InterventionAction::Abort,
                        Some("Interactive TUI Ctrl+C System 5 abort".to_string()),
                    );
                }
                if finished_report.is_some() {
                    break;
                }
            } else if matches!(key.code, KeyCode::Char('q') | KeyCode::Esc | KeyCode::Enter)
                && (finished_report.is_some() || state.phase != HudRunPhase::Circulating)
            {
                break;
            } else {
                handle_common_navigation(&key, &state, &mut view);
            }
        }
    }

    drop(guard);
    match finished_report {
        Some(res) => Ok(res?),
        None => {
            let res = run_handle.await.context("accelerator task panicked")?;
            Ok(res?)
        }
    }
}

/// Displays a pre-built [`HudState`] snapshot (e.g. legacy `state.json`) interactively in the HUD.
pub async fn run_static_snapshot_tui(state: HudState, source_label: String) -> Result<()> {
    let mut guard = TerminalGuard::enter()?;
    let mut view = HudViewState::new(HudModeKind::Replay, source_label);
    view.replay = Some(ReplayUiInfo {
        paused: true,
        speed: 1,
        cursor: state.last_seq as usize,
        total: state.last_seq as usize,
    });

    loop {
        view.tick = view.tick.wrapping_add(1);
        view.clamp_selections(&state);
        guard.terminal.draw(|f| render_hud(f, &state, &view))?;

        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if is_quit_or_ctrl_c(&key) {
                break;
            }
            handle_common_navigation(&key, &state, &mut view);
        }
    }
    Ok(())
}

fn is_quit_or_ctrl_c(key: &KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || (key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c'))
}

fn handle_common_navigation(key: &KeyEvent, state: &HudState, view: &mut HudViewState) {
    match key.code {
        KeyCode::Tab => {
            view.focused = view.focused.next();
        }
        KeyCode::BackTab => {
            view.focused = view.focused.prev();
        }
        KeyCode::Char(']') => {
            view.cycle_package_filter(state, true);
        }
        KeyCode::Char('[') => {
            view.cycle_package_filter(state, false);
        }
        KeyCode::Char('j') | KeyCode::Down => {
            if view.focused == FocusedPane::Feed {
                view.feed_scroll_from_bottom = view.feed_scroll_from_bottom.saturating_sub(1);
            } else {
                let vis_len = view.visible_particles(state).len();
                if vis_len > 0 {
                    view.selected_particle = (view.selected_particle + 1).min(vis_len - 1);
                }
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            if view.focused == FocusedPane::Feed {
                let max_scroll = state.feed.len().saturating_sub(1);
                view.feed_scroll_from_bottom = (view.feed_scroll_from_bottom + 1).min(max_scroll);
            } else {
                view.selected_particle = view.selected_particle.saturating_sub(1);
            }
        }
        KeyCode::PageUp => {
            let max_scroll = state.feed.len().saturating_sub(1);
            view.feed_scroll_from_bottom = (view.feed_scroll_from_bottom + 8).min(max_scroll);
        }
        KeyCode::PageDown => {
            view.feed_scroll_from_bottom = view.feed_scroll_from_bottom.saturating_sub(8);
        }
        KeyCode::End => {
            view.feed_scroll_from_bottom = 0;
        }
        _ => {}
    }
}
