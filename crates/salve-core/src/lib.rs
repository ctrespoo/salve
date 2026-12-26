//! Núcleo do Salve: implementa o contrato de `salve-api` sobre o matrix-rust-sdk.
//!
//! A casca monta um [`Config`] e chama [`start`]. No Windows o núcleo roda em uma thread própria;
//! na Web, na própria thread da página. Detalhes em `crates/salve-core/README.md`.

#![recursion_limit = "256"]

mod account;
mod actor;
mod auth;
mod calls;
mod config;
mod error;
mod formatted;
mod manage;
mod media;
mod mentions;
mod messages;
mod notify;
mod people;
mod presence;
mod queue;
mod reaction;
mod rooms;
mod runtime;
mod search;
mod secrets;
mod security;
mod session;
mod spaces;
mod timeline;

pub use config::{CallEngineHandle, CallSetup, Config, DefaultChannels, OAuthRedirect};
pub use runtime::{OAUTH_CHANNEL, TAB_LOCKED, start};
#[cfg(not(target_family = "wasm"))]
pub use runtime::{Shutdown, start_with_shutdown};
#[cfg(target_family = "wasm")]
pub use secrets::BrowserSecrets;
#[cfg(windows)]
pub use secrets::DpapiSecrets;
pub use secrets::SecretStore;
