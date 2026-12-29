//! Separate device delivery from user-facing alerts. Muting a room does not mark it read.
use crate::{actor::Ctx, rooms, session::Session, timeline};
use futures_channel::mpsc;
use futures_util::StreamExt;
use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        OwnedEventId, OwnedUserId,
        events::{
            poll::unstable_start::{OriginalSyncUnstablePollStartEvent, UnstablePollStartEventContent},
            room::message::{
                MessageType, OriginalSyncRoomMessageEvent, Relation, RelationWithoutReplacement,
            },
            sticker::OriginalSyncStickerEvent,
        },
        push::Action,
    },
};
use salve_api::{Event, EventId, Notification, PreviewContent, RoomId};
use std::{
    collections::{HashSet, VecDeque},
    rc::Rc,
};

const CLOCK_SLACK_MS: i64 = 30_000;
const REMEMBERED: usize = 512;
const DELIVERY_WINDOW_MS: i64 = 7 * 86_400_000;

struct Incoming {
    event_id: OwnedEventId,
    thread: Option<EventId>,
    sender: OwnedUserId,
    timestamp: i64,
    content: Content,
}

enum Content {
    Message(Box<MessageType>),
    Preview(PreviewContent),
}

pub(crate) fn listen(ctx: &Ctx, session: &Rc<Session>) {
    crate::delivery::listen(ctx, session);
    let (incoming, mut queue) = mpsc::unbounded();
    let messages = incoming.clone();
    session.client.add_event_handler(
        move |event: OriginalSyncRoomMessageEvent, room: SdkRoom, actions: Vec<Action>| {
            if !matches!(event.content.relates_to, Some(Relation::Replacement(_)))
                && !matches!(event.content.msgtype, MessageType::VerificationRequest(_))
            {
                let item = Incoming {
                    event_id: event.event_id,
                    sender: event.sender,
                    timestamp: event.origin_server_ts.0.into(),
                    thread: match event.content.relates_to {
                        Some(Relation::Thread(thread)) => Some(EventId::new(thread.event_id.as_str())),
                        _ => None,
                    },
                    content: Content::Message(Box::new(event.content.msgtype)),
                };
                let _ = messages.unbounded_send((item, room, actions));
            }
            async {}
        },
    );
    let polls = incoming.clone();
    session.client.add_event_handler(
        move |event: OriginalSyncUnstablePollStartEvent, room: SdkRoom, actions: Vec<Action>| {
            if let UnstablePollStartEventContent::New(start) = event.content {
                let item = Incoming {
                    event_id: event.event_id,
                    sender: event.sender,
                    timestamp: event.origin_server_ts.0.into(),
                    thread: match start.relates_to {
                        Some(RelationWithoutReplacement::Thread(thread)) => {
                            Some(EventId::new(thread.event_id.as_str()))
                        }
                        _ => None,
                    },
                    content: Content::Preview(crate::polls::preview(&start.poll_start.question.text)),
                };
                let _ = polls.unbounded_send((item, room, actions));
            }
            async {}
        },
    );
    session.client.add_event_handler(
        move |event: OriginalSyncStickerEvent, room: SdkRoom, actions: Vec<Action>| {
            let item = Incoming {
                event_id: event.event_id,
                sender: event.sender,
                timestamp: event.origin_server_ts.0.into(),
                thread: match event.content.relates_to {
                    Some(Relation::Thread(thread)) => Some(EventId::new(thread.event_id.as_str())),
                    _ => None,
                },
                content: Content::Preview(PreviewContent::Sticker),
            };
            let _ = incoming.unbounded_send((item, room, actions));
            async {}
        },
    );
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        let mut seen = HashSet::<OwnedEventId>::new();
        let mut order = VecDeque::new();
        while let Some((event, room, actions)) = queue.next().await {
            if owner.client.user_id().is_some_and(|me| me == event.sender)
                || owner.is_ignored(&event.sender)
                || !seen.insert(event.event_id.clone())
            {
                continue;
            }
            order.push_back(event.event_id.clone());
            if order.len() > REMEMBERED
                && let Some(oldest) = order.pop_front()
            {
                seen.remove(&oldest);
            }
            if event.timestamp >= rooms::now_ms() - DELIVERY_WINDOW_MS && crate::rooms::one_to_one(&room) {
                crate::delivery::acknowledge(&owner, &room, &event.sender, &event.event_id);
            }
            if event.timestamp >= i64::from(owner.started.0) - CLOCK_SLACK_MS
                && actions.iter().any(Action::should_notify)
            {
                owner.emit(Event::Notify(build(&owner, &room, event, &actions).await));
            }
        }
    });
}

async fn build(session: &Session, room: &SdkRoom, event: Incoming, actions: &[Action]) -> Notification {
    let content = match event.content {
        Content::Message(message) => {
            timeline::message_preview(&message, &rooms::link_names(session, room, &message).await)
        }
        Content::Preview(preview) => preview,
    };
    Notification {
        room: RoomId::new(room.room_id().as_str()),
        event: EventId::new(event.event_id.as_str()),
        thread: event.thread,
        room_name: rooms::room_name(room).await,
        sender: rooms::person(session, room, &event.sender).await,
        content,
        mention: actions.iter().any(Action::is_highlight),
    }
}
