//! AI request snapshots carried by exec events.

use std::sync::Arc;

use serde_json::Value;
use uuid::Uuid;

/// Full snapshot of one AI request.
#[derive(Debug, Clone, PartialEq)]
pub struct AipAir {
    /// AIR identifier, generated as UUID v7.
    pub id: Uuid,

    /// Run this request belongs to, when known.
    pub run_id: Option<Uuid>,

    /// Model name.
    pub model: String,

    /// Provider name, when reported.
    pub provider: Option<String>,

    /// Start time in epoch microseconds.
    pub start_us: i64,

    /// End time in epoch microseconds.
    pub end_us: Option<i64>,

    /// Prompt token count.
    pub tk_prompt: Option<i64>,

    /// Completion token count.
    pub tk_completion: Option<i64>,

    /// Cached token count.
    pub tk_cached: Option<i64>,

    /// Reasoning token count.
    pub tk_reasoning: Option<i64>,

    /// Request cost, when reported.
    pub cost: Option<f64>,

    /// Whether the request succeeded.
    pub success: Option<bool>,

    /// Request error message.
    pub error: Option<Arc<str>>,

    /// Optional request payload.
    pub req_payload: Option<Arc<Value>>,

    /// Optional response payload.
    pub res_payload: Option<Arc<Value>>,
}
