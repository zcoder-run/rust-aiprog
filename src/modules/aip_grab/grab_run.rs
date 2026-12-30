use super::fetch_types::{AipGrabFetchOutput, AipGrabFetchedFile, AipGrabFileStatus};
use crate::event::exec_lifecycle::RunLogEntry;
use crate::registry::HandlerResult;
use crate::{AipRunStatus, HandlerCallContext};
use serde_json::json;
use std::future::Future;
use std::sync::Arc;

pub(super) async fn report_fetch<F, Fut>(call_ctx: &HandlerCallContext, fetch: F) -> HandlerResult<AipGrabFetchOutput>
where
	F: FnOnce(Option<HandlerCallContext>) -> Fut,
	Fut: Future<Output = HandlerResult<AipGrabFetchOutput>>,
{
	let Some(parent) = call_ctx.run_scope()? else {
		return fetch(None).await;
	};
	let Some(run) = parent.start_run("grab").await else {
		return fetch(None).await;
	};
	let scope = run.scope();
	let report_ctx = scope.is_reporting_available().await.then(|| call_ctx.for_run(scope.clone()));
	if let Some(report_ctx) = &report_ctx {
		set_pin_patch(
			report_ctx,
			"info",
			Some("md"),
			Some(0.0),
			render_info(None, None, None).into(),
		)
		.await;
		set_pin_patch(report_ctx, "progress", Some("txt"), Some(1.0), "0".into()).await;
	}

	let result = fetch(report_ctx.clone()).await;
	match &result {
		Ok(output) => {
			if let Some(report_ctx) = &report_ctx {
				report_items(report_ctx, output).await;
				scope.delete_pin("progress").await;
				set_pin_patch(
					report_ctx,
					"info",
					None,
					None,
					render_info(Some(&output.source), Some(&output.dest_dir), Some(output.files.len())).into(),
				)
				.await;
			}

			// An event-only serialization failure must not change the Lua result.
			let summary = report_ctx.as_ref().and_then(|_| serde_json::to_value(output).ok()).map(Arc::new);
			run.finish_with(AipRunStatus::Success, summary, None).await;
		}
		Err(error) => {
			let error = error.to_string();
			if let Some(report_ctx) = &report_ctx {
				scope.delete_pin("progress").await;
				set_pin_patch(report_ctx, "error", Some("txt"), Some(1.0), Arc::from(error.as_str())).await;
			}
			run.finish_with(AipRunStatus::Failed, None, Some(Arc::from(error))).await;
		}
	}

	result
}

pub(super) async fn report_destination(report_ctx: &HandlerCallContext, dest_dir: &str) {
	set_pin_patch(
		report_ctx,
		"info",
		None,
		None,
		render_info(None, Some(dest_dir), None).into(),
	)
	.await;
}

// region:    --- Support

const LOG_BATCH_SIZE: usize = 128;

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

async fn set_pin_patch(
	report_ctx: &HandlerCallContext,
	name: &str,
	kind: Option<&str>,
	ord: Option<f64>,
	content: Arc<str>,
) {
	let _ = report_ctx
		.set_run_pin(name.to_owned(), None, ord, kind.map(str::to_owned), Some(content))
		.await;
}

async fn report_items(report_ctx: &HandlerCallContext, output: &AipGrabFetchOutput) {
	// Grabr returns item outcomes together; do not infer individual source URLs from destination paths.
	for entries in fetch_log_batches(&output.source, &output.dest_dir, &output.files) {
		let _ = report_ctx.add_run_logs(entries).await;
	}
}

fn fetch_log_batches<'a>(
	source: &'a str,
	dest_dir: &'a str,
	files: &'a [AipGrabFetchedFile],
) -> impl Iterator<Item = Vec<RunLogEntry>> + 'a {
	files
		.chunks(LOG_BATCH_SIZE)
		.map(move |batch| batch.iter().map(|file| fetch_log_entry(source, dest_dir, file)).collect())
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

	#[test]
	fn test_aip_grab_grab_run_fetch_log_batches_preserve_outcome_order() -> Result<()> {
		// -- Setup & Fixtures
		let paths = ["b.md", "a.md", "c.md"];
		let files = paths.map(|path| AipGrabFetchedFile {
			path: path.to_owned(),
			size: 1,
			status: AipGrabFileStatus::Added,
			conflict: None,
		});

		// -- Exec
		let entries = fetch_log_batches("safe-source", "/resolved/dest", &files).flatten().collect::<Vec<_>>();

		// -- Check
		assert_eq!(entries.len(), paths.len());
		for (entry, path) in entries.iter().zip(paths) {
			let data = entry.data.as_deref().ok_or("Should carry log data")?;
			assert_eq!(data["file"]["path"], path);
		}

		Ok(())
	}

	#[test]
	fn test_aip_grab_grab_run_fetch_log_batches_empty_and_multiple() -> Result<()> {
		// -- Setup & Fixtures
		let file = |index: usize| AipGrabFetchedFile {
			path: format!("file-{index}.txt"),
			size: 1,
			status: AipGrabFileStatus::Added,
			conflict: None,
		};
		let files = (0..(LOG_BATCH_SIZE * 2 + 3)).map(file).collect::<Vec<_>>();

		// -- Exec
		let empty = fetch_log_batches("safe-source", "/resolved/dest", &[]).count();
		let batches = fetch_log_batches("safe-source", "/resolved/dest", &files).collect::<Vec<_>>();

		// -- Check
		assert_eq!(empty, 0);
		assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [LOG_BATCH_SIZE, LOG_BATCH_SIZE, 3]);
		for (entry, file) in batches.iter().flatten().zip(&files) {
			let data = entry.data.as_deref().ok_or("Should carry log data")?;
			assert_eq!(data["file"]["path"].as_str(), Some(file.path.as_str()));
		}

		Ok(())
	}
}

// endregion: --- Tests
