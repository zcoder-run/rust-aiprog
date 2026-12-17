//! Public exec event channel and payload types.
//!
//! The endpoints wrap the crate-internal bounded MPSC channel. Hosts must
//! drain the receiver concurrently with script execution. Waiting for
//! completion before reading can fill the bounded queue and stall the exec.
//! Both receive modes drain buffered events before returning `None`.

// region:    --- Modules

mod aip_air;
mod aip_exec_event;
mod aip_pin_delete;
mod aip_pin_set;
mod aip_run;
mod aip_run_log;
mod exec_channel;
mod exec_send_error;

pub use aip_air::*;
pub use aip_exec_event::*;
pub use aip_pin_delete::*;
pub use aip_pin_set::*;
pub use aip_run::*;
pub use aip_run_log::*;
pub use exec_channel::*;
pub use exec_send_error::*;

// endregion: --- Modules
