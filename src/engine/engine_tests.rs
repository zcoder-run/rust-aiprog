use crate::engine::LuaEngine;
use crate::impl_lua_serde_traits;
use crate::registry::{HandlerError, HandlerResult};
use crate::{AipIntoLua, AipRegistry, AipRegistryBuilder, RunningContext, ScriptEngine};
use mlua::Value;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
struct TestParams {
	data: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
struct TestResponse {
	data: String,
}

#[derive(Debug, Clone, JsonSchema)]
struct AsyncLuaOnlyResponse {
	data: String,
}

impl_lua_serde_traits!(TestParams);
impl_lua_serde_traits!(TestResponse);

impl crate::AipParams for TestParams {}
impl crate::AipOutput for TestResponse {}
impl crate::AipOutput for AsyncLuaOnlyResponse {}

impl AipIntoLua for AsyncLuaOnlyResponse {
	fn into_lua(self, lua: &mlua::Lua) -> crate::Result<Value> {
		let table = lua.create_table()?;
		table.set("data", self.data)?;
		Ok(Value::Table(table))
	}
}

fn test_sync_handler(_call: crate::HandlerCallContext, params: TestParams) -> HandlerResult<TestResponse> {
	Ok(TestResponse { data: params.data })
}

async fn test_async_handler(_call: crate::HandlerCallContext, params: TestParams) -> HandlerResult<TestResponse> {
	Ok(TestResponse { data: params.data })
}

async fn test_async_lua_only_handler(
	_call: crate::HandlerCallContext,
	params: TestParams,
) -> HandlerResult<AsyncLuaOnlyResponse> {
	Ok(AsyncLuaOnlyResponse { data: params.data })
}

fn test_error_handler(_call: crate::HandlerCallContext, _params: TestParams) -> HandlerResult<TestResponse> {
	Err(HandlerError::custom("[TEST_ERROR] forced test error"))
}

// region:    --- Nested table creation

#[tokio::test]
async fn test_lua_engine_nested_table_creation() -> Result<()> {
	// -- Setup & Fixtures
	let registry = AipRegistryBuilder::default()
		.register_sync("aip.test.my_func", test_sync_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec("return aip.test.my_func({data='hello'})", RunningContext::default())
		.await?;

	// -- Check
	let value = outcome.result?;
	assert_eq!(value.get("data").and_then(serde_json::Value::as_str), Some("hello"));

	Ok(())
}

// endregion: --- Nested table creation

// region:    --- Existing compatible intermediate table

#[test]
fn test_lua_engine_existing_compatible_table() -> Result<()> {
	// -- Setup & Fixtures
	let lua = mlua::Lua::new();
	let aip = lua.create_table()?;
	let existing = lua.create_table()?;
	aip.set("existing", existing)?;
	lua.globals().set("aip", aip)?;

	let mut engine = LuaEngine {
		lua,
		registered_fns: Vec::new(),
	};

	let registry = AipRegistryBuilder::default()
		.register_sync("aip.existing.my_func", test_sync_handler)?
		.build();

	// -- Exec
	engine.register(registry)?;

	// -- Check
	let lua = engine.lua();
	let value: Value = lua.load("return aip.existing.my_func({data='world'})").eval()?;
	let table = value.as_table().ok_or("Expected table")?;
	assert_eq!(table.get::<String>("data")?, "world");

	Ok(())
}

// endregion: --- Existing compatible intermediate table

// region:    --- Intermediate non-table conflict

#[test]
fn test_lua_engine_intermediate_non_table_conflict() -> Result<()> {
	// -- Setup & Fixtures
	let lua = mlua::Lua::new();
	lua.globals().set("aip", lua.create_table()?)?;
	let aip_table: mlua::Table = lua.globals().get("aip")?;
	aip_table.set("existing", 42)?;

	let mut engine = LuaEngine {
		lua,
		registered_fns: Vec::new(),
	};

	let registry = AipRegistryBuilder::default()
		.register_sync("aip.existing.my_func", test_sync_handler)?
		.build();

	// -- Exec
	let result = engine.register(registry);

	// -- Check
	assert!(result.is_err());
	let err_str = result.as_ref().unwrap_err().to_string();
	assert!(err_str.contains("not a table"));

	Ok(())
}

// endregion: --- Intermediate non-table conflict

// region:    --- Leaf conflict

#[test]
fn test_lua_engine_leaf_conflict() -> Result<()> {
	// -- Setup & Fixtures
	let lua = mlua::Lua::new();
	let aip = lua.create_table()?;
	let conflict = lua.create_table()?;
	conflict.set(
		"my_func",
		lua.create_function(|_, _: mlua::Value| Ok(mlua::Value::Nil))?,
	)?;
	aip.set("conflict", conflict)?;
	lua.globals().set("aip", aip)?;

	let mut engine = LuaEngine {
		lua,
		registered_fns: Vec::new(),
	};

	let registry = AipRegistryBuilder::default()
		.register_sync("aip.conflict.my_func", test_sync_handler)?
		.build();

	// -- Exec
	let result = engine.register(registry);

	// -- Check
	assert!(result.is_err());
	let err_str = result.as_ref().unwrap_err().to_string();
	assert!(err_str.contains("already exists"));

	Ok(())
}

// endregion: --- Leaf conflict

// region:    --- Sync invocation

#[tokio::test]
async fn test_lua_engine_sync_invocation() -> Result<()> {
	// -- Setup & Fixtures
	let registry = AipRegistryBuilder::default()
		.register_sync("aip.test.echo", test_sync_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec("return aip.test.echo({data='sync test'})", RunningContext::default())
		.await?;

	// -- Check
	let value = outcome.result?;
	assert_eq!(value.get("data").and_then(serde_json::Value::as_str), Some("sync test"));

	Ok(())
}

// endregion: --- Sync invocation

// region:    --- Sync handler error conversion

#[tokio::test]
async fn test_lua_engine_sync_error_conversion() -> Result<()> {
	// -- Setup & Fixtures
	let registry = AipRegistryBuilder::default()
		.register_sync("aip.test.fail", test_error_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec("return aip.test.fail({data='boom'})", RunningContext::default())
		.await?;

	// -- Check
	assert!(outcome.result.is_err());
	let err_msg = outcome.result.unwrap_err().to_string();
	assert!(err_msg.contains("TEST_ERROR"));
	assert!(err_msg.contains("forced test error"));

	Ok(())
}

// endregion: --- Sync handler error conversion

// region:    --- Async invocation

#[tokio::test]
async fn test_lua_engine_async_invocation() -> Result<()> {
	// -- Setup & Fixtures
	let registry = AipRegistryBuilder::default()
		.register_async("aip.test.echo_async", test_async_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec(
			"return aip.test.echo_async({data='async test'})",
			RunningContext::default(),
		)
		.await?;

	// -- Check
	let value = outcome.result?;
	assert_eq!(
		value.get("data").and_then(serde_json::Value::as_str),
		Some("async test")
	);

	Ok(())
}

// endregion: --- Async invocation

// region:    --- Async handler error conversion

#[tokio::test]
async fn test_lua_engine_async_error_conversion() -> Result<()> {
	// -- Setup & Fixtures
	async fn async_error_handler(_: crate::HandlerCallContext, _: TestParams) -> HandlerResult<TestResponse> {
		Err(HandlerError::custom("[ASYNC_ERROR] forced async error"))
	}

	let registry = AipRegistryBuilder::default()
		.register_async("aip.test.fail_async", async_error_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec("return aip.test.fail_async({data='boom'})", RunningContext::default())
		.await?;

	// -- Check
	assert!(outcome.result.is_err());
	let err_msg = outcome.result.unwrap_err().to_string();
	assert!(err_msg.contains("ASYNC_ERROR"));
	assert!(err_msg.contains("forced async error"));

	Ok(())
}

// endregion: --- Async handler error conversion

// region:    --- generate_doc test

#[test]
fn test_generate_doc_content() -> Result<()> {
	let registry = AipRegistryBuilder::default()
		.register_sync("aip.test.echo", test_sync_handler)?
		.register_async("aip.test.echo_async", test_async_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	let doc = engine.generate_doc()?;

	// Check for expected sections
	assert!(doc.contains("## aip.test.*"));
	assert!(doc.contains("echo(params: AipTestEchoParams): AipTestEchoOutput"));
	assert!(doc.contains("echo_async(params: AipTestEchoParams): AipTestEchoOutput"));
	// // Verify TypeScript block and types are present
	assert!(doc.contains("```ts"));
	assert!(doc.contains("### aip.test.* Types"));
	assert!(doc.contains("type AipTestEchoParams ="));

	Ok(())
}

// endregion: --- generate_doc test

// region:    --- Rich error paths

#[tokio::test]
async fn test_lua_engine_exec_invalid_params_rich_message() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::modules::init_registry()?;
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let script = r#"
local res = aip.web.get({ url = 42 })
return res
"#;

	// -- Exec
	let outcome = engine.exec(script, RunningContext::default()).await?;

	// -- Check
	assert!(outcome.result.is_err());
	let err = outcome.result.unwrap_err();
	let crate::Error::LuaScript(details) = err else {
		return Err("Expected Error::LuaScript".into());
	};
	let msg = details.message();
	assert!(
		msg.contains("aip.web.get"),
		"message should contain handler path: {msg}"
	);
	assert!(msg.contains("'url'"), "message should contain field name: {msg}");
	assert!(msg.contains("string"), "message should contain expected type: {msg}");
	assert!(msg.contains("integer"), "message should contain actual type: {msg}");
	assert!(msg.contains("42"), "message should contain value preview: {msg}");

	Ok(())
}

#[tokio::test]
async fn test_luan_engine_context_free_file_handler_reports_missing_context() -> Result<()> {
	// -- Setup & Fixtures
	let lua = mlua::Lua::new();
	let mut engine = LuaEngine {
		lua,
		registered_fns: Vec::new(),
	};
	let registry = crate::modules::init_registry()?;
	engine.register(registry)?;

	// -- Exec
	let result = engine.exec("return aip.file.exists({ path = 'missing.txt' })").await;

	// -- Check
	let error = result.err().ok_or("Should reject a context-dependent file handler")?;
	let crate::Error::LuaScript(details) = error else {
		return Err("Expected Error::LuaScript".into());
	};
	assert!(details.message().contains("Running context does not contain a value of type"));
	assert!(details.message().contains("DirContext"));

	Ok(())
}

#[tokio::test]
async fn test_lua_engine_exec_lua_script_error_details() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let script = "local a = 1\nlocal b = 2\nerror('boom')\nreturn a + b";

	// -- Exec
	let outcome = engine.exec(script, RunningContext::default()).await?;

	// -- Check
	assert!(outcome.result.is_err());
	let err = outcome.result.unwrap_err();
	let crate::Error::LuaScript(details) = err else {
		return Err("Expected Error::LuaScript".into());
	};
	assert_eq!(details.line_number(), Some(3));
	let surround = details.surround_code().ok_or("Expected surround_code")?;
	assert!(surround.contains("error('boom')"));
	assert!(surround.contains("> 3 |"));
	assert!(details.message().contains("boom"));
	assert!(!details.message().contains("stack traceback:"));

	Ok(())
}

// endregion: --- Rich error paths

// region:    --- Async Lua-only output

#[tokio::test]
async fn test_lua_engine_async_lua_only_output() -> Result<()> {
	// -- Setup & Fixtures
	let registry = AipRegistryBuilder::default()
		.register_async("aip.test.lua_only", test_async_lua_only_handler)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec(
			"return aip.test.lua_only({data='lua native'})",
			RunningContext::default(),
		)
		.await?;

	// -- Check
	let value = outcome.result?;
	assert_eq!(
		value.get("data").and_then(serde_json::Value::as_str),
		Some("lua native")
	);

	Ok(())
}

// endregion: --- Async Lua-only output

// region:    --- Standard libraries

#[tokio::test]
async fn test_lua_engine_stdlib_configuration() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let running = engine.start_session()?;
	let lua = running.engine.lua();

	// -- Check enabled libraries
	assert!(lua.globals().get::<mlua::Table>("string").is_ok());
	assert!(lua.globals().get::<mlua::Table>("math").is_ok());
	assert!(lua.globals().get::<mlua::Table>("table").is_ok());
	assert!(lua.globals().get::<mlua::Table>("utf8").is_ok());

	// -- Check disabled libraries
	assert_eq!(lua.globals().get::<mlua::Value>("os")?, Value::Nil);
	assert_eq!(lua.globals().get::<mlua::Value>("package")?, Value::Nil);
	assert_eq!(lua.globals().get::<mlua::Value>("debug")?, Value::Nil);
	assert_eq!(lua.globals().get::<mlua::Value>("coroutine")?, Value::Nil);
	assert_eq!(lua.globals().get::<mlua::Value>("io")?, Value::Nil);

	// -- Check standard library functions work
	let str_val: String = lua.load("return string.sub('hello world', 1, 5)").eval()?;
	assert_eq!(str_val, "hello");

	let math_val: i64 = lua.load("return math.floor(42.7)").eval()?;
	assert_eq!(math_val, 42);

	let tbl_val: String = lua.load("return table.concat({'a', 'b', 'c'}, '-')").eval()?;
	assert_eq!(tbl_val, "a-b-c");

	let utf8_val: usize = lua.load("return utf8.len('hello')").eval()?;
	assert_eq!(utf8_val, 5);

	Ok(())
}

// endregion: --- Standard libraries

#[tokio::test]
async fn test_engine_exec_root_events_match_current_run_id() -> Result<()> {
	// -- Setup & Fixtures
	use crate::{AipExecEvent, AipRunStatus, new_exec_channel};

	let registry = AipRegistryBuilder::default()
		.register_sync("aip.test.run_id", |call: crate::HandlerCallContext, _: TestParams| {
			let run_id = call
				.current_run_id()
				.map_err(|error| HandlerError::custom(error.to_string()))?
				.ok_or_else(|| HandlerError::custom("Should have a current run ID"))?;
			Ok(TestResponse { data: run_id.to_string() })
		})?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let (tx, mut rx) = new_exec_channel();
	let parent_id = uuid::Uuid::now_v7();
	let context = RunningContext::default().with_exec_tx(tx).with_parent_run_id(parent_id);

	// -- Exec
	let handle = engine.exec("return aip.test.run_id({data=''})", context);
	let run_id = handle.run_id();
	let created = rx.recv().await;
	let updated = rx.recv().await;
	let outcome = handle.wait().await?;
	let output = outcome.result?;

	// -- Check
	let Some(AipExecEvent::RunCreated(created)) = created else {
		return Err("Should create the root".into());
	};
	let Some(AipExecEvent::RunUpdated(updated)) = updated else {
		return Err("Should close the root".into());
	};
	assert_eq!(run_id.get_version_num(), 7);
	assert_eq!(created.id, run_id);
	assert_eq!(created.parent_id, Some(parent_id));
	assert_eq!(created.kind.as_deref(), Some("script"));
	assert_eq!(created.status, AipRunStatus::Running);
	assert!(created.start_us.is_some());
	assert!(created.end_us.is_none());
	assert_eq!(updated.id, run_id);
	assert_eq!(updated.parent_id, Some(parent_id));
	assert_eq!(updated.start_us, created.start_us);
	assert_eq!(updated.status, AipRunStatus::Success);
	assert!(updated.end_us.is_some());
	assert!(updated.error.is_none());
	assert_eq!(output["data"], serde_json::Value::from(run_id.to_string()));
	assert_eq!(updated.output.as_deref(), Some(&output));
	assert!(outcome.context.get::<crate::AipExecTx>().is_none());
	assert!(rx.recv().await.is_none());
	Ok(())
}

#[tokio::test]
async fn test_running_engine_exec_root_events_blocking_receiver() -> Result<()> {
	// -- Setup & Fixtures
	use crate::{AipExecEvent, AipRunStatus, new_exec_channel};

	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let mut running = engine.start()?;
	let (tx, rx) = new_exec_channel();
	let rx = rx.into_sync();

	// -- Exec
	let handle = running.exec("return 42", RunningContext::default().with_exec_tx(tx));
	let run_id = handle.run_id();
	let reader = tokio::task::spawn_blocking(move || (rx.recv(), rx.recv(), rx.recv()));
	let outcome = handle.wait().await?;
	let (created, updated, eof) = reader.await?;

	// -- Check
	let Some(AipExecEvent::RunCreated(created)) = created else {
		return Err("Should create the root".into());
	};
	let Some(AipExecEvent::RunUpdated(updated)) = updated else {
		return Err("Should close the root".into());
	};
	assert_eq!(created.id, run_id);
	assert_eq!(updated.id, run_id);
	assert_eq!(updated.status, AipRunStatus::Success);
	assert_eq!(updated.output.as_deref(), Some(&serde_json::Value::from(42)));
	assert!(eof.is_none());
	assert_eq!(outcome.result?, serde_json::Value::from(42));
	Ok(())
}

#[tokio::test]
async fn test_engine_exec_root_events_disconnected_receiver() -> Result<()> {
	// -- Setup & Fixtures
	let engine = ScriptEngine::builder().with_registry(AipRegistry::from_empty()).build()?;
	let (tx, rx) = crate::new_exec_channel();
	drop(rx);

	// -- Exec
	let outcome = engine
		.exec("return true", RunningContext::default().with_exec_tx(tx))
		.wait()
		.await?;

	// -- Check
	assert_eq!(outcome.result?, serde_json::Value::Bool(true));
	assert!(outcome.context.get::<crate::AipExecTx>().is_none());
	Ok(())
}

#[tokio::test]
async fn test_engine_exec_add_run_logs_uses_current_run() -> Result<()> {
	// -- Setup & Fixtures
	use crate::{AipExecEvent, AipRunLogEntry, new_exec_channel};

	let registry = AipRegistryBuilder::default()
		.add_module(crate::modules::RunModule)?
		.register_async(
			"aip.test.log",
			async |call: crate::HandlerCallContext, params: TestParams| -> HandlerResult<TestResponse> {
				call.add_run_logs(vec![
					AipRunLogEntry {
						msg: Some(params.data.clone()),
						..Default::default()
					},
					AipRunLogEntry {
						msg: Some("second".to_owned()),
						..Default::default()
					},
				])
				.await?;
				Ok(TestResponse { data: params.data })
			},
		)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let (tx, mut rx) = new_exec_channel();

	// -- Exec
	let handle = engine.exec(
		r#"
		aip.test.log({ data = "root" })
		return aip.run.exec_batch({
			script = [[function main(params) return aip.test.log(params) end]],
			items = {{ data = "item" }},
		})
		"#,
		RunningContext::default().with_exec_tx(tx),
	);
	let (outcome, events) = tokio::join!(handle.wait(), async {
		let mut events = Vec::new();
		while let Some(event) = rx.recv().await {
			events.push(event);
		}
		events
	});

	// -- Check
	assert_eq!(outcome?.result?["succeeded"], 1);
	let [
		AipExecEvent::RunCreated(root),
		AipExecEvent::RunLogsAdded(root_logs),
		AipExecEvent::RunCreated(_),
		AipExecEvent::RunsCreated(items),
		AipExecEvent::RunUpdated(item_started),
		AipExecEvent::RunLogsAdded(item_logs),
		AipExecEvent::RunUpdated(item_done),
		AipExecEvent::RunUpdated(_),
		AipExecEvent::RunUpdated(root_done),
	] = events.as_slice()
	else {
		return Err(format!("Unexpected events: {events:?}").into());
	};
	let item = items.first().ok_or("Should create a batch item")?;
	assert_eq!(item_started.id, item.id);
	assert_eq!(item_done.id, item.id);
	assert_eq!(root_done.id, root.id);
	for (logs, run_id, first_msg) in [(root_logs, root.id, "root"), (item_logs, item.id, "item")] {
		let [first, second] = logs.as_slice() else {
			return Err("Should emit two logs in one batch".into());
		};
		assert_eq!(first.msg.as_deref(), Some(first_msg));
		assert_eq!(second.msg.as_deref(), Some("second"));
		for log in [first, second] {
			assert_eq!(log.run_id, run_id);
			assert_eq!(log.id.get_version_num(), 7);
		}
	}
	Ok(())
}
