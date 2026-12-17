use crate::modules::aip_run_batch;
use crate::registry::{HandlerError, HandlerResult};
use crate::{AipIntoLua, AipModule, AipOutput, AipParams, AipPinSet, AipRegistryBuilder, HandlerCallContext};
use aiprog_macros::{aip_handler, register_handler};
use mlua::{Lua, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default)]
pub struct RunModule;

impl AipModule for RunModule {
	fn register(mut builder: AipRegistryBuilder) -> crate::Result<AipRegistryBuilder> {
		register_handler!(builder, "aip.run.pin", aip_run_pin_handler)?;
		aip_run_batch::register(&mut builder)?;
		Ok(builder)
	}
}

/// Parameters for setting a named pin on the current run.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde_with::skip_serializing_none]
pub struct AipRunPinParams {
	/// Non-blank pin name, unique within the run.
	pub name: String,

	/// Display label. Omit to keep the existing label.
	pub label: Option<String>,

	/// Finite sort order. Omit to keep the existing order.
	pub ord: Option<f64>,

	/// Pin kind, such as `txt`, `md`, or `json`. Omit to keep the existing kind.
	pub kind: Option<String>,

	/// Omit or pass Lua nil to keep the existing content.
	/// `txt` and `md` require a string. Other explicit kinds use JSON encoding.
	/// If kind is omitted, strings are kept raw and other values are JSON encoded.
	#[serde(default, deserialize_with = "deserialize_pin_content")]
	pub content: Option<serde_json::Value>,
}

#[derive(Debug, Clone, JsonSchema)]
pub struct AipRunPinOutput;

crate::impl_lua_serde_traits!(AipRunPinParams);

impl AipParams for AipRunPinParams {}

impl AipOutput for AipRunPinOutput {}

impl AipIntoLua for AipRunPinOutput {
	fn into_lua(self, _lua: &Lua) -> crate::Result<Value> {
		Ok(Value::Nil)
	}
}

/// Sets a named pin on the current run and returns nil.
///
/// Only supplied fields overwrite existing values. Without an event receiver,
/// the call still validates its parameters but produces no visible output.
#[aip_handler]
async fn aip_run_pin_handler(call: HandlerCallContext, params: AipRunPinParams) -> HandlerResult<AipRunPinOutput> {
	if params.name.trim().is_empty() {
		return Err(HandlerError::custom("Pin name must not be blank"));
	}
	if params.ord.is_some_and(|ord| !ord.is_finite()) {
		return Err(HandlerError::custom("Pin order must be finite"));
	}

	let content = match (params.kind.as_deref(), params.content) {
		(_, None) => None,
		(None | Some("txt" | "md"), Some(serde_json::Value::String(text))) => Some(text.into()),
		(Some("txt" | "md"), Some(_)) => {
			return Err(HandlerError::custom(
				"Pin content must be a string for kind 'txt' or 'md'",
			));
		}
		(_, Some(value)) => Some(serde_json::to_string(&value).map_err(HandlerError::custom_from_err)?.into()),
	};

	if let Some(scope) = call.run_scope()? {
		scope
			.set_pin(AipPinSet {
				id: Uuid::now_v7(),
				run_id: scope.id(),
				name: params.name,
				label: params.label,
				ord: params.ord,
				kind: params.kind,
				content,
			})
			.await;
	}

	Ok(AipRunPinOutput)
}

// region:    --- Support

fn deserialize_pin_content<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	serde_json::Value::deserialize(deserializer).map(Some)
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
#[path = "aip_run_tests.rs"]
mod tests;

// endregion: --- Tests
