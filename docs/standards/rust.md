# Rust backend standards

These apply to `src/grab-it/src-tauri/`. Each feature has its own module in `src/`, and `lib.rs` wires them into the app.

## Commands

- A `#[tauri::command]` lives in the module it belongs to. Give it `#[specta::specta]` as well, and list it in `specta_builder` in `lib.rs`, or the page cannot reach it.
- Derive `specta::Type` on every struct and enum a command sends or receives. Then run `npm run bindings` from `src/grab-it` and commit the result; `cargo test` fails until you do. Two types may not share a name in the bindings: give one a `#[serde(rename = "...")]`.
- A command that sends or receives raw bytes goes in `byte_commands!` in `lib.rs` instead, because Specta cannot describe it. Send bytes as `tauri::ipc::Response`, never as a JSON array.
- Commands return `Result<T, String>` with a message the page can show. Inside a module, use a typed error (such as `LibraryResult`) and convert it at the command.
- Check every argument before using it, such as `factor.is_finite() && factor > 0.0` in `pin_zoom`. The page is not trusted.
- Name handles through the `crate::rt` aliases (`AppHandle`, `WebviewWindow`), never `tauri::AppHandle` or `tauri::Wry`. Tests swap in Tauri's mock runtime through them.

## Windows and threads

- A new window label must match a pattern in `capabilities/*.json`, or its page cannot listen for events or be dragged. Add a permission only to the capability of the window that needs it.
- Never create a window on the main thread inside a synchronous command or event callback: Windows deadlocks. See [capture](../architecture/capture.md#rules-for-every-window).
- Never block the main thread with encoding, file access or OCR. The overlay has to appear at once.

## Platforms

- Put platform code behind `#[cfg(target_os = "...")]` with a `#[cfg(not(...))]` fallback, so that Windows, macOS and Linux all compile.
- Wayland is a run-time case (`WAYLAND_DISPLAY`). A feature that cannot work there must say so rather than fail quietly.

## Style

- `cargo fmt` and `cargo clippy --all-targets -- -D warnings` must be clean.
- Tests go in `#[cfg(test)] mod tests` at the bottom of their module and need no network or display. The exception is `src/ipc_tests.rs`, which calls commands through Tauri's IPC. Mark a test that needs a display or an ffmpeg with libx264 `#[ignore = "why"]` and add it to the "Test Rust with ffmpeg and X11" step in `ci.yml`, or nothing runs it.
- Debug switches are `GRAB_IT_*` environment variables. Document a new one in the subsystem's page in `docs/architecture/`.
