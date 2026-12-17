use super::error::{EngineError, EngineResult};
use crate::event::exec_lifecycle::ExecLifecycle;
use crate::{AipExecOutcome, AipExecTx, AipRunStatus, RunningContext};
use derive_more::Display;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// A spawned script execution. Dropping this handle does not cancel the execution.
#[derive(Debug)]
pub struct AipExecHandle {
	/// The UUID v7 allocated for the execution's root run.
	pub run_id: Uuid,
	completed_rx: AipExecCompletedRx,
}

/// Single-owner receiver for one execution's completion. Dropping it does not cancel the execution.
#[derive(Debug)]
pub struct AipExecCompletedRx {
	inner: oneshot::Receiver<ExecResult>,
}

/// A failure outside the script result. Lua script errors are returned in [`AipExecOutcome::result`].
#[derive(Debug, Display)]
pub enum AipExecError {
	#[display("{_0}")]
	Engine(EngineError),

	#[display("Script execution requires an active Tokio runtime")]
	RuntimeUnavailable,

	#[display("Script execution task panicked: {_0}")]
	TaskPanicked(String),

	#[display("Script execution task was aborted")]
	TaskAborted,

	#[display("Script execution completion was lost, possibly because the runtime shut down")]
	CompletionLost,
}

type ExecResult = core::result::Result<AipExecOutcome, AipExecError>;

/// Accessors and completion.
impl AipExecHandle {
	pub fn run_id(&self) -> Uuid {
		self.run_id
	}

	/// Waits for execution to finish, consuming the handle.
	///
	/// If an event receiver is open, drain it concurrently with execution. A full
	/// queue can delay completion, including delivery of the final run update.
	pub async fn wait(self) -> core::result::Result<AipExecOutcome, AipExecError> {
		self.completed_rx.recv().await
	}

	/// Takes the single-use completion receiver.
	pub fn into_completed_rx(self) -> AipExecCompletedRx {
		self.completed_rx
	}
}

/// Completion.
impl AipExecCompletedRx {
	/// Receives the execution outcome or a lifecycle failure exactly once.
	pub async fn recv(self) -> core::result::Result<AipExecOutcome, AipExecError> {
		self.inner.await.unwrap_or(Err(AipExecError::CompletionLost))
	}
}

/// Preserves `engine.exec(...).await` and its `EngineError` boundary during migration.
impl IntoFuture for AipExecHandle {
	type Output = core::result::Result<AipExecOutcome, EngineError>;
	type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

	fn into_future(self) -> Self::IntoFuture {
		Box::pin(async move {
			self.wait().await.map_err(|error| match error {
				AipExecError::Engine(source) => source,
				other => EngineError::Custom(other.to_string()),
			})
		})
	}
}

impl std::error::Error for AipExecError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Engine(source) => Some(source),
			_ => None,
		}
	}
}

// region:    --- Support

#[derive(Default)]
pub(super) struct ExecQueue {
	tail: Option<oneshot::Receiver<()>>,
}

/// Task submission.
impl AipExecHandle {
	pub(super) fn spawn<F>(
		mut context: RunningContext,
		run: impl FnOnce(RunningContext) -> F + Send + 'static,
		queue: Option<&mut ExecQueue>,
	) -> Self
	where
		F: Future<Output = EngineResult<AipExecOutcome>> + Send + 'static,
	{
		let run_id = Uuid::now_v7();
		let (completed_tx, inner) = oneshot::channel();
		let handle = Self {
			run_id,
			completed_rx: AipExecCompletedRx { inner },
		};
		let Ok(runtime) = Handle::try_current() else {
			let _ = completed_tx.send(Err(AipExecError::RuntimeUnavailable));
			return handle;
		};

		// Link submissions synchronously. Having workers race for a mutex would not preserve submission order.
		let (previous, turn) = if let Some(queue) = queue {
			let (turn, next) = oneshot::channel();
			(queue.tail.replace(next), Some(turn))
		} else {
			(None, None)
		};

		runtime.spawn(async move {
			if let Some(previous) = previous {
				let _ = previous.await;
			}

			let tx = context.remove::<AipExecTx>();
			let lifecycle = ExecLifecycle::start(run_id, context.parent_run_id(), tx).await;
			context.run_scope = Some(lifecycle.scope());
			let worker = tokio::spawn(async move { run(context).await });
			publish_completion(worker, lifecycle, completed_tx).await;
			drop(turn);
		});
		handle
	}
}

async fn publish_completion(
	worker: JoinHandle<EngineResult<AipExecOutcome>>,
	lifecycle: ExecLifecycle,
	completed_tx: oneshot::Sender<ExecResult>,
) {
	let mut result = match worker.await {
		Ok(result) => result.map_err(AipExecError::Engine),
		Err(error) if error.is_cancelled() => Err(AipExecError::TaskAborted),
		Err(error) => Err(AipExecError::TaskPanicked(error.to_string())),
	};
	let (status, output, error) = match &mut result {
		Ok(outcome) => {
			outcome.context.run_scope = None;
			match &outcome.result {
				Ok(output) => (AipRunStatus::Success, Some(output), None),
				Err(error) => (AipRunStatus::Failed, None, Some(Arc::from(error.to_string()))),
			}
		}
		Err(error) => {
			let status = if matches!(error, AipExecError::TaskAborted) {
				AipRunStatus::Cancelled
			} else {
				AipRunStatus::Failed
			};
			(status, None, Some(Arc::from(error.to_string())))
		}
	};
	lifecycle.finish(status, output, error).await;
	let _ = completed_tx.send(result);
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
mod tests {
	type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

	use super::*;
	use crate::{AipExecEvent, new_exec_channel};

	#[tokio::test]
	async fn test_engine_exec_handle_returns_before_worker_finishes() -> Result<()> {
		// -- Setup & Fixtures
		let (release, gate) = oneshot::channel();

		// -- Exec
		let handle = AipExecHandle::spawn(
			Default::default(),
			async move |_| {
				gate.await.map_err(|error| EngineError::Custom(error.to_string()))?;
				Ok(AipExecOutcome::new(
					Ok(serde_json::Value::Bool(true)),
					Default::default(),
				))
			},
			None,
		);
		let run_id = handle.run_id();
		let mut completion = std::pin::pin!(handle.into_completed_rx().recv());

		// -- Check
		assert_eq!(run_id.get_version_num(), 7);
		tokio::select! {
			biased;
			result = &mut completion => panic!("completion arrived before release: {result:?}"),
			() = std::future::ready(()) => {}
		}
		release.send(()).map_err(|_| "Should release the worker")?;
		assert_eq!(completion.await?.result?, serde_json::Value::Bool(true));
		Ok(())
	}

	#[tokio::test]
	async fn test_engine_exec_handle_wait_reports_worker_panic() -> Result<()> {
		// -- Setup & Fixtures
		let (tx, mut rx) = new_exec_channel();
		let context = RunningContext::default().with_exec_tx(tx);

		// -- Exec
		let handle = AipExecHandle::spawn(
			context,
			async |context| {
				let scope = context.run_scope.ok_or("Should have a root scope")?;
				let _child = scope.start_run("child").await.ok_or("Should start child")?;
				let _grandchild = _child.scope().start_run("grandchild").await.ok_or("Should start grandchild")?;
				panic!("forced worker panic");
			},
			None,
		);
		let root_id = handle.run_id();
		let result = handle.wait().await;

		// -- Check
		assert!(matches!(result, Err(AipExecError::TaskPanicked(_))));
		let Some(AipExecEvent::RunCreated(root)) = rx.recv().await else {
			return Err("Should create the root".into());
		};
		let Some(AipExecEvent::RunCreated(child)) = rx.recv().await else {
			return Err("Should create the child".into());
		};
		let Some(AipExecEvent::RunCreated(grandchild)) = rx.recv().await else {
			return Err("Should create the grandchild".into());
		};
		assert_eq!(root.id, root_id);
		assert_eq!(child.parent_id, Some(root_id));
		assert_eq!(grandchild.parent_id, Some(child.id));
		for id in [grandchild.id, child.id, root_id] {
			let Some(AipExecEvent::RunUpdated(run)) = rx.recv().await else {
				return Err("Should close the run".into());
			};
			assert_eq!(run.id, id);
			assert_eq!(run.status, AipRunStatus::Failed);
			assert!(run.error.is_some());
		}
		assert!(rx.recv().await.is_none());
		Ok(())
	}

	#[tokio::test]
	async fn test_engine_exec_handle_wait_reports_worker_abort() -> Result<()> {
		// -- Setup & Fixtures
		let (tx, mut rx) = new_exec_channel();
		let (completed_tx, inner) = oneshot::channel();
		let handle = AipExecHandle {
			run_id: Uuid::now_v7(),
			completed_rx: AipExecCompletedRx { inner },
		};
		let lifecycle = ExecLifecycle::start(handle.run_id(), None, Some(tx)).await;
		let scope = lifecycle.scope();
		let (started_tx, started_rx) = oneshot::channel();
		let worker = tokio::spawn(async move {
			let child = scope.start_run("child").await.ok_or("Should start child")?;
			let _ = started_tx.send(child.scope().id());
			std::future::pending::<()>().await;
			drop(child);
			Ok(AipExecOutcome::new(Ok(serde_json::Value::Null), Default::default()))
		});
		let child_id = started_rx.await?;
		let root_id = handle.run_id();

		// -- Exec
		worker.abort();
		publish_completion(worker, lifecycle, completed_tx).await;
		let result = handle.wait().await;

		// -- Check
		assert!(matches!(result, Err(AipExecError::TaskAborted)));
		for id in [root_id, child_id] {
			let Some(AipExecEvent::RunCreated(run)) = rx.recv().await else {
				return Err("Should create the run".into());
			};
			assert_eq!(run.id, id);
		}
		for id in [child_id, root_id] {
			let Some(AipExecEvent::RunUpdated(run)) = rx.recv().await else {
				return Err("Should close the run".into());
			};
			assert_eq!(run.id, id);
			assert_eq!(run.status, AipRunStatus::Cancelled);
			assert!(run.error.is_some());
		}
		assert!(rx.recv().await.is_none());
		Ok(())
	}
}

// endregion: --- Tests
