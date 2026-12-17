use crate::modules::DirContext;
use crate::registry::{HandlerError, HandlerResult};
use crate::{AipFromLua, AipIntoLua, AipOutput, AipParams, AipRegistryBuilder, AipRunStatus, HandlerCallContext};
use crate::{LuaExt as _, LuaJsonExt as _};
use aiprog_macros::{aip_handler, register_handler};
use mlua::{Lua, Value};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value as JsonValue;
use simple_fs::read_to_string;
use std::sync::Arc;
use uuid::Uuid;

/// Batch script, item parameters, and stopping policy.
#[derive(Debug, JsonSchema)]
struct AipRunExecBatchParams {
	/// Inline Lua source defining a global `main(params)`. Supply exactly one script source.
	script: Option<String>,

	/// Lua script path resolved by the current directory read policy.
	script_path: Option<String>,

	/// Dense sequence of JSON-compatible Lua tables, one for each call to `main`.
	items: Vec<JsonValue>,

	/// Defaults to `stop`, or to `continue` when `max_errors` is supplied.
	on_error: Option<BatchErrorPolicy>,

	/// Positive failure limit for `continue`. Explicit `stop` takes precedence.
	max_errors: Option<usize>,
}

#[derive(Debug, Clone, Copy, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum BatchErrorPolicy {
	Stop,
	Continue,
}

/// Summary of a sequential batch. Items are in input order.
#[derive(Debug, Serialize, JsonSchema)]
struct AipRunExecBatchOutput {
	run_id: UuidString,
	total: usize,
	succeeded: usize,
	failed: usize,
	pending: usize,
	items: Vec<BatchItemResult>,
}

type UuidString = String;

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize, JsonSchema)]
struct BatchItemResult {
	run_id: UuidString,

	/// Present on success, including JSON null for a Lua nil return.
	output: Option<JsonValue>,

	/// Present on failure. An item with neither output nor error is still pending.
	error: Option<String>,
}

pub(super) fn register(builder: &mut AipRegistryBuilder) -> crate::Result<()> {
	register_handler!(builder, "aip.run.exec_batch", aip_run_exec_batch_handler)?;
	Ok(())
}

/// Conversion from named Lua parameters.
impl AipFromLua for AipRunExecBatchParams {
	fn from_lua(_lua: &Lua, value: Value) -> crate::Result<Self> {
		let table = value.as_table().ok_or("Batch params must be a table")?;
		let script = table.x_try_get_utf8_string("script")?;
		let script_path = table.x_try_get_utf8_string("script_path")?;
		if script.is_some() == script_path.is_some() {
			return Err("Supply exactly one of 'script' or 'script_path'".into());
		}
		let on_error = match table.x_try_get_utf8_string("on_error")?.as_deref() {
			None => None,
			Some("stop") => Some(BatchErrorPolicy::Stop),
			Some("continue") => Some(BatchErrorPolicy::Continue),
			Some(_) => return Err("'on_error' must be 'stop' or 'continue'".into()),
		};
		let max_errors = table
			.x_try_get_u64("max_errors")?
			.map(|limit| {
				usize::try_from(limit)
					.ok()
					.filter(|&limit| limit > 0)
					.ok_or("'max_errors' must be a positive integer within range")
			})
			.transpose()?;

		let items = table.raw_get::<Value>("items")?;
		let items = items.as_table().ok_or("'items' must be a dense list of tables")?;

		Ok(Self {
			script,
			script_path,
			items: parse_items(items)?,
			on_error,
			max_errors,
		})
	}
}

impl AipParams for AipRunExecBatchParams {}

/// Conversion to the Lua summary table.
impl AipIntoLua for AipRunExecBatchOutput {
	fn into_lua(self, lua: &Lua) -> crate::Result<Value> {
		let value = serde_json::to_value(self).map_err(|error| crate::Error::custom(error.to_string()))?;
		Value::x_from_json_value(lua, value)
	}
}

impl AipOutput for AipRunExecBatchOutput {}

/// Runs each item in a fresh Lua session by calling the script's global `main(params)`.
///
/// A failed item is recorded in the summary rather than raised to the caller.
/// Any failed item makes the batch run fail, even if the caller receives its summary.
#[aip_handler]
async fn aip_run_exec_batch_handler(
	call: HandlerCallContext,
	params: AipRunExecBatchParams,
) -> HandlerResult<AipRunExecBatchOutput> {
	let engine = call
		.script_engine()
		.ok_or_else(|| HandlerError::custom("Batch execution requires a script engine"))?;
	let parent = call
		.run_scope()?
		.ok_or_else(|| HandlerError::custom("Batch execution requires an active run"))?;
	let script = load_script(&call, params.script, params.script_path)?;
	let error_limit = match (params.on_error, params.max_errors) {
		(Some(BatchErrorPolicy::Stop) | None, None) | (Some(BatchErrorPolicy::Stop), Some(_)) => Some(1),
		(_, limit) => limit,
	};

	let batch = parent.start_run("batch").await.ok_or_else(run_closed_error)?;
	let batch_scope = batch.scope();
	let items = params.items.into_iter().map(Arc::new).collect::<Vec<_>>();
	let pending_runs = batch_scope
		.create_pending_runs(items.iter().cloned())
		.await
		.ok_or_else(run_closed_error)?;
	let mut summary = AipRunExecBatchOutput {
		run_id: batch_scope.id().to_string(),
		total: items.len(),
		succeeded: 0,
		failed: 0,
		pending: items.len(),
		items: pending_runs.iter().map(|run| pending_item(run.id())).collect(),
	};

	for ((pending, params), result) in pending_runs.into_iter().zip(items).zip(&mut summary.items) {
		let child = batch_scope.start_pending_run(pending).await.ok_or_else(run_closed_error)?;
		let child_context = call.for_run(child.scope());
		let outcome = match engine.exec_batch_item(child_context, &script, (*params).clone()).await {
			Ok(output) => {
				summary.succeeded += 1;
				result.output = Some(output.clone());
				Ok(output)
			}
			Err(error) => {
				summary.failed += 1;
				let message = error.to_string();
				let event_error = Arc::from(message.as_str());
				result.error = Some(message);
				Err(event_error)
			}
		};
		child.finish(outcome).await.ok_or_else(run_closed_error)?;
		summary.pending -= 1;

		if error_limit.is_some_and(|limit| summary.failed >= limit) {
			break;
		}
	}

	let (status, error) = if summary.failed == 0 {
		(AipRunStatus::Success, None)
	} else {
		let failed = summary.failed;
		(
			AipRunStatus::Failed,
			Some(Arc::from(format!("{failed} batch item(s) failed"))),
		)
	};
	let output = serde_json::to_value(&summary).map_err(HandlerError::custom_from_err)?;
	batch
		.finish_with(status, Some(Arc::new(output)), error)
		.await
		.ok_or_else(run_closed_error)?;

	Ok(summary)
}

// region:    --- Support

fn parse_items(items: &mlua::Table) -> crate::Result<Vec<JsonValue>> {
	let len = items.raw_len();
	for pair in items.pairs::<Value, Value>() {
		let (key, _) = pair?;
		if !matches!(key, Value::Integer(index) if usize::try_from(index).is_ok_and(|i| (1..=len).contains(&i))) {
			return Err("'items' must be a dense list of tables".into());
		}
	}

	(1..=len)
		.map(|index| {
			let item = items.raw_get::<Value>(index)?;
			if !matches!(item, Value::Table(_)) {
				return Err(format!("'items[{index}]' must be a table").into());
			}
			item.x_to_json_value()
				.map_err(|error| crate::Error::cc(format!("Invalid 'items[{index}]'"), error))?
				.ok_or_else(|| format!("'items[{index}]' must not be nil").into())
		})
		.collect()
}

fn load_script(
	call: &HandlerCallContext,
	script: Option<String>,
	script_path: Option<String>,
) -> HandlerResult<String> {
	match (script, script_path) {
		(Some(script), None) => Ok(script),
		(None, Some(path)) => {
			let resolved = call
				.with::<DirContext, _>(|dir| dir.resolve_read(&path, None))?
				.map_err(|error| HandlerError::custom(format!("[PATH_POLICY_DENIED] {error}")))?;
			read_to_string(resolved.path()).map_err(|error| {
				HandlerError::custom(format!("[READ_FAILED] Failed to read batch script '{path}': {error}"))
			})
		}
		_ => Err(HandlerError::custom("Supply exactly one of 'script' or 'script_path'")),
	}
}

fn pending_item(id: Uuid) -> BatchItemResult {
	BatchItemResult {
		run_id: id.to_string(),
		output: None,
		error: None,
	}
}

fn run_closed_error() -> HandlerError {
	HandlerError::custom("Batch run closed before its work completed")
}

// endregion: --- Support
