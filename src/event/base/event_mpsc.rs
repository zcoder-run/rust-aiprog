//! Named, unbounded multi-producer, single-consumer channels.
//!
//! The original unbounded design has been replaced by bounded queues with
//! asynchronous backpressure.

use super::event_base_error::{EventBaseError, EventBaseResult};
use crossfire::{AsyncRx, MAsyncTx, Rx, mpsc};
use std::fmt;

const DEFAULT_CAPACITY: usize = 1000;

// region:    --- Types

/// Cloneable sender that does not wait for queue capacity.
///
/// That describes the former unbounded sender. The bounded sender waits
/// asynchronously when the queue is full.
pub(crate) struct MpscTx<T: Send + 'static> {
	inner: MAsyncTx<mpsc::Array<T>>,
	name: &'static str,
}

/// Single-owner asynchronous receiver.
pub(crate) struct MpscRx<T: Send + 'static> {
	inner: AsyncRx<mpsc::Array<T>>,
	name: &'static str,
}

/// Single-owner blocking receiver.
pub(crate) struct SyncMpscRx<T: Send + 'static> {
	inner: Rx<mpsc::Array<T>>,
	name: &'static str,
}

// endregion: --- Types

// region:    --- Factories

/// Creates a named bounded MPSC channel with the default capacity.
pub(crate) fn new_mpsc_bounded_default<T: Send + 'static>(
	name: &'static str,
) -> EventBaseResult<(MpscTx<T>, MpscRx<T>)> {
	new_mpsc_bounded(name, DEFAULT_CAPACITY)
}

/// Creates a named unbounded MPSC channel with an asynchronous receiver.
///
/// The queue does not apply backpressure. If producers outrun the receiver,
/// queued messages accumulate in memory.
///
/// The above describes the former factory. This factory creates a bounded
/// channel with an asynchronous receiver and rejects zero capacity.
pub(crate) fn new_mpsc_bounded<T: Send + 'static>(
	name: &'static str,
	capacity: usize,
) -> EventBaseResult<(MpscTx<T>, MpscRx<T>)> {
	if capacity == 0 {
		return Err(EventBaseError::InvalidCapacity { name, capacity });
	}
	let (tx, rx) = mpsc::bounded_async::<T>(capacity);
	Ok((MpscTx { inner: tx, name }, MpscRx { inner: rx, name }))
}

// endregion: --- Factories

// region:    --- MpscTx Implementations

/// Send operations.
impl<T: Send + 'static> MpscTx<T> {
	/// Enqueues a message without waiting for capacity.
	///
	/// If the receiver has disconnected, returns an error without recovering the message.
	///
	/// Unlike the former unbounded send, this method waits asynchronously
	/// for capacity. Cancelling the future before completion leaves delivery
	/// unspecified. Crossfire's send future requires `T: Unpin`.
	pub(crate) async fn send(&self, message: T) -> EventBaseResult<()>
	where
		T: Unpin,
	{
		self.inner
			.send(message)
			.await
			.map_err(|_| EventBaseError::TxDisconnected { name: self.name })
	}
}

// endregion: --- MpscTx Implementations

// region:    --- MpscRx Implementations

/// Asynchronous receive and blocking conversion.
impl<T: Send + 'static> MpscRx<T> {
	/// Waits for the next message. Disconnection is reported after queued messages are drained.
	///
	/// Mutable access lets the receive future be `Send` without requiring the receiver to be `Sync`.
	pub(crate) async fn recv(&mut self) -> EventBaseResult<T> {
		self.inner
			.recv()
			.await
			.map_err(|_| EventBaseError::RxDisconnected { name: self.name })
	}

	/// Converts this receiver to blocking mode on the same queue.
	///
	/// Buffered messages are preserved. This conversion is one way.
	pub(crate) fn into_sync_rx(self) -> SyncMpscRx<T> {
		SyncMpscRx {
			inner: self.inner.into_blocking(),
			name: self.name,
		}
	}
}

// endregion: --- MpscRx Implementations

// region:    --- Synchronous MPSC Endpoints

/// Blocking receive operations.
impl<T: Send + 'static> SyncMpscRx<T> {
	/// Waits for the next message. Disconnection is reported after queued messages are drained.
	///
	/// Do not call this inside an async task. Use a dedicated thread or the runtime's
	/// blocking-task API.
	pub(crate) fn recv_sync(&self) -> EventBaseResult<T> {
		self.inner
			.recv()
			.map_err(|_| EventBaseError::RxDisconnected { name: self.name })
	}
}

// endregion: --- Synchronous MPSC Endpoints

// region:    --- Endpoint Trait Implementations

/// Duplicates the handle without cloning queued messages.
impl<T: Send + 'static> Clone for MpscTx<T> {
	fn clone(&self) -> Self {
		Self {
			inner: self.inner.clone(),
			name: self.name,
		}
	}
}

/// Channel diagnostics without requiring a debuggable payload.
impl<T: Send + 'static> fmt::Debug for MpscTx<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("MpscTx").field("name", &self.name).finish()
	}
}

/// Channel diagnostics without requiring a debuggable payload.
impl<T: Send + 'static> fmt::Debug for MpscRx<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("MpscRx").field("name", &self.name).finish()
	}
}

/// Channel diagnostics without requiring a debuggable payload.
impl<T: Send + 'static> fmt::Debug for SyncMpscRx<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("SyncMpscRx").field("name", &self.name).finish()
	}
}

// endregion: --- Endpoint Trait Implementations

// region:    --- Tests

#[cfg(test)]
mod tests {
	type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

	use super::*;

	#[tokio::test]
	async fn test_event_base_mpsc_recv_drains_after_last_sender() -> Result<()> {
		// -- Setup & Fixtures
		struct Message(u32);

		let (tx, mut rx) = new_mpsc_bounded_default("async-events")?;
		let other_tx = tx.clone();

		// -- Exec
		tx.send(Message(1)).await?;
		drop(tx);
		other_tx.send(Message(2)).await?;
		drop(other_tx);
		let first = rx.recv().await?;
		let second = rx.recv().await?;
		let closed = rx.recv().await;

		// -- Check
		assert_eq!((first.0, second.0), (1, 2));
		assert!(matches!(
			closed,
			Err(EventBaseError::RxDisconnected { name: "async-events" })
		));
		Ok(())
	}

	#[tokio::test]
	async fn test_event_base_mpsc_into_sync_rx_preserves_queue() -> Result<()> {
		// -- Setup & Fixtures
		let (tx, rx) = new_mpsc_bounded("blocking-events", 2)?;
		tx.send(1).await?;

		// -- Exec
		let rx = rx.into_sync_rx();
		tx.send(2).await?;
		drop(tx);
		let (first, second, closed) = tokio::task::spawn_blocking(move || -> EventBaseResult<_> {
			Ok((rx.recv_sync()?, rx.recv_sync()?, rx.recv_sync()))
		})
		.await??;

		// -- Check
		assert_eq!((first, second), (1, 2));
		assert!(matches!(
			closed,
			Err(EventBaseError::RxDisconnected {
				name: "blocking-events"
			})
		));
		Ok(())
	}

	#[tokio::test]
	async fn test_event_base_mpsc_send_receiver_disconnected() -> Result<()> {
		// -- Setup & Fixtures
		let (tx, rx) = new_mpsc_bounded("disconnected-events", 1)?;
		drop(rx);

		// -- Exec
		let result = tx.send(1).await;

		// -- Check
		assert!(matches!(
			result,
			Err(EventBaseError::TxDisconnected {
				name: "disconnected-events"
			})
		));
		Ok(())
	}

	#[tokio::test]
	async fn test_event_base_mpsc_send_waits_for_capacity() -> Result<()> {
		// -- Setup & Fixtures
		let (tx, mut rx) = new_mpsc_bounded("backpressure-events", 1)?;
		tx.send(1).await?;
		let mut send = std::pin::pin!(tx.send(2));

		// -- Exec
		tokio::select! {
			biased;
			result = &mut send => panic!("send completed while the queue was full: {result:?}"),
			() = std::future::ready(()) => {}
		}
		let first = rx.recv().await?;
		send.await?;
		let second = rx.recv().await?;

		// -- Check
		assert_eq!((first, second), (1, 2));
		Ok(())
	}

	#[test]
	fn test_event_base_mpsc_rejects_zero_capacity() {
		// -- Exec
		let result = new_mpsc_bounded::<u32>("invalid-capacity-events", 0);

		// -- Check
		assert!(matches!(
			result,
			Err(EventBaseError::InvalidCapacity {
				name: "invalid-capacity-events",
				capacity: 0
			})
		));
	}
}

// endregion: --- Tests
