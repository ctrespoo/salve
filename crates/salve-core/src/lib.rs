//! Salve's implementation of the `salve-api` contract using matrix-rust-sdk.
//!
//! Clients provide [`Config`] and call [`start`]. The core runs on a dedicated thread on Windows and on the
//! page thread on the Web. See `crates/salve-core/README.md`.

#![recursion_limit = "256"]

mod account;
mod activity;
mod actor;
mod auth;
mod bookmarks;
mod calls;
mod config;
mod contacts;
mod delivery;
mod directory;
mod directory_admin;
mod drafts;
mod error;
mod formatted;
mod keywords;
mod manage;
mod media;
mod mentions;
mod messages;
mod notes;
mod notify;
mod people;
mod polls;
mod presence;
mod profile;
mod profile_media;
mod queue;
mod reaction;
mod recognition;
mod rooms;
mod runtime;
mod search;
mod secrets;
mod security;
mod session;
mod social;
mod space_edit;
mod spaces;
mod spoilers;
mod stickers;
mod timeline;
mod typing;

pub use config::{CallEngineHandle, CallSetup, Config, OAuthRedirect};
pub use runtime::{OAUTH_CHANNEL, start};
#[cfg(not(target_family = "wasm"))]
pub use runtime::{Shutdown, start_with_shutdown};
#[cfg(target_family = "wasm")]
pub use secrets::BrowserSecrets;
#[cfg(windows)]
pub use secrets::DpapiSecrets;
pub use secrets::SecretStore;
