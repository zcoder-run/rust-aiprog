use crate::event::exec_lifecycle::RunScope;
use crate::{AipExecTx, AipPinSet, AipRunLogEntry, ScriptEngine};
use core::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Owned, typed state supplied to a single script execution.
#[derive(Default)]
pub struct RunningContext {
	values: HashMap<TypeId, Box<dyn Any + Send + Sync + 'static>>,
	parent_run_id: Option<Uuid>,
	pub(crate) run_scope: Option<RunScope>,
}

impl fmt::Debug for RunningContext {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("RunningContext")
			.field("value_count", &self.values.len())
			.finish()
	}
}

/// Execution options.
impl RunningContext {
	/// Supplies the event sender for this execution. The sender is not returned in the outcome.
	pub fn with_exec_tx(mut self, tx: AipExecTx) -> Self {
		self.insert(tx);
		self
	}

	/// Sets the optional parent of this execution's root run.
	pub fn with_parent_run_id(mut self, parent_run_id: impl Into<Option<Uuid>>) -> Self {
		self.parent_run_id = parent_run_id.into();
		self
	}

	/// Returns the supplied parent run ID, if any.
	pub fn parent_run_id(&self) -> Option<Uuid> {
		self.parent_run_id
	}
}

/// Typed values.
impl RunningContext {
	pub fn insert<T>(&mut self, value: T) -> Option<T>
	where
		T: Any + Send + Sync + 'static,
	{
		self.values
			.insert(TypeId::of::<T>(), Box::new(value))
			.and_then(downcast_owned::<T>)
	}

	pub fn get<T>(&self) -> Option<&T>
	where
		T: Any + Send + Sync + 'static,
	{
		self.values.get(&TypeId::of::<T>()).and_then(|value| value.downcast_ref::<T>())
	}

	pub fn get_mut<T>(&mut self) -> Option<&mut T>
	where
		T: Any + Send + Sync + 'static,
	{
		self.values
			.get_mut(&TypeId::of::<T>())
			.and_then(|value| value.downcast_mut::<T>())
	}

	pub fn remove<T>(&mut self) -> Option<T>
	where
		T: Any + Send + Sync + 'static,
	{
		self.values.remove(&TypeId::of::<T>()).and_then(downcast_owned::<T>)
	}
}

#[derive(Clone)]
pub struct HandlerCallContext {
	running: RunningContextHandle,
	script_engine: Option<ScriptEngine>,
	run_scope_override: Option<RunScope>,
}

impl HandlerCallContext {
	/// Returns the current run ID, or `None` when invoked outside a tracked execution.
	pub fn current_run_id(&self) -> core::result::Result<Option<Uuid>, ContextAccessError> {
		Ok(self.run_scope()?.as_ref().map(RunScope::id))
	}

	/// Appends one batch of logs to the current run in input order.
	///
	/// Waits asynchronously if the event queue is full. An empty batch, an
	/// inactive run, or a missing or disconnected receiver is a no-op.
	pub async fn add_run_logs(&self, entries: Vec<AipRunLogEntry>) -> core::result::Result<(), ContextAccessError> {
		if !entries.is_empty()
			&& let Some(scope) = self.reporting_scope()?
		{
			scope.add_logs(entries).await;
		}
		Ok(())
	}

	pub(crate) async fn set_run_pin(
		&self,
		name: String,
		label: Option<String>,
		ord: Option<f64>,
		kind: Option<String>,
		content: Option<Arc<str>>,
	) -> core::result::Result<(), ContextAccessError> {
		if let Some(scope) = self.reporting_scope()? {
			scope
				.set_pin(AipPinSet {
					id: Uuid::now_v7(),
					run_id: scope.id(),
					name,
					label,
					ord,
					kind,
					content,
				})
				.await;
		}
		Ok(())
	}

	fn reporting_scope(&self) -> core::result::Result<Option<RunScope>, ContextAccessError> {
		match self.run_scope() {
			Err(ContextAccessError::ContextUnavailable) => Ok(None),
			result => result,
		}
	}

	pub(crate) fn run_scope(&self) -> core::result::Result<Option<RunScope>, ContextAccessError> {
		let slot = self.running.inner.lock().map_err(|_| ContextAccessError::LockPoisoned)?;
		let context = slot.as_ref().ok_or(ContextAccessError::ContextUnavailable)?;
		Ok(self.run_scope_override.as_ref().or(context.run_scope.as_ref()).cloned())
	}

	pub fn with<T, R>(&self, action: impl FnOnce(&T) -> R) -> core::result::Result<R, ContextAccessError>
	where
		T: Any + Send + Sync + 'static,
	{
		self.running.with(action)
	}

	pub fn with_mut<T, R>(&self, action: impl FnOnce(&mut T) -> R) -> core::result::Result<R, ContextAccessError>
	where
		T: Any + Send + Sync + 'static,
	{
		self.running.with_mut(action)
	}

	pub(crate) fn new(running: RunningContextHandle) -> Self {
		Self {
			running,
			script_engine: None,
			run_scope_override: None,
		}
	}

	pub(crate) fn with_script_engine(mut self, script_engine: ScriptEngine) -> Self {
		self.script_engine = Some(script_engine);
		self
	}

	pub(crate) fn script_engine(&self) -> Option<&ScriptEngine> {
		self.script_engine.as_ref()
	}

	pub(crate) fn for_run(&self, scope: RunScope) -> Self {
		let mut child = self.clone();
		child.run_scope_override = Some(scope);
		child
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAccessError {
	MissingValue { type_name: &'static str },
	ContextUnavailable,
	LockPoisoned,
}

impl fmt::Display for ContextAccessError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::MissingValue { type_name } => {
				write!(f, "Running context does not contain a value of type '{type_name}'")
			}
			Self::ContextUnavailable => f.write_str("Running context is not available"),
			Self::LockPoisoned => f.write_str("Running context lock is poisoned"),
		}
	}
}

impl std::error::Error for ContextAccessError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextRecoveryError {
	OutstandingHandles,
	ContextUnavailable,
	LockPoisoned,
}

impl fmt::Display for ContextRecoveryError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::OutstandingHandles => f.write_str("Running context cannot be recovered while handles remain"),
			Self::ContextUnavailable => f.write_str("Running context is not available"),
			Self::LockPoisoned => f.write_str("Running context lock is poisoned"),
		}
	}
}

impl std::error::Error for ContextRecoveryError {}

// region:    --- Support

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum ContextSlotError {
	Occupied,
	Empty,
	LockPoisoned,
}

impl fmt::Display for ContextSlotError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Occupied => f.write_str("Running context slot is already occupied"),
			Self::Empty => f.write_str("Running context slot is empty"),
			Self::LockPoisoned => f.write_str("Running context lock is poisoned"),
		}
	}
}

impl std::error::Error for ContextSlotError {}

#[derive(Clone)]
pub(crate) struct RunningContextHandle {
	inner: Arc<Mutex<Option<RunningContext>>>,
}

impl RunningContextHandle {
	pub(crate) fn new(context: RunningContext) -> Self {
		Self {
			inner: Arc::new(Mutex::new(Some(context))),
		}
	}

	#[allow(dead_code)]
	pub(crate) fn new_empty() -> Self {
		Self {
			inner: Arc::new(Mutex::new(None)),
		}
	}

	pub(crate) fn with<T, R>(&self, action: impl FnOnce(&T) -> R) -> core::result::Result<R, ContextAccessError>
	where
		T: Any + Send + Sync + 'static,
	{
		let context = self.inner.lock().map_err(|_| ContextAccessError::LockPoisoned)?;
		let context = context.as_ref().ok_or(ContextAccessError::ContextUnavailable)?;
		let value = context.get::<T>().ok_or(ContextAccessError::MissingValue {
			type_name: core::any::type_name::<T>(),
		})?;

		Ok(action(value))
	}

	pub(crate) fn with_mut<T, R>(&self, action: impl FnOnce(&mut T) -> R) -> core::result::Result<R, ContextAccessError>
	where
		T: Any + Send + Sync + 'static,
	{
		let mut context = self.inner.lock().map_err(|_| ContextAccessError::LockPoisoned)?;
		let context = context.as_mut().ok_or(ContextAccessError::ContextUnavailable)?;
		let value = context.get_mut::<T>().ok_or(ContextAccessError::MissingValue {
			type_name: core::any::type_name::<T>(),
		})?;

		Ok(action(value))
	}

	#[allow(dead_code)]
	pub(crate) fn set_context(&self, context: RunningContext) -> core::result::Result<(), ContextSlotError> {
		let mut slot = self.inner.lock().map_err(|_| ContextSlotError::LockPoisoned)?;
		if slot.is_some() {
			return Err(ContextSlotError::Occupied);
		}

		*slot = Some(context);
		Ok(())
	}

	#[allow(dead_code)]
	pub(crate) fn take_context(&self) -> core::result::Result<RunningContext, ContextSlotError> {
		let mut slot = self.inner.lock().map_err(|_| ContextSlotError::LockPoisoned)?;
		slot.take().ok_or(ContextSlotError::Empty)
	}

	#[allow(dead_code)]
	pub(crate) fn recover(self) -> core::result::Result<RunningContext, ContextRecoveryError> {
		Arc::try_unwrap(self.inner)
			.map_err(|_| ContextRecoveryError::OutstandingHandles)?
			.into_inner()
			.map_err(|_| ContextRecoveryError::LockPoisoned)?
			.ok_or(ContextRecoveryError::ContextUnavailable)
	}
}

fn downcast_owned<T>(value: Box<dyn Any + Send + Sync + 'static>) -> Option<T>
where
	T: Any + Send + Sync + 'static,
{
	value.downcast::<T>().ok().map(|value| *value)
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
mod tests {
	type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

	use super::*;

	#[test]
	fn test_running_context_insert_replaces_same_type() -> Result<()> {
		// -- Setup & Fixtures
		let mut context = RunningContext::default();

		// -- Exec
		let initial = context.insert(String::from("initial"));
		let replaced = context.insert(String::from("replacement"));
		let current = context.get::<String>().ok_or("Should contain a String value")?;

		// -- Check
		assert!(initial.is_none());
		assert_eq!(replaced.as_deref(), Some("initial"));
		assert_eq!(current, "replacement");
		assert!(context.get::<u32>().is_none());

		Ok(())
	}

	#[test]
	fn test_running_context_get_mut_updates_value() -> Result<()> {
		// -- Setup & Fixtures
		let mut context = RunningContext::default();
		context.insert::<u32>(10);

		// -- Exec
		let value = context.get_mut::<u32>().ok_or("Should contain a mutable u32 value")?;
		*value += 5;

		// -- Check
		assert_eq!(context.get::<u32>(), Some(&15));

		Ok(())
	}

	#[test]
	fn test_running_context_remove_returns_owned_value() -> Result<()> {
		// -- Setup & Fixtures
		let mut context = RunningContext::default();
		context.insert(String::from("stored"));

		// -- Exec
		let removed = context.remove::<String>();
		let remaining = context.get::<String>();

		// -- Check
		assert_eq!(removed.as_deref(), Some("stored"));
		assert!(remaining.is_none());

		Ok(())
	}

	#[test]
	fn test_running_context_handle_set_and_take_context() -> Result<()> {
		// -- Setup & Fixtures
		let handle = RunningContextHandle::new_empty();
		let mut context = RunningContext::default();
		context.insert::<u32>(42);

		// -- Exec
		handle.set_context(context)?;
		let recovered = handle.take_context()?;
		let value = recovered.get::<u32>().ok_or("Should take the stored u32 value")?;

		// -- Check
		assert_eq!(*value, 42);

		Ok(())
	}

	#[test]
	fn test_running_context_handle_set_rejects_occupied_slot() -> Result<()> {
		// -- Setup & Fixtures
		let handle = RunningContextHandle::new_empty();
		handle.set_context(RunningContext::default())?;

		// -- Exec
		let error = handle
			.set_context(RunningContext::default())
			.err()
			.ok_or("Should reject replacing an occupied context slot")?;

		// -- Check
		assert_eq!(error, ContextSlotError::Occupied);

		Ok(())
	}

	#[test]
	fn test_running_context_handler_call_context_reports_missing_value() -> Result<()> {
		// -- Setup & Fixtures
		let handle = RunningContextHandle::new(RunningContext::default());
		let call_context = HandlerCallContext::new(handle);

		// -- Exec
		let error = call_context
			.with::<String, _>(String::len)
			.err()
			.ok_or("Should return a missing context value error")?;

		// -- Check
		assert_eq!(
			error,
			ContextAccessError::MissingValue {
				type_name: core::any::type_name::<String>(),
			}
		);

		Ok(())
	}

	#[test]
	fn test_running_context_handle_recover_success() -> Result<()> {
		// -- Setup & Fixtures
		let mut context = RunningContext::default();
		context.insert::<u32>(42);
		let handle = RunningContextHandle::new(context);

		// -- Exec
		let recovered = handle.recover()?;
		let value = recovered.get::<u32>().ok_or("Should recover the stored u32 value")?;

		// -- Check
		assert_eq!(*value, 42);

		Ok(())
	}

	#[test]
	fn test_running_context_handle_recover_outstanding_handle() -> Result<()> {
		// -- Setup & Fixtures
		let handle = RunningContextHandle::new(RunningContext::default());
		let outstanding = handle.clone();

		// -- Exec
		let error = handle
			.recover()
			.err()
			.ok_or("Should reject recovery while another handle exists")?;

		// -- Check
		assert_eq!(error, ContextRecoveryError::OutstandingHandles);
		drop(outstanding);

		Ok(())
	}
}

// endregion: --- Tests
