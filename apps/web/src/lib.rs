//! Salve's browser entry point. See `static/` for the page and `js/` for the platform bridge.

#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod webm;

#[cfg(target_family = "wasm")]
mod js;
#[cfg(target_family = "wasm")]
mod platform;
#[cfg(target_family = "wasm")]
mod start;
