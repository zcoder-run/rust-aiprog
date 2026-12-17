//! Run pin patches carried by exec events.

use std::sync::Arc;

use uuid::Uuid;

/// Patch for a named run pin.
///
/// Fields that are `Some` overwrite stored values, and `None` fields keep their
/// stored values. Hosts upsert on `(run_id, name)` and keep the existing stored
/// ID when the pin already exists.
#[derive(Debug, Clone, PartialEq)]
pub struct AipPinSet {
    /// Pin identifier candidate, generated as UUID v7 for new pins.
    pub id: Uuid,

    /// Run the pin belongs to.
    pub run_id: Uuid,

    /// Pin name, unique per run.
    pub name: String,

    /// Display label.
    pub label: Option<String>,

    /// Sort order, a float so pins can be inserted between others.
    pub ord: Option<f64>,

    /// Open pin kind, such as `txt`, `md`, or `json`.
    pub kind: Option<String>,

    /// Raw text for text kinds, serialized JSON otherwise.
    pub content: Option<Arc<str>>,
}
