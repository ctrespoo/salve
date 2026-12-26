//! Enviar, editar, apagar e reagir.

use crate::{
    error::{self, Result},
    media,
    session::Session,
};
use matrix_sdk::{
    Room as SdkRoom,
    attachment::{AttachmentInfo, BaseAudioInfo, BaseFileInfo, BaseImageInfo, BaseVideoInfo},
    room::edit::EditedContent,
    ruma::{
        OwnedEventId, UInt, UserId,
        events::{
            Mentions,
            room::message::{
                RoomMessageEventContent, RoomMessageEventContentWithoutRelation, TextMessageEventContent,
            },
        },
    },
};
use matrix_sdk_ui::timeline::{AttachmentConfig, AttachmentSource, EventTimelineItem};
use salve_api::{MessageId, Outcome, Recording, RoomId, Upload};
use std::time::Duration;

/// Identificadores completos (`@nome:servidor`) de membros citados no texto.
async fn mentions(room: &SdkRoom, text: &str) -> Option<Mentions> {
    let mut mentions = Mentions::new();
    for word in text.split_whitespace() {
        let word = word.trim_end_matches([',', '.', '!', '?', ':', ';', ')']);
        if word.starts_with('@')
            && let Ok(user) = UserId::parse(word)
            && matches!(room.get_member_no_sync(&user).await, Ok(Some(_)))
        {
            mentions.user_ids.insert(user);
        }
    }
    (!mentions.user_ids.is_empty()).then_some(mentions)
}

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
        &self,
        id: &RoomId,
        text: &str,
        reply_to: Option<&MessageId>,
    ) -> Result<Outcome> {
        let room = self.room(id)?;
        // Um envio por vez mantém a ordem em que a pessoa escreveu.
        let _order = self.send_order.lock().await;
        let mut content = RoomMessageEventContentWithoutRelation::text_markdown(text);
        content.mentions = mentions(&room, text).await;
        if let Some(event) = self.event_id(id, reply_to).await? {
            let timeline = self.open(id).await?;
            timeline.send_reply(content, event).await.map_err(error::unexpected)?;
        } else {
            let content = RoomMessageEventContent::from(content);
            room.send_queue().send(content.into()).await.map_err(error::unexpected)?;
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn send_file(
        &self,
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
        self.attach(id, file, mime, config, reply_to).await
    }

    pub(crate) async fn send_voice(
        &self,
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
        self.attach(id, file, mime, config, reply_to).await
    }

    async fn attach(
        &self,
        id: &RoomId,
        file: Upload,
        mime: mime::Mime,
        mut config: AttachmentConfig,
        reply_to: Option<&MessageId>,
    ) -> Result<Outcome> {
        let _order = self.send_order.lock().await;
        config.in_reply_to = self.event_id(id, reply_to).await?;
        let timeline = self.open(id).await?;
        let source =
            AttachmentSource::Data { bytes: file.bytes.to_vec(), filename: file.file_name.to_string() };
        // Pela fila de envio: aparece na hora e sobrevive à falta de rede.
        timeline.send_attachment(source, mime, config).use_send_queue().await.map_err(error::unexpected)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn edit_message(
        &self,
        room: &RoomId,
        message: &MessageId,
        text: &str,
    ) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let is_media =
            item.content().as_message().is_some_and(|message| crate::timeline::is_media(message.msgtype()));
        let content = if is_media {
            EditedContent::MediaCaption {
                caption: (!text.is_empty()).then(|| text.to_owned()),
                formatted_caption: None,
                mentions: None,
            }
        } else {
            EditedContent::RoomMessage(RoomMessageEventContentWithoutRelation::text_markdown(text))
        };
        let timeline = self.open(room).await?;
        timeline.edit(&item.identifier(), content).await.map_err(error::unexpected)?;
        Ok(Outcome::Done)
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
