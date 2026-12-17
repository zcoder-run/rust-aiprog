//! Run snapshots carried by exec events.

use std::sync::Arc;

use serde_json::Value;
use uuid::Uuid;

/// Full snapshot of a run.
#[derive(Debug, Clone, PartialEq)]
pub struct AipRun {
    /// Run identifier, generated as UUID v7.
    pub id: Uuid,

    /// Parent run identifier, when the run is nested.
    pub parent_id: Option<Uuid>,

    /// Open run kind, such as `script`, `batch`, or `grab`.
    pub kind: Option<String>,

    /// Human-readable run label.
    pub label: Option<String>,

    /// Current run status.
    pub status: AipRunStatus,

    /// Start time in epoch microseconds.
    pub start_us: Option<i64>,

    /// End time in epoch microseconds.
    pub end_us: Option<i64>,

    /// Values the run was called with. Immutable after creation.
    pub params: Option<Arc<Value>>,

    /// Kind-specific dynamic state.
    pub data: Option<Arc<Value>>,

    /// Run output value.
    pub output: Option<Arc<Value>>,

    /// Failure or cancellation message.
    pub error: Option<Arc<str>>,
}

/// Lifecycle status of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AipRunStatus {
    /// The run is known but has not started.
    Pending,

    /// The run is executing.
    Running,

    /// The run completed successfully.
    Success,

    /// The run failed.
    Failed,

    /// The run was cancelled.
    Cancelled,
}
