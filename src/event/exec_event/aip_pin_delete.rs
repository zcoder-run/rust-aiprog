//! Run pin deletions carried by exec events.

use uuid::Uuid;

/// Deletes a named pin by `(run_id, name)`, the same key used for pin upserts.
///
/// If the pin does not exist, hosts should treat the event as a no-op.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AipPinDelete {
    /// Run the pin belongs to.
    pub run_id: Uuid,

    /// Pin name, unique per run.
    pub name: String,
}
