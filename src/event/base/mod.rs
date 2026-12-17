//! Crate-internal channel facade. Domain endpoints should wrap these types
//! and translate their errors before exposing them to hosts.

#![allow(dead_code, unused_imports)]

 // region:    --- Modules

mod event_base_error;
mod event_mpsc;

pub(crate) use event_base_error::{EventBaseError, EventBaseResult};
pub(crate) use event_mpsc::{MpscRx, MpscTx, SyncMpscRx, new_mpsc_bounded, new_mpsc_bounded_default};

// endregion: --- Modules
