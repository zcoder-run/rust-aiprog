mod fetch_local;
mod fetch_types;
mod fetch_web;
mod grab_run;

use crate::{AipModule, AipRegistryBuilder};
use aiprog_macros::register_handler;

#[derive(Debug, Clone, Copy, Default)]
pub struct GrabModule;

impl AipModule for GrabModule {
	fn register(builder: AipRegistryBuilder) -> crate::Result<AipRegistryBuilder> {
		register(builder)
	}
}

fn register(mut builder: AipRegistryBuilder) -> crate::Result<AipRegistryBuilder> {
	register_handler!(
		builder,
		"aip.grab.fetch_local",
		fetch_local::aip_grab_fetch_local_handler
	)?;
	register_handler!(builder, "aip.grab.fetch_web", fetch_web::aip_grab_fetch_web_handler)?;
	Ok(builder)
}
