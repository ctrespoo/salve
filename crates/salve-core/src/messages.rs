//! Enviar, editar, apagar e reagir.

use crate::{
    actor::Ctx,
    error::{self, Result},
    media, mentions,
    session::Session,
};
use matrix_sdk::{
    attachment::{AttachmentInfo, BaseAudioInfo, BaseFileInfo, BaseImageInfo, BaseVideoInfo},
    media::{MediaFormat, MediaRequestParameters},
    room::edit::EditedContent,
    ruma::{
        OwnedEventId, UInt,
        events::{
            Mentions as SdkMentions,
            room::{
                MediaSource,
                message::{
                    ImageMessageEventContent, MessageType, RoomMessageEventContent, TextMessageEventContent,
                },
            },
        },
    },
};
use matrix_sdk_ui::timeline::{
    AttachmentConfig, AttachmentSource, EventTimelineItem, MsgLikeKind, TimelineItemContent,
};
use salve_api::{Mentions, MessageId, Outcome, Recording, RoomId, Upload};
use std::{collections::HashMap, rc::Rc, time::Duration};

fn percent_amplitudes(waveform: &[u8]) -> Vec<f32> {
    waveform.iter().map(|value| f32::from(*value) / 255.0).collect()
}

impl Session {
    /// Evento da linha do tempo aberta que a interface chamou de `message`.
    async fn item(&self, room: &RoomId, message: &MessageId) -> Result<EventTimelineItem> {
        let timeline = self.open(room).await?;
        let items = timeline.items().await;
        items
            .iter()
            .find(|item| item.unique_id().0 == message.as_str())
            .and_then(|item| item.as_event())
            .cloned()
            .ok_or_else(|| error::not_found(message))
    }

    async fn event_id(&self, room: &RoomId, message: Option<&MessageId>) -> Result<Option<OwnedEventId>> {
        let Some(message) = message else { return Ok(None) };
        let item = self.item(room, message).await?;
        let id =
            item.event_id().ok_or_else(|| error::not_found("a mensagem respondida ainda não foi enviada"))?;
        Ok(Some(id.to_owned()))
    }

    pub(crate) async fn send_text(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        text: &str,
        cited: &Mentions,
        reply_to: Option<&MessageId>,
    ) -> Result<Outcome> {
        let room = self.room(id)?;
        // Um envio por vez mantém a ordem em que a pessoa escreveu.
        let _order = self.send_order.lock().await;
        let content = mentions::content(&room, text, cited).await;
        let reply_to = self.event_id(id, reply_to).await?;
        self.show_latest(ctx, id).await?;
        let shown = self.shown(id)?;
        if let Some(event) = reply_to {
            let timeline = self.open(id).await?;
            timeline.send_reply(content, event).await.map_err(error::unexpected)?;
        } else {
            let content = RoomMessageEventContent::from(content);
            room.send_queue().send(content.into()).await.map_err(error::unexpected)?;
        }
        shown.wait().await;
        Ok(Outcome::Done)
    }

    pub(crate) async fn send_file(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        file: Upload,
        caption: Option<&str>,
        reply_to: Option<&MessageId>,
    ) -> Result<Outcome> {
        media::check_size(&self.client, file.bytes.len()).await?;
        let mime = media::mime_of(&file);
        let size = UInt::try_from(file.bytes.len() as u64).ok();
        let mut config = AttachmentConfig::default();
        config.info = Some(match mime.type_() {
            mime::IMAGE => {
                let picture = media::picture(&file).await;
                let info = BaseImageInfo {
                    size,
                    width: picture.as_ref().map(|picture| UInt::from(picture.width)),
                    height: picture.as_ref().map(|picture| UInt::from(picture.height)),
                    ..BaseImageInfo::default()
                };
                config.thumbnail = picture.and_then(|picture| picture.thumbnail);
                AttachmentInfo::Image(info)
            }
            mime::VIDEO => AttachmentInfo::Video(BaseVideoInfo { size, ..BaseVideoInfo::default() }),
            mime::AUDIO => AttachmentInfo::Audio(BaseAudioInfo { size, ..BaseAudioInfo::default() }),
            _ => AttachmentInfo::File(BaseFileInfo { size }),
        });
        config.caption = caption.map(TextMessageEventContent::plain);
        self.attach(ctx, id, file, mime, config, reply_to).await
    }

    pub(crate) async fn send_voice(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        recording: Recording,
        reply_to: Option<&MessageId>,
    ) -> Result<Outcome> {
        let file = recording.audio;
        media::check_size(&self.client, file.bytes.len()).await?;
        let mime = media::mime_of(&file);
        let config = AttachmentConfig {
            info: Some(AttachmentInfo::Voice(BaseAudioInfo {
                duration: Some(Duration::from_millis(recording.duration_ms)),
                size: UInt::try_from(file.bytes.len() as u64).ok(),
                waveform: Some(percent_amplitudes(&recording.waveform)),
            })),
            ..AttachmentConfig::default()
        };
        self.attach(ctx, id, file, mime, config, reply_to).await
    }

    async fn attach(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        file: Upload,
        mime: mime::Mime,
        mut config: AttachmentConfig,
        reply_to: Option<&MessageId>,
    ) -> Result<Outcome> {
        let _order = self.send_order.lock().await;
        config.in_reply_to = self.event_id(id, reply_to).await?;
        self.show_latest(ctx, id).await?;
        let timeline = self.open(id).await?;
        let shown = self.shown(id)?;
        let source =
            AttachmentSource::Data { bytes: file.bytes.to_vec(), filename: file.file_name.to_string() };
        // Pela fila de envio: aparece na hora e sobrevive à falta de rede.
        timeline.send_attachment(source, mime, config).use_send_queue().await.map_err(error::unexpected)?;
        shown.wait().await;
        Ok(Outcome::Done)
    }

    pub(crate) async fn edit_message(
        &self,
        room: &RoomId,
        message: &MessageId,
        text: &str,
        cited: &Mentions,
    ) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let is_media =
            item.content().as_message().is_some_and(|message| crate::timeline::is_media(message.msgtype()));
        let content = mentions::content(&self.room(room)?, text, cited).await;
        let content = if is_media {
            EditedContent::MediaCaption {
                caption: (!text.is_empty()).then(|| text.to_owned()),
                formatted_caption: match &content.msgtype {
                    MessageType::Text(text) => text.formatted.clone(),
                    _ => None,
                },
                mentions: content.mentions,
            }
        } else {
            EditedContent::RoomMessage(content)
        };
        let timeline = self.open(room).await?;
        timeline.edit(&item.identifier(), content).await.map_err(error::unexpected)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn forward(
        self: &Rc<Self>,
        ctx: &Ctx,
        from: &RoomId,
        message: &MessageId,
        to: &[RoomId],
    ) -> Result<Outcome> {
        let item = self.item(from, message).await?;
        // Antes disso a mídia só existe neste aparelho, num endereço que os outros não abrem.
        if item.event_id().is_none() {
            return Err(error::not_found("a mensagem ainda não foi enviada"));
        }
        let original = match item.content() {
            TimelineItemContent::MsgLike(like) => match &like.kind {
                MsgLikeKind::Message(message) => Some(message.msgtype().clone()),
                MsgLikeKind::Sticker(sticker) => {
                    let sticker = sticker.content();
                    let source = MediaSource::from(sticker.source.clone());
                    let mut image = ImageMessageEventContent::new(sticker.body.clone(), source);
                    image.info = Some(Box::new(sticker.info.clone()));
                    Some(MessageType::Image(image))
                }
                _ => None,
            },
            _ => None,
        };
        let original = original.ok_or_else(|| error::not_found("não há o que encaminhar"))?;
        let _order = self.send_order.lock().await;
        // Cada arquivo decifrado é reenviado uma vez só.
        let mut opened = HashMap::new();
        for target in to {
            let room = self.room(target)?;
            let mut kind = original.clone();
            if !room.latest_encryption_state().await.map_err(error::sdk)?.is_encrypted() {
                self.open_media(&mut kind, &mut opened).await?;
            }
            let mut content = RoomMessageEventContent::new(kind);
            // Encaminhar não chama de novo quem foi citado.
            content.mentions = Some(SdkMentions::new());
            self.show_latest(ctx, target).await.ok();
            room.send_queue().send(content.into()).await.map_err(error::unexpected)?;
        }
        Ok(Outcome::Done)
    }

    /// Para uma sala sem cifra a mídia cifrada é baixada e reenviada em claro: as chaves dela não
    /// podem ir no evento.
    async fn open_media(
        &self,
        kind: &mut MessageType,
        opened: &mut HashMap<String, MediaSource>,
    ) -> Result<()> {
        let (source, thumbnail, mime) = match kind {
            MessageType::Image(image) => {
                let info = image.info.as_deref_mut();
                let (thumbnail, mime) =
                    info.map(|i| (Some(&mut i.thumbnail_source), i.mimetype.clone())).unwrap_or_default();
                (&mut image.source, thumbnail, mime)
            }
            MessageType::Video(video) => {
                let info = video.info.as_deref_mut();
                let (thumbnail, mime) =
                    info.map(|i| (Some(&mut i.thumbnail_source), i.mimetype.clone())).unwrap_or_default();
                (&mut video.source, thumbnail, mime)
            }
            MessageType::File(file) => {
                let info = file.info.as_deref_mut();
                let (thumbnail, mime) =
                    info.map(|i| (Some(&mut i.thumbnail_source), i.mimetype.clone())).unwrap_or_default();
                (&mut file.source, thumbnail, mime)
            }
            MessageType::Audio(audio) => {
                let mime = audio.info.as_deref().and_then(|i| i.mimetype.clone());
                (&mut audio.source, None, mime)
            }
            _ => return Ok(()),
        };
        self.open_source(source, mime.as_deref(), opened).await?;
        if let Some(Some(thumbnail)) = thumbnail {
            self.open_source(thumbnail, None, opened).await?;
        }
        Ok(())
    }

    async fn open_source(
        &self,
        source: &mut MediaSource,
        mime: Option<&str>,
        opened: &mut HashMap<String, MediaSource>,
    ) -> Result<()> {
        let MediaSource::Encrypted(file) = source else { return Ok(()) };
        let key = file.url.to_string();
        if let Some(plain) = opened.get(&key) {
            *source = plain.clone();
            return Ok(());
        }
        let request = MediaRequestParameters { source: source.clone(), format: MediaFormat::File };
        let media = self.client.media();
        let bytes = media.get_media_content(&request, true).await.map_err(error::sdk)?;
        let mime = mime.and_then(|mime| mime.parse().ok()).unwrap_or(mime::APPLICATION_OCTET_STREAM);
        let url = media.upload(&mime, bytes, None).await.map_err(error::sdk)?.content_uri;
        *source = MediaSource::Plain(url);
        opened.insert(key, source.clone());
        Ok(())
    }

    pub(crate) async fn delete_message(
        &self,
        room: &RoomId,
        message: &MessageId,
        reason: Option<&str>,
    ) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let timeline = self.open(room).await?;
        timeline.redact(&item.identifier(), reason).await.map_err(|error| match error {
            matrix_sdk_ui::timeline::Error::RedactError(error) => error::unexpected(error),
            other => error::unexpected(other),
        })?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn toggle_reaction(
        &self,
        room: &RoomId,
        message: &MessageId,
        key: &str,
    ) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let timeline = self.open(room).await?;
        timeline.toggle_reaction(&item.identifier(), key).await.map_err(error::unexpected)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn retry_send(&self, room: &RoomId, message: &MessageId) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let handle = item
            .local_echo_send_handle()
            .ok_or_else(|| error::not_found("não há envio pendente nesta mensagem"))?;
        handle.unwedge().await.map_err(error::unexpected)?;
        self.room(room)?.send_queue().set_enabled(true);
        Ok(Outcome::Done)
    }

    pub(crate) async fn discard_failed(&self, room: &RoomId, message: &MessageId) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let handle = item
            .local_echo_send_handle()
            .ok_or_else(|| error::not_found("não há envio pendente nesta mensagem"))?;
        if !handle.abort().await.map_err(error::unexpected)? {
            return Err(error::not_found("a mensagem já foi enviada"));
        }
        Ok(Outcome::Done)
    }
}
