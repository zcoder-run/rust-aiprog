type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

use crate::{AipExecEvent, AipRunStatus, RunningContext, ScriptEngine, new_exec_channel};

#[tokio::test]
async fn test_aip_run_pin_emits_patch_for_current_run() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::modules::init_registry()?;
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let (tx, mut rx) = new_exec_channel();

	// -- Exec
	let handle = engine.exec(
		r#"
		assert(aip.run.pin({ name = "progress", kind = "md", content = "**Working**" }) == nil)
		aip.run.pin({ name = "progress", label = "Fetching", ord = 1.5 })
		aip.run.pin({ name = "details", kind = "json", content = { count = 3 } })
		"#,
		RunningContext::default().with_exec_tx(tx),
	);
	let run_id = handle.run_id();
	let (outcome, events) = tokio::join!(handle.wait(), async {
		let mut events = Vec::new();
		while let Some(event) = rx.recv().await {
			events.push(event);
		}
		events
	});

	// -- Check
	outcome?.result?;
	let [
		AipExecEvent::RunCreated(created),
		AipExecEvent::PinSet(initial),
		AipExecEvent::PinSet(patch),
		AipExecEvent::PinSet(details),
		AipExecEvent::RunUpdated(closed),
	] = events.as_slice()
	else {
		return Err(format!("Unexpected events: {events:?}").into());
	};
	assert_eq!(created.id, run_id);
	assert_eq!(closed.id, run_id);
	assert_eq!(closed.status, AipRunStatus::Success);
	for pin in [initial, patch, details] {
		assert_eq!(pin.run_id, run_id);
		assert_eq!(pin.id.get_version_num(), 7);
	}
	assert_eq!(initial.name, "progress");
	assert_eq!(initial.content.as_deref(), Some("**Working**"));
	assert_eq!(initial.kind.as_deref(), Some("md"));
	assert!(initial.label.is_none());
	assert!(initial.ord.is_none());
	assert_eq!(patch.name, initial.name);
	assert_eq!(patch.label.as_deref(), Some("Fetching"));
	assert_eq!(patch.ord, Some(1.5));
	assert!(patch.kind.is_none());
	assert!(patch.content.is_none());
	assert_eq!(details.content.as_deref(), Some(r#"{"count":3}"#));

	Ok(())
}

#[tokio::test]
async fn test_aip_run_pin_without_event_sender() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::modules::init_registry()?;
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec(
			r#"
			local ok, err = pcall(aip.run.pin, { name = " ", content = "invalid" })
			assert(not ok and string.find(tostring(err), "Pin name must not be blank", 1, true))
			return aip.run.pin({ name = "progress" }) == nil
			"#,
			RunningContext::default(),
		)
		.wait()
		.await?;

	// -- Check
	assert_eq!(outcome.result?, serde_json::Value::Bool(true));

	Ok(())
}

#[test]
fn test_aip_run_pin_generated_doc() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::modules::init_registry()?;
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let doc = engine.generate_doc()?;

	// -- Check
	assert!(doc.contains("aip.run.pin(params: AipRunPinParams)"));
	assert!(doc.contains("Sets a named pin on the current run"));

	Ok(())
}

#[tokio::test]
async fn test_aip_run_exec_batch_error_policies() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::AipRegistryBuilder::default()
		.add_module(crate::modules::RunModule)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec & Check
	for (policy, started, failures) in [
		("", 2, 1),
		(r#"on_error = "continue","#, 4, 2),
		("max_errors = 2,", 3, 2),
		(r#"on_error = "stop", max_errors = 2,"#, 2, 1),
	] {
		let script = format!(
			r#"
			return aip.run.exec_batch({{
				{policy}
				script = [[
					function main(params)
						counter = (counter or 0) + 1
						if params.fail then error("item failed") end
						return {{ name = params.name, counter = counter }}
					end
				]],
				items = {{{{ name = "first" }}, {{ fail = true }}, {{ fail = true }}, {{ name = "last" }}}}
			}})
			"#
		);
		let (tx, mut rx) = new_exec_channel();
		let handle = engine.exec(script, RunningContext::default().with_exec_tx(tx));
		let root_id = handle.run_id();
		let (outcome, events) = tokio::join!(handle.wait(), async {
			let mut events = Vec::new();
			while let Some(event) = rx.recv().await {
				events.push(event);
			}
			events
		});
		let summary = outcome?.result?;
		let [
			AipExecEvent::RunCreated(root),
			AipExecEvent::RunCreated(batch),
			AipExecEvent::RunsCreated(items),
			updates @ ..,
			AipExecEvent::RunUpdated(batch_done),
			AipExecEvent::RunUpdated(root_done),
		] = events.as_slice()
		else {
			return Err(format!("Unexpected batch events: {events:?}").into());
		};

		assert_eq!(root.id, root_id);
		assert_eq!(root_done.id, root_id);
		assert_eq!(root_done.status, AipRunStatus::Success);
		assert_eq!(batch.parent_id, Some(root_id));
		assert_eq!(batch.kind.as_deref(), Some("batch"));
		assert_eq!(batch.id.get_version_num(), 7);
		assert_eq!(batch_done.id, batch.id);
		assert_eq!(batch_done.status, AipRunStatus::Failed);
		assert!(batch_done.error.is_some());
		assert_eq!(batch_done.output.as_deref(), Some(&summary));
		assert_eq!(summary["run_id"], batch.id.to_string());
		assert_eq!(summary["total"], 4);
		assert_eq!(summary["failed"], failures);
		assert_eq!(summary["succeeded"], started - failures);
		assert_eq!(summary["pending"], 4 - started);
		assert_eq!(items.len(), 4);
		assert_eq!(updates.len(), 2 * started);
		assert_eq!(summary["items"][0]["output"]["counter"], 1);

		for (index, item) in items.iter().enumerate() {
			assert_eq!(item.id.get_version_num(), 7);
			assert_eq!(item.parent_id, Some(batch.id));
			assert_eq!(item.status, AipRunStatus::Pending);
			assert!(item.start_us.is_none());
			assert_eq!(summary["items"][index]["run_id"], item.id.to_string());
			if index < started {
				let [AipExecEvent::RunUpdated(running), AipExecEvent::RunUpdated(done)] =
					&updates[2 * index..2 * index + 2]
				else {
					return Err("Should emit exactly two updates per started item".into());
				};
				assert_eq!(running.id, item.id);
				assert_eq!(running.status, AipRunStatus::Running);
				assert!(running.start_us.is_some());
				assert_eq!(done.id, item.id);
				assert_eq!(done.start_us, running.start_us);
				assert!(done.end_us.is_some());
				assert_eq!(done.params, item.params);
				if matches!(index, 1 | 2) {
					assert_eq!(done.status, AipRunStatus::Failed);
					assert!(done.error.as_deref().is_some_and(|error| error.contains("item failed")));
				} else {
					assert_eq!(done.status, AipRunStatus::Success);
					let output = done.output.as_deref().ok_or("Should include item output")?;
					assert_eq!(output["counter"], 1);
				}
			} else {
				assert!(summary["items"][index].get("output").is_none());
				assert!(summary["items"][index].get("error").is_none());
			}
		}
	}
	Ok(())
}

#[tokio::test]
async fn test_aip_run_exec_batch_pin_uses_item_scope() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::AipRegistryBuilder::default()
		.add_module(crate::modules::RunModule)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;
	let (tx, mut rx) = new_exec_channel();

	// -- Exec
	let handle = engine.exec(
		r#"
		local summary = aip.run.exec_batch({
			script = [[function main(params) aip.run.pin({ name = params.name }) end]],
			items = {{ name = "child" }},
		})
		aip.run.pin({ name = "root" })
		return summary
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
	let summary = outcome?.result?;
	let [
		AipExecEvent::RunCreated(root),
		AipExecEvent::RunCreated(_),
		AipExecEvent::RunsCreated(items),
		AipExecEvent::RunUpdated(_),
		AipExecEvent::PinSet(item_pin),
		AipExecEvent::RunUpdated(item_done),
		AipExecEvent::RunUpdated(batch_done),
		AipExecEvent::PinSet(root_pin),
		AipExecEvent::RunUpdated(_),
	] = events.as_slice()
	else {
		return Err(format!("Unexpected batch events: {events:?}").into());
	};
	let item = items.first().ok_or("Should create one item")?;
	assert_eq!(item_pin.run_id, item.id);
	assert_eq!(item_pin.name, "child");
	assert_eq!(root_pin.run_id, root.id);
	assert_eq!(root_pin.name, "root");
	assert_eq!(item_done.output.as_deref(), Some(&serde_json::Value::Null));
	assert_eq!(batch_done.status, AipRunStatus::Success);
	assert_eq!(summary["items"][0].get("output"), Some(&serde_json::Value::Null));
	Ok(())
}

#[tokio::test]
async fn test_aip_run_exec_batch_validates_params_without_event_sender() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::AipRegistryBuilder::default()
		.add_module(crate::modules::RunModule)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let outcome = engine
		.exec(
			r#"
			local function reject(params, message)
				local ok, err = pcall(aip.run.exec_batch, params)
				assert(not ok and string.find(tostring(err), message, 1, true))
			end
			reject({ script = "", script_path = "file.lua", items = {} }, "exactly one")
			reject({ script = "", items = {}, max_errors = 0 }, "positive integer")
			reject({ script = "", items = { [2] = {}, extra = true } }, "dense list")
			return aip.run.exec_batch({ script = "function main() return 42 end", items = {{}} })
			"#,
			RunningContext::default(),
		)
		.wait()
		.await?;

	// -- Check
	let summary = outcome.result?;
	assert_eq!(summary["succeeded"], 1);
	assert_eq!(summary["items"][0]["output"], 42);
	Ok(())
}

#[test]
fn test_aip_run_exec_batch_generated_doc() -> Result<()> {
	// -- Setup & Fixtures
	let registry = crate::AipRegistryBuilder::default()
		.add_module(crate::modules::RunModule)?
		.build();
	let engine = ScriptEngine::builder().with_registry(registry).build()?;

	// -- Exec
	let doc = engine.generate_doc()?;

	// -- Check
	assert!(doc.contains("aip.run.exec_batch(params: AipRunExecBatchParams)"));
	assert!(doc.contains("max_errors"));
	assert!(doc.contains("Runs each item in a fresh Lua session"));
	Ok(())
}
