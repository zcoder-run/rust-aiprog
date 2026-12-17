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
	assert_eq!(standalone_paths, ["aip.grab.fetch_local", "aip.grab.fetch_web"]);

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
	let throttle_schema = web_properties.get("throttle_ms").expect("web schema should expose throttle_ms");
	assert!(
		throttle_schema
			.get("description")
			.and_then(serde_json::Value::as_str)
			.is_some_and(|description| description.contains("Defaults to 100 ms"))
	);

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

#[tokio::test]
async fn test_modules_grab_emits_fetch_run_events() -> Result<()> {
	// -- Setup & Fixtures
	use crate::_test_support::TestServerBuilder;
	use crate::{AipExecEvent, AipRunStatus, new_exec_channel};
	use simple_fs::SPath;
	use tempfile::TempDir;

	let root = TempDir::new()?;
	let dir = DirContext::from_base_dir(SPath::from_std_path(root.path())?)?;
	let server = TestServerBuilder::new()
		.header("Content-Type", "text/html")
		.body(r#"<html><body><a href="child.html">child</a></body></html>"#)
		.start()
		.await?;
	let registry = AipRegistryBuilder::default().add_module(GrabModule)?.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let (tx, mut rx) = new_exec_channel();
	let mut context = RunningContext::default().with_exec_tx(tx);
	context.insert(dir);
	let url = server.path_url("/index.html");
	let script = format!(
		r#"
		local web = aip.grab.fetch_web({{
			url = "{url}", dest_dir = "web", strategy = "http", max_link_depth = 1, throttle_ms = 0
		}})
		local copy = aip.grab.fetch_local({{ path = "web/index.html", dest_dir = "copy" }})
		local ok, err = pcall(aip.grab.fetch_local, {{ path = "missing.txt", dest_dir = "copy" }})
		assert(not ok and string.find(tostring(err), "[PATH_POLICY_DENIED]", 1, true))
		return {{ web = web, copy = copy }}
		"#
	);

	// -- Exec
	let handle = engine.exec(script, context);
	let root_id = handle.run_id();
	let (outcome, events) = tokio::join!(handle.wait(), async {
		let mut events = Vec::new();
		while let Some(event) = rx.recv().await {
			events.push(event);
		}
		events
	});
	server.close().await?;
	let result = outcome?.result?;

	// -- Check
	let [AipExecEvent::RunCreated(root), web @ .., AipExecEvent::RunUpdated(root_done)] = events.as_slice() else {
		return Err(format!("Unexpected exec events: {events:?}").into());
	};
	let [
		AipExecEvent::RunCreated(web_started),
		AipExecEvent::PinSet(web_info_initial),
		AipExecEvent::PinSet(web_progress_initial),
		AipExecEvent::PinSet(web_info_resolved),
		AipExecEvent::PinSet(web_info_source),
		AipExecEvent::RunLogsAdded(web_logs),
		AipExecEvent::PinSet(web_progress_first),
		AipExecEvent::PinSet(web_progress_second),
		AipExecEvent::PinDelete(web_progress_delete),
		AipExecEvent::PinSet(web_info_final),
		AipExecEvent::RunUpdated(web_done),
		AipExecEvent::RunCreated(local_started),
		AipExecEvent::PinSet(local_info_initial),
		AipExecEvent::PinSet(local_progress_initial),
		AipExecEvent::PinSet(local_info_resolved),
		AipExecEvent::PinSet(local_info_source),
		AipExecEvent::RunLogsAdded(local_logs),
		AipExecEvent::PinSet(local_progress),
		AipExecEvent::PinDelete(local_progress_delete),
		AipExecEvent::PinSet(local_info_final),
		AipExecEvent::RunUpdated(local_done),
		AipExecEvent::RunCreated(failed),
		AipExecEvent::PinSet(failed_info),
		AipExecEvent::PinSet(failed_progress_initial),
		AipExecEvent::PinDelete(failed_progress_delete),
		AipExecEvent::PinSet(failed_error),
		AipExecEvent::RunUpdated(failed_done),
	] = web
	else {
		return Err(format!("Unexpected Grab events: {web:?}").into());
	};
	assert_eq!(root.id, root_id);
	assert_eq!(root_done.id, root_id);
	assert_eq!(root_done.status, AipRunStatus::Success);

	let assert_pin =
		|pin: &crate::AipPinSet, run_id, name: &str, kind: Option<&str>, ord: Option<f64>, content: &str| {
			assert_eq!(pin.run_id, run_id);
			assert_eq!(pin.name, name);
			assert_eq!(pin.kind.as_deref(), kind);
			assert_eq!(pin.ord, ord);
			assert_eq!(pin.content.as_deref(), Some(content));
		};
	let web_source = result["web"]["source"].as_str().ok_or("Should include the safe web source")?;
	let web_dest = result["web"]["dest_dir"]
		.as_str()
		.ok_or("Should include the resolved web destination")?;
	let local_source = result["copy"]["source"]
		.as_str()
		.ok_or("Should include the safe local source")?;
	let local_dest = result["copy"]["dest_dir"]
		.as_str()
		.ok_or("Should include the resolved local destination")?;

	for (
		started,
		info_initial,
		progress_initial,
		info_resolved,
		info_source,
		progress_values,
		progress_delete,
		info_final,
		done,
		source,
		dest,
		completion,
	) in [
		(
			web_started,
			web_info_initial,
			web_progress_initial,
			web_info_resolved,
			web_info_source,
			[web_progress_first, web_progress_second].as_slice(),
			web_progress_delete,
			web_info_final,
			web_done,
			web_source,
			web_dest,
			"completed: 2 files processed",
		),
		(
			local_started,
			local_info_initial,
			local_progress_initial,
			local_info_resolved,
			local_info_source,
			[local_progress].as_slice(),
			local_progress_delete,
			local_info_final,
			local_done,
			local_source,
			local_dest,
			"completed: 1 file processed",
		),
	] {
		assert_eq!(started.parent_id, Some(root_id));
		assert_eq!(started.kind.as_deref(), Some("grab"));
		assert_eq!(started.status, AipRunStatus::Running);
		assert_eq!(started.id.get_version_num(), 7);
		assert_eq!(done.id, started.id);
		assert_eq!(done.status, AipRunStatus::Success);
		assert_eq!(
			done.output.as_deref(),
			Some(if started.id == web_started.id {
				&result["web"]
			} else {
				&result["copy"]
			})
		);
		assert_pin(
			info_initial,
			started.id,
			"info",
			Some("md"),
			Some(0.0),
			"source: `pending`\ndest: `pending`",
		);
		assert_pin(progress_initial, started.id, "progress", Some("txt"), Some(1.0), "0");
		assert_pin(
			info_resolved,
			started.id,
			"info",
			None,
			None,
			&format!("source: `pending`\ndest: `{dest}`"),
		);
		assert_pin(
			info_source,
			started.id,
			"info",
			None,
			None,
			&format!("source: `{source}`\ndest: `{dest}`"),
		);
		for (index, pin) in progress_values.iter().enumerate() {
			assert_pin(pin, started.id, "progress", None, None, &(index + 1).to_string());
		}
		assert_eq!(progress_delete.run_id, started.id);
		assert_eq!(progress_delete.name, "progress");
		assert_pin(
			info_final,
			started.id,
			"info",
			None,
			None,
			&format!("source: `{source}`\ndest: `{dest}`\n{completion}"),
		);
	}

	for (started, logs, summary, paths) in [
		(web_started, web_logs, &result["web"], &["child.html", "index.html"][..]),
		(local_started, local_logs, &result["copy"], &["index.html"][..]),
	] {
		assert_eq!(logs.len(), paths.len());
		for (log, path) in logs.iter().zip(paths) {
			assert_eq!(log.run_id, started.id);
			assert_eq!(log.id.get_version_num(), 7);
			assert_eq!(log.kind.as_deref(), Some("grab.fetch"));
			assert_eq!(log.key.as_deref(), summary["source"].as_str());
			assert_eq!(log.status.as_deref(), Some("ok"));
			let data = log.data.as_deref().ok_or("Should include destination and file outcome")?;
			assert_eq!(data["dest_dir"], summary["dest_dir"]);
			assert_eq!(data["file"]["path"].as_str(), Some(*path));
			assert_eq!(data["file"]["status"], "added");
		}
	}

	assert_eq!(failed.parent_id, Some(root_id));
	assert_pin(
		failed_info,
		failed.id,
		"info",
		Some("md"),
		Some(0.0),
		"source: `pending`\ndest: `pending`",
	);
	assert_pin(
		failed_progress_initial,
		failed.id,
		"progress",
		Some("txt"),
		Some(1.0),
		"0",
	);
	assert_eq!(failed_progress_delete.run_id, failed.id);
	assert_eq!(failed_progress_delete.name, "progress");
	let failed_error_text = failed_error
		.content
		.as_deref()
		.ok_or("Should include the caller-facing error")?;
	assert!(failed_error_text.contains("[PATH_POLICY_DENIED]"));
	assert_pin(
		failed_error,
		failed.id,
		"error",
		Some("txt"),
		Some(1.0),
		failed_error_text,
	);
	assert_eq!(failed_done.id, failed.id);
	assert_eq!(failed_done.status, AipRunStatus::Failed);
	assert!(failed_done.output.is_none());
	assert_eq!(failed_done.error.as_deref(), Some(failed_error_text));
	Ok(())
}

#[tokio::test]
async fn test_modules_grab_conflicts_and_empty_results_keep_runs_successful() -> Result<()> {
	// -- Setup & Fixtures
	use crate::{AipExecEvent, AipRunStatus, new_exec_channel};
	use simple_fs::SPath;
	use tempfile::TempDir;

	let root = TempDir::new()?;
	std::fs::write(root.path().join("source.txt"), "source content")?;
	let conflict_dir = root.path().join("conflict");
	std::fs::create_dir_all(&conflict_dir)?;
	std::fs::write(conflict_dir.join("source.txt"), "local content")?;
	let dir = DirContext::from_base_dir(SPath::from_std_path(root.path())?)?;
	let registry = AipRegistryBuilder::default().add_module(GrabModule)?.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let (tx, mut rx) = new_exec_channel();
	let mut context = RunningContext::default().with_exec_tx(tx);
	context.insert(dir);

	// -- Exec
	let handle = engine.exec(
		r#"
		local conflict = aip.grab.fetch_local({ path = "source.txt", dest_dir = "conflict" })
		local empty = aip.grab.fetch_local({
			path = "source.txt", dest_dir = "empty", include = "missing/**"
		})
		return { conflict = conflict, empty = empty }
		"#,
		context,
	);
	let root_id = handle.run_id();
	let (outcome, events) = tokio::join!(handle.wait(), async {
		let mut events = Vec::new();
		while let Some(event) = rx.recv().await {
			events.push(event);
		}
		events
	});
	let result = outcome?.result?;

	// -- Check
	assert_eq!(result["conflict"]["files"][0]["status"], "conflict");
	assert_eq!(result["empty"]["files"].as_array().map(Vec::len), Some(0));
	let grab_runs = events
		.iter()
		.filter_map(|event| match event {
			AipExecEvent::RunCreated(run) if run.kind.as_deref() == Some("grab") => Some(run),
			_ => None,
		})
		.collect::<Vec<_>>();
	let [conflict_run, empty_run] = grab_runs.as_slice() else {
		return Err(format!("Unexpected Grab runs: {grab_runs:?}").into());
	};
	assert_eq!(conflict_run.parent_id, Some(root_id));
	assert_eq!(empty_run.parent_id, Some(root_id));

	let progress_values = |run_id| {
		events
			.iter()
			.filter_map(|event| match event {
				AipExecEvent::PinSet(pin) if pin.run_id == run_id && pin.name == "progress" => {
					pin.content.as_deref().map(str::to_owned)
				}
				_ => None,
			})
			.collect::<Vec<_>>()
	};
	assert_eq!(progress_values(conflict_run.id), ["0", "1"].map(str::to_owned));
	assert_eq!(progress_values(empty_run.id), ["0"].map(str::to_owned));

	let logs = events
		.iter()
		.flat_map(|event| match event {
			AipExecEvent::RunLogsAdded(logs) => logs.iter().collect::<Vec<_>>(),
			_ => Vec::new(),
		})
		.collect::<Vec<_>>();
	assert_eq!(logs.len(), 1);
	assert_eq!(logs[0].run_id, conflict_run.id);
	assert_eq!(logs[0].status.as_deref(), Some("failed"));
	let log_data = logs[0].data.as_deref().ok_or("Should include conflict log data")?;
	assert_eq!(log_data["file"]["status"], "conflict");

	for (run_id, completion, expected_output) in [
		(conflict_run.id, "completed: 1 file processed", &result["conflict"]),
		(empty_run.id, "completed: 0 files processed", &result["empty"]),
	] {
		let delete_index = events
			.iter()
			.position(
				|event| matches!(event, AipExecEvent::PinDelete(pin) if pin.run_id == run_id && pin.name == "progress"),
			)
			.ok_or("Should delete each progress pin")?;
		let info_index = events
			.iter()
			.position(|event| matches!(event, AipExecEvent::PinSet(pin) if pin.run_id == run_id && pin.name == "info" && pin.content.as_deref().is_some_and(|content| content.contains(completion))))
			.ok_or("Should finalize each info pin")?;
		let terminal_index = events
			.iter()
			.position(|event| matches!(event, AipExecEvent::RunUpdated(run) if run.id == run_id))
			.ok_or("Should close each Grab run")?;
		assert!(delete_index < info_index);
		assert!(info_index < terminal_index);

		let terminal = events
			.iter()
			.find_map(|event| match event {
				AipExecEvent::RunUpdated(run) if run.id == run_id => Some(run),
				_ => None,
			})
			.ok_or("Should include the terminal Grab snapshot")?;
		assert_eq!(terminal.status, AipRunStatus::Success);
		assert_eq!(terminal.output.as_deref(), Some(expected_output));
	}

	Ok(())
}

#[tokio::test]
async fn test_modules_grab_fetch_survives_disconnected_exec_receiver() -> Result<()> {
	// -- Setup & Fixtures
	use crate::new_exec_channel;
	use simple_fs::SPath;
	use tempfile::TempDir;

	let root = TempDir::new()?;
	std::fs::write(root.path().join("source.txt"), "source content")?;
	let dir = DirContext::from_base_dir(SPath::from_std_path(root.path())?)?;
	let registry = AipRegistryBuilder::default().add_module(GrabModule)?.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let (tx, rx) = new_exec_channel();
	drop(rx);
	let mut context = RunningContext::default().with_exec_tx(tx);
	context.insert(dir);

	// -- Exec
	let outcome = engine
		.exec(
			r#"return aip.grab.fetch_local({ path = "source.txt", dest_dir = "destination" })"#,
			context,
		)
		.await?;

	// -- Check
	assert_eq!(outcome.result?["files"][0]["status"], "added");

	Ok(())
}
