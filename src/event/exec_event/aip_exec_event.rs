//! Event variants emitted by AIProg during script execution.

use super::{AipAir, AipPinDelete, AipPinSet, AipRun, AipRunLog};

/// Event emitted by AIProg during script execution.
///
/// Run and AIR events always carry the full current state, so applying one
/// twice is harmless and a later event repairs an earlier one.
#[derive(Debug, Clone, PartialEq)]
pub enum AipExecEvent {
    /// A run was created with its full current state.
    RunCreated(AipRun),

    /// A batch of runs was created at once, each with its full current state.
    RunsCreated(Vec<AipRun>),

    /// A run changed with its full current state; the host overwrites.
    RunUpdated(AipRun),

    /// An AI request started with its full current state.
    AirCreated(AipAir),

    /// An AI request finished with its full current state.
    AirUpdated(AipAir),

    /// A run pin patch; only present fields overwrite stored values.
    PinSet(AipPinSet),

    /// Deletes a run pin by name.
    PinDelete(AipPinDelete),

    /// A batch of append-only run logs.
    RunLogsAdded(Vec<AipRunLog>),
}
