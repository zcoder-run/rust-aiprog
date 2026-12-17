//! Internal event infrastructure for AIProg.

// region:    --- Modules

pub(crate) mod base;
mod exec_event;
pub(crate) mod exec_lifecycle;

pub use exec_event::*;

// endregion: --- Modules
