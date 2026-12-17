use super::fetch_types::{AipGrabFetchOptions, AipGrabFetchOutput, params_table, required_string};
use super::grab_run::{FetchReporter, report_fetch};
use crate::modules::{DirContext, DirPolicyError};
use crate::registry::{HandlerError, HandlerResult};
use crate::{AipFromLua, AipParams, HandlerCallContext, LuaExt};
use aiprog_macros::aip_handler;
use mlua::{Lua, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Retrieval strategy for HTTP(S) resources and supported Git locators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum AipGrabWebStrategy {
	/// Use Git for recognized Git locators and HTTP otherwise. This can invoke the git executable.
	Auto,
	/// Treat the URL as an HTTP resource.
	Http,
	/// Require Git retrieval.
	Git,
}

impl AipGrabWebStrategy {
	fn into_grabr_strategy(self) -> grabr::WebStrategy {
		match self {
			Self::Auto => grabr::WebStrategy::Auto,
			Self::Http => grabr::WebStrategy::Http,
			Self::Git => grabr::WebStrategy::Git,
		}
	}
}

/// Parameters for `aip.grab.fetch_web`.
#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AipGrabFetchWebParams {
	/// HTTP(S) URL or supported Git locator. This does not constrain redirects or Git transport.
	pub url: String,
	/// Destination directory, resolved under the write policy.
	pub dest_dir: String,
	/// Optional base directory for a relative destination path.
	pub base_dir: Option<String>,
	/// Retrieval strategy. When omitted, the upstream `auto` default is used.
	pub strategy: Option<AipGrabWebStrategy>,
	/// Maximum eligible HTML link depth. HTTP links stay on the effective origin and within its base directory. Fragments are deduplicated, query links are skipped, inspected HTML is limited to 8 MiB, and linked 404 or 410 responses are skipped. Git ignores this option.
	pub max_link_depth: Option<usize>,
	/// Optional delay in milliseconds before each HTTP request after the first. Defaults to 100 ms when omitted; set to 0 to disable throttling. Negative values are invalid. Git ignores this option.
	pub throttle_ms: Option<i32>,
	#[serde(flatten)]
	pub options: AipGrabFetchOptions,
}

impl AipFromLua for AipGrabFetchWebParams {
	fn from_lua(_lua: &Lua, value: Value) -> crate::Result<Self> {
		let table = params_table(&value)?;
		let strategy = match table.x_try_get_utf8_string("strategy")?.as_deref() {
			None => None,
			Some("auto") => Some(AipGrabWebStrategy::Auto),
			Some("http") => Some(AipGrabWebStrategy::Http),
			Some("git") => Some(AipGrabWebStrategy::Git),
			Some(_) => {
				return Err(crate::Error::custom(
					"Property 'strategy' must be one of 'auto', 'http', or 'git'",
				));
			}
		};

		Ok(Self {
			url: required_string(table, "url")?,
			dest_dir: required_string(table, "dest_dir")?,
			base_dir: table.x_try_get_utf8_string("base_dir")?,
			strategy,
			max_link_depth: super::fetch_types::optional_usize(table, "max_link_depth", 0)?,
			throttle_ms: super::fetch_types::optional_nonnegative_i32(table, "throttle_ms")?,
			options: AipGrabFetchOptions::parse(table)?,
		})
	}
}

impl AipParams for AipGrabFetchWebParams {}

/// Synchronizes an HTTP(S) resource or supported Git content into the destination directory.
#[aip_handler]
pub(crate) async fn aip_grab_fetch_web_handler(
	call_ctx: HandlerCallContext,
	params: AipGrabFetchWebParams,
) -> HandlerResult<AipGrabFetchOutput> {
	report_fetch(&call_ctx, |reporter| fetch_web(&call_ctx, params, reporter)).await
}

// region:    --- Support

async fn fetch_web(
	call_ctx: &HandlerCallContext,
	params: AipGrabFetchWebParams,
	reporter: Option<FetchReporter>,
) -> HandlerResult<AipGrabFetchOutput> {
	let dest_dir = call_ctx
		.with::<DirContext, _>(|dir| {
			let dest_dir = dir.resolve_write(&params.dest_dir, params.base_dir.as_deref())?;
			Ok::<_, DirPolicyError>(dest_dir.path().clone())
		})?
		.map_err(|error| HandlerError::custom(format!("[PATH_POLICY_DENIED] {error}")))?;

	if let Some(reporter) = &reporter {
		reporter.set_destination(dest_dir.as_str().to_owned()).await;
	}

	let mut fetch_params =
		grabr::FetchWebParams::new(params.url, dest_dir.clone()).with_options(params.options.into_grabr_options());
	if let Some(strategy) = params.strategy {
		fetch_params = fetch_params.with_strategy(strategy.into_grabr_strategy());
	}
	if let Some(max_link_depth) = params.max_link_depth {
		fetch_params = fetch_params.with_max_link_depth(max_link_depth);
	}
	if let Some(throttle_ms) = params.throttle_ms {
		fetch_params = fetch_params.with_throttle_ms(throttle_ms);
	}

	let result = match reporter {
		Some(reporter) => reporter.fetch_with_events(|tx| grabr::fetch_web(fetch_params, tx)).await,
		None => grabr::fetch_web(fetch_params, None).await,
	}
	.map_err(|_| HandlerError::custom("[GRAB_FETCH_FAILED] Web fetch failed"))?;

	Ok(super::fetch_types::project_fetch_result(result, dest_dir))
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
#[path = "fetch_web_tests.rs"]
mod tests;

// endregion: --- Tests
