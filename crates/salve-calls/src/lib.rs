//! Motor de mídia das chamadas: conexões com os SFUs LiveKit, chaves E2EE, captura, reprodução
//! e vídeo. A sinalização MatrixRTC (membros, chaves, tokens) fica em quem usa este crate.
//!
//! Quem usa cria um [`Engine`] com [`Engine::new`], guarda o motor enquanto o aplicativo viver,
//! envia pedidos pelos métodos de [`CallEngine`] e lê os [`EngineEvent`]s.

mod engine;
#[cfg(windows)]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

pub use engine::*;
pub use futures_channel::mpsc::UnboundedReceiver as EngineEvents;
#[cfg(windows)]
pub use native::Engine;
#[cfg(target_arch = "wasm32")]
pub use web::{E2EE_WORKER_URL, Engine};
