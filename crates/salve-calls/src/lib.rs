//! Media engine for LiveKit SFU connections, E2EE keys, capture, playback and video. The caller handles
//! MatrixRTC signaling for membership, keys and tokens.
//!
//! Create an [`Engine`] with [`Engine::new`] and retain it for the application lifetime. Use [`CallEngine`]
//! methods to send requests and observe [`EngineEvent`] for results.

mod engine;
#[cfg(windows)]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

pub use engine::*;
pub use futures_channel::mpsc::UnboundedReceiver as EngineEvents;
#[cfg(windows)]
pub use native::{Engine, VoiceDenoiser};
#[cfg(target_arch = "wasm32")]
pub use web::{E2EE_WORKER_URL, Engine};
