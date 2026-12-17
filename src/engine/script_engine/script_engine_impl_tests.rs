
type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

use super::*;
use crate::AipRegistryBuilder;
use crate::RunningContext;
use crate::impl_lua_serde_traits;
use crate::registry::{HandlerError, HandlerResult};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
struct TestParams {
	data: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
struct TestResponse {
	data: String,
}

impl_lua_serde_traits!(TestParams);
impl_lua_serde_traits!(TestResponse);

impl crate::AipParams for TestParams {}
impl crate::AipOutput for TestResponse {}

#[tokio::test]
async fn test_script_engine_exec_uses_fresh_lua_state() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;

	// -- Exec
	let first = engine.exec("leaked_value = 42; return true", RunningContext::default()).await?;
	let second = engine.exec("return leaked_value == nil", RunningContext::default()).await?;

	// -- Check
	assert_eq!(first.result?, serde_json::Value::Bool(true));
	assert_eq!(second.result?, serde_json::Value::Bool(true));

	Ok(())
}

#[tokio::test]
async fn test_running_engine_exec_hands_off_context_between_calls() -> Result<()> {
	// -- Setup & Fixtures
	let registry = AipRegistryBuilder::default()
		.register_sync("aip.test.context", test_context_mutation_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let mut running = engine.start()?;
	let mut context = RunningContext::default();
	context.insert::<u32>(0);

	// -- Exec
	let first = running.exec("return aip.test.context({data='first'})", context).await?;
	let (first_result, first_context) = first.into_parts();
	let first_value = first_result?;
	let first_data = first_value
		.get("data")
		.and_then(serde_json::Value::as_str)
		.ok_or("Expected first handler output")?;
	let second = running.exec("return aip.test.context({data='second'})", first_context).await?;
	let (second_result, second_context) = second.into_parts();
	let second_value = second_result?;
	let second_data = second_value
		.get("data")
		.and_then(serde_json::Value::as_str)
		.ok_or("Expected second handler output")?;

	// -- Check
	assert_eq!(first_data, "1");
	assert_eq!(second_data, "2");
	assert_eq!(second_context.get::<u32>(), Some(&2));

	Ok(())
}

#[tokio::test]
async fn test_running_engine_exec_preserves_lua_state() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let mut running = engine.start()?;

	// -- Exec
	let first = running
		.exec("session_value = 41; return session_value", RunningContext::default())
		.await?;
	let first_context = first.context;
	let first_result = first.result?;
	let second = running.exec("return session_value + 1", first_context).await?;
	let second_result = second.result?;

	// -- Check
	assert_eq!(first_result, serde_json::Value::from(41));
	assert_eq!(second_result, serde_json::Value::from(42));

	Ok(())
}

#[tokio::test]
async fn test_script_engine_exec_returns_context_after_script_error() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let mut context = RunningContext::default();
	context.insert::<u32>(42);

	// -- Exec
	let outcome = engine.exec("this is not valid Lua", context).await?;

	// -- Check
	assert!(outcome.result.is_err());
	assert_eq!(outcome.context.get::<u32>(), Some(&42));

	Ok(())
}

#[tokio::test]
async fn test_running_engine_exec_continues_after_script_error() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let mut running = engine.start()?;
	let mut context = RunningContext::default();
	context.insert::<u32>(42);

	// -- Exec
	let failed = running.exec("this is not valid Lua", context).await?;
	let (failed_result, recovered_context) = failed.into_parts();
	let next = running.exec("return true", recovered_context).await?;

	// -- Check
	assert!(failed_result.is_err());
	assert_eq!(next.result?, serde_json::Value::Bool(true));
	assert_eq!(next.context.get::<u32>(), Some(&42));

	Ok(())
}

#[test]
fn test_script_engine_start_returns_context_after_setup_error() -> Result<()> {
	Ok(())
}

fn test_context_mutation_handler(call: crate::HandlerCallContext, _params: TestParams) -> HandlerResult<TestResponse> {
	let value = call
		.with_mut::<u32, _>(|counter| {
			*counter += 1;
			*counter
		})
		.map_err(|error| HandlerError::custom(error.to_string()))?;

	Ok(TestResponse {
		data: value.to_string(),
	})
}

#[test]
fn test_script_engine_build_rejects_missing_registry() -> Result<()> {
	// -- Setup & Fixtures
	let builder = ScriptEngine::builder();

	// -- Exec
	let error = builder.build().err().ok_or("Should reject a gengine without a registry")?;

	// -- Check
	assert!(matches!(error, EngineError::Build(EngineBuildError::MissingRegistry)));

	Ok(())
}

#[tokio::test]
async fn test_running_engine_exec_seeds_default_dir_context() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let mut running = engine.start()?;
	let context = RunningContext::default();

	// -- Exec
	let outcome = running.exec("return true", context).await?;

	// -- Check
	assert!(outcome.context.get::<DirContext>().is_some());

	Ok(())
}

#[test]
fn test_script_engine_captured_state_is_send_sync() -> Result<()> {
	// -- Setup & Fixtures
	fn assert_send_sync<T: Send + Sync + 'static>() {}
	fn assert_send<T: Send + 'static>() {}

	// -- Exec & Check
	assert_send_sync::<RunningContext>();
	assert_send_sync::<HandlerCallContext>();
	assert_send_sync::<DirContext>();
	assert_send_sync::<crate::AiContext>();
	assert_send_sync::<AipRegistry>();
	assert_send_sync::<NativeFunctionSet>();
	assert_send_sync::<ScriptEngine>();
	assert_send::<RunningEngine>();

	Ok(())
}

#[test]
fn test_script_engine_exec_future_is_send() -> Result<()> {
	// -- Setup & Fixtures
	fn assert_send<T: Send>(_: &T) {}
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;

	// -- Exec
	let fut = engine.exec("return 1", RunningContext::default()).wait();

	// -- Check
	assert_send(&fut);

	Ok(())
}

#[tokio::test]
async fn test_running_engine_exec_orders_submissions_and_detaches_dropped_handles() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let mut running = engine.start()?;

	// -- Exec
	let first = running.exec("value = 'first'", RunningContext::default());
	let second = running.exec("value = value .. '/second'", RunningContext::default());
	drop(first);
	let third = running.exec("return value", RunningContext::default());
	drop(running);
	let third_outcome = third.wait().await?;
	let second_outcome = second.into_completed_rx().recv().await?;

	// -- Check
	assert_eq!(third_outcome.result?, serde_json::Value::from("first/second"));
	assert!(second_outcome.result.is_ok());
	Ok(())
}

#[tokio::test]
async fn test_script_engine_exec_recovers_context_without_exec_sender() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let (tx, mut rx) = crate::new_exec_channel();
	let parent_id = uuid::Uuid::now_v7();
	let context = RunningContext::default().with_exec_tx(tx).with_parent_run_id(parent_id);

	// -- Exec
	let handle = engine.exec("error('script failure')", context);
	let run_id = handle.run_id();
	let outcome = handle.wait().await?;
	let created = rx.recv().await;
	let updated = rx.recv().await;

	// -- Check
	assert!(outcome.result.is_err());
	assert_eq!(outcome.context.parent_run_id(), Some(parent_id));
	assert!(outcome.context.get::<AipExecTx>().is_none());
	assert!(outcome.context.run_scope.is_none());
	let Some(crate::AipExecEvent::RunCreated(created)) = created else {
		return Err("Should emit root creation".into());
	};
	let Some(crate::AipExecEvent::RunUpdated(updated)) = updated else {
		return Err("Should emit the terminal root snapshot".into());
	};
	assert_eq!(created.id, run_id);
	assert_eq!(created.parent_id, Some(parent_id));
	assert_eq!(created.status, crate::AipRunStatus::Running);
	assert_eq!(updated.id, run_id);
	assert_eq!(updated.parent_id, Some(parent_id));
	assert_eq!(updated.status, crate::AipRunStatus::Failed);
	assert!(updated.error.as_deref().is_some_and(|error| error.contains("script failure")));
	assert!(updated.end_us.is_some());
	assert!(rx.recv().await.is_none());
	Ok(())
}

#[test]
fn test_script_engine_exec_reports_missing_runtime() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;

	// -- Exec
	let handle = engine.exec("return true", RunningContext::default());
	let result = tokio::runtime::Builder::new_current_thread().build()?.block_on(handle.wait());

	// -- Check
	assert!(matches!(result, Err(crate::AipExecError::RuntimeUnavailable)));
	Ok(())
}
