use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlgedonicSeverity {
    Pain,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlgedonicKind {
    RepeatedBetrayal { detail: String },
    SandboxViolation { detail: String },
    BudgetHardStop,
    ConsecutiveBunchDump,
    ManualAbort { note: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlgedonicSignal {
    pub run_id: Uuid,
    pub source_particle: Option<Uuid>,
    pub severity: AlgedonicSeverity,
    pub kind: AlgedonicKind,
}

/// VSM System 5 Algedonic Pain Fast-Path: broadcasts high-priority alerts and preemptively cancels
/// child execution tokens on `AlgedonicSeverity::Critical`.
#[derive(Clone)]
pub struct AlgedonicChannel {
    root_token: CancellationToken,
    tx: broadcast::Sender<AlgedonicSignal>,
}

impl AlgedonicChannel {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(64);
        Self {
            root_token: CancellationToken::new(),
            tx,
        }
    }

    pub fn child_token(&self) -> CancellationToken {
        self.root_token.child_token()
    }

    pub fn is_cancelled(&self) -> bool {
        self.root_token.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.root_token.cancelled().await;
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AlgedonicSignal> {
        self.tx.subscribe()
    }

    pub fn trigger(&self, signal: AlgedonicSignal) {
        let is_critical = signal.severity == AlgedonicSeverity::Critical;
        let _ = self.tx.send(signal);
        if is_critical {
            self.root_token.cancel();
        }
    }
}

impl Default for AlgedonicChannel {
    fn default() -> Self {
        Self::new()
    }
}
