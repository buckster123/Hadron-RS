use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum HadronError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error(
        "file ownership violation: attempted to mutate '{attempted}' outside owned paths {owned:?}"
    )]
    OwnershipViolation {
        attempted: PathBuf,
        owned: Vec<PathBuf>,
    },

    #[error("path traversal or absolute path rejected: '{0}'")]
    UnsafePath(PathBuf),

    #[error("sandbox failure: {0}")]
    Sandbox(String),

    #[error("cerebro memory adapter failure: {0}")]
    Memory(String),

    #[error("llm provider failure: {0}")]
    Llm(String),

    #[error("system 5 algedonic halt triggered: {0}")]
    AlgedonicHalt(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, HadronError>;
