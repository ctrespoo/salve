# Vendored dependencies

## GPUI Web

[gpui_platform_web 0.3.0](https://crates.io/crates/gpui_platform_web/0.3.0) comes from [GPUI](https://github.com/zed-industries/gpui) under [Apache 2.0](gpui_platform_web/LICENSE-APACHE). The workspace selects this copy through `[patch.crates-io]`.

The browser renderer normally relies on embedded fonts. Salve extends the Canvas fallback for emoji to missing characters in other writing systems, including CJK, Arabic, Hebrew, Thai and symbols. Search for `Salve:` in [canvas_fallback.rs](gpui_platform_web/src/canvas_fallback.rs) and [run_replacements.rs](gpui_platform_web/src/run_replacements.rs) for the local changes.

In scripts with contextual shaping or reordering, including Arabic and Devanagari, the fallback renders an entire word as one unit. A very long word is split into pieces that fit the Canvas raster limit. Cursor movement and wrapping can therefore operate on a whole word or piece. Lines that run right to left are measured and widened from left to right. Test text entry, selection and line breaking on the Web before adding a locale.

The hidden input in [events.rs](gpui_platform_web/src/events.rs) is a textarea. An Enter key press that GPUI receives is cancelled in the browser, so it is not delivered a second time as a line break, and pasted line breaks become LF to match the textarea's offsets, both in the paste event and in the clipboard read in [platform.rs](gpui_platform_web/src/platform.rs).

Salve also keeps the browser layout in CSS pixels in [window.rs](gpui_platform_web/src/window.rs). The renderer applies the screen density to the drawing buffer only. A browser can report inconsistent device-pixel boxes when emulating a high-density screen. When a GPU texture limit is reached, both axes use the same reduced scale. The full layout and touch targets stay in view. The site test covers phone densities and rotation.

When neither WebGPU nor WebGL2 starts, [platform.rs](gpui_platform_web/src/platform.rs) also dispatches a `salve-graphics-failed` event on the window. Graphics start after the WebAssembly module has loaded, and the loading screen covers the renderer's own message. [boot.js](../apps/web/static/boot.js) listens for the event and offers a retry.

[Cargo.toml](gpui_platform_web/Cargo.toml) differs from the published manifest. It restores the `gpui` and `gpui_util` dev-dependencies that publishing strips, which the tests need on the host, and drops the `web-sys` features that only the removed device-pixel sizing used.

`vendor` is outside the workspace, so `cargo test --workspace` skips these tests and the Windows CI job runs them in a separate step. After changing the copy, run them from the repository root. Copying the workspace lockfile first keeps the versions Salve ships.

```sh
cp Cargo.lock vendor/gpui_platform_web/
cargo test --manifest-path vendor/gpui_platform_web/Cargo.toml --target-dir target/vendor --lib
```

When upgrading GPUI, check whether upstream supports equivalent fallback, shaping and viewport sizing. If so, remove the patch and the copy together. Otherwise reapply the documented changes to a clean upstream version and preserve the license and upstream notices.
