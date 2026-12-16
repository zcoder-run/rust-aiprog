type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

use super::*;
use crate::{RegistrySelectionOptions, RunningContext, ScriptEngine, UnmatchedPatternPolicy};

#[test]
fn test_modules_add_module_independent_composition() -> Result<()> {
	// -- Setup & Fixtures
	let json_registry = AipRegistryBuilder::default().add_module(JsonModule)?.build();
	let web_registry = AipRegistryBuilder::default().add_module(WebModule)?.build();

	// -- Exec
	let combined = json_registry.to_builder().merge(web_registry)?.build();
	let paths = combined
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();

	// -- Check
	assert!(paths.iter().any(|path| path == "aip.json.parse"));
	assert!(paths.iter().any(|path| path == "aip.web.get"));
	assert_eq!(json_registry.list_registered_fns().len(), 3);

	Ok(())
}

#[test]
fn test_modules_select_changes_exposed_surface() -> Result<()> {
	// -- Setup & Fixtures
	let registry = init_registry()?;

	// -- Exec
	let selected = registry.select(
		["aip.json.*"],
		RegistrySelectionOptions {
			unmatched_patterns: UnmatchedPatternPolicy::Error,
		},
	)?;
	let paths = selected
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();

	// -- Check
	assert!(!paths.is_empty());
	assert!(paths.iter().all(|path| path.starts_with("aip.json.")));

	Ok(())
}

#[test]
fn test_modules_init_registry_contains_md_module() -> Result<()> {
	// -- Exec
	let registry = init_registry()?;
	let paths = registry
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();

	// -- Check
	assert!(paths.iter().any(|path| path == "aip.md.make_table"));

	Ok(())
}

#[test]
fn test_modules_init_registry_contains_time_module() -> Result<()> {
	// -- Exec
	let registry = init_registry()?;
	let paths = registry
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();

	// -- Check
	assert!(paths.iter().any(|path| path == "aip.time.now"));
	assert!(paths.iter().any(|path| path == "aip.time.parse"));

	Ok(())
}

#[test]
fn test_modules_init_registry_contains_refiner_module() -> Result<()> {
	// -- Exec
	let registry = init_registry()?;
	let paths = registry
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();

	// -- Check
	assert!(paths.iter().any(|path| path == "aip.refiner.process"));

	Ok(())
}

#[tokio::test]
async fn test_modules_web_native_functions_install_constants() -> Result<()> {
	// -- Setup & Fixtures
	let registry = AipRegistryBuilder::default().add_module(WebModule)?.build();
	let template = ScriptEngine::builder()
		.with_registry(registry)
		.with_native_functions(WebModule.native_functions())
		.build()?;

	// -- Exec
	let outcome = template
		.exec(
			"return { aip.web.UA_AIPROG, aip.web.UA_BROWSER }",
			RunningContext::default(),
		)
		.await?;
	let value = outcome.result?;

	// -- Check
	assert_eq!(value[0], "aiprog");
	assert!(value[1].as_str().is_some_and(|value| value.contains("Mozilla/5.0")));

	Ok(())
}

#[test]
fn test_grab_module_is_composable_and_registry_selection_can_omit_web() -> Result<()> {
	let standalone = AipRegistryBuilder::default().add_module(GrabModule)?.build();
	let standalone_paths = standalone
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();
	assert_eq!(
		standalone_paths,
		["aip.grab.fetch_local", "aip.grab.fetch_web"]
	);

	let registry = init_registry()?;
	let registered_paths = registry
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();
	assert!(registered_paths.iter().any(|path| path == "aip.grab.fetch_local"));
	assert!(registered_paths.iter().any(|path| path == "aip.grab.fetch_web"));
	assert!(!registered_paths.iter().any(|path| path == "aip.grab.fetch_s3"));

	let local_only = registry.select(
		["aip.grab.fetch_local"],
		RegistrySelectionOptions {
			unmatched_patterns: UnmatchedPatternPolicy::Error,
		},
	)?;
	let local_paths = local_only
		.list_registered_fns()
		.into_iter()
		.map(|registered| registered.path)
		.collect::<Vec<_>>();
	assert_eq!(local_paths, ["aip.grab.fetch_local"]);

	Ok(())
}

#[test]
fn test_grab_generated_docs_match_flat_lua_api() -> Result<()> {
	let registry = init_registry()?;
	let registered = registry.list_registered_fns();
	let local = registered
		.iter()
		.find(|function| function.path == "aip.grab.fetch_local")
		.expect("local fetch handler should be registered");
	let web = registered
		.iter()
		.find(|function| function.path == "aip.grab.fetch_web")
		.expect("web fetch handler should be registered");

	let local_schema = serde_json::to_value(&local.params_schema)?;
	let web_schema = serde_json::to_value(&web.params_schema)?;
	let local_properties = local_schema
		.get("properties")
		.and_then(serde_json::Value::as_object)
		.expect("local fetch schema should expose top-level properties");
	let web_properties = web_schema
		.get("properties")
		.and_then(serde_json::Value::as_object)
		.expect("web fetch schema should expose top-level properties");

	for field in [
		"path",
		"dest_dir",
		"base_dir",
		"include",
		"exclude",
		"max_files",
		"max_size",
		"timeout_ms",
		"concurrency",
		"prune",
		"adopt_existing",
		"html_slim",
		"html_to_md",
	] {
		assert!(local_properties.contains_key(field), "missing local property {field}");
	}
	for field in [
		"url",
		"dest_dir",
		"base_dir",
		"strategy",
		"max_link_depth",
		"include",
		"exclude",
		"max_files",
		"max_size",
		"timeout_ms",
		"concurrency",
		"prune",
		"adopt_existing",
		"html_slim",
		"html_to_md",
		"throttle_ms",
	] {
		assert!(web_properties.contains_key(field), "missing web property {field}");
	}
	assert!(!local_properties.contains_key("options"));
	assert!(!web_properties.contains_key("options"));

	let is_required = |schema: &serde_json::Value, name: &str| {
		schema
			.get("required")
			.and_then(serde_json::Value::as_array)
			.is_some_and(|fields| fields.iter().any(|field| field.as_str() == Some(name)))
	};
	assert!(is_required(&local_schema, "path"));
	assert!(is_required(&local_schema, "dest_dir"));
	assert!(is_required(&web_schema, "url"));
	assert!(is_required(&web_schema, "dest_dir"));
	assert!(!is_required(&web_schema, "throttle_ms"));
	let throttle_schema = web_properties
		.get("throttle_ms")
		.expect("web schema should expose throttle_ms");
	assert!(throttle_schema
		.get("description")
		.and_then(serde_json::Value::as_str)
		.is_some_and(|description| description.contains("Defaults to 100 ms")));

	let local_schema_text = serde_json::to_string(&local_schema)?;
	assert!(local_schema_text.contains("\"type\":\"string\""));
	assert!(local_schema_text.contains("\"type\":\"array\""));
	let web_schema_text = serde_json::to_string(&web_schema)?;
	for strategy in ["\"auto\"", "\"http\"", "\"git\""] {
		assert!(web_schema_text.contains(strategy));
	}

	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let doc = engine.generate_doc()?;
	assert!(doc.contains("aip.grab.fetch_local(params: AipGrabFetchLocalParams):"));
	assert!(doc.contains("aip.grab.fetch_web(params: AipGrabFetchWebParams):"));
	assert!(doc.contains("type AipGrabFetchLocalOutput = {"));
	assert!(doc.contains("type AipGrabFetchedFile = {"));
	assert!(doc.contains("type AipGrabFetchStats = {"));
	assert!(doc.contains("type AipGrabResourceKind ="));
	assert!(doc.contains("string | Array<string>"));
	for field in [
		"include?",
		"exclude?",
		"max_files?",
		"max_size?",
		"timeout_ms?",
		"concurrency?",
		"prune?",
		"adopt_existing?",
		"html_slim?",
		"html_to_md?",
		"strategy?",
		"max_link_depth?",
		"throttle_ms?",
	] {
		assert!(doc.contains(field), "missing documented optional field {field}");
	}
	for strategy in ["\"auto\"", "\"http\"", "\"git\""] {
		assert!(doc.contains(strategy));
	}

	Ok(())
}
