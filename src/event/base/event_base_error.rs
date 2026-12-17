use derive_more::Display;

/// Result returned by event-base channel operations.
pub(crate) type EventBaseResult<T> = core::result::Result<T, EventBaseError>;

/// The peer of a named event channel has disconnected.
///
/// Bounded channel construction can also fail before either endpoint exists.
#[derive(Debug, Display)]
pub(crate) enum EventBaseError {
	/// A bounded channel was requested with zero capacity.
	#[display("invalid capacity {capacity} for channel `{name}`")]
	InvalidCapacity { name: &'static str, capacity: usize },

	/// Sending failed because the receiver was dropped.
	#[display("channel `{name}` receiver disconnected")]
	TxDisconnected { name: &'static str },

	/// The channel is drained and every sender has been dropped.
	#[display("channel `{name}` senders disconnected")]
	RxDisconnected { name: &'static str },
}

/// Standard error integration.
impl std::error::Error for EventBaseError {}
