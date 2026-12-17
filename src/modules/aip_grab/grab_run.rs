use super::fetch_types::{AipGrabFetchOutput, AipGrabFetchedFile, AipGrabFileStatus, project_fetched_file};
use crate::event::exec_lifecycle::{RunLogEntry, RunScope};
use crate::registry::HandlerResult;
use crate::{AipPinSet, AipRunStatus, HandlerCallContext};
use serde_json::json;
use std::future::Future;
use std::sync::Arc;
use tokio::join;
use uuid::Uuid;

pub(super) async fn report_fetch<F, Fut>(call_ctx: &HandlerCallContext, fetch: F) -> HandlerResult<AipGrabFetchOutput>
where
	F: FnOnce(Option<FetchReporter>) -> Fut,
	Fut: Future<Output = HandlerResult<AipGrabFetchOutput>>,
{
	let Some(parent) = call_ctx.run_scope()? else {
		return fetch(None).await;
	};
	let Some(run) = parent.start_run("grab").await else {
		return fetch(None).await;
	};
	let scope = run.scope();
	let reporter = if scope.is_reporting_available().await {
		Some(FetchReporter::new(scope))
	} else {
		None
	};
	if let Some(reporter) = &reporter {
		reporter.initialize().await;
	}

	let result = fetch(reporter.clone()).await;
	match &result {
		Ok(output) => {
			if let Some(reporter) = &reporter {
				reporter.complete(&output.source).await;
			}

			// An event-only serialization failure must not change the Lua result.
			let summary = serde_json::to_value(output).ok().map(Arc::new);
			run.finish_with(AipRunStatus::Success, summary, None).await;
		}
		Err(error) => {
			let error = error.to_string();
			if let Some(reporter) = &reporter {
				reporter.fail(&error).await;
			}
			run.finish_with(AipRunStatus::Failed, None, Some(Arc::from(error))).await;
		}
	}

	result
}

// region:    --- Support

const LOG_BATCH_SIZE: usize = 128;

#[derive(Clone)]
pub(super) struct FetchReporter {
	scope: RunScope,
	state: Arc<tokio::sync::Mutex<FetchReportState>>,
}

#[derive(Default)]
struct FetchReportState {
	source: Option<String>,
	dest_dir: Option<String>,
	processed: usize,
	reported_paths: std::collections::HashSet<String>,
	pending_logs: Vec<RunLogEntry>,
}

impl FetchReporter {
	fn new(scope: RunScope) -> Self {
		Self {
			scope,
			state: Arc::new(tokio::sync::Mutex::new(FetchReportState::default())),
		}
	}

	pub(super) async fn fetch_with_events<F, Fut>(&self, fetch: F) -> grabr::Result<grabr::FetchOutcome>
	where
		F: FnOnce(Option<grabr::GrabrTx>) -> Fut,
		Fut: Future<Output = grabr::Result<grabr::FetchOutcome>>,
	{
		self.fetch_with_channel(grabr::new_channel, fetch).await
	}

	async fn fetch_with_channel<F, Fut, C>(&self, create_channel: C, fetch: F) -> grabr::Result<grabr::FetchOutcome>
	where
		F: FnOnce(Option<grabr::GrabrTx>) -> Fut,
		Fut: Future<Output = grabr::Result<grabr::FetchOutcome>>,
		C: FnOnce() -> grabr::EventResult<(grabr::GrabrTx, grabr::GrabrRx)>,
	{
		let result = match create_channel() {
			Ok((tx, mut rx)) => {
				let fetch_future = fetch(Some(tx));
				let drain_future = async {
					while let Ok(event) = rx.recv().await {
						self.handle_event(event).await;
					}
				};
				let (result, ()) = join!(fetch_future, drain_future);

				while let Ok(Some(event)) = rx.try_recv() {
					self.handle_event(event).await;
				}

				result
			}
			Err(_) => fetch(None).await,
		};

		match &result {
			Ok(outcome) => report_items(self, outcome).await,
			Err(_) => self.flush_pending().await,
		}

		result
	}

	async fn handle_event(&self, event: grabr::Event) {
		match event {
			grabr::Event::Entry { entry, .. } => {
				let source = entry.source().to_owned();
				let dest_dir = entry.dest_dir.as_str().to_owned();
				self.report_entry(&source, &dest_dir, entry.file).await;
			}
			grabr::Event::FetchStarted { .. }
			| grabr::Event::FetchCompleted { .. }
			| grabr::Event::FetchFailed { .. } => {}
			_ => {}
		}
	}

	async fn initialize(&self) {
		let state = self.state.lock().await;
		set_pin_patch(
			&self.scope,
			"info",
			Some("md"),
			Some(0.0),
			render_info(state.source.as_deref(), state.dest_dir.as_deref(), None).into(),
		)
		.await;
		set_pin_patch(&self.scope, "progress", Some("txt"), Some(1.0), "0".into()).await;
	}

	pub(super) async fn set_destination(&self, dest_dir: String) {
		let mut state = self.state.lock().await;
		state.dest_dir = Some(dest_dir);
		set_pin_patch(
			&self.scope,
			"info",
			None,
			None,
			render_info(state.source.as_deref(), state.dest_dir.as_deref(), None).into(),
		)
		.await;
	}

	async fn report_entry(&self, source: &str, dest_dir: &str, file: grabr::FetchedFile) {
		self.report_file(source, dest_dir, project_fetched_file(file)).await;
	}

	async fn report_file(&self, source: &str, dest_dir: &str, file: AipGrabFetchedFile) {
		let should_flush = {
			let mut state = self.state.lock().await;
			if !state.reported_paths.insert(file.path.clone()) {
				return;
			}

			let metadata_changed =
				state.source.as_deref() != Some(source) || state.dest_dir.as_deref() != Some(dest_dir);
			state.source = Some(source.to_owned());
			state.dest_dir = Some(dest_dir.to_owned());
			if metadata_changed {
				set_pin_patch(
					&self.scope,
					"info",
					None,
					None,
					render_info(state.source.as_deref(), state.dest_dir.as_deref(), None).into(),
				)
				.await;
			}

			state.pending_logs.push(fetch_log_entry(source, dest_dir, &file));
			state.pending_logs.len() >= LOG_BATCH_SIZE
		};

		if should_flush {
			self.flush_pending().await;
		}
	}

	async fn reconcile_files<I>(&self, source: &str, dest_dir: &str, files: I)
	where
		I: IntoIterator<Item = AipGrabFetchedFile>,
	{
		for file in files {
			self.report_file(source, dest_dir, file).await;
		}
		self.flush_pending().await;
	}

	async fn flush_pending(&self) {
		let entries = {
			let mut state = self.state.lock().await;
			std::mem::take(&mut state.pending_logs)
		};
		if entries.is_empty() {
			return;
		}

		let count = entries.len();
		self.scope.add_logs(entries).await;
		for _ in 0..count {
			self.advance_progress().await;
		}
	}

	async fn advance_progress(&self) {
		let mut state = self.state.lock().await;
		state.processed += 1;
		set_pin_patch(&self.scope, "progress", None, None, state.processed.to_string().into()).await;
	}

	async fn complete(&self, source: &str) {
		self.scope.delete_pin("progress").await;
		let mut state = self.state.lock().await;
		state.source = Some(source.to_owned());
		set_pin_patch(
			&self.scope,
			"info",
			None,
			None,
			render_info(
				state.source.as_deref(),
				state.dest_dir.as_deref(),
				Some(state.processed),
			)
			.into(),
		)
		.await;
	}

	async fn fail(&self, error: &str) {
		self.scope.delete_pin("progress").await;
		set_pin_patch(&self.scope, "error", Some("txt"), Some(1.0), Arc::from(error)).await;
	}
}

fn render_info(source: Option<&str>, dest_dir: Option<&str>, completion: Option<usize>) -> String {
	let mut content = format!(
		"source: {}\ndest: {}",
		markdown_code(source.unwrap_or("pending")),
		markdown_code(dest_dir.unwrap_or("pending"))
	);
	if let Some(processed) = completion {
		let file_label = if processed == 1 { "file" } else { "files" };
		content.push_str(&format!("\ncompleted: {processed} {file_label} processed"));
	}
	content
}

fn markdown_code(value: &str) -> String {
	let escaped = value.chars().fold(String::new(), |mut escaped, character| {
		match character {
			'\n' => escaped.push_str("\\n"),
			'\r' => escaped.push_str("\\r"),
			'\t' => escaped.push_str("\\t"),
			'\u{2028}' => escaped.push_str("\\u{2028}"),
			'\u{2029}' => escaped.push_str("\\u{2029}"),
			_ => escaped.push(character),
		}
		escaped
	});
	let backtick_run = escaped
		.split(|character| character != '`')
		.map(str::len)
		.max()
		.unwrap_or_default();
	let delimiter = "`".repeat(backtick_run + 1);
	let needs_padding = !escaped.trim().is_empty() && (escaped.starts_with(' ') || escaped.ends_with(' '));
	if needs_padding {
		format!("{delimiter} {escaped} {delimiter}")
	} else {
		format!("{delimiter}{escaped}{delimiter}")
	}
}

pub(super) async fn set_pin_patch(
	scope: &RunScope,
	name: &str,
	kind: Option<&str>,
	ord: Option<f64>,
	content: Arc<str>,
) {
	scope
		.set_pin(AipPinSet {
			id: Uuid::now_v7(),
			run_id: scope.id(),
			name: name.to_owned(),
			label: None,
			ord,
			kind: kind.map(str::to_owned),
			content: Some(content),
		})
		.await;
}

async fn report_items(reporter: &FetchReporter, output: &grabr::FetchOutcome) {
	// Grabr returns item outcomes together; do not infer individual source URLs from destination paths.
	for files in output.files.chunks(LOG_BATCH_SIZE) {
		let files = files.iter().cloned().map(project_fetched_file);
		reporter.reconcile_files(&output.source, output.dest_dir.as_str(), files).await;
	}
	reporter.flush_pending().await;
}

pub(super) fn fetch_log_entry(source: &str, dest_dir: &str, file: &AipGrabFetchedFile) -> RunLogEntry {
	RunLogEntry {
		kind: Some("grab.fetch".to_owned()),
		key: Some(source.to_owned()),
		status: Some(fetch_log_status(file.status).to_owned()),
		data: Some(Arc::new(json!({
			"dest_dir": dest_dir,
			"file": file,
		}))),
		..RunLogEntry::default()
	}
}

fn fetch_log_status(status: AipGrabFileStatus) -> &'static str {
	match status {
		AipGrabFileStatus::Added
		| AipGrabFileStatus::Updated
		| AipGrabFileStatus::Adopted
		| AipGrabFileStatus::Removed => "ok",
		AipGrabFileStatus::Unchanged | AipGrabFileStatus::Retained => "skipped",
		AipGrabFileStatus::Conflict => "failed",
		AipGrabFileStatus::Unknown => "unknown",
	}
}

// endregion: --- Support

// region:    --- Tests

#[cfg(test)]
mod tests {
	type Result<T> = core::result::Result<T, Box<dyn std::error::Error>>;

	use super::super::fetch_types::AipGrabConflictReason;
	use super::*;

	#[test]
	fn test_aip_grab_grab_run_fetch_log_entry_status_mapping() -> Result<()> {
		// -- Setup & Fixtures
		let file = |status| AipGrabFetchedFile {
			path: "docs/guide.md".to_owned(),
			size: 42,
			status,
			conflict: None,
		};

		// -- Exec & Check
		for (status, expected) in [
			(AipGrabFileStatus::Added, "ok"),
			(AipGrabFileStatus::Updated, "ok"),
			(AipGrabFileStatus::Adopted, "ok"),
			(AipGrabFileStatus::Removed, "ok"),
			(AipGrabFileStatus::Unchanged, "skipped"),
			(AipGrabFileStatus::Retained, "skipped"),
			(AipGrabFileStatus::Conflict, "failed"),
			(AipGrabFileStatus::Unknown, "unknown"),
		] {
			let entry = fetch_log_entry("https://example.test/source", "/work/dest", &file(status));

			assert_eq!(entry.kind.as_deref(), Some("grab.fetch"));
			assert_eq!(entry.key.as_deref(), Some("https://example.test/source"));
			assert_eq!(entry.status.as_deref(), Some(expected));

			let data = entry.data.as_deref().ok_or("Should carry log data")?;
			assert_eq!(data["dest_dir"], "/work/dest");
			assert_eq!(data["file"]["path"], "docs/guide.md");
			assert_eq!(data["file"]["size"], 42);
		}

		Ok(())
	}

	#[test]
	fn test_aip_grab_grab_run_fetch_log_entry_preserves_conflict_details() -> Result<()> {
		// -- Setup & Fixtures
		let file = AipGrabFetchedFile {
			path: "docs/guide.md".to_owned(),
			size: 42,
			status: AipGrabFileStatus::Conflict,
			conflict: Some(AipGrabConflictReason::LocallyModified),
		};

		// -- Exec
		let entry = fetch_log_entry("source-identity", "/work/dest", &file);

		// -- Check
		assert_eq!(entry.status.as_deref(), Some("failed"));
		let data = entry.data.as_deref().ok_or("Should carry log data")?;
		assert_eq!(data["dest_dir"], "/work/dest");
		assert_eq!(data["file"]["path"], "docs/guide.md");
		assert_eq!(data["file"]["status"], "conflict");
		assert_eq!(data["file"]["conflict"], "locally_modified");

		Ok(())
	}

	#[test]
	fn test_aip_grab_grab_run_render_info_escapes_markdown_metadata() -> Result<()> {
		// -- Setup & Fixtures
		let source = "https://example.test/a`b\nc";
		let dest_dir = "dir **&`\nchild";

		// -- Exec
		let info = render_info(Some(source), Some(dest_dir), Some(2));

		// -- Check
		assert_eq!(
			info,
			"source: ``https://example.test/a`b\\nc``\ndest: ``dir **&`\\nchild``\ncompleted: 2 files processed"
		);
		assert_eq!(
			render_info(None, None, Some(1)),
			"source: `pending`\ndest: `pending`\ncompleted: 1 file processed"
		);

		Ok(())
	}

	#[tokio::test]
	async fn test_aip_grab_grab_run_reconcile_entries_deduplicates_and_fills_gaps() -> Result<()> {
		// -- Setup & Fixtures
		let lifecycle = crate::event::exec_lifecycle::ExecLifecycle::start(Uuid::now_v7(), None, None).await;
		let reporter = FetchReporter::new(lifecycle.scope());
		let file = |path: &str| AipGrabFetchedFile {
			path: path.to_owned(),
			size: 1,
			status: AipGrabFileStatus::Added,
			conflict: None,
		};

		// -- Exec
		reporter.report_file("safe-source", "/resolved/dest", file("b.md")).await;
		reporter.report_file("safe-source", "/resolved/dest", file("d.md")).await;
		reporter.report_file("safe-source", "/resolved/dest", file("b.md")).await;
		reporter
			.reconcile_files(
				"safe-source",
				"/resolved/dest",
				["a.md", "b.md", "c.md", "d.md", "e.md"].into_iter().map(file),
			)
			.await;

		// -- Check
		let state = reporter.state.lock().await;
		let mut paths = state.reported_paths.iter().cloned().collect::<Vec<_>>();
		paths.sort();
		assert_eq!(paths, ["a.md", "b.md", "c.md", "d.md", "e.md"]);
		assert_eq!(state.processed, 5);
		assert!(state.pending_logs.is_empty());

		Ok(())
	}

	#[tokio::test]
	async fn test_aip_grab_grab_run_reconcile_empty_and_multiple_log_batches() -> Result<()> {
		// -- Setup & Fixtures
		let lifecycle = crate::event::exec_lifecycle::ExecLifecycle::start(Uuid::now_v7(), None, None).await;
		let reporter = FetchReporter::new(lifecycle.scope());
		let file = |index: usize| AipGrabFetchedFile {
			path: format!("file-{index}.txt"),
			size: 1,
			status: AipGrabFileStatus::Added,
			conflict: None,
		};

		// -- Exec
		reporter.reconcile_files("safe-source", "/resolved/dest", Vec::new()).await;
		reporter
			.reconcile_files("safe-source", "/resolved/dest", (0..(LOG_BATCH_SIZE * 2 + 3)).map(file))
			.await;

		// -- Check
		let state = reporter.state.lock().await;
		assert_eq!(state.processed, LOG_BATCH_SIZE * 2 + 3);
		assert_eq!(state.reported_paths.len(), LOG_BATCH_SIZE * 2 + 3);
		assert!(state.pending_logs.is_empty());

		Ok(())
	}
}

// endregion: --- Tests
