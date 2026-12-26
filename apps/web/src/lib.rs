//! Casca web do Salve. Os arquivos da página ficam em `static/` e a ponte em `js/`.

#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod webm;

#[cfg(target_family = "wasm")]
mod js;
#[cfg(target_family = "wasm")]
mod platform;
#[cfg(target_family = "wasm")]
mod start;
