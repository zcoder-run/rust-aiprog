use aiprog::{AipRegistry, RunningContext, ScriptEngine};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	let engine = ScriptEngine::builder()
		.with_registry(AipRegistry::from_aip_modules()?)
		.build()?;

	let result = engine
		.exec(
			r#"
			aip.grab.fetch_web({
				url = "https://britesnow.com/",
				dest_dir = "examples/.out/c06-grab/",
				html_to_md = true
			})

			aip.grab.fetch_web({
				url = "https://docs.rs/crate/genai/latest/download",
				dest_dir = "examples/.out/c06-grab/",
				html_to_md = true
			})
			"#,
			RunningContext::default(),
		)
		.await?
		.result?;

	println!("{result:#?}");

	Ok(())
}
