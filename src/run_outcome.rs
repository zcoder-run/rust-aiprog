use crate::RunningContext;

/// The result of one script execution together with its recovered context.
#[derive(Debug)]
pub struct AipExecOutcome<T = serde_json::Value, E = crate::Error> {
	pub result: core::result::Result<T, E>,
	pub context: RunningContext,
}

/// Construction and decomposition.
impl<T, E> AipExecOutcome<T, E> {
	pub fn new(result: core::result::Result<T, E>, context: RunningContext) -> Self {
		Self { result, context }
	}

	pub fn into_parts(self) -> (core::result::Result<T, E>, RunningContext) {
		(self.result, self.context)
	}
}
