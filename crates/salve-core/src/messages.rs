//! Send, edit, redact and react to messages.

use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::parse_event,
    media, mentions, queue, reaction,
    session::Session,
};
use futures_util::future;
use matrix_sdk::{
    EncryptionState,
    attachment::{AttachmentInfo, BaseAudioInfo, BaseFileInfo, BaseImageInfo, BaseVideoInfo},
    media::{MediaFormat, MediaRequestParameters},
    room::edit::EditedContent,
    ruma::{
        UInt,
        events::{
            Mentions as SdkMentions,
            reaction::ReactionEventContent,
            relation::Annotation,
            room::{
                MediaSource,
                message::{
                    EmoteMessageEventContent, LocationMessageEventContent, MessageType,
                    RoomMessageEventContent, RoomMessageEventContentWithoutRelation,
                },
            },
            sticker::StickerEventContent,
        },
    },
    send_queue::SendHandle,
};
use matrix_sdk_ui::timeline::{
    AttachmentConfig, AttachmentSource, EventTimelineItem, MsgLikeKind, TimelineItemContent,
};
use salve_api::{EventId, ForwardFailure, Mentions, MessageId, Outcome, Recording, RoomId, Upload};
use std::{collections::HashMap, rc::Rc, time::Duration};

fn percent_amplitudes(waveform: &[u8]) -> Vec<f32> {
    waveform.iter().map(|value| f32::from(*value) / 255.0).collect()
}

/// Fails while the state is unknown, so that media never goes out in the clear by mistake.
pub(crate) async fn known_encryption(room: &matrix_sdk::Room) -> Result<EncryptionState> {
    let encryption = room.latest_encryption_state().await.map_err(error::sdk)?;
    if encryption.is_unknown() {
        return Err(salve_api::Failure::new(salve_api::FailureKind::Offline, "Room encryption is not known"));
    }
    Ok(encryption)
}

pub(crate) enum Line<'a> {
    Text(&'a str, &'a Mentions),
    Emote(&'a str, &'a Mentions),
    Location(&'a salve_api::Place),
}

impl Line<'_> {
    async fn content(self, room: &matrix_sdk::Room) -> RoomMessageEventContentWithoutRelation {
        let (text, cited) = match self {
            Self::Location(place) => {
                let content = LocationMessageEventContent::new(
                    place.label.to_string(),
                    format!("geo:{}", place.point.coordinates()),
                );
                return RoomMessageEventContentWithoutRelation::new(MessageType::Location(content))
                    .add_mentions(SdkMentions::new());
            }
            Self::Text(text, cited) | Self::Emote(text, cited) => (text, cited),
        };
        let mut content = mentions::content(room, text, cited).await;
        if matches!(self, Self::Emote(..))
            && let MessageType::Text(message) = &mut content.msgtype
        {
            let mut action = EmoteMessageEventContent::plain(std::mem::take(&mut message.body));
            action.formatted = message.formatted.take();
            content.msgtype = MessageType::Emote(action);
        }
        content
    }
}

#[derive(Clone, Copy)]
enum Forward<'a> {
    Message(&'a MessageType),
    Sticker(&'a StickerEventContent),
}

fn forward_result(results: Vec<(&RoomId, usize, Result<()>)>) -> Result<Outcome> {
    let mut first = None;
    let mut failures: Vec<ForwardFailure> = Vec::new();
    let mut confirmed = false;
    for (room, index, result) in results {
        let Err(failure) = result else {
            confirmed = true;
            continue;
        };
        if let Some(report) = failures.last_mut().filter(|f| f.room == *room) {
            report.positions.push(index);
        } else {
            failures.push(ForwardFailure {
                room: room.clone(),
                positions: vec![index],
                first_problem: failure.kind,
            });
        }
        first.get_or_insert(failure);
    }
    match first {
        None => Ok(Outcome::Done),
        Some(_) if confirmed => Ok(Outcome::PartialForward(failures.into())),
        Some(failure) => Err(failure),
    }
}

impl Session {
    /// Resolve the UI message ID against the open timeline.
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

    pub(crate) async fn send_line(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        line: Line<'_>,
        reply_to: Option<&EventId>,
    ) -> Result<Outcome> {
        // Serialize sends to preserve composition order.
        let _order = self.send_order.lock().await;
        let room = self.writable_room(id)?;
        let content = line.content(&room).await;
        let reply_to = reply_to.map(parse_event).transpose()?;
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
        reply_to: Option<&EventId>,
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
        config.caption = caption.map(crate::spoilers::caption);
        self.attach(ctx, id, file, mime, config, reply_to).await
    }

    pub(crate) async fn send_voice(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        recording: Recording,
        reply_to: Option<&EventId>,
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
        reply_to: Option<&EventId>,
    ) -> Result<Outcome> {
        let _order = self.send_order.lock().await;
        self.writable_room(id)?;
        config.in_reply_to = reply_to.map(parse_event).transpose()?;
        self.show_latest(ctx, id).await?;
        let timeline = self.open(id).await?;
        let shown = self.shown(id)?;
        let source =
            AttachmentSource::Data { bytes: file.bytes.to_vec(), filename: file.file_name.to_string() };
        // The send queue provides immediate local echo and offline persistence.
        timeline.send_attachment(source, mime, config).use_send_queue().await.map_err(error::unexpected)?;
        shown.wait().await;
        Ok(Outcome::Done)
    }

    pub(crate) async fn edit_message(
        &self,
        id: &RoomId,
        message: &MessageId,
        text: &str,
        cited: &Mentions,
    ) -> Result<Outcome> {
        let item = self.item(id, message).await?;
        let original = item.content().as_message().map(|message| message.msgtype());
        let is_media = original.is_some_and(crate::timeline::is_media);
        let room = self.writable_room(id)?;
        let line = if matches!(original, Some(MessageType::Emote(_))) {
            Line::Emote(text, cited)
        } else {
            Line::Text(text, cited)
        };
        let content = line.content(&room).await;
        let content = if is_media {
            let MessageType::Text(message) = content.msgtype else {
                return Err(error::unexpected("Expected a text caption"));
            };
            EditedContent::MediaCaption {
                caption: (!message.body.is_empty()).then_some(message.body),
                formatted_caption: message.formatted,
                mentions: content.mentions,
            }
        } else {
            EditedContent::RoomMessage(content)
        };
        if let Some(event) = item.event_id() {
            queue::check_open(&room).await?;
            let edit = room.make_edit_event(event, content).await.map_err(error::unexpected)?;
            let handle = room.send_queue().send(edit).await.map_err(error::unexpected)?;
            self.waiters.wait(&handle).await?;
            return Ok(Outcome::Done);
        }
        // Replace the unsent text in the queue.
        let handle =
            item.local_echo_send_handle().ok_or_else(|| error::not_found("The message left the queue"))?;
        let refused = queue::pending(&room)
            .await
            .iter()
            .any(|echo| echo.transaction_id == handle.transaction_id() && queue::refused(echo));
        let accepted = self.waiters.wait(&handle);
        let timeline = self.open(id).await?;
        timeline.edit(&item.identifier(), content).await.map_err(error::unexpected)?;
        // Editing a rejected message retries with the new text.
        if refused {
            handle.unwedge().await.map_err(error::unexpected)?;
        }
        accepted.await?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn forward(
        self: &Rc<Self>,
        ctx: &Ctx,
        from: &RoomId,
        messages: &[MessageId],
        to: &[RoomId],
    ) -> Result<Outcome> {
        if messages.is_empty() || messages.len() > salve_api::MAX_SELECTION || to.is_empty() {
            return Err(error::not_found("Invalid forward selection"));
        }
        let mut wanted: std::collections::HashSet<_> = messages.iter().map(MessageId::as_str).collect();
        let timeline = self.open(from).await?;
        let items = timeline.items().await;
        let mut originals = Vec::with_capacity(messages.len());
        // Resolve the whole selection against one consistent timeline snapshot,
        // preserving its order even if rows were selected backwards.
        for item in items.iter() {
            if !wanted.remove(item.unique_id().0.as_str()) {
                continue;
            }
            let Some(event) = item.as_event().filter(|m| m.event_id().is_some()) else {
                return Err(error::not_found("Message unavailable or still pending"));
            };
            let original = match event.content() {
                TimelineItemContent::MsgLike(like) => match &like.kind {
                    MsgLikeKind::Message(message) => Some(Forward::Message(message.msgtype())),
                    MsgLikeKind::Sticker(sticker) => Some(Forward::Sticker(sticker.content())),
                    _ => None,
                },
                _ => None,
            };
            originals.push(original.ok_or_else(|| error::not_found("Nothing to forward"))?);
            if wanted.is_empty() {
                break;
            }
        }
        if originals.len() != messages.len() {
            return Err(error::not_found("A selected message changed or was repeated"));
        }
        let order = self.send_order.lock().await;
        let mut sent = Vec::new();
        let mut opened = HashMap::new();
        let mut unique = std::collections::HashSet::new();
        for target in to.iter().filter(|room| unique.insert(*room)) {
            // Attempt every destination even if the previous room rejected a send.
            for (n, original) in originals.iter().enumerate() {
                let queued = self.queue_forward(ctx, target, *original, &mut opened).await;
                let wait = queued.map(|handle| (self.waiters.wait(&handle), handle));
                sent.push((target, n + 1, wait));
            }
        }
        drop(order);
        drop(originals);
        drop(items);
        let results = future::join_all(sent.into_iter().map(async |(room, index, queued)| {
            let result = match queued {
                Ok((accepted, handle)) => {
                    let result = accepted.await;
                    if result.is_err()
                        && let Err(error) = handle.abort().await
                    {
                        log::warn!(error:? = error; "Could not discard rejected forward");
                    }
                    result
                }
                Err(error) => Err(error),
            };
            (room, index, result)
        }))
        .await;
        forward_result(results)
    }

    async fn queue_forward(
        self: &Rc<Self>,
        ctx: &Ctx,
        target: &RoomId,
        original: Forward<'_>,
        opened: &mut HashMap<String, MediaSource>,
    ) -> Result<SendHandle> {
        let room = match original {
            Forward::Message(_) => self.writable_room(target)?,
            Forward::Sticker(_) => self.sticker_room(target).await?,
        };
        let encryption = known_encryption(&room).await?;
        let content = match original {
            Forward::Message(kind) => {
                let mut kind = kind.clone();
                if !encryption.is_encrypted() {
                    self.open_media(&mut kind, opened).await?;
                }
                let mut content = RoomMessageEventContent::new(kind);
                // Forward without notifying the original mentions again.
                content.mentions = Some(SdkMentions::new());
                content.into()
            }
            Forward::Sticker(sticker) => {
                let mut source = MediaSource::from(sticker.source.clone());
                if !encryption.is_encrypted() {
                    self.open_source(&mut source, sticker.info.mimetype.as_deref(), opened).await?;
                }
                // A forward is independent of the original conversation. Omit its
                // reply relation and any separate thumbnails with their own keys.
                let mut info = sticker.info.clone();
                info.thumbnail_source = None;
                info.thumbnail_info = None;
                StickerEventContent::with_source(sticker.body.clone(), info, source.into()).into()
            }
        };
        self.show_latest(ctx, target).await.ok();
        queue::check_open(&room).await?;
        room.send_queue().send(content).await.map_err(error::unexpected)
    }

    /// For an unencrypted destination, re-upload decrypted media to avoid exposing the original keys in a
    /// cleartext event.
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
        id: &RoomId,
        message: &MessageId,
        reason: Option<&str>,
    ) -> Result<Outcome> {
        let item = self.item(id, message).await?;
        if let Some(event) = item.event_id() {
            let room = self.room(id)?;
            queue::check_open(&room).await?;
            let handle =
                room.send_queue().redact(event.to_owned(), reason).await.map_err(error::unexpected)?;
            self.waiters.wait(&handle).await?;
        } else {
            // Discard an unsent message directly from the queue.
            let timeline = self.open(id).await?;
            timeline.redact(&item.identifier(), reason).await.map_err(error::unexpected)?;
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn toggle_reaction(
        &self,
        id: &RoomId,
        message: &MessageId,
        key: &str,
    ) -> Result<Outcome> {
        let item = self.item(id, message).await?;
        let me = self.own_user()?;
        let plain = reaction::plain(key);
        // Preserve another client's reaction key when this account already reacted.
        let existing = item.reactions().iter().find_map(|(other, by)| {
            (reaction::plain(other) == plain && by.contains_key(me)).then(|| other.clone())
        });
        let Some(event) = item.event_id() else {
            // Removing stays allowed where adding is not.
            if existing.is_none() {
                self.writable_room(id)?;
            }
            let key = existing.unwrap_or_else(|| reaction::styled(key));
            let timeline = self.open(id).await?;
            timeline.toggle_reaction(&item.identifier(), &key).await.map_err(error::unexpected)?;
            return Ok(Outcome::Done);
        };
        let room = self.room(id)?;
        let mut accepted = Vec::new();
        {
            // Serialize taps so each sees the previous operation in the queue.
            let _order = self.send_order.lock().await;
            let pending = queue::pending(&room).await;
            if let Some(echo) = pending.iter().find(|echo| reaction::adds(echo, event, &plain))
                && queue::send_handle(echo).abort().await.map_err(error::unexpected)?
            {
                return Ok(Outcome::Done);
            }
            let own = reaction::own(&room, me, event, &plain).await;
            // A queued removal may already be in flight. Queue a new reaction after it to restore the
            // previous one.
            let removing = pending.iter().any(|echo| reaction::removes(echo, &own));
            queue::check_open(&room).await?;
            match existing.filter(|_| !removing) {
                Some(existing) if own.is_empty() => {
                    let timeline = self.open(id).await?;
                    timeline
                        .toggle_reaction(&item.identifier(), &existing)
                        .await
                        .map_err(error::unexpected)?;
                }
                Some(_) => {
                    for reaction in own {
                        let handle =
                            room.send_queue().redact(reaction, None).await.map_err(error::unexpected)?;
                        accepted.push(self.waiters.wait(&handle));
                    }
                }
                None => {
                    self.writable_room(id)?;
                    let annotation = Annotation::new(event.to_owned(), reaction::styled(key));
                    let content = ReactionEventContent::new(annotation);
                    let handle = room.send_queue().send(content.into()).await.map_err(error::unexpected)?;
                    accepted.push(self.waiters.wait(&handle));
                }
            }
        }
        for accepted in accepted {
            accepted.await?;
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn retry_send(&self, room: &RoomId, message: &MessageId) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let handle = item
            .local_echo_send_handle()
            .ok_or_else(|| error::not_found("This message has no pending send"))?;
        let room = self.writable_room(room)?;
        handle.unwedge().await.map_err(error::unexpected)?;
        // A message may be stuck behind an earlier rejection. Retry the rejected message too.
        for echo in queue::pending(&room).await.iter().filter(|echo| queue::refused(echo)) {
            queue::send_handle(echo).unwedge().await.map_err(error::unexpected)?;
        }
        room.send_queue().set_enabled(true);
        self.stopped.borrow_mut().remove(room.room_id());
        Ok(Outcome::Done)
    }

    pub(crate) async fn discard_failed(&self, room: &RoomId, message: &MessageId) -> Result<Outcome> {
        let item = self.item(room, message).await?;
        let handle = item
            .local_echo_send_handle()
            .ok_or_else(|| error::not_found("This message has no pending send"))?;
        if !handle.abort().await.map_err(error::unexpected)? {
            return Err(error::not_found("The message was already sent"));
        }
        Ok(Outcome::Done)
    }
}
