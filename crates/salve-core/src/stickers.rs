//! Stickers from Matrix image packs and from the user's own images.
use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::{parse_event, parse_room},
    media, rooms,
    session::Session,
};
use matrix_sdk::{
    Room, RoomState,
    room::reply::{EnforceThread, Reply},
    ruma::{
        UInt,
        events::{
            MessageLikeEventType,
            room::{
                ImageInfo,
                image_pack::ImagePackImage,
                message::{AddMentions, Relation, RoomMessageEventContentWithoutRelation},
            },
            sticker::{StickerEventContent, StickerMediaSource},
        },
    },
};
use matrix_sdk_ui::{
    image_packs::{self, ImagePack},
    spaces::SpaceService,
};
use salve_api::{
    EventId, Failure, FailureKind, Outcome, PackSticker, RoomId, StickerPack, StickerPackId, StickerSource,
};
use std::{io::Cursor, rc::Rc, sync::Arc};

fn invalid_sticker() -> Failure {
    Failure::new(FailureKind::InvalidSticker, "Invalid sticker or unavailable image pack")
}

pub(crate) fn label(text: &str) -> Option<Arc<str>> {
    let text = text.trim();
    (!text.is_empty()
        && text.len() <= 1024
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')))
    .then(|| text.into())
}

fn matches(pack: &ImagePack, id: &StickerPackId) -> bool {
    pack.room_id.as_str() == id.room.as_str() && pack.state_key == id.key.as_ref() && pack.is_sticker_pack()
}

impl Session {
    async fn available_packs(&self, room: &Room) -> Result<Vec<ImagePack>> {
        if room.state() != RoomState::Joined {
            return Err(invalid_sticker());
        }
        // Start the SDK's Space graph only when the first picker opens.
        let spaces = self.image_spaces.get_or_init(|| SpaceService::new(self.client.clone())).await;
        image_packs::available_image_packs(room, spaces).await.map_err(error::unexpected)
    }

    fn pack_item(&self, code: &str, image: &ImagePackImage) -> Option<PackSticker> {
        if !image.url.is_valid() || code.trim() != code {
            return None;
        }
        let shortcode = label(code)?;
        let description = image.body.as_deref().and_then(label).unwrap_or_else(|| Arc::clone(&shortcode));
        Some(PackSticker { shortcode, description, preview: self.media.sticker(&image.url) })
    }

    pub(crate) async fn sticker_packs(&self, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        let result = self
            .available_packs(&room)
            .await?
            .into_iter()
            .filter(ImagePack::is_sticker_pack)
            .filter_map(|pack| {
                let items: Vec<_> = pack
                    .content
                    .images
                    .iter()
                    .filter_map(|(code, image)| self.pack_item(code, image))
                    .collect();
                (!items.is_empty()).then(|| StickerPack {
                    id: StickerPackId {
                        room: RoomId::new(pack.room_id.as_str()),
                        key: pack.state_key.into(),
                    },
                    title: pack.content.pack.display_name.as_deref().and_then(label),
                    attribution: pack.content.pack.attribution.as_deref().and_then(label),
                    enabled_globally: pack.is_enabled_globally,
                    items: items.into(),
                })
            })
            .collect();
        Ok(Outcome::StickerPacks(result))
    }

    pub(crate) async fn enable_sticker_pack(
        &self,
        id: &RoomId,
        pack: &StickerPackId,
        enabled: bool,
    ) -> Result<Outcome> {
        let room = self.room(id)?;
        if !self.available_packs(&room).await?.iter().any(|p| matches(p, pack)) {
            return Err(invalid_sticker());
        }
        let source = parse_room(&pack.room)?;
        self.client
            .account()
            .set_image_pack_enabled_globally(&source, &pack.key, enabled)
            .await
            .map_err(error::sdk)?;
        Ok(Outcome::Done)
    }

    // Re-resolve the shortcode so a replaced image cannot silently be sent.
    async fn pack_content(
        &self,
        room: &Room,
        pack: &StickerPackId,
        item: &PackSticker,
    ) -> Result<StickerEventContent> {
        let mut current = self
            .available_packs(room)
            .await?
            .into_iter()
            .find(|p| matches(p, pack))
            .ok_or_else(invalid_sticker)?;
        let image = current.content.images.remove(item.shortcode.as_ref()).ok_or_else(invalid_sticker)?;
        if self.pack_item(&item.shortcode, &image).as_ref() != Some(item) {
            return Err(invalid_sticker());
        }
        Ok(StickerEventContent::new(item.description.to_string(), image.info.unwrap_or_default(), image.url))
    }

    async fn upload_sticker(
        &self,
        room: &Room,
        bytes: Arc<[u8]>,
        description: &str,
    ) -> Result<StickerEventContent> {
        let name = label(description).ok_or_else(invalid_sticker)?;
        #[cfg(not(target_family = "wasm"))]
        let image =
            tokio::task::spawn_blocking(move || normalize(&bytes)).await.map_err(error::unexpected)?;
        #[cfg(target_family = "wasm")]
        let image = normalize(&bytes);
        let (data, info) = image.ok_or_else(invalid_sticker)?;
        media::check_size(&self.client, data.len()).await?;
        let encryption = room.latest_encryption_state().await.map_err(error::sdk)?;
        if encryption.is_unknown() {
            return Err(Failure::new(FailureKind::Offline, "Room encryption is not known"));
        }
        let source = if encryption.is_encrypted() {
            let file = self.client.upload_encrypted_file(&mut data.as_slice()).await.map_err(error::sdk)?;
            StickerMediaSource::Encrypted(Box::new(file))
        } else {
            let file = self.client.media().upload(&mime::IMAGE_PNG, data, None).await.map_err(error::sdk)?;
            StickerMediaSource::Plain(file.content_uri)
        };
        Ok(StickerEventContent::with_source(name.to_string(), info, source))
    }

    pub(crate) async fn sticker_room(&self, id: &RoomId) -> Result<Room> {
        let room = self.writable_room(id)?;
        if room.state() != RoomState::Joined
            || !rooms::power_levels(&room)
                .await
                .user_can_send_message(self.own_user()?, MessageLikeEventType::Sticker)
        {
            return Err(Failure::new(FailureKind::PermissionDenied, "Stickers are disabled for this member"));
        }
        Ok(room)
    }

    pub(crate) async fn send_sticker(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        source: StickerSource,
        reply_to: Option<&EventId>,
    ) -> Result<Outcome> {
        let room = self.sticker_room(id).await?;
        let reply = reply_to.map(parse_event).transpose()?;
        let mut content = match source {
            StickerSource::Image { file, description } => {
                self.upload_sticker(&room, file.bytes, &description).await?
            }
            StickerSource::Pack { pack, item } => self.pack_content(&room, &pack, &item).await?,
        };
        // The typed sticker content has no `m.mentions`.
        let mut extra = serde_json::Map::new();
        if let Some(event_id) = reply {
            // Reply as a text message does: stay in the thread and mention the sender.
            let reply = Reply {
                event_id,
                enforce_thread: EnforceThread::MaybeThreaded,
                add_mentions: AddMentions::Yes,
            };
            let text = RoomMessageEventContentWithoutRelation::text_plain("");
            let message = room.make_reply_event(text, reply).await.map_err(error::unexpected)?;
            content.relates_to = match message.relates_to {
                Some(Relation::Reply(reply)) => Some(Relation::Reply(reply)),
                Some(Relation::Thread(thread)) => Some(Relation::Thread(thread)),
                _ => None,
            };
            if let Some(mentions) = message.mentions {
                let mentions = serde_json::to_value(mentions).map_err(error::unexpected)?;
                extra.insert("m.mentions".into(), mentions);
            }
        }
        let room = self.writable_room(id)?;
        self.show_latest(ctx, id).await?;
        let shown = self.shown(id)?;
        let queue = room.send_queue();
        queue.send(content.into()).with_extra_content(extra).await.map_err(error::unexpected)?;
        shown.wait().await;
        Ok(Outcome::Done)
    }
}

// Stickers are still pictures. Apply orientation before removing camera
// metadata. Never copy the original filename or image metadata into the event.
fn normalize(bytes: &[u8]) -> Option<(Vec<u8>, ImageInfo)> {
    let mut image = media::decode(bytes, 24_000_000)?;
    if image.width().max(image.height()) > 512 {
        image = image.thumbnail(512, 512);
    }
    let mut data = Cursor::new(Vec::new());
    image.write_to(&mut data, image::ImageFormat::Png).ok()?;
    let bytes = data.into_inner();
    let mut info = ImageInfo::new();
    info.width = Some(UInt::from(image.width().div_ceil(2)));
    info.height = Some(UInt::from(image.height().div_ceil(2)));
    info.size = UInt::try_from(bytes.len() as u64).ok();
    info.mimetype = Some("image/png".into());
    Some((bytes, info))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sticker_reencodes_content_and_limits_display_size() {
        assert!(normalize(b"not an image").is_none());
        let image = image::DynamicImage::new_rgba8(1200, 600);
        let mut data = Cursor::new(Vec::new());
        image.write_to(&mut data, image::ImageFormat::Png).unwrap();
        let mut data = data.into_inner();
        data.extend_from_slice(b"private data");
        let (file, info) = normalize(&data).unwrap();
        assert!(!file.ends_with(b"private data"));
        assert_eq!(info.width, Some(UInt::from(256u16)));
        assert_eq!(info.height, Some(UInt::from(128u16)));
        let image = image::load_from_memory(&file).unwrap();
        assert_eq!((image.width(), image.height()), (512, 256));
        assert!(image.color().has_alpha());
        assert!(label("unsafe\u{202e}label").is_none());
    }
}
