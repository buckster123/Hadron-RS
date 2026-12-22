//! Out-of-process sequenced JSONL Flight Recorder (`events.jsonl` + `latest.jsonl`/`latest.json`).
//!
//! Enables `hadron top` (terminal `ratatui` HUD), `hadron_poll(since_seq)`, and future 3D GPU
//! collider HUDs to attach live to any headless CLI / MCP / ACP run or replay recorded runs.

use crate::error::{HadronError, Result};
use crate::model::HadronEvent;
use crate::ports::EventSink;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use uuid::Uuid;

/// Sequenced, timestamped JSONL wire envelope written for every [`HadronEvent`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlightRecordEnvelope {
    pub seq: u64,
    pub timestamp: DateTime<Utc>,
    pub run_id: Uuid,
    pub event: HadronEvent,
}

/// Atomic pointer metadata written to `<dir>/runs/latest.json` alongside `latest.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatestFlightPointer {
    pub run_id: Uuid,
    pub workspace_path: PathBuf,
    pub workspace_events_path: Option<PathBuf>,
    pub data_events_path: PathBuf,
    pub updated_at: DateTime<Utc>,
}

/// Tee [`EventSink`] that forwards every [`HadronEvent`] to an inner bus while durably appending
/// flushed [`FlightRecordEnvelope`] JSONL lines to `<workspace>/.hadron/runs/<run_id>/events.jsonl`
/// and `$HADRON_DATA_DIR/runs/<run_id>/events.jsonl`.
pub struct FlightRecorderSink {
    run_id: Uuid,
    inner: Arc<dyn EventSink>,
    seq: AtomicU64,
    writers: Mutex<Vec<File>>,
    primary_events_path: PathBuf,
}

impl FlightRecorderSink {
    pub fn open(
        run_id: Uuid,
        workspace_path: &Path,
        data_dir: &Path,
        inner: Arc<dyn EventSink>,
    ) -> Result<Self> {
        let data_runs_dir = data_dir.join("runs");
        let data_run_dir = data_runs_dir.join(run_id.to_string());
        std::fs::create_dir_all(&data_run_dir)?;
        let data_events_path = data_run_dir.join("events.jsonl");

        let mut writers = Vec::with_capacity(2);
        let data_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&data_events_path)?;
        writers.push(data_file);

        // Mirror into `<workspace>/.hadron/runs/<run_id>/events.jsonl` when workspace exists,
        // guarding `<workspace>/.hadron/.gitignore` with `"*\n"` so git working trees stay clean.
        let mut ws_events_path_opt = None;
        if workspace_path.is_dir() {
            let ws_hadron = workspace_path.join(".hadron");
            if std::fs::create_dir_all(&ws_hadron).is_ok() {
                let gi = ws_hadron.join(".gitignore");
                if !gi.exists() {
                    let _ = std::fs::write(&gi, "*\n");
                }
                let ws_runs = ws_hadron.join("runs");
                let ws_run_dir = ws_runs.join(run_id.to_string());
                if std::fs::create_dir_all(&ws_run_dir).is_ok() {
                    let ws_events = ws_run_dir.join("events.jsonl");
                    if let Ok(f) = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&ws_events)
                    {
                        update_latest_symlink(&ws_runs, &ws_events);
                        ws_events_path_opt = Some(ws_events);
                        writers.push(f);
                    }
                }
            }
        }

        update_latest_symlink(&data_runs_dir, &data_events_path);

        let ptr = LatestFlightPointer {
            run_id,
            workspace_path: workspace_path.to_path_buf(),
            workspace_events_path: ws_events_path_opt.clone(),
            data_events_path: data_events_path.clone(),
            updated_at: Utc::now(),
        };
        write_latest_pointer(&data_runs_dir, &ptr);
        if workspace_path.is_dir() {
            write_latest_pointer(&workspace_path.join(".hadron").join("runs"), &ptr);
        }

        let primary_events_path = ws_events_path_opt.unwrap_or(data_events_path);

        Ok(Self {
            run_id,
            inner,
            seq: AtomicU64::new(0),
            writers: Mutex::new(writers),
            primary_events_path,
        })
    }

    pub fn primary_events_path(&self) -> &Path {
        &self.primary_events_path
    }
}

impl EventSink for FlightRecorderSink {
    fn emit(&self, event: HadronEvent) {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let env = FlightRecordEnvelope {
            seq,
            timestamp: Utc::now(),
            run_id: self.run_id,
            event: event.clone(),
        };

        if let Ok(mut line) = serde_json::to_string(&env) {
            line.push('\n');
            if let Ok(mut guard) = self.writers.lock() {
                for f in guard.iter_mut() {
                    let _ = f.write_all(line.as_bytes());
                    let _ = f.flush();
                }
            }
        }

        self.inner.emit(event);
    }

    fn subscribe(&self) -> broadcast::Receiver<HadronEvent> {
        self.inner.subscribe()
    }
}

fn update_latest_symlink(runs_dir: &Path, target_events_jsonl: &Path) {
    let latest_link = runs_dir.join("latest.jsonl");
    let tmp_link = runs_dir.join(".latest.jsonl.tmp");
    let _ = std::fs::remove_file(&tmp_link);

    #[cfg(unix)]
    {
        if std::os::unix::fs::symlink(target_events_jsonl, &tmp_link).is_ok() {
            let _ = std::fs::rename(&tmp_link, &latest_link);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (latest_link, tmp_link, target_events_jsonl);
    }
}

fn write_latest_pointer(runs_dir: &Path, ptr: &LatestFlightPointer) {
    if std::fs::create_dir_all(runs_dir).is_err() {
        return;
    }
    if let Ok(json) = serde_json::to_string_pretty(ptr) {
        let tmp = runs_dir.join(".latest.json.tmp");
        let dst = runs_dir.join("latest.json");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &dst);
        }
    }
}

/// Atomically updates `latest.json` + `latest.jsonl` inside `observer_runs_dir` to point at an
/// active trial's `target_events_path` (e.g. `hadron bench`) without creating `<run_id>` directories
/// inside `observer_runs_dir` (preserving clean `hadron leaderboard` / `hadron digest` history while
/// letting `hadron top` and `hadron viz` attach live with zero extra flags).
pub fn publish_external_latest_pointer(
    observer_runs_dir: &Path,
    run_id: Uuid,
    workspace_path: &Path,
    target_events_path: &Path,
) {
    if std::fs::create_dir_all(observer_runs_dir).is_err() {
        return;
    }
    update_latest_symlink(observer_runs_dir, target_events_path);
    let ptr = LatestFlightPointer {
        run_id,
        workspace_path: workspace_path.to_path_buf(),
        workspace_events_path: None,
        data_events_path: target_events_path.to_path_buf(),
        updated_at: Utc::now(),
    };
    write_latest_pointer(observer_runs_dir, &ptr);
}

/// When `runs_dir/latest.json` points into an external benchmark `runs` directory (`.../bench_data/runs/<id>/events.jsonl`),
/// returns that external `runs` directory so `hadron viz` and `hadron top --replay <id>` can inspect all trials in the suite.
pub fn external_runs_dir_from_latest(runs_dir: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(runs_dir.join("latest.json")).ok()?;
    let ptr: LatestFlightPointer = serde_json::from_str(&raw).ok()?;
    let ext_runs = ptr.data_events_path.parent()?.parent()?.to_path_buf();
    if ext_runs != runs_dir && ext_runs.is_dir() {
        Some(ext_runs)
    } else {
        None
    }
}

/// Non-blocking incremental JSONL tail reader that safely ignores incomplete trailing lines
/// while an external process is mid-write.
#[derive(Debug)]
pub struct FlightTailReader {
    path: PathBuf,
    byte_offset: u64,
    last_seq: u64,
}

impl FlightTailReader {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            byte_offset: 0,
            last_seq: 0,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    pub fn reset(&mut self) {
        self.byte_offset = 0;
        self.last_seq = 0;
    }

    /// Reads all newly completed `\n`-terminated [`FlightRecordEnvelope`] lines since the last call.
    pub fn poll_next_batch(&mut self) -> Result<Vec<FlightRecordEnvelope>> {
        if !self.path.is_file() {
            return Ok(Vec::new());
        }

        let mut file = File::open(&self.path)?;
        let len = file.metadata()?.len();
        if len < self.byte_offset {
            // File was truncated/replaced (e.g. `latest.jsonl` retargeted) -> reset to start.
            self.byte_offset = 0;
            self.last_seq = 0;
        }
        if len == self.byte_offset {
            return Ok(Vec::new());
        }

        file.seek(SeekFrom::Start(self.byte_offset))?;
        let mut buf = Vec::with_capacity((len - self.byte_offset) as usize);
        file.read_to_end(&mut buf)?;

        let Some(last_nl_idx) = buf.iter().rposition(|&b| b == b'\n') else {
            // Writer has not flushed a newline yet; hold byte_offset unchanged.
            return Ok(Vec::new());
        };

        let complete_slice = &buf[..=last_nl_idx];
        self.byte_offset += complete_slice.len() as u64;

        let text = String::from_utf8_lossy(complete_slice);
        let mut out = Vec::new();
        for raw_line in text.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(env) = serde_json::from_str::<FlightRecordEnvelope>(trimmed) {
                self.last_seq = self.last_seq.max(env.seq);
                out.push(env);
            }
        }
        Ok(out)
    }
}

/// Reads all recorded [`FlightRecordEnvelope`] entries with `seq > since_seq` from `path`.
pub fn read_flight_events_since(path: &Path, since_seq: u64) -> Result<Vec<FlightRecordEnvelope>> {
    let mut reader = FlightTailReader::new(path.to_path_buf());
    let all = reader.poll_next_batch()?;
    Ok(all.into_iter().filter(|e| e.seq > since_seq).collect())
}

/// Resolves an `events.jsonl` path for `hadron top` (either live attach or `--replay <id|path>`).
pub fn resolve_flight_jsonl_path(
    data_dir: &Path,
    workspace: Option<&Path>,
    replay_target: Option<&str>,
) -> Result<PathBuf> {
    if let Some(target) = replay_target {
        let direct = PathBuf::from(target);
        if direct.is_file() {
            return Ok(direct);
        }
        if direct.is_dir() && direct.join("events.jsonl").is_file() {
            return Ok(direct.join("events.jsonl"));
        }

        let mut base_roots = Vec::new();
        if let Some(ws) = workspace {
            base_roots.push(ws.join(".hadron").join("runs"));
        }
        if let Ok(cwd) = std::env::current_dir() {
            base_roots.push(cwd.join(".hadron").join("runs"));
        }
        base_roots.push(data_dir.join("runs"));

        let mut search_roots = Vec::with_capacity(base_roots.len() * 2);
        for r in base_roots {
            if let Some(ext) = external_runs_dir_from_latest(&r) {
                search_roots.push(ext);
            }
            search_roots.push(r);
        }

        for root in search_roots {
            let exact = root.join(target).join("events.jsonl");
            if exact.is_file() {
                return Ok(exact);
            }
            if root.is_dir()
                && let Ok(entries) = std::fs::read_dir(&root)
            {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if name.to_string_lossy().starts_with(target) {
                        let cand = entry.path().join("events.jsonl");
                        if cand.is_file() {
                            return Ok(cand);
                        }
                    }
                }
            }
        }

        return Err(HadronError::Config(format!(
            "flight recording '{}' not found in workspace .hadron/runs or {}",
            target,
            data_dir.join("runs").display()
        )));
    }

    // Live attach discovery: explicit `--workspace` wins; otherwise pick the freshest `latest.json`
    // across `cwd/.hadron/runs` and `$HADRON_DATA_DIR/runs`.
    if let Some(ws) = workspace {
        let ws_runs = ws.join(".hadron").join("runs");
        if let Some(p) = resolve_latest_in_runs_dir(&ws_runs) {
            return Ok(p);
        }
        return Err(HadronError::Config(format!(
            "no flight recording found under {}",
            ws_runs.display()
        )));
    }

    let mut candidates: Vec<(DateTime<Utc>, PathBuf)> = Vec::new();
    if let Ok(cwd) = std::env::current_dir()
        && let Some((ts, p)) = read_latest_pointer_with_ts(&cwd.join(".hadron").join("runs"))
    {
        candidates.push((ts, p));
    }
    if let Some((ts, p)) = read_latest_pointer_with_ts(&data_dir.join("runs")) {
        candidates.push((ts, p));
    }
    candidates.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    if let Some((_, best)) = candidates.into_iter().next() {
        return Ok(best);
    }

    if let Some(p) = resolve_latest_in_runs_dir(&data_dir.join("runs")) {
        return Ok(p);
    }

    Err(HadronError::Config(format!(
        "no active or recorded Hadron runs found in {}",
        data_dir.join("runs").display()
    )))
}

fn read_latest_pointer_with_ts(runs_dir: &Path) -> Option<(DateTime<Utc>, PathBuf)> {
    let ptr_file = runs_dir.join("latest.json");
    let raw = std::fs::read_to_string(ptr_file).ok()?;
    let ptr: LatestFlightPointer = serde_json::from_str(&raw).ok()?;
    if let Some(ws_ev) = ptr.workspace_events_path
        && ws_ev.is_file()
    {
        return Some((ptr.updated_at, ws_ev));
    }
    if ptr.data_events_path.is_file() {
        return Some((ptr.updated_at, ptr.data_events_path));
    }
    None
}

fn resolve_latest_in_runs_dir(runs_dir: &Path) -> Option<PathBuf> {
    if let Some((_, p)) = read_latest_pointer_with_ts(runs_dir) {
        return Some(p);
    }
    let link = runs_dir.join("latest.jsonl");
    if link.is_file() {
        return Some(link);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RingKind;
    use crate::ports::BroadcastEventBus;

    #[test]
    fn flight_recorder_mirrors_jsonl_creates_gitignore_and_tails_partial_writes_safely() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("target_repo");
        let data_dir = tmp.path().join("hadron_data");
        std::fs::create_dir_all(&ws).unwrap();

        let run_id = Uuid::new_v4();
        let bus = Arc::new(BroadcastEventBus::default());
        let recorder = FlightRecorderSink::open(run_id, &ws, &data_dir, bus).unwrap();

        // `.hadron/.gitignore` must exist and ignore `*`
        let gi = std::fs::read_to_string(ws.join(".hadron/.gitignore")).unwrap();
        assert_eq!(gi, "*\n");

        recorder.emit(HadronEvent::RunStarted {
            run_id,
            task: "Test flight recorder".into(),
            target_ring: RingKind::Lhc,
            workspace_path: Some(ws.clone()),
            reaction: None,
        });

        let resolved = resolve_flight_jsonl_path(&data_dir, Some(&ws), None).unwrap();
        let mut tail = FlightTailReader::new(resolved.clone());
        let batch1 = tail.poll_next_batch().unwrap();
        assert_eq!(batch1.len(), 1);
        assert_eq!(batch1[0].seq, 1);

        // Simulate an external writer mid-flush (partial JSON without trailing `\n`)
        {
            let mut f = OpenOptions::new().append(true).open(&resolved).unwrap();
            f.write_all(b"{\"seq\":2,\"partial_not_flushed_yet")
                .unwrap();
            f.flush().unwrap();
        }
        assert!(
            tail.poll_next_batch().unwrap().is_empty(),
            "partial line without newline must not advance offset or fail"
        );

        // Prefix replay resolution works too
        let prefix = &run_id.to_string()[..8];
        let replay_path = resolve_flight_jsonl_path(&data_dir, None, Some(prefix)).unwrap();
        assert!(replay_path.is_file());
    }
}
