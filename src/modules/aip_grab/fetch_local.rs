use super::fetch_types::{
	AipGrabFetchOptions, AipGrabFetchOutput, params_table, project_fetch_result, required_string,
};
use crate::modules::{DirContext, DirPolicyError};
use crate::registry::{HandlerError, HandlerResult};
use crate::{AipFromLua, AipParams, HandlerCallContext};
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
			base_dir: super::fetch_types::optional_string(table, "base_dir")?,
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

	if source_is_symlink {
		return Err(HandlerError::custom(
			"[GRAB_FETCH_FAILED] Explicit symbolic-link sources are not supported",
		));
	}

	let fetch_params = grabr::FetchLocalParams::new(source, dest_dir.clone())
		.with_options(params.options.into_grabr_options());
	let result = grabr::fetch_local(fetch_params)
		.await
		.map_err(|_| HandlerError::custom("[GRAB_FETCH_FAILED] Local fetch failed"))?;

	Ok(project_fetch_result(result, dest_dir))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::modules::{AbsolutePathPolicy, PathPolicy};
	use crate::running_context::{RunningContext, RunningContextHandle};
	use simple_fs::SPath;
	use tempfile::TempDir;

	type TestResult<T> = core::result::Result<T, Box<dyn std::error::Error>>;

	fn call_context(read_root: &Path, write_root: &Path) -> TestResult<HandlerCallContext> {
		let read_root = SPath::from_std_path(read_root)?;
		let write_root = SPath::from_std_path(write_root)?;
		let read_policy = PathPolicy::new([read_root.clone()], AbsolutePathPolicy::Allow)?;
		let write_policy = PathPolicy::new([write_root], AbsolutePathPolicy::Allow)?;
		let dir_context = DirContext::new(read_root, read_policy, write_policy)?;
		let mut running = RunningContext::default();
		running.insert(dir_context);
		Ok(HandlerCallContext::new(RunningContextHandle::new(running)))
	}

	fn params(path: String, dest_dir: String, base_dir: Option<String>) -> AipGrabFetchLocalParams {
		AipGrabFetchLocalParams {
			path,
			dest_dir,
			base_dir,
			options: AipGrabFetchOptions::default(),
		}
	}

	#[tokio::test]
	async fn local_file_sync_tracks_repeats_and_preserves_conflicts() -> TestResult<()> {
		let root = TempDir::new()?;
		let workspace = root.path().join("workspace");
		let destination = workspace.join("destination");
		std::fs::create_dir_all(&destination)?;
		std::fs::write(workspace.join("source.txt"), "source version one")?;
		let call_ctx = call_context(root.path(), root.path())?;

		let request = || {
			params(
				"source.txt".to_string(),
				"destination".to_string(),
				Some("workspace".to_string()),
			)
		};

		let first = aip_grab_fetch_local_handler(call_ctx.clone(), request()).await?;
		assert_eq!(first.files.len(), 1);
		assert_eq!(first.files[0].status, super::super::fetch_types::AipGrabFileStatus::Added);
		assert_eq!(
			std::fs::read_to_string(destination.join("source.txt"))?,
			"source version one"
		);

		let second = aip_grab_fetch_local_handler(call_ctx.clone(), request()).await?;
		assert_eq!(
			second.files[0].status,
			super::super::fetch_types::AipGrabFileStatus::Unchanged
		);

		std::fs::write(destination.join("source.txt"), "local edit")?;
		std::fs::write(workspace.join("source.txt"), "source version two")?;
		let third = aip_grab_fetch_local_handler(call_ctx, request()).await?;
		assert_eq!(
			third.files[0].status,
			super::super::fetch_types::AipGrabFileStatus::Conflict
		);
		assert_eq!(
			third.files[0].conflict,
			Some(super::super::fetch_types::AipGrabConflictReason::LocallyModified)
		);
		assert_eq!(
			std::fs::read_to_string(destination.join("source.txt"))?,
			"local edit"
		);

		Ok(())
	}

	#[tokio::test]
	async fn local_directory_sync_filters_and_obeys_separate_policies() -> TestResult<()> {
		let read_root = TempDir::new()?;
		let write_root = TempDir::new()?;
		let outside_root = TempDir::new()?;
		let source_dir = read_root.path().join("source");
		let destination = write_root.path().join("destination");
		std::fs::create_dir_all(&source_dir)?;
		std::fs::create_dir_all(&destination)?;
		std::fs::write(source_dir.join("b.md"), "b")?;
		std::fs::write(source_dir.join("a.md"), "a")?;
		std::fs::write(source_dir.join("ignored.txt"), "ignored")?;
		let call_ctx = call_context(read_root.path(), write_root.path())?;

		let mut request = params(
			source_dir.to_string_lossy().into_owned(),
			destination.to_string_lossy().into_owned(),
			None,
		);
		request.options.include = Some(super::super::fetch_types::AipGrabPatterns::Single(
			"*.md".to_string(),
		));

		let result = aip_grab_fetch_local_handler(call_ctx.clone(), request).await?;
		let paths = result.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>();
		assert_eq!(paths, vec!["a.md", "b.md"]);
		assert_eq!(
			std::fs::read_to_string(destination.join("a.md"))?,
			"a"
		);
		assert!(!destination.join("ignored.txt").exists());

		let outside_source = outside_root.path().join("outside.txt");
		std::fs::write(&outside_source, "outside")?;
		let denied_source = aip_grab_fetch_local_handler(
			call_ctx.clone(),
			params(
				outside_source.to_string_lossy().into_owned(),
				destination.to_string_lossy().into_owned(),
				None,
			),
		)
		.await
		.err()
		.ok_or("Expected the read policy to reject an outside source")?;
		assert!(denied_source.to_string().contains("[PATH_POLICY_DENIED]"));

		let denied_destination = read_root.path().join("not-writable");
		std::fs::create_dir_all(&denied_destination)?;
		let denied_destination_error = aip_grab_fetch_local_handler(
			call_ctx,
			params(
				source_dir.to_string_lossy().into_owned(),
				denied_destination.to_string_lossy().into_owned(),
				None,
			),
		)
		.await
		.err()
		.ok_or("Expected the write policy to reject an outside destination")?;
		assert!(denied_destination_error
			.to_string()
			.contains("[PATH_POLICY_DENIED]"));

		Ok(())
	}

	#[cfg(unix)]
	#[tokio::test]
	async fn explicitly_requested_source_symlink_is_rejected() -> TestResult<()> {
		use std::os::unix::fs::symlink;

		let root = TempDir::new()?;
		let destination = root.path().join("destination");
		std::fs::create_dir_all(&destination)?;
		let source = root.path().join("source.txt");
		std::fs::write(&source, "source")?;
		let link = root.path().join("source-link.txt");
		symlink(&source, &link)?;
		let call_ctx = call_context(root.path(), root.path())?;

		let error = aip_grab_fetch_local_handler(
			call_ctx,
			params(
				link.to_string_lossy().into_owned(),
				destination.to_string_lossy().into_owned(),
				None,
			),
		)
		.await
		.err()
		.ok_or("Expected an explicitly requested symbolic link to be rejected")?;

		assert!(error.to_string().contains("symbolic-link"));
		assert!(!destination.join("source-link.txt").exists());

		Ok(())
	}
}
