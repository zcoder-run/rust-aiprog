use super::*;
use crate::_test_support::TestServerBuilder;
use crate::RunningContext;
use crate::modules::{AbsolutePathPolicy, PathPolicy};
use crate::running_context::RunningContextHandle;
use simple_fs::SPath;
use std::path::Path;
use tempfile::TempDir;

type TestResult<T> = core::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::test]
async fn web_fetch_respects_link_depth_and_publishes_resources() -> TestResult<()> {
	let root = TempDir::new()?;
	let server = TestServerBuilder::new()
		.header("Content-Type", "text/html")
		.body(r#"<html><body><a href="child.html">child</a></body></html>"#)
		.start()
		.await?;
	let call_ctx = call_context(root.path())?;
	let url = server.path_url("/index.html");

	let shallow = aip_grab_fetch_web_handler(
		call_ctx.clone(),
		web_params(url.clone(), "depth-zero".to_string(), Some(0)),
	)
	.await?;
	let shallow_paths = shallow.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>();
	assert_eq!(shallow_paths, vec!["index.html"]);
	assert!(root.path().join("depth-zero/index.html").is_file());

	let deep = aip_grab_fetch_web_handler(call_ctx, web_params(url, "depth-one".to_string(), Some(1))).await?;
	let deep_paths = deep.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>();
	assert_eq!(deep_paths, vec!["child.html", "index.html"]);
	assert!(root.path().join("depth-one/index.html").is_file());
	assert!(root.path().join("depth-one/child.html").is_file());

	server.close().await?;
	Ok(())
}

#[tokio::test]
async fn missing_starting_resource_returns_a_safe_fetch_error() -> TestResult<()> {
	let root = TempDir::new()?;
	let server = TestServerBuilder::new().status(404).body("not found").start().await?;
	let call_ctx = call_context(root.path())?;
	let error = aip_grab_fetch_web_handler(
		call_ctx,
		web_params(server.path_url("/missing.html"), "destination".to_string(), Some(0)),
	)
	.await
	.err()
	.ok_or("Expected the missing starting resource to fail")?;

	assert!(error.to_string().contains("[GRAB_FETCH_FAILED] Web fetch failed"));
	assert!(!error.to_string().contains(&server.url()));

	server.close().await?;
	Ok(())
}

#[test]
fn web_params_reject_invalid_strategy_and_link_depth_before_fetch() -> crate::Result<()> {
	let lua = Lua::new();

	let invalid_strategy = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out", strategy = "ftp" }"#)
		.eval::<Value>()?;
	let error = AipGrabFetchWebParams::from_lua(&lua, invalid_strategy)
		.err()
		.ok_or_else(|| crate::Error::custom("Expected an invalid strategy to be rejected"))?;
	assert!(error.to_string().contains("must be one of 'auto', 'http', or 'git'"));

	let invalid_depth = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out", max_link_depth = -1 }"#)
		.eval::<Value>()?;
	let error = AipGrabFetchWebParams::from_lua(&lua, invalid_depth)
		.err()
		.ok_or_else(|| crate::Error::custom("Expected a negative link depth to be rejected"))?;
	assert!(error.to_string().contains("nonnegative integer"));

	let zero_depth = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out", max_link_depth = 0 }"#)
		.eval::<Value>()?;
	let parsed = AipGrabFetchWebParams::from_lua(&lua, zero_depth)?;
	assert_eq!(parsed.max_link_depth, Some(0));

	Ok(())
}

#[test]
fn web_params_parse_optional_throttle_ms_and_reject_invalid_values() -> crate::Result<()> {
	let lua = Lua::new();

	let omitted = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out" }"#)
		.eval::<Value>()?;
	let parsed = AipGrabFetchWebParams::from_lua(&lua, omitted)?;
	assert_eq!(parsed.throttle_ms, None);

	let zero = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out", throttle_ms = 0 }"#)
		.eval::<Value>()?;
	let parsed = AipGrabFetchWebParams::from_lua(&lua, zero)?;
	assert_eq!(parsed.throttle_ms, Some(0));

	let positive = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out", throttle_ms = 25 }"#)
		.eval::<Value>()?;
	let parsed = AipGrabFetchWebParams::from_lua(&lua, positive)?;
	assert_eq!(parsed.throttle_ms, Some(25));

	let negative = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out", throttle_ms = -1 }"#)
		.eval::<Value>()?;
	let error = AipGrabFetchWebParams::from_lua(&lua, negative)
		.err()
		.ok_or_else(|| crate::Error::custom("Expected a negative throttle delay to be rejected"))?;
	assert!(error.to_string().contains("nonnegative integer"));

	let too_large = lua
		.load(r#"return { url = "http://127.0.0.1/", dest_dir = "out", throttle_ms = 2147483648 }"#)
		.eval::<Value>()?;
	let error = AipGrabFetchWebParams::from_lua(&lua, too_large)
		.err()
		.ok_or_else(|| crate::Error::custom("Expected an out-of-range throttle delay to be rejected"))?;
	assert!(error.to_string().contains("too large"));

	Ok(())
}

#[test]
fn maps_all_web_strategies_without_invoking_git() {
	assert_eq!(AipGrabWebStrategy::Auto.into_grabr_strategy(), grabr::WebStrategy::Auto);
	assert_eq!(AipGrabWebStrategy::Http.into_grabr_strategy(), grabr::WebStrategy::Http);
	assert_eq!(AipGrabWebStrategy::Git.into_grabr_strategy(), grabr::WebStrategy::Git);
}

// region:    --- Test Support

fn call_context(root: &Path) -> TestResult<HandlerCallContext> {
	let root = SPath::from_std_path(root)?;
	let read_policy = PathPolicy::new([root.clone()], AbsolutePathPolicy::Allow)?;
	let write_policy = PathPolicy::new([root.clone()], AbsolutePathPolicy::Allow)?;
	let dir_context = DirContext::new(root, read_policy, write_policy)?;
	let mut running = RunningContext::default();
	running.insert(dir_context);
	Ok(HandlerCallContext::new(RunningContextHandle::new(running)))
}

fn web_params(url: String, dest_dir: String, max_link_depth: Option<usize>) -> AipGrabFetchWebParams {
	AipGrabFetchWebParams {
		url,
		dest_dir,
		base_dir: None,
		strategy: Some(AipGrabWebStrategy::Http),
		max_link_depth,
		throttle_ms: None,
		options: AipGrabFetchOptions::default(),
	}
}

// endregion: --- Test Support
