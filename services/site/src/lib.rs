//! Servidor do site do Salve: aplicativo Web, instalador e feed de atualização do Windows.

mod config;
mod router;

pub use config::Config;
pub use router::router;
