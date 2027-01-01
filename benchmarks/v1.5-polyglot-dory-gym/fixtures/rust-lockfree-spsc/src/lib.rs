//! Brownfield Rust 2024 telemetry frame header baseline (`RFC-COLONY-2027` Wave 2B).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetryHeader {
    pub stream_id: u32,
    pub seq: u64,
    pub payload_len: u16,
}

#[must_use]
pub const fn saturating_seq_delta(newer: u64, older: u64) -> u64 {
    newer.saturating_sub(older)
}
