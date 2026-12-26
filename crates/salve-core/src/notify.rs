//! Avisos: só mensagens novas, de outra pessoa, que as regras de push mandam notificar.

use crate::{actor::Ctx, rooms, session::Session, timeline};
use futures_channel::mpsc;
use futures_util::StreamExt;
use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        OwnedEventId,
        events::room::message::{OriginalSyncRoomMessageEvent, Relation},
        push::Action,
    },
};
use salve_api::{Event, Notification, RoomId};
use std::{
    collections::{HashSet, VecDeque},
    rc::Rc,
};

/// Folga para relógios diferentes entre este aparelho e o provedor.
const CLOCK_SLACK_MS: i64 = 30_000;
const REMEMBERED: usize = 512;

pub(crate) fn listen(ctx: &Ctx, session: &Rc<Session>) {
    let (incoming, mut queue) = mpsc::unbounded();
    session.client.add_event_handler(
        move |event: OriginalSyncRoomMessageEvent, room: SdkRoom, actions: Vec<Action>| {
            let incoming = incoming.clone();
            async move {
                // A sessão pode já ter terminado.
                let _ = incoming.unbounded_send((event, room, actions));
            }
        },
    );
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        let mut seen = HashSet::<OwnedEventId>::new();
        let mut order = VecDeque::new();
        while let Some((event, room, actions)) = queue.next().await {
            if !seen.insert(event.event_id.clone()) {
                continue;
            }
            order.push_back(event.event_id.clone());
            if order.len() > REMEMBERED
                && let Some(oldest) = order.pop_front()
            {
                seen.remove(&oldest);
            }
            if let Some(notification) = build(&owner, &room, &event, &actions).await {
                owner.emit(Event::Notify(notification));
            }
        }
    });
}

async fn build(
    session: &Session,
    room: &SdkRoom,
    event: &OriginalSyncRoomMessageEvent,
    actions: &[Action],
) -> Option<Notification> {
    let old = i64::from(event.origin_server_ts.0) < i64::from(session.started.0) - CLOCK_SLACK_MS;
    let edit = matches!(event.content.relates_to, Some(Relation::Replacement(_)));
    let mine = session.client.user_id().is_some_and(|me| me == event.sender);
    if old || edit || mine || !actions.iter().any(Action::should_notify) {
        return None;
    }
    Some(Notification {
        room: RoomId::new(room.room_id().as_str()),
        room_name: rooms::room_name(room).await,
        sender: rooms::person(session, room, &event.sender).await,
        content: timeline::message_preview(
            &event.content.msgtype,
            &rooms::link_names(session, room, &event.content.msgtype).await,
        ),
        mention: actions.iter().any(Action::is_highlight),
    })
}
