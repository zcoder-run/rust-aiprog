use crate::{AipIntoLua, AipOutput, LuaExt, LuaJsonExt};
use mlua::{Lua, Table, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use simple_fs::SPath;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AipGrabPatterns {
	/// One glob pattern.
	Single(String),
	/// Multiple glob patterns.
	Multiple(Vec<String>),
}

impl AipGrabPatterns {
	pub fn into_vec(self) -> Vec<String> {
		match self {
			Self::Single(pattern) => vec![pattern],
			Self::Multiple(patterns) => patterns,
		}
	}
}

/// Shared flat options for `aip.grab` fetch handlers.
#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct AipGrabFetchOptions {
	/// Patterns selecting content to include. A leading `!` adds an exclusion.
	pub include: Option<AipGrabPatterns>,
	/// Patterns selecting content to exclude. Exclusions take precedence.
	pub exclude: Option<AipGrabPatterns>,
	/// Maximum number of selected source files.
	pub max_files: Option<usize>,
	/// Maximum aggregate size of selected source content in bytes.
	pub max_size: Option<u64>,
	/// Timeout for the entire fetch operation, in milliseconds.
	pub timeout_ms: Option<u64>,
	/// Maximum number of active retrieval tasks.
	pub concurrency: Option<usize>,
	/// Remove eligible managed files that disappeared from the source.
	pub prune: Option<bool>,
	/// Adopt existing unmanaged files only when their content matches.
	pub adopt_existing: Option<bool>,
	/// Slim HTML before saving. When omitted, slimming applies only to Markdown conversion.
	pub html_slim: Option<bool>,
	/// Convert HTML files to Markdown before saving.
	pub html_to_md: Option<bool>,
}

impl AipGrabFetchOptions {
	pub(crate) fn parse(table: &Table) -> crate::Result<Self> {
		let read_bool = |key: &str| table.x_try_get_with(key, "boolean", |value| Ok(value.x_as_bool()));
		Ok(Self {
			include: optional_patterns(table, "include")?,
			exclude: optional_patterns(table, "exclude")?,
			max_files: optional_usize(table, "max_files", 0)?,
			max_size: table.x_try_get_u64("max_size")?,
			timeout_ms: optional_positive_u64(table, "timeout_ms")?,
			concurrency: optional_usize(table, "concurrency", 1)?,
			prune: read_bool("prune")?,
			adopt_existing: read_bool("adopt_existing")?,
			html_slim: read_bool("html_slim")?,
			html_to_md: read_bool("html_to_md")?,
		})
	}

	pub(crate) fn into_grabr_options(self) -> grabr::FetchOptions {
		let mut options = grabr::FetchOptions::default();

		if let Some(include) = self.include {
			options = options.with_include(include.into_vec());
		}
		if let Some(exclude) = self.exclude {
			options = options.with_exclude(exclude.into_vec());
		}
		if let Some(max_files) = self.max_files {
			options = options.with_max_files(max_files);
		}
		if let Some(max_size) = self.max_size {
			options = options.with_max_size(max_size);
		}
		if let Some(timeout_ms) = self.timeout_ms {
			options = options.with_timeout(Duration::from_millis(timeout_ms));
		}
		if let Some(concurrency) = self.concurrency {
			options = options.with_concurrency(concurrency);
		}
		if let Some(prune) = self.prune {
			options = options.with_prune(prune);
		}
		if let Some(adopt_existing) = self.adopt_existing {
			options = options.with_adopt_existing(adopt_existing);
		}
		if let Some(html_slim) = self.html_slim {
			options = options.with_html_slim(html_slim);
		}
		if let Some(html_to_md) = self.html_to_md {
			options = options.with_html_to_md(html_to_md);
		}

		options
	}
}

/// Resource category reported by a fetch operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AipGrabResourceKind {
	WebPage,
	WebFile,
	GitRepo,
	GitTree,
	GitFile,
	S3Object,
	S3Prefix,
	LocalFile,
	LocalDir,
	Unknown,
}

/// Outcome of synchronizing a fetched path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AipGrabFileStatus {
	Added,
	Updated,
	Unchanged,
	Adopted,
	Retained,
	Removed,
	Conflict,
	Unknown,
}

/// Reason a destination path was not changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AipGrabConflictReason {
	LocallyModified,
	UnmanagedDestination,
	IncompatibleDestination,
	Unknown,
}

/// Result for one destination-relative path.
#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AipGrabFetchedFile {
	/// Path relative to the destination directory.
	pub path: String,
	/// Size of the fetched source content in bytes.
	pub size: u64,
	/// Synchronization outcome.
	pub status: AipGrabFileStatus,
	/// Present when the destination could not be synchronized.
	pub conflict: Option<AipGrabConflictReason>,
}

/// Aggregate statistics for a fetch operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AipGrabFetchStats {
	/// Number of added files.
	pub added: usize,
	/// Number of updated files.
	pub updated: usize,
	/// Number of unchanged files.
	pub unchanged: usize,
	/// Number of adopted files.
	pub adopted: usize,
	/// Number of retained files.
	pub retained: usize,
	/// Number of removed files.
	pub removed: usize,
	/// Number of conflicted files.
	pub conflicts: usize,
	/// Newly retrieved payload bytes.
	pub bytes_transferred: u64,
}

/// Result returned by a local or web synchronization operation.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AipGrabFetchOutput {
	/// Stable source identity without credentials or sensitive URL parameters.
	pub source: String,
	/// Kind of fetched resource.
	pub kind: AipGrabResourceKind,
	/// Resolved destination directory.
	pub dest_dir: String,
	/// Per-path outcomes ordered by destination-relative path.
	pub files: Vec<AipGrabFetchedFile>,
	/// Aggregate synchronization statistics.
	pub stats: AipGrabFetchStats,
}

impl AipIntoLua for AipGrabFetchOutput {
	fn into_lua(self, lua: &Lua) -> crate::Result<Value> {
		let value = serde_json::to_value(self).map_err(|error| crate::Error::custom(error.to_string()))?;
		Value::x_from_json_value(lua, value)
	}
}

impl AipOutput for AipGrabFetchOutput {}

pub(crate) fn project_fetch_result(outcome: grabr::FetchOutcome, dest_dir: SPath) -> AipGrabFetchOutput {
	let files = outcome.files.into_iter().map(project_fetched_file).collect();

	AipGrabFetchOutput {
		source: outcome.source,
		kind: project_resource_kind(outcome.kind),
		dest_dir: dest_dir.as_str().to_string(),
		files,
		stats: AipGrabFetchStats {
			added: outcome.stats.added,
			updated: outcome.stats.updated,
			unchanged: outcome.stats.unchanged,
			adopted: outcome.stats.adopted,
			retained: outcome.stats.retained,
			removed: outcome.stats.removed,
			conflicts: outcome.stats.conflicts,
			bytes_transferred: outcome.stats.bytes_transferred,
		},
	}
}

pub(crate) fn project_fetched_file(file: grabr::FetchedFile) -> AipGrabFetchedFile {
	project_fetched_file_fields(file.path.as_str(), file.size, file.status, file.conflict)
}

fn project_fetched_file_fields(
	path: &str,
	size: u64,
	status: grabr::FileStatus,
	conflict: Option<grabr::ConflictReason>,
) -> AipGrabFetchedFile {
	AipGrabFetchedFile {
		path: path.to_owned(),
		size,
		status: project_file_status(status),
		conflict: conflict.map(project_conflict_reason),
	}
}

fn project_resource_kind(kind: grabr::ResourceKind) -> AipGrabResourceKind {
	match kind {
		grabr::ResourceKind::WebPage => AipGrabResourceKind::WebPage,
		grabr::ResourceKind::WebFile => AipGrabResourceKind::WebFile,
		grabr::ResourceKind::GitRepo => AipGrabResourceKind::GitRepo,
		grabr::ResourceKind::GitTree => AipGrabResourceKind::GitTree,
		grabr::ResourceKind::GitFile => AipGrabResourceKind::GitFile,
		grabr::ResourceKind::S3Object => AipGrabResourceKind::S3Object,
		grabr::ResourceKind::S3Prefix => AipGrabResourceKind::S3Prefix,
		grabr::ResourceKind::LocalFile => AipGrabResourceKind::LocalFile,
		grabr::ResourceKind::LocalDir => AipGrabResourceKind::LocalDir,
		_ => AipGrabResourceKind::Unknown,
	}
}

fn project_file_status(status: grabr::FileStatus) -> AipGrabFileStatus {
	match status {
		grabr::FileStatus::Added => AipGrabFileStatus::Added,
		grabr::FileStatus::Updated => AipGrabFileStatus::Updated,
		grabr::FileStatus::Unchanged => AipGrabFileStatus::Unchanged,
		grabr::FileStatus::Adopted => AipGrabFileStatus::Adopted,
		grabr::FileStatus::Retained => AipGrabFileStatus::Retained,
		grabr::FileStatus::Removed => AipGrabFileStatus::Removed,
		grabr::FileStatus::Conflict => AipGrabFileStatus::Conflict,
		_ => AipGrabFileStatus::Unknown,
	}
}

fn project_conflict_reason(reason: grabr::ConflictReason) -> AipGrabConflictReason {
	match reason {
		grabr::ConflictReason::LocallyModified => AipGrabConflictReason::LocallyModified,
		grabr::ConflictReason::UnmanagedDestination => AipGrabConflictReason::UnmanagedDestination,
		grabr::ConflictReason::IncompatibleDestination => AipGrabConflictReason::IncompatibleDestination,
		_ => AipGrabConflictReason::Unknown,
	}
}

pub(crate) fn params_table(value: &Value) -> crate::Result<&Table> {
	value.as_table().ok_or_else(|| {
		crate::Error::custom(format!(
			"Params expected to be a table, but was of type '{}'",
			value.type_name()
		))
	})
}

pub(crate) fn required_string(table: &Table, key: &str) -> crate::Result<String> {
	table
		.x_try_get_utf8_string(key)?
		.ok_or_else(|| crate::Error::custom(format!("Missing required property '{key}' of type 'string'")))
}

pub(crate) fn optional_usize(table: &Table, key: &str, minimum: usize) -> crate::Result<Option<usize>> {
	let Some(value) = table.x_try_get_u64(key)? else {
		return Ok(None);
	};
	let value = usize::try_from(value).map_err(|_| crate::Error::custom(format!("Property '{key}' is too large")))?;
	if value < minimum {
		return Err(crate::Error::custom(format!(
			"Property '{key}' must be greater than or equal to {minimum}"
		)));
	}
	Ok(Some(value))
}

pub(crate) fn optional_nonnegative_i32(table: &Table, key: &str) -> crate::Result<Option<i32>> {
	let Some(value) = table.x_try_get_u64(key)? else {
		return Ok(None);
	};
	i32::try_from(value)
		.map(Some)
		.map_err(|_| crate::Error::custom(format!("Property '{key}' is too large")))
}

fn optional_positive_u64(table: &Table, key: &str) -> crate::Result<Option<u64>> {
	let value = table.x_try_get_u64(key)?;
	if value == Some(0) {
		return Err(crate::Error::custom(format!(
			"Property '{key}' must be greater than zero"
		)));
	}
	Ok(value)
}

fn optional_patterns(table: &Table, key: &str) -> crate::Result<Option<AipGrabPatterns>> {
	table.x_try_get_with(key, "string or string[]", |value| {
		if let Some(pattern) = value.x_as_lua_str() {
			return Ok(Some(AipGrabPatterns::Single(pattern.to_string())));
		}

		let Some(patterns) = value.as_table() else {
			return Ok(None);
		};

		let mut values = Vec::new();
		for pattern in patterns.clone().sequence_values::<Value>() {
			let pattern = pattern?;
			let pattern = pattern.x_as_lua_str().ok_or_else(|| {
				crate::Error::custom(format!(
					"Property '{key}' entries expected to be strings, but got type '{}'",
					pattern.type_name()
				))
			})?;
			values.push(pattern.to_string());
		}

		let mut pair_count = 0;
		for pair in patterns.clone().pairs::<Value, Value>() {
			let _ = pair?;
			pair_count += 1;
		}
		if pair_count != values.len() {
			return Err(crate::Error::custom(format!(
				"Property '{key}' expected to be a contiguous array of strings"
			)));
		}

		Ok(Some(AipGrabPatterns::Multiple(values)))
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use mlua::Lua;

	#[test]
	fn treats_null_options_as_absent_and_rejects_sparse_patterns() -> crate::Result<()> {
		let lua = Lua::new();
		let table = lua.create_table()?;
		table.set("include", Value::NULL)?;
		table.set("max_size", Value::NULL)?;
		table.set("prune", Value::NULL)?;
		let options = AipGrabFetchOptions::parse(&table)?;
		assert_eq!(options.include, None);
		assert_eq!(options.max_size, None);
		assert_eq!(options.prune, None);

		let sparse = lua
			.load("return { include = { [1] = 'one', [3] = 'three' } }")
			.eval::<Value>()?;
		let error = AipGrabFetchOptions::parse(params_table(&sparse)?)
			.err()
			.ok_or_else(|| crate::Error::custom("Expected sparse patterns to be rejected"))?;
		assert!(error.to_string().contains("contiguous array of strings"));

		Ok(())
	}

	#[test]
	fn parses_flat_options_and_preserves_explicit_false() -> crate::Result<()> {
		let lua = Lua::new();
		let value = lua
			.load(
				r#"
				return {
					include = "**/*.md",
					exclude = { "private/**", "!ignored/**" },
					max_files = 0,
					max_size = 42,
					timeout_ms = 25,
					concurrency = 3,
					prune = false,
					adopt_existing = true,
					html_slim = false,
					html_to_md = true
				}
				"#,
			)
			.eval::<Value>()?;
		let table = params_table(&value)?;
		let options = AipGrabFetchOptions::parse(table)?;

		assert_eq!(options.include, Some(AipGrabPatterns::Single("**/*.md".to_string())));
		assert_eq!(
			options.exclude,
			Some(AipGrabPatterns::Multiple(vec![
				"private/**".to_string(),
				"!ignored/**".to_string()
			]))
		);
		assert_eq!(options.max_files, Some(0));
		assert_eq!(options.max_size, Some(42));
		assert_eq!(options.timeout_ms, Some(25));
		assert_eq!(options.concurrency, Some(3));
		assert_eq!(options.prune, Some(false));
		assert_eq!(options.adopt_existing, Some(true));
		assert_eq!(options.html_slim, Some(false));
		assert_eq!(options.html_to_md, Some(true));

		Ok(())
	}

	#[test]
	fn rejects_invalid_option_shapes_and_ranges() -> crate::Result<()> {
		let lua = Lua::new();

		let invalid_concurrency = lua.load("return { concurrency = 0 }").eval::<Value>()?;
		let error = AipGrabFetchOptions::parse(params_table(&invalid_concurrency)?)
			.err()
			.ok_or_else(|| crate::Error::custom("Expected zero concurrency to be rejected"))?;
		assert!(error.to_string().contains("greater than or equal to 1"));

		let invalid_patterns = lua.load("return { include = { 'valid', 2 } }").eval::<Value>()?;
		let error = AipGrabFetchOptions::parse(params_table(&invalid_patterns)?)
			.err()
			.ok_or_else(|| crate::Error::custom("Expected a non-string pattern to be rejected"))?;
		assert!(error.to_string().contains("entries expected to be strings"));

		let invalid_timeout = lua.load("return { timeout_ms = 0 }").eval::<Value>()?;
		let error = AipGrabFetchOptions::parse(params_table(&invalid_timeout)?)
			.err()
			.ok_or_else(|| crate::Error::custom("Expected zero timeout to be rejected"))?;
		assert!(error.to_string().contains("greater than zero"));

		Ok(())
	}

	#[test]
	fn test_aip_grab_fetch_types_project_file_status_mapping() -> crate::Result<()> {
		// -- Exec & Check
		for (status, expected) in [
			(grabr::FileStatus::Added, AipGrabFileStatus::Added),
			(grabr::FileStatus::Updated, AipGrabFileStatus::Updated),
			(grabr::FileStatus::Unchanged, AipGrabFileStatus::Unchanged),
			(grabr::FileStatus::Adopted, AipGrabFileStatus::Adopted),
			(grabr::FileStatus::Retained, AipGrabFileStatus::Retained),
			(grabr::FileStatus::Removed, AipGrabFileStatus::Removed),
			(grabr::FileStatus::Conflict, AipGrabFileStatus::Conflict),
		] {
			assert_eq!(project_file_status(status), expected);
		}

		Ok(())
	}

	#[test]
	fn test_aip_grab_fetch_types_project_conflict_reason_mapping() -> crate::Result<()> {
		// -- Exec & Check
		for (reason, expected) in [
			(
				grabr::ConflictReason::LocallyModified,
				AipGrabConflictReason::LocallyModified,
			),
			(
				grabr::ConflictReason::UnmanagedDestination,
				AipGrabConflictReason::UnmanagedDestination,
			),
			(
				grabr::ConflictReason::IncompatibleDestination,
				AipGrabConflictReason::IncompatibleDestination,
			),
		] {
			assert_eq!(project_conflict_reason(reason), expected);
		}

		Ok(())
	}

	#[test]
	fn test_aip_grab_fetch_types_project_fetched_file_fields_conflict_details() -> crate::Result<()> {
		// -- Exec
		let file = project_fetched_file_fields(
			"docs/guide.md",
			42,
			grabr::FileStatus::Conflict,
			Some(grabr::ConflictReason::LocallyModified),
		);
		let clean = project_fetched_file_fields("docs/readme.md", 0, grabr::FileStatus::Added, None);

		// -- Check
		assert_eq!(file.path, "docs/guide.md");
		assert_eq!(file.size, 42);
		assert_eq!(file.status, AipGrabFileStatus::Conflict);
		assert_eq!(file.conflict, Some(AipGrabConflictReason::LocallyModified));
		assert_eq!(clean.path, "docs/readme.md");
		assert_eq!(clean.size, 0);
		assert_eq!(clean.status, AipGrabFileStatus::Added);
		assert_eq!(clean.conflict, None);

		Ok(())
	}
}
