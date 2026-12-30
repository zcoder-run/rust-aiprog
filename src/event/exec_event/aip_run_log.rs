//! Append-only run logs carried by exec events.

use std::sync::Arc;

use serde_json::Value;
use uuid::Uuid;

/// One append-only log entry recorded by a run.
#[derive(Debug, Clone, PartialEq)]
pub struct AipRunLog {
    /// Log identifier, generated as UUID v7.
    pub id: Uuid,

    /// Run the log belongs to.
    pub run_id: Uuid,

    /// Open log kind, such as `grab.fetch`.
    pub kind: Option<String>,

    /// What the log is about, such as a URL.
    pub key: Option<String>,

    /// Status string, such as `ok`, `failed`, or `skipped`.
    pub status: Option<String>,

    /// Human-readable message.
    pub msg: Option<String>,

    /// Additional structured data.
    pub data: Option<Arc<Value>>,

    /// Event time in epoch microseconds.
    pub ts_us: i64,
}

/// Fields supplied by a handler for an append-only run log.
///
/// [`crate::HandlerCallContext::add_run_logs`] supplies the log ID, run ID, and timestamp.
#[derive(Debug, Default)]
pub struct AipRunLogEntry {
    pub kind: Option<String>,
    pub key: Option<String>,
    pub status: Option<String>,
    pub msg: Option<String>,
    pub data: Option<Arc<Value>>,
}
