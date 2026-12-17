use crate::base::time::now_micro;
use crate::{AipExecEvent, AipExecTx, AipPinDelete, AipPinSet, AipRun, AipRunLog, AipRunStatus};
use serde_json::Value;
use std::io::{Write, stderr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use tokio::sync::Mutex;
use uuid::Uuid;

/// Owns lifecycle delivery independently of the script task.
pub(crate) struct ExecLifecycle {
	root: AipRun,
	state: Arc<Mutex<LifecycleState>>,
}

/// Identifies one run without keeping the exec sender alive.
#[derive(Clone)]
pub(crate) struct RunScope {
	id: Uuid,
	state: Weak<Mutex<LifecycleState>>,
}

/// Marks a started sub-run as unfinished if it is dropped before explicit closure.
pub(crate) struct RunGuard {
	scope: RunScope,
	abandoned: Arc<AtomicBool>,
}

/// A created batch item that is not tracked for terminal cleanup until it starts.
pub(crate) struct PendingRun(AipRun);

/// Log fields supplied by a producer. The run scope supplies identity and time.
#[derive(Default)]
#[allow(dead_code, reason = "Available for internal run log producers")]
pub(crate) struct RunLogEntry {
	pub(crate) kind: Option<String>,
	pub(crate) key: Option<String>,
	pub(crate) status: Option<String>,
	pub(crate) msg: Option<String>,
	pub(crate) data: Option<Arc<Value>>,
}

/// Creation and terminal delivery.
impl ExecLifecycle {
	pub(crate) async fn start(id: Uuid, parent_id: Option<Uuid>, tx: Option<AipExecTx>) -> Self {
		let root = running_snapshot(id, parent_id, "script".to_owned());
		let mut state = LifecycleState {
			root_id: id,
			tx,
			open: Vec::new(),
			closed: false,
		};
		if state.tx.is_some() {
			state.send(AipExecEvent::RunCreated(root.clone())).await;
		}
		Self {
			root,
			state: Arc::new(Mutex::new(state)),
		}
	}

	pub(crate) fn scope(&self) -> RunScope {
		RunScope {
			id: self.root.id,
			state: Arc::downgrade(&self.state),
		}
	}

	pub(crate) async fn finish(self, status: AipRunStatus, output: Option<&Value>, error: Option<Arc<str>>) {
		let mut state = self.state.lock().await;
		state.closed = true;

		// A child can only start while its parent is open, so reverse start order closes descendants first.
		while let Some(tracked) = state.open.pop() {
			let child_status = if status == AipRunStatus::Cancelled {
				AipRunStatus::Cancelled
			} else {
				AipRunStatus::Failed
			};
			let child_error = error.clone().unwrap_or_else(|| {
				if tracked.abandoned.load(Ordering::Relaxed) {
					Arc::from("Run guard dropped before the run finished")
				} else {
					Arc::from("Execution ended before the run finished")
				}
			});
			state
				.send(AipExecEvent::RunUpdated(terminal_snapshot(
					tracked.run,
					child_status,
					None,
					Some(child_error),
				)))
				.await;
		}

		if state.tx.is_some() {
			let output = output.cloned().map(Arc::new);
			let root = terminal_snapshot(self.root, status, output, error);
			state.send(AipExecEvent::RunUpdated(root)).await;
		}
		drop(state.tx.take());
	}
}

/// Current run identity.
impl RunScope {
	pub(crate) fn id(&self) -> Uuid {
		self.id
	}
}

/// Event reporting availability.
impl RunScope {
	pub(crate) async fn is_reporting_available(&self) -> bool {
		let Some(state) = self.state.upgrade() else {
			return false;
		};
		let state = state.lock().await;
		state.is_run_open(self.id) && state.tx.is_some()
	}
}

/// Sub-run creation.
#[allow(dead_code, reason = "Sub-run producers are wired in subsequent steps")]
impl RunScope {
	/// Starts a child if this scope is still open.
	pub(crate) async fn start_run(&self, kind: impl Into<String>) -> Option<RunGuard> {
		let state = self.state.upgrade()?;
		let mut state = state.lock().await;
		if !state.is_run_open(self.id) {
			return None;
		}

		let id = Uuid::now_v7();
		let run = running_snapshot(id, Some(self.id), kind.into());
		let guard = state.track_started_run(self.state.clone(), &run);

		// Track before sending so an interrupted creation still has a terminal snapshot.
		state.send(AipExecEvent::RunCreated(run)).await;
		Some(guard)
	}

	pub(crate) async fn create_pending_runs(
		&self,
		params: impl IntoIterator<Item = Arc<Value>>,
	) -> Option<Vec<PendingRun>> {
		let state = self.state.upgrade()?;
		let mut state = state.lock().await;
		if !state.is_run_open(self.id) {
			return None;
		}

		let runs = params
			.into_iter()
			.map(|params| {
				PendingRun(AipRun {
					id: Uuid::now_v7(),
					parent_id: Some(self.id),
					kind: Some("script".to_owned()),
					label: None,
					status: AipRunStatus::Pending,
					start_us: None,
					end_us: None,
					params: Some(params),
					data: None,
					output: None,
					error: None,
				})
			})
			.collect::<Vec<_>>();
		if state.tx.is_some() {
			state.send(AipExecEvent::RunsCreated(runs.iter().map(|run| run.0.clone()).collect())).await;
		}
		Some(runs)
	}

	pub(crate) async fn start_pending_run(&self, pending: PendingRun) -> Option<RunGuard> {
		let state = self.state.upgrade()?;
		let mut state = state.lock().await;
		let mut run = pending.0;
		if run.parent_id != Some(self.id) || !state.is_run_open(self.id) {
			return None;
		}

		run.status = AipRunStatus::Running;
		run.start_us = Some(now_micro());
		let guard = state.track_started_run(self.state.clone(), &run);
		state.send(AipExecEvent::RunUpdated(run)).await;
		Some(guard)
	}
}

/// Identity of a batch item before it starts.
impl PendingRun {
	pub(crate) fn id(&self) -> Uuid {
		self.0.id
	}
}

/// Run annotations.
impl RunScope {
	pub(crate) async fn set_pin(&self, pin: AipPinSet) {
		debug_assert_eq!(pin.run_id, self.id);
		let Some(state) = self.state.upgrade() else {
			return;
		};
		let mut state = state.lock().await;
		if state.is_run_open(self.id) {
			state.send(AipExecEvent::PinSet(pin)).await;
		}
	}

	#[allow(dead_code, reason = "Available for internal pin deletion producers")]
	pub(crate) async fn delete_pin(&self, name: impl Into<String>) {
		let Some(state) = self.state.upgrade() else {
			return;
		};
		let mut state = state.lock().await;
		if state.is_run_open(self.id) && state.tx.is_some() {
			state
				.send(AipExecEvent::PinDelete(AipPinDelete {
					run_id: self.id,
					name: name.into(),
				}))
				.await;
		}
	}

	/// Sends one batch in input order. Delivery is serialized with run closure,
	/// so a terminal snapshot cannot overtake an accepted batch.
	#[allow(dead_code, reason = "Available for internal run log producers")]
	pub(crate) async fn add_logs(&self, entries: Vec<RunLogEntry>) {
		if entries.is_empty() {
			return;
		}
		let Some(state) = self.state.upgrade() else {
			return;
		};
		let mut state = state.lock().await;
		if !state.is_run_open(self.id) || state.tx.is_none() {
			return;
		}

		let ts_us = now_micro();
		let logs = entries
			.into_iter()
			.map(|entry| AipRunLog {
				id: Uuid::now_v7(),
				run_id: self.id,
				kind: entry.kind,
				key: entry.key,
				status: entry.status,
				msg: entry.msg,
				data: entry.data,
				ts_us,
			})
			.collect();
		state.send(AipExecEvent::RunLogsAdded(logs)).await;
	}
}

/// Sub-run scope and explicit closure.
#[allow(dead_code, reason = "Sub-run producers are wired in subsequent steps")]
impl RunGuard {
	pub(crate) fn scope(&self) -> RunScope {
		self.scope.clone()
	}

	/// Closes this run after its children have closed. Otherwise the exec owner closes it.
	pub(crate) async fn finish(self, result: Result<Value, Arc<str>>) -> Option<()> {
		match result {
			Ok(output) => self.finish_with(AipRunStatus::Success, Some(Arc::new(output)), None).await,
			Err(error) => self.finish_with(AipRunStatus::Failed, None, Some(error)).await,
		}
	}

	pub(crate) async fn finish_with(
		self,
		status: AipRunStatus,
		output: Option<Arc<Value>>,
		error: Option<Arc<str>>,
	) -> Option<()> {
		let state = self.scope.state.upgrade()?;
		let mut state = state.lock().await;
		if state.closed || state.open.iter().any(|entry| entry.run.parent_id == Some(self.scope.id)) {
			return None;
		}

		let index = state.open.iter().position(|entry| entry.run.id == self.scope.id)?;
		let run = state.open[index].run.clone();
		let terminal = terminal_snapshot(run, status, output, error);

		// Do not untrack a run until its terminal send has completed.
		state.send(AipExecEvent::RunUpdated(terminal)).await;
		state.open.remove(index);
		Some(())
	}
}

impl Drop for RunGuard {
	fn drop(&mut self) {
		self.abandoned.store(true, Ordering::Relaxed);
	}
}

// region:    --- Support

struct LifecycleState {
	root_id: Uuid,
	tx: Option<AipExecTx>,
	open: Vec<TrackedRun>,
	closed: bool,
}

struct TrackedRun {
	run: AipRun,
	abandoned: Arc<AtomicBool>,
}

/// Serialized delivery. No sender clone leaves this state.
impl LifecycleState {
	fn is_run_open(&self, id: Uuid) -> bool {
		!self.closed && (id == self.root_id || self.open.iter().any(|entry| entry.run.id == id))
	}

	fn track_started_run(&mut self, state: Weak<Mutex<Self>>, run: &AipRun) -> RunGuard {
		let abandoned = Arc::new(AtomicBool::new(false));
		self.open.push(TrackedRun {
			run: run.clone(),
			abandoned: Arc::clone(&abandoned),
		});
		RunGuard {
			scope: RunScope { id: run.id, state },
			abandoned,
		}
	}

	async fn send(&mut self, event: AipExecEvent) {
		if let Some(tx) = &self.tx
			&& tx.send(event).await.is_err()
		{
			drop(self.tx.take());
			let root_id = self.root_id;
			let _ = writeln!(stderr().lock(), "Warning: exec {root_id} event receiver disconnected");
		}
	}
}

fn running_snapshot(id: Uuid, parent_id: Option<Uuid>, kind: String) -> AipRun {
	AipRun {
		id,
		parent_id,
		kind: Some(kind),
		label: None,
		status: AipRunStatus::Running,
		start_us: Some(now_micro()),
		end_us: None,
		params: None,
		data: None,
		output: None,
		error: None,
	}
}

fn terminal_snapshot(
	mut run: AipRun,
	status: AipRunStatus,
	output: Option<Arc<Value>>,
	error: Option<Arc<str>>,
) -> AipRun {
	run.status = status;
	run.end_us = Some(now_micro());
	run.output = output;
	run.error = error;
	run
}

// endregion: --- Support

 // region:    --- Tests
