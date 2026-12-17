//! Public exec event channel endpoints.

use std::fmt;

use crate::event::base::{MpscRx, MpscTx, SyncMpscRx, new_mpsc_bounded_default};

use super::aip_exec_event::AipExecEvent;
use super::exec_send_error::AipExecSendError;

const EXEC_CHANNEL_NAME: &str = "aip-exec-events";

// region:    --- Factories

/// Creates a new exec event channel with the default bounded capacity.
///
/// The default capacity is 1,000 queued events. The returned sender is
/// cloneable and the receiver is single-owner. Hosts must drain the receiver
/// concurrently with script execution. Waiting for completion before reading
/// can fill the queue and stall the exec.
///
/// The receiver is asynchronous by default. Use [`AipExecRx::into_sync`] for a
/// one-way conversion to blocking receive.
pub fn new_exec_channel() -> (AipExecTx, AipExecRx) {
    match new_mpsc_bounded_default::<AipExecEvent>(EXEC_CHANNEL_NAME) {
        Ok((tx, rx)) => (AipExecTx { inner: tx }, AipExecRx { inner: rx }),
        // The default capacity is a nonzero constant, so construction cannot fail.
        Err(_) => unreachable!("default exec channel capacity is nonzero"),
    }
}

// endregion: --- Factories

// region:    --- AipExecTx Implementations

/// Cloneable sender for the exec event stream.
///
/// A full queue waits for capacity. A dropped receiver returns
/// [`AipExecSendError`].
pub struct AipExecTx {
    inner: MpscTx<AipExecEvent>,
}

impl AipExecTx {
    /// Sends an event asynchronously, waiting for queue capacity when full.
    ///
    /// If the receiver has been dropped, returns [`AipExecSendError`].
    /// Cancelling the returned future before it completes leaves delivery
    /// unspecified.
    pub async fn send(&self, event: AipExecEvent) -> Result<(), AipExecSendError> {
        self.inner.send(event).await.map_err(|_| AipExecSendError)
    }
}

// endregion: --- AipExecTx Implementations

// region:    --- AipExecRx Implementations

/// Single-owner receiver for the exec event stream.
///
/// The receiver is asynchronous by default. Buffered events are drained before
/// [`Self::recv`] returns `None`.
pub struct AipExecRx {
    inner: MpscRx<AipExecEvent>,
}

impl AipExecRx {
    /// Receives the next event, waiting until one is available or all senders
    /// have disconnected.
    ///
    /// Returns `None` after queued events are drained and every sender has
    /// been dropped. Hosts must call this concurrently with execution to avoid
    /// filling the bounded queue.
    pub async fn recv(&mut self) -> Option<AipExecEvent> {
        self.inner.recv().await.ok()
    }

    /// Converts this receiver to blocking mode on the same queue.
    ///
    /// Buffered events are preserved. The conversion is one way by design.
    pub fn into_sync(self) -> AipExecSyncRx {
        AipExecSyncRx {
            inner: self.inner.into_sync_rx(),
        }
    }
}

// endregion: --- AipExecRx Implementations

// region:    --- AipExecSyncRx Implementations

/// Blocking receiver for the exec event stream.
///
/// Obtained from [`AipExecRx::into_sync`]. Do not call [`Self::recv`] inside an
/// async task.
pub struct AipExecSyncRx {
    inner: SyncMpscRx<AipExecEvent>,
}

impl AipExecSyncRx {
    /// Receives the next event, blocking the current thread until one is
    /// available or all senders have disconnected.
    ///
    /// Returns `None` after queued events are drained and every sender has
    /// been dropped. Do not call this inside an async task.
    pub fn recv(&self) -> Option<AipExecEvent> {
        self.inner.recv_sync().ok()
    }
}

// endregion: --- AipExecSyncRx Implementations

// region:    --- Endpoint Trait Implementations

/// Duplicates the handle without cloning queued messages.
impl Clone for AipExecTx {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

/// Channel diagnostics without requiring a debuggable payload.
impl fmt::Debug for AipExecTx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AipExecTx").finish()
    }
}

/// Channel diagnostics without requiring a debuggable payload.
impl fmt::Debug for AipExecRx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AipExecRx").finish()
    }
}

/// Channel diagnostics without requiring a debuggable payload.
impl fmt::Debug for AipExecSyncRx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AipExecSyncRx").finish()
    }
}

// endregion: --- Endpoint Trait Implementations

// region:    --- Tests

#[cfg(test)]
#[path = "exec_channel_tests.rs"]
mod tests;

// endregion: --- Tests
