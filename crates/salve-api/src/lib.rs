//! Contrato entre a interface e os serviços do Salve.
//!
//! Só há dados simples aqui: nenhum tipo do SDK Matrix, do LiveKit ou do GPUI atravessa esta
//! fronteira. A interface envia [`Command`]s e desenha os retratos recebidos em [`Event`]s.
//! Windows, Web e as futuras versões móveis implementam os mesmos contratos.

mod backend;
mod calls;
mod command;
mod event;
mod failure;
mod ids;
mod platform;
mod rooms;
mod session;
mod timeline;

pub use backend::*;
pub use calls::*;
pub use command::*;
pub use event::*;
pub use failure::*;
pub use ids::*;
pub use platform::*;
pub use rooms::*;
pub use session::*;
pub use timeline::*;
