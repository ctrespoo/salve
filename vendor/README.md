# Vendored dependencies

## GPUI Web

[gpui_platform_web 0.3.0](https://crates.io/crates/gpui_platform_web/0.3.0) comes from [GPUI](https://github.com/zed-industries/gpui) under [Apache 2.0](gpui_platform_web/LICENSE-APACHE). The workspace selects this copy through `[patch.crates-io]`.

The browser renderer normally relies on embedded fonts. Salve extends the Canvas fallback for emoji to missing characters in other writing systems, including CJK, Arabic, Hebrew, Thai and symbols. Search for `Salve:` in [canvas_fallback.rs](gpui_platform_web/src/canvas_fallback.rs) and [run_replacements.rs](gpui_platform_web/src/run_replacements.rs) for the local changes.

In scripts with contextual shaping or reordering, including Arabic and Devanagari, the fallback renders an entire word as one unit. Cursor movement and wrapping can therefore operate on a whole word. Test text entry, selection and line breaking on the Web before adding a locale.

When upgrading GPUI, check whether upstream supports equivalent fallback and shaping. If so, remove the patch and the copy together. Otherwise reapply the documented changes to a clean upstream version and preserve the license and upstream notices.
