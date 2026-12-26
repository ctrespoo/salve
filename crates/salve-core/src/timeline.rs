//! Linhas do tempo abertas e a tradução dos itens do SDK para o contrato.

use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::parse_room,
    rooms,
    session::Session,
};
use futures_channel::mpsc::{self, UnboundedSender};
use futures_util::{FutureExt, StreamExt, future::AbortHandle, lock::Mutex, pin_mut, select};
use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        OwnedEventId, OwnedRoomId, OwnedUserId, UserId,
        api::client::receipt::create_receipt::v3::ReceiptType,
        events::{
            StateEventContentChange,
            room::{MediaSource, message::MessageType},
        },
    },
    sleep::sleep,
};
use matrix_sdk_ui::timeline::{
    AnyOtherStateEventContentChange, EmbeddedEvent, EventSendState, EventTimelineItem, MembershipChange,
    MsgLikeKind, Profile, RoomExt, Timeline, TimelineDetails, TimelineItem as SdkItem, TimelineItemContent,
    TimelineItemKind, VirtualTimelineItem,
};
use salve_api::{
    Body, Delivery, Event, Failure, FailureKind, History, Media, Message, MessageId, Notice, Outcome, Person,
    PreviewContent, Reaction, Reply, RoomId, TimelineItem, UserId as PersonId,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::broadcast::error::RecvError;

const PAGE: u16 = 30;
const COALESCE: Duration = Duration::from_millis(50);

pub(crate) struct Open {
    timeline: Rc<Timeline>,
    history: RefCell<History>,
    refresh: UnboundedSender<()>,
    task: RefCell<Option<AbortHandle>>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(task) = self.task.get_mut().take() {
            task.abort();
        }
    }
}

#[derive(Default)]
pub(crate) struct Timelines {
    open: RefCell<HashMap<OwnedRoomId, Rc<Open>>>,
    /// Quem pede uma sala que está abrindo espera a abertura terminar.
    opening: Mutex<()>,
}

impl Timelines {
    pub(crate) fn clear(&self) {
        // A tarefa segura a própria `Open`: precisa ser abortada, não só esquecida.
        for (_, open) in self.open.borrow_mut().drain() {
            abort(&open);
        }
    }

    pub(crate) fn remove(&self, room: &matrix_sdk::ruma::RoomId) {
        if let Some(open) = self.open.borrow_mut().remove(room) {
            abort(&open);
        }
    }

    pub(crate) fn refresh(&self) {
        for open in self.open.borrow().values() {
            let _ = open.refresh.unbounded_send(());
        }
    }

    pub(crate) fn rooms(&self) -> Vec<OwnedRoomId> {
        self.open.borrow().keys().cloned().collect()
    }

    fn get(&self, room: &matrix_sdk::ruma::RoomId) -> Option<Rc<Open>> {
        self.open.borrow().get(room).cloned()
    }
}

fn abort(open: &Open) {
    if let Some(task) = open.task.borrow_mut().take() {
        task.abort();
    }
}

impl Session {
    /// Linha do tempo aberta pela interface.
    pub(crate) async fn open(&self, id: &RoomId) -> Result<Rc<Timeline>> {
        let id = parse_room(id)?;
        let _guard = self.timelines.opening.lock().await;
        let open = self.timelines.get(&id);
        open.map(|open| Rc::clone(&open.timeline))
            .ok_or_else(|| error::not_found(format!("a conversa {id} não está aberta")))
    }

    async fn subscribe_open_rooms(&self) {
        let rooms = self.timelines.rooms();
        let rooms: Vec<&matrix_sdk::ruma::RoomId> = rooms.iter().map(AsRef::as_ref).collect();
        self.sync.room_list_service().reset_and_add_room_subscriptions(&rooms).await;
    }

    pub(crate) async fn open_timeline(self: &Rc<Self>, ctx: &Ctx, id: &RoomId) -> Result<Outcome> {
        let room_id = parse_room(id)?;
        let guard = self.timelines.opening.lock().await;
        if let Some(open) = self.timelines.get(&room_id) {
            let _ = open.refresh.unbounded_send(());
            return Ok(Outcome::Done);
        }
        let room = self.room(id)?;
        let timeline = Rc::new(room.timeline().await.map_err(error::unexpected)?);
        if self.closed.get() {
            return Err(Failure::new(FailureKind::Cancelled, "a conta saiu"));
        }
        let (refresh, refreshes) = mpsc::unbounded();
        let open = Rc::new(Open {
            timeline,
            history: RefCell::new(History::Idle),
            refresh,
            task: RefCell::new(None),
        });
        self.timelines.open.borrow_mut().insert(room_id, Rc::clone(&open));
        let task = ctx.spawn(publish(Rc::clone(self), room, Rc::clone(&open), refreshes));
        open.task.replace(Some(task));
        drop(guard);
        self.subscribe_open_rooms().await;
        // O banco local costuma ter pouco: completa uma primeira página.
        if open.timeline.items().await.iter().filter(|item| item.as_event().is_some()).count() < 20 {
            let session = Rc::clone(self);
            self.spawn(ctx, async move { session.paginate(&open).await });
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn close_timeline(&self, id: &RoomId) -> Result<Outcome> {
        let id = parse_room(id)?;
        let _guard = self.timelines.opening.lock().await;
        self.timelines.remove(&id);
        self.subscribe_open_rooms().await;
        Ok(Outcome::Done)
    }

    async fn paginate(&self, open: &Open) {
        if matches!(*open.history.borrow(), History::Loading | History::Complete) {
            return;
        }
        open.history.replace(History::Loading);
        let _ = open.refresh.unbounded_send(());
        let history = match open.timeline.paginate_backwards(PAGE).await {
            Ok(true) => History::Complete,
            Ok(false) => History::Idle,
            Err(failure) => {
                let kind = if self.online.get() { FailureKind::Unexpected } else { FailureKind::Offline };
                History::Failed(Failure::new(kind, failure.to_string()))
            }
        };
        open.history.replace(history);
        let _ = open.refresh.unbounded_send(());
    }

    pub(crate) async fn load_older(&self, id: &RoomId) -> Result<Outcome> {
        let room = parse_room(id)?;
        let open = {
            let _guard = self.timelines.opening.lock().await;
            self.timelines.get(&room)
        };
        let open = open.ok_or_else(|| error::not_found("a conversa não está aberta"))?;
        self.paginate(&open).await;
        match &*open.history.borrow() {
            History::Failed(failure) => Err(failure.clone()),
            History::Idle | History::Loading | History::Complete => Ok(Outcome::Done),
        }
    }

    pub(crate) async fn mark_read(&self, id: &RoomId) -> Result<Outcome> {
        let timeline = match self.open(id).await {
            Ok(timeline) => timeline,
            Err(_) => Rc::new(self.room(id)?.timeline().await.map_err(error::unexpected)?),
        };
        timeline.mark_as_read(ReceiptType::Read).await.map_err(error::sdk)?;
        let _ = self.rooms_dirty.unbounded_send(Some(parse_room(id)?));
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_typing(&self, id: &RoomId, typing: bool) -> Result<Outcome> {
        self.room(id)?.typing_notice(typing).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }
}

/// Itens já traduzidos, reaproveitados enquanto o item do SDK for o mesmo.
struct Cached {
    source: Arc<SdkItem>,
    online: bool,
    readers: u32,
    can_redact: bool,
    item: TimelineItem,
}

async fn publish(
    session: Rc<Session>,
    room: SdkRoom,
    open: Rc<Open>,
    mut refreshes: mpsc::UnboundedReceiver<()>,
) {
    let (_, changes) = open.timeline.subscribe().await;
    let changes = changes.fuse();
    pin_mut!(changes);
    let (_guard, mut typing) = room.subscribe_to_typing_notifications();
    let mut typing_users: Vec<OwnedUserId> = Vec::new();
    let mut cache = HashMap::<String, Cached>::new();
    let mut fetched = HashSet::new();
    let mut published: Option<salve_api::Timeline> = None;
    loop {
        let (snapshot, missing) = snapshot(&session, &room, &open, &typing_users, &mut cache).await;
        if published.as_ref() != Some(&snapshot) {
            published = Some(snapshot.clone());
            session.emit(Event::Timeline(Arc::new(snapshot)));
        }
        for event in missing {
            if fetched.insert(event.clone())
                && let Err(error) = open.timeline.fetch_details_for_event(&event).await
            {
                log::debug!("mensagem respondida indisponível: {error}");
            }
        }
        select! {
            change = changes.next() => if change.is_none() { return },
            _ = refreshes.next() => {}
            users = typing.recv().fuse() => match users {
                Ok(users) => typing_users = users,
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            },
        }
        sleep(COALESCE).await;
        while let Some(Some(_)) = changes.next().now_or_never() {}
        while let Some(Some(())) = refreshes.next().now_or_never() {}
    }
}

/// Retrato completo e as respostas cujo original ainda precisa ser buscado.
async fn snapshot(
    session: &Session,
    room: &SdkRoom,
    open: &Open,
    typing: &[OwnedUserId],
    cache: &mut HashMap<String, Cached>,
) -> (salve_api::Timeline, Vec<OwnedEventId>) {
    let items = open.timeline.items().await;
    let me = session.client.user_id();
    let can_redact = match me {
        Some(me) => rooms::power_levels(room).await.user_can_redact_event_of_other(me),
        None => false,
    };
    let online = session.online.get();

    // Quem leu uma mensagem mais nova também leu as anteriores.
    let mut readers = vec![0_u32; items.len()];
    let mut seen = HashSet::<&UserId>::new();
    for (index, item) in items.iter().enumerate().rev() {
        if let Some(event) = item.as_event() {
            for user in event.read_receipts().keys() {
                if Some(user.as_ref()) != me {
                    seen.insert(user);
                }
            }
        }
        readers[index] = u32::try_from(seen.len()).unwrap_or(u32::MAX);
    }

    let ids: HashMap<&matrix_sdk::ruma::EventId, &str> = items
        .iter()
        .filter_map(|item| Some((item.as_event()?.event_id()?, item.unique_id().0.as_str())))
        .collect();

    let mut translated = Vec::with_capacity(items.len());
    let mut next_cache = HashMap::with_capacity(items.len());
    let mut missing = Vec::new();
    let mut reached_start = false;
    for (index, item) in items.iter().enumerate() {
        let key = item.unique_id().0.clone();
        if let Some(event) = item.as_event()
            && let Some(event_id) = event.event_id()
            && let Some(reply) = event.content().in_reply_to()
            && reply.event.is_unavailable()
        {
            missing.push(event_id.to_owned());
        }
        if matches!(item.kind(), TimelineItemKind::Virtual(VirtualTimelineItem::TimelineStart)) {
            reached_start = true;
        }
        let cached = cache.remove(&key).filter(|cached| {
            Arc::ptr_eq(&cached.source, item)
                && cached.online == online
                && cached.readers == readers[index]
                && cached.can_redact == can_redact
        });
        let cached = match cached {
            Some(cached) => cached,
            None => {
                let context = Context { session, room, ids: &ids, online, can_redact };
                let Some(translation) = context.item(item, &key, readers[index]).await else {
                    continue;
                };
                Cached {
                    source: Arc::clone(item),
                    online,
                    readers: readers[index],
                    can_redact,
                    item: translation,
                }
            }
        };
        translated.push(cached.item.clone());
        next_cache.insert(key, cached);
    }
    *cache = next_cache;
    drop_own_marker(&mut translated);

    let mut writing = Vec::with_capacity(typing.len());
    for user in typing.iter().filter(|user| Some(user.as_ref()) != me) {
        writing.push(rooms::person(session, room, user).await);
    }
    let history = if reached_start { History::Complete } else { open.history.borrow().clone() };
    let timeline = salve_api::Timeline {
        room: RoomId::new(room.room_id().as_str()),
        items: translated.into(),
        history,
        typing: writing.into(),
    };
    (timeline, missing)
}

/// O marcador do SDK também para antes do que a própria conta enviou, e isso não é novidade para ela.
fn drop_own_marker(items: &mut Vec<TimelineItem>) {
    let Some(marker) = items.iter().position(|item| matches!(item, TimelineItem::NewMessages)) else {
        return;
    };
    let news =
        items[marker..].iter().any(|item| matches!(item, TimelineItem::Message(message) if !message.mine));
    if !news {
        items.remove(marker);
    }
}

struct Context<'a> {
    session: &'a Session,
    room: &'a SdkRoom,
    ids: &'a HashMap<&'a matrix_sdk::ruma::EventId, &'a str>,
    online: bool,
    can_redact: bool,
}

impl Context<'_> {
    async fn item(&self, item: &SdkItem, key: &str, readers: u32) -> Option<TimelineItem> {
        let event = match item.kind() {
            TimelineItemKind::Event(event) => event,
            TimelineItemKind::Virtual(VirtualTimelineItem::DateDivider(day)) => {
                return Some(TimelineItem::Day { timestamp_ms: i64::from(day.0) });
            }
            TimelineItemKind::Virtual(VirtualTimelineItem::ReadMarker) => {
                return Some(TimelineItem::NewMessages);
            }
            TimelineItemKind::Virtual(VirtualTimelineItem::TimelineStart) => return None,
        };
        let sender = self.sender(event.sender(), event.sender_profile());
        let timestamp_ms = i64::from(event.timestamp().0);
        let notice = match event.content() {
            TimelineItemContent::MsgLike(_) | TimelineItemContent::FailedToParseMessageLike { .. } => {
                let message = self.message(event, key, sender, readers).await;
                return Some(TimelineItem::Message(Arc::new(message)));
            }
            TimelineItemContent::MembershipChange(change) => {
                let target = || rooms::person(self.session, self.room, change.user_id());
                match change.change()? {
                    MembershipChange::Joined | MembershipChange::InvitationAccepted => Notice::Joined,
                    MembershipChange::Left => Notice::Left,
                    MembershipChange::Invited => Notice::Invited(target().await),
                    MembershipChange::Kicked | MembershipChange::InvitationRevoked => {
                        Notice::Removed(target().await)
                    }
                    MembershipChange::Banned | MembershipChange::KickedAndBanned => {
                        Notice::Banned(target().await)
                    }
                    _ => return None,
                }
            }
            TimelineItemContent::ProfileChange(_) => Notice::ProfileChanged,
            TimelineItemContent::OtherState(state) => match state.content() {
                AnyOtherStateEventContentChange::RoomCreate(_) => Notice::Created,
                AnyOtherStateEventContentChange::RoomEncryption(_) => Notice::EncryptionEnabled,
                AnyOtherStateEventContentChange::RoomName(StateEventContentChange::Original {
                    content,
                    ..
                }) => Notice::RoomRenamed(content.name.as_str().into()),
                AnyOtherStateEventContentChange::RoomTopic(StateEventContentChange::Original {
                    content,
                    ..
                }) => Notice::TopicChanged(content.topic.as_str().into()),
                _ => return None,
            },
            TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
                Notice::CallStarted
            }
            TimelineItemContent::FailedToParseState { .. } => return None,
        };
        Some(TimelineItem::Notice { id: MessageId::new(key), who: sender, timestamp_ms, notice })
    }

    fn sender(&self, user: &UserId, profile: &TimelineDetails<Profile>) -> Person {
        let profile = match profile {
            TimelineDetails::Ready(profile) => Some(profile),
            _ => None,
        };
        Person {
            id: PersonId::new(user.as_str()),
            name: profile
                .and_then(|profile| profile.display_name.as_deref())
                .unwrap_or_else(|| user.localpart())
                .into(),
            avatar: self.session.avatar_id(profile.and_then(|profile| profile.avatar_url.as_deref())),
        }
    }

    async fn message(&self, event: &EventTimelineItem, key: &str, sender: Person, readers: u32) -> Message {
        let content = event.content();
        let me = self.session.client.user_id();
        let (body, edited) = match content {
            TimelineItemContent::MsgLike(like) => match &like.kind {
                MsgLikeKind::Message(message) => (self.body(message.msgtype()), message.is_edited()),
                MsgLikeKind::Redacted => (Body::Deleted, false),
                MsgLikeKind::UnableToDecrypt(_) => (Body::Undecryptable, false),
                MsgLikeKind::Sticker(sticker) => {
                    let sticker = sticker.content();
                    let source = MediaSource::from(sticker.source.clone());
                    let media = Media {
                        id: self.session.media.file(&source),
                        thumbnail: None,
                        file_name: sticker.body.as_str().into(),
                        caption: None,
                        mime: sticker.info.mimetype.as_deref().unwrap_or("image/png").into(),
                        size_bytes: sticker.info.size.map(Into::into),
                        width: sticker.info.width.and_then(|value| u32::try_from(value).ok()),
                        height: sticker.info.height.and_then(|value| u32::try_from(value).ok()),
                        duration_ms: None,
                    };
                    (Body::Image(media), false)
                }
                _ => (Body::Unsupported, false),
            },
            _ => (Body::Unsupported, false),
        };
        let delivery = match event.send_state() {
            None | Some(EventSendState::Sent { .. }) => {
                if event.is_own() && readers > 0 {
                    Delivery::Read { by: readers }
                } else {
                    Delivery::Sent
                }
            }
            Some(EventSendState::NotSentYet { progress }) if self.online => Delivery::Sending {
                progress_percent: progress.as_ref().and_then(|upload| {
                    let done = upload.progress.current.checked_mul(100)?;
                    u8::try_from(done.checked_div(upload.progress.total)?.min(100)).ok()
                }),
            },
            Some(EventSendState::NotSentYet { .. }) => Delivery::Queued,
            Some(EventSendState::SendingFailed { is_recoverable: true, .. }) => Delivery::Queued,
            Some(EventSendState::SendingFailed { error, .. }) => {
                let kind = match error.client_api_error_kind() {
                    Some(matrix_sdk::ruma::api::error::ErrorKind::Forbidden) => FailureKind::PermissionDenied,
                    Some(matrix_sdk::ruma::api::error::ErrorKind::TooLarge) => {
                        FailureKind::FileTooLarge { limit_bytes: None }
                    }
                    _ => FailureKind::Unexpected,
                };
                Delivery::Failed(Failure::new(kind, error.to_string()))
            }
        };
        let reply_to = match content.in_reply_to() {
            Some(reply) => Some(self.reply(reply.event_id, &reply.event).await),
            None => None,
        };
        let reactions = Some(event.reactions()).map(|reactions| {
            reactions
                .iter()
                .map(|(key, by)| Reaction {
                    key: key.as_str().into(),
                    count: u32::try_from(by.len()).unwrap_or(u32::MAX),
                    mine: me.is_some_and(|me| by.contains_key(me)),
                })
                .collect()
        });
        let deleted = matches!(body, Body::Deleted);
        Message {
            id: MessageId::new(key),
            sender,
            mine: event.is_own(),
            timestamp_ms: i64::from(event.timestamp().0),
            body,
            reply_to,
            reactions: reactions.unwrap_or_else(|| [].into()),
            edited,
            delivery,
            can_edit: event.is_editable() && !deleted,
            can_delete: !deleted && (event.is_own() || self.can_redact),
        }
    }

    async fn reply(&self, event_id: OwnedEventId, details: &TimelineDetails<Box<EmbeddedEvent>>) -> Reply {
        let id = self.ids.get(&*event_id).map_or(event_id.as_str(), |id| id);
        let original = match details {
            TimelineDetails::Ready(original) => Some(original),
            _ => None,
        };
        Reply {
            id: MessageId::new(id),
            sender: original.map(|original| self.sender(&original.sender, &original.sender_profile)),
            preview: original.and_then(|original| preview_content(&original.content)),
        }
    }

    fn body(&self, kind: &MessageType) -> Body {
        let media = &self.session.media;
        let size = |value: Option<matrix_sdk::ruma::UInt>| value.map(u64::from);
        let side = |value: Option<matrix_sdk::ruma::UInt>| value.and_then(|v| u32::try_from(v).ok());
        let millis = |value: Option<Duration>| value.and_then(|value| u64::try_from(value.as_millis()).ok());
        let file = |source: &MediaSource, name: &str, caption: Option<&str>| Media {
            id: media.file(source),
            thumbnail: None,
            file_name: name.into(),
            caption: caption.map(Into::into),
            mime: "application/octet-stream".into(),
            size_bytes: None,
            width: None,
            height: None,
            duration_ms: None,
        };
        match kind {
            MessageType::Text(text) => Body::Text(text.body.as_str().into()),
            MessageType::Notice(text) => Body::Text(text.body.as_str().into()),
            MessageType::Emote(text) => Body::Text(format!("* {}", text.body).into()),
            MessageType::Image(image) => {
                let mut result = file(&image.source, image.filename(), image.caption());
                if let Some(info) = &image.info {
                    result.mime = info.mimetype.as_deref().unwrap_or("image/jpeg").into();
                    result.size_bytes = size(info.size);
                    result.width = side(info.width);
                    result.height = side(info.height);
                    result.thumbnail = info.thumbnail_source.as_ref().map(|source| media.file(source));
                }
                if result.thumbnail.is_none()
                    && let MediaSource::Plain(url) = &image.source
                {
                    result.thumbnail = Some(media.server_thumbnail(url));
                }
                Body::Image(result)
            }
            MessageType::Video(video) => {
                let mut result = file(&video.source, video.filename(), video.caption());
                result.mime = "video/mp4".into();
                if let Some(info) = &video.info {
                    if let Some(mime) = &info.mimetype {
                        result.mime = mime.as_str().into();
                    }
                    result.size_bytes = size(info.size);
                    result.width = side(info.width);
                    result.height = side(info.height);
                    result.duration_ms = millis(info.duration);
                    result.thumbnail = info.thumbnail_source.as_ref().map(|source| media.file(source));
                }
                Body::Video(result)
            }
            MessageType::Audio(audio) => {
                let mut result = file(&audio.source, audio.filename(), audio.caption());
                if let Some(info) = &audio.info {
                    if let Some(mime) = &info.mimetype {
                        result.mime = mime.as_str().into();
                    }
                    result.size_bytes = size(info.size);
                    result.duration_ms = millis(info.duration);
                }
                match &audio.voice {
                    Some(_) => {
                        let details = audio.audio.as_ref();
                        if let Some(details) = details {
                            result.duration_ms = millis(Some(details.duration));
                        }
                        let waveform = details
                            .map(|details| {
                                details
                                    .waveform
                                    .iter()
                                    .map(|value| waveform_byte(u64::from(value.get())))
                                    .collect()
                            })
                            .unwrap_or_default();
                        Body::Voice { media: result, waveform }
                    }
                    None => Body::File(result),
                }
            }
            MessageType::File(document) => {
                let mut result = file(&document.source, document.filename(), document.caption());
                if let Some(info) = &document.info {
                    if let Some(mime) = &info.mimetype {
                        result.mime = mime.as_str().into();
                    }
                    result.size_bytes = size(info.size);
                }
                Body::File(result)
            }
            _ => Body::Unsupported,
        }
    }
}

/// A escala do MSC3246 vai de 0 a 1024; o contrato, de 0 a 255.
fn waveform_byte(amplitude: u64) -> u8 {
    u8::try_from(amplitude.min(1024) * 255 / 1024).unwrap_or(u8::MAX)
}

pub(crate) fn is_media(kind: &MessageType) -> bool {
    matches!(
        kind,
        MessageType::Image(_) | MessageType::Video(_) | MessageType::Audio(_) | MessageType::File(_)
    )
}

pub(crate) fn message_preview(kind: &MessageType) -> PreviewContent {
    match kind {
        MessageType::Text(text) => PreviewContent::Text(text.body.as_str().into()),
        MessageType::Notice(text) => PreviewContent::Text(text.body.as_str().into()),
        MessageType::Emote(text) => PreviewContent::Text(format!("* {}", text.body).into()),
        MessageType::Image(_) => PreviewContent::Image,
        MessageType::Video(_) => PreviewContent::Video,
        MessageType::Audio(audio) if audio.voice.is_some() => PreviewContent::Voice {
            duration_ms: audio
                .audio
                .as_ref()
                .map(|details| details.duration)
                .or_else(|| audio.info.as_ref().and_then(|info| info.duration))
                .map_or(0, |duration| u64::try_from(duration.as_millis()).unwrap_or(0)),
        },
        MessageType::Audio(audio) => PreviewContent::File(audio.filename().into()),
        MessageType::File(file) => PreviewContent::File(file.filename().into()),
        _ => PreviewContent::Other,
    }
}

pub(crate) fn preview_content(content: &TimelineItemContent) -> Option<PreviewContent> {
    // Entrada na sala e outros eventos de estado não são mensagens: a lista fica sem prévia.
    let like = match content {
        TimelineItemContent::MsgLike(like) => like,
        TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
            return Some(PreviewContent::Call);
        }
        _ => return None,
    };
    Some(match &like.kind {
        MsgLikeKind::Message(message) => message_preview(message.msgtype()),
        MsgLikeKind::Redacted => PreviewContent::Deleted,
        MsgLikeKind::UnableToDecrypt(_) => PreviewContent::Undecryptable,
        MsgLikeKind::Sticker(_) => PreviewContent::Image,
        _ => PreviewContent::Other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(mine: bool) -> TimelineItem {
        TimelineItem::Message(Arc::new(Message {
            id: MessageId::new("m"),
            sender: Person { id: PersonId::new("@ana:x"), name: "Ana".into(), avatar: None },
            mine,
            timestamp_ms: 0,
            body: Body::Text("oi".into()),
            reply_to: None,
            reactions: Arc::default(),
            edited: false,
            delivery: Delivery::Sent,
            can_edit: false,
            can_delete: false,
        }))
    }

    #[test]
    fn marker_needs_a_message_from_someone_else() {
        let mut own = vec![message(false), TimelineItem::NewMessages, message(true)];
        drop_own_marker(&mut own);
        assert_eq!(own, [message(false), message(true)]);

        let news = vec![message(true), TimelineItem::NewMessages, message(true), message(false)];
        let mut kept = news.clone();
        drop_own_marker(&mut kept);
        assert_eq!(kept, news);
    }
}
