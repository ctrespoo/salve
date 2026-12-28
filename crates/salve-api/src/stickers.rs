//! Matrix image packs. UI selections contain opaque media handles, never
//! encryption keys or arbitrary remote addresses.
use crate::{MediaId, RoomId, Upload};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StickerPackId {
    pub room: RoomId,
    pub key: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickerPack {
    pub id: StickerPackId,
    pub title: Option<Arc<str>>,
    pub attribution: Option<Arc<str>>,
    pub enabled_globally: bool,
    pub items: Arc<[PackSticker]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackSticker {
    pub shortcode: Arc<str>,
    pub description: Arc<str>,
    pub preview: MediaId,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StickerSource {
    /// A still image. The sender removes metadata and limits both dimensions.
    Image { file: Upload, description: Arc<str> },
    /// Recheck the selected image against the pack before sending.
    Pack { pack: StickerPackId, item: PackSticker },
}
