//! Error returned when an exec event cannot be sent.

use std::fmt;

/// Error returned when an exec event cannot be sent.
///
/// Sending fails when the receiver has been dropped. A full queue waits for
/// capacity instead of returning an error.
#[derive(Debug, PartialEq, Eq)]
pub struct AipExecSendError;

impl fmt::Display for AipExecSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("exec event receiver disconnected")
    }
}

impl std::error::Error for AipExecSendError {}
