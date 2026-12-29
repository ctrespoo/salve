//! Shared types for Salve's user interface and services.
//! The UI submits operations through [`Command`] and renders snapshots from [`Event`]. Only portable data
//! crosses this boundary. Matrix SDK, LiveKit and GPUI types stay in their respective implementations.

mod backend;
mod calls;
mod command;
mod event;
mod failure;
mod ids;
mod keywords;
mod location;
mod platform;
mod polls;
mod recognition;
mod rooms;
mod session;
pub mod spoiler;
mod stickers;
pub mod text;
mod timeline;

pub use backend::*;
pub use calls::*;
pub use command::*;
pub use event::*;
pub use failure::*;
pub use ids::*;
pub use keywords::*;
pub use location::*;
pub use platform::*;
pub use polls::*;
pub use recognition::*;
pub use rooms::*;
pub use session::*;
pub use stickers::*;
pub use timeline::*;
