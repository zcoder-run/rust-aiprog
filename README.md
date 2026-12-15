# AIProg

Crate status: AIProg is in the early design and implementation phase.

AIProg is a Rust engine for moving AI systems from tool-call chaining to program execution.

Instead of asking an AI model to choose one tool at a time, AIProg asks it to write a small, constrained Lua program. The runtime executes that program through approved, Rust-backed, sandboxed APIs.

## Simple example

```lua
local page = aip.web.get("https://example.com")
local slimmed = aip.html.slim(page)
local summary = aip.genai.exec({
	model = "gemini-3.1-flash-lite",
	message = "Summarize this page:\n---\n" .. slimmed
})

return summary
```

An AI program does not need to call an AI model to be useful. It can use any available APIs to process, transform, and format data before returning results to the caller or host application.

## APIs

AIProg is designed around natural script functions.

- `aip.*` APIs are the batteries-included APIs, inspired by AIPack.
- Rust authors can add custom APIs or namespaces.
- Tools, MCPs, services, and host functions can be exposed as script functions that AI-authored programs orchestrate.

For example, an application might expose:

- `aip.file.*`
- `aip.git.*`
- `aip.web.*`
- `aip.llm.*`
- `zc.workspace.*`
- `myapp.deploy.*`

The AI does not need to reason over raw tool schemas. It writes a program against the APIs made available for the task.

## Built-in grab module

The combined built-in registry includes `aip.grab.fetch_local` and `aip.grab.fetch_web`. `GrabModule` can also be composed independently. Both handlers synchronize content into `dest_dir` and return the stable source identity, resource kind, per-file outcomes, and aggregate statistics.

```lua
local local_result = aip.grab.fetch_local({
  path = "docs",
  dest_dir = "out/docs",
  include = "**/*.md",
})

local web_result = aip.grab.fetch_web({
  url = "https://docs.rs/gpui-component/1.0.0/gpui_component/",
  dest_dir = ".out/gpui_component/",
  html_to_md = true
})
```

`fetch_local` accepts a file or directory. Its source is resolved under the filesystem read policy, and the destination is resolved under the write policy. `base_dir` applies to relative source and destination paths. An explicitly requested symbolic link is rejected; symbolic links encountered during directory traversal are skipped.

`fetch_web` accepts an HTTP(S) URL or a supported Git locator. Its optional `base_dir` applies only to a relative destination path. `strategy` accepts `auto`, `http`, or `git`; `auto` may invoke the `git` executable. HTTP link discovery follows eligible links within the effective origin and base directory. Selecting the initial URL does not constrain redirects or Git transport. Hosts that cannot enforce outbound network and Git policy should omit `fetch_web` through registry selection.

Both handlers accept flat shared options such as `include`, `exclude`, `max_files`, `max_size`, `timeout_ms`, `concurrency`, `prune`, `adopt_existing`, `html_slim`, and `html_to_md`. `include` and `exclude` each accept a string or an array of strings. Patterns match destination-relative paths after any HTML-to-Markdown path conversion.

The result's `files` list is ordered by destination-relative path. Each entry reports its path, size, status, and optional conflict reason. Conflicts preserve the destination file and are returned as successful results. Statistics include added, updated, unchanged, adopted, retained, removed, conflicted files, and newly retrieved payload bytes.

Invalid arguments, path-policy denials, and operational failures raise Lua errors. Path-policy errors use `[PATH_POLICY_DENIED]`; fetch failures use `[GRAB_FETCH_FAILED]` without exposing upstream diagnostics. Fetches inspect destination files and store state under the destination's `.grabr/` directory. Callers must serialize operations to the same resolved destination and avoid overlapping destination trees. `fetch_s3` is not registered.

## Positioning

AIProg asks the AI to write a program using available capabilities.

It moves AI systems from chaining tool calls to orchestrating workflows as code.

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.

Copyright (c) 2026 BriteSnow, Inc.

---

[This Repo](https://github.com/zcoder-run/rust-aiprog)
