use super::error::{
	EngineBuildError, EngineError, EngineResult, EngineStartError, RunningEngineContextError, RunningEngineFinishError,
};
use super::exec_handle::{AipExecHandle, ExecQueue};
use super::lua_runtime_policy::LuaRuntimePolicy;
use crate::engine::LuaEngine;
use crate::modules::DirContext;
use crate::running_context::RunningContextHandle;
use crate::{AipExecOutcome, AipExecTx, AipRegistry, HandlerCallContext, RunningContext};
use mlua::{Lua, LuaOptions, StdLib};
use std::sync::Arc;
use tokio::sync::Mutex;

pub type NativeFunctionInstaller = Arc<dyn Fn(&Lua) -> mlua::Result<()> + Send + Sync>;

#[derive(Clone)]
pub struct NativeFunctionSet {
	installers: Arc<[NativeFunctionInstaller]>,
}

#[derive(Clone)]
pub struct ScriptEngine {
	inner: Arc<ScriptEngineInner>,
}

struct ScriptEngineInner {
	registry: AipRegistry,
	lua_policy: LuaRuntimePolicy,
	native_functions: NativeFunctionSet,
}

#[derive(Default)]
pub struct ScriptEngineBuilder {
	registry: Option<AipRegistry>,
	lua_policy: LuaRuntimePolicy,
	native_functions: NativeFunctionSet,
}

pub struct RunningEngine {
	session: Arc<Mutex<Option<RunningSession>>>,
	queue: ExecQueue,
}

pub(in crate::engine) struct RunningSession {
	pub(in crate::engine) engine: LuaEngine,
	context: RunningContextHandle,
}

impl NativeFunctionSet {
	pub fn new(installers: impl Into<Arc<[NativeFunctionInstaller]>>) -> Self {
		Self {
			installers: installers.into(),
		}
	}

	pub fn append_installer(mut self, installer: NativeFunctionInstaller) -> Self {
		let mut installers = self.installers.iter().cloned().collect::<Vec<_>>();
		installers.push(installer);
		self.installers = installers.into();
		self
	}

	pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
		for installer in self.installers.iter() {
			installer(lua)?;
		}
		Ok(())
	}
}

impl Default for NativeFunctionSet {
	fn default() -> Self {
		Self {
			installers: Arc::from([]),
		}
	}
}

impl ScriptEngine {
	pub fn builder() -> ScriptEngineBuilder {
		ScriptEngineBuilder::default()
	}

	pub fn generate_doc(&self) -> EngineResult<String> {
		let lua = create_restricted_lua(&self.inner.lua_policy)?;
		let mut engine = LuaEngine {
			lua,
			registered_fns: Vec::new(),
		};
		engine.init_native_fns().map_err(|e| EngineError::Custom(e.to_string()))?;
		engine
			.register(self.inner.registry.clone())
			.map_err(|e| EngineError::Custom(e.to_string()))?;
		engine.generate_doc().map_err(|e| EngineError::Custom(e.to_string()))
	}

	pub fn start(&self) -> EngineResult<RunningEngine> {
		Ok(RunningEngine {
			session: Arc::new(Mutex::new(Some(self.start_session()?))),
			queue: ExecQueue::default(),
		})
	}

	/// Submits an isolated script execution to the current Tokio runtime.
	///
	/// The handle is returned before setup or script execution finishes. If no Tokio runtime
	/// is active, the handle reports [`super::AipExecError::RuntimeUnavailable`] on completion.
	pub fn exec(&self, script: impl Into<String>, context: RunningContext) -> AipExecHandle {
		let engine = self.clone();
		let script = script.into();
		AipExecHandle::spawn(
			context,
			async move |context| engine.start_session()?.exec(&script, context).await,
			None,
		)
	}

	pub(in crate::engine) fn start_session(&self) -> EngineResult<RunningSession> {
		let context_handle = RunningContextHandle::new_empty();
		let call_context = HandlerCallContext::new(context_handle.clone()).with_script_engine(self.clone());

		match self.create_running_session(call_context, context_handle) {
			Ok(engine) => Ok(engine),
			Err(setup_source) => Err(EngineStartError::Setup {
				source: Box::new(crate::Error::Engine(setup_source)),
			}
			.into()),
		}
	}

	fn create_running_session(
		&self,
		call_context: HandlerCallContext,
		context: RunningContextHandle,
	) -> EngineResult<RunningSession> {
		let engine = self.create_lua_engine(call_context)?;
		Ok(RunningSession { engine, context })
	}

	pub(crate) async fn exec_batch_item(
		&self,
		call_context: HandlerCallContext,
		script: &str,
		params: serde_json::Value,
	) -> crate::Result<serde_json::Value> {
		let engine = self.create_lua_engine(call_context).map_err(crate::Error::Engine)?;
		engine.exec_main(script, params).await
	}

	fn create_lua_engine(&self, call_context: HandlerCallContext) -> EngineResult<LuaEngine> {
		let lua = create_restricted_lua(&self.inner.lua_policy)?;
		let mut engine = LuaEngine {
			lua,
			registered_fns: Vec::new(),
		};
		engine.init_native_fns().map_err(|e| EngineError::Custom(e.to_string()))?;
		engine
			.register_with_context(self.inner.registry.clone(), call_context)
			.map_err(|e| EngineError::Custom(e.to_string()))?;
		self.inner.native_functions.install(engine.lua())?;

		Ok(engine)
	}
}

impl ScriptEngineBuilder {
	pub fn with_registry(mut self, registry: AipRegistry) -> Self {
		self.registry = Some(registry);
		self
	}

	pub fn with_lua_policy(mut self, policy: LuaRuntimePolicy) -> Self {
		self.lua_policy = policy;
		self
	}

	pub fn with_native_functions(mut self, native_functions: NativeFunctionSet) -> Self {
		self.native_functions = native_functions;
		self
	}
	pub fn build(self) -> EngineResult<ScriptEngine> {
		validate_runtime_policy(&self.lua_policy)?;
		let registry = self.registry.ok_or(EngineBuildError::MissingRegistry)?;

		Ok(ScriptEngine {
			inner: Arc::new(ScriptEngineInner {
				registry,
				lua_policy: self.lua_policy,
				native_functions: self.native_functions,
			}),
		})
	}
}

/// Task submission.
impl RunningEngine {
	/// Submits a script to this session on the current Tokio runtime.
	///
	/// Submissions execute in call order and share Lua state. Dropping a completion
	/// handle does not cancel the script. If a worker is aborted or panics while
	/// executing in this session, subsequent submissions fail instead of reusing its Lua state.
	/// If no Tokio runtime is active, the returned handle reports a runtime error.
	pub fn exec(&mut self, script: impl Into<String>, context: RunningContext) -> AipExecHandle {
		let session = Arc::clone(&self.session);
		let script = script.into();
		AipExecHandle::spawn(
			context,
			async move |context| {
				// The worker owns the VM while executing. Only a successful context handoff returns it to the queue.
				let mut running = session.lock().await.take().ok_or("Lua session is no longer available")?;
				let outcome = running.exec(&script, context).await?;
				*session.lock().await = Some(running);
				Ok(outcome)
			},
			Some(&mut self.queue),
		)
	}
}

/// Session execution.
impl RunningSession {
	async fn exec(&mut self, script: &str, mut context: RunningContext) -> EngineResult<AipExecOutcome> {
		// Until lifecycle emission is wired in, release the exec sender without exposing it to handlers.
		// The exec owner now extracts the sender before handing over the context.
		debug_assert!(context.get::<AipExecTx>().is_none());
		if context.get::<DirContext>().is_none() {
			context.insert(DirContext::default());
		}

		self.context.set_context(context).map_err(RunningEngineContextError::from)?;

		let result = self.engine.exec(script).await;

		let context = match self.context.take_context().map_err(RunningEngineContextError::from) {
			Ok(context) => context,
			Err(source) => {
				return Err(RunningEngineFinishError {
					result: result.map_err(|e| EngineError::Custom(e.to_string())),
					source,
				}
				.into());
			}
		};

		Ok(AipExecOutcome::new(result, context))
	}
}

// region:    --- Support
fn validate_runtime_policy(policy: &LuaRuntimePolicy) -> EngineResult<()> {
	if !policy.std_lib_policy().base {
		return Err(EngineBuildError::BaseLibraryRequired.into());
	}
	if policy.limits().max_instructions.is_some() {
		return Err(EngineBuildError::InstructionLimitUnsupported.into());
	}
	if policy.limits().wall_clock_timeout.is_some() {
		return Err(EngineBuildError::WallClockTimeoutUnsupported.into());
	}
	Ok(())
}

fn create_restricted_lua(policy: &LuaRuntimePolicy) -> mlua::Result<Lua> {
	let std_lib_policy = &policy.std_lib_policy();
	let mut std_libs = StdLib::NONE;

	if std_lib_policy.coroutine {
		std_libs |= StdLib::COROUTINE;
	}
	if std_lib_policy.math {
		std_libs |= StdLib::MATH;
	}
	if std_lib_policy.string {
		std_libs |= StdLib::STRING;
	}
	if std_lib_policy.table {
		std_libs |= StdLib::TABLE;
	}
	if std_lib_policy.utf8 {
		std_libs |= StdLib::UTF8;
	}
	if std_lib_policy.package {
		std_libs |= StdLib::PACKAGE;
	}
	if std_lib_policy.io {
		std_libs |= StdLib::IO;
	}
	if std_lib_policy.os {
		std_libs |= StdLib::OS;
	}
	if std_lib_policy.debug {
		std_libs |= StdLib::DEBUG;
	}

	let lua = Lua::new_with(std_libs, LuaOptions::default())?;
	if let Some(max_memory_bytes) = policy.limits().max_memory_bytes {
		lua.set_memory_limit(max_memory_bytes)?;
	}

	Ok(lua)
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
#[path = "script_engine_impl_tests.rs"]
mod tests;

// endregion: --- Tests
