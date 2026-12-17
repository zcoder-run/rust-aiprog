use super::fetch_types::{
	AipGrabFetchOptions, AipGrabFetchOutput, params_table, project_fetch_result, required_string,
};
use super::grab_run::{FetchReporter, report_fetch};
use crate::modules::{DirContext, DirPolicyError};
use crate::registry::{HandlerError, HandlerResult};
use crate::{AipFromLua, AipParams, HandlerCallContext, LuaExt};
use aiprog_macros::aip_handler;
use mlua::{Lua, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Parameters for `aip.grab.fetch_local`.
#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AipGrabFetchLocalParams {
	/// Source file or directory, resolved under the read policy.
	pub path: String,
	/// Destination directory, resolved under the write policy.
	pub dest_dir: String,
	/// Optional base directory for relative source and destination paths.
	pub base_dir: Option<String>,
	#[serde(flatten)]
	pub options: AipGrabFetchOptions,
}

impl AipFromLua for AipGrabFetchLocalParams {
	fn from_lua(_lua: &Lua, value: Value) -> crate::Result<Self> {
		let table = params_table(&value)?;
		Ok(Self {
			path: required_string(table, "path")?,
			dest_dir: required_string(table, "dest_dir")?,
			base_dir: table.x_try_get_utf8_string("base_dir")?,
			options: AipGrabFetchOptions::parse(table)?,
		})
	}
}

impl AipParams for AipGrabFetchLocalParams {}

/// Synchronizes a local file or directory into the destination directory.
#[aip_handler]
pub(crate) async fn aip_grab_fetch_local_handler(
	call_ctx: HandlerCallContext,
	params: AipGrabFetchLocalParams,
) -> HandlerResult<AipGrabFetchOutput> {
	report_fetch(&call_ctx, |reporter| fetch_local(&call_ctx, params, reporter)).await
}

// region:    --- Support

async fn fetch_local(
	call_ctx: &HandlerCallContext,
	params: AipGrabFetchLocalParams,
	reporter: Option<FetchReporter>,
) -> HandlerResult<AipGrabFetchOutput> {
	let (source, dest_dir, source_is_symlink) = call_ctx
		.with::<DirContext, _>(|dir| {
			let requested_source = Path::new(&params.path);
			let source_candidate = if requested_source.is_absolute() {
				requested_source.to_path_buf()
			} else {
				dir.read_policy()
					.resolve_base(dir.base_dir(), params.base_dir.as_deref())?
					.join(requested_source)
			};
			let source_is_symlink = match std::fs::symlink_metadata(&source_candidate) {
				Ok(metadata) => metadata.file_type().is_symlink(),
				Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
				Err(error) => {
					return Err(DirPolicyError::InvalidPath(format!(
						"{}: {error}",
						source_candidate.display()
					)));
				}
			};
			let source = dir.resolve_read(&params.path, params.base_dir.as_deref())?;
			let dest_dir = dir.resolve_write(&params.dest_dir, params.base_dir.as_deref())?;
			Ok::<_, DirPolicyError>((source.path().clone(), dest_dir.path().clone(), source_is_symlink))
		})?
		.map_err(|error| HandlerError::custom(format!("[PATH_POLICY_DENIED] {error}")))?;

	if let Some(reporter) = &reporter {
		reporter.set_destination(dest_dir.as_str().to_owned()).await;
	}

	if source_is_symlink {
		return Err(HandlerError::custom(
			"[GRAB_FETCH_FAILED] Explicit symbolic-link sources are not supported",
		));
	}

	let fetch_params =
		grabr::FetchLocalParams::new(source, dest_dir.clone()).with_options(params.options.into_grabr_options());
	let result = match reporter {
		Some(reporter) => reporter.fetch_with_events(|tx| grabr::fetch_local(fetch_params, tx)).await,
		None => grabr::fetch_local(fetch_params, None).await,
	}
	.map_err(|_| HandlerError::custom("[GRAB_FETCH_FAILED] Local fetch failed"))?;

	Ok(project_fetch_result(result, dest_dir))
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
#[path = "fetch_local_tests.rs"]
mod tests;

// endregion: --- Tests
