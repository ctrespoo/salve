//! Typing updates apply to the inbox as well as the open chat. Keep these
//! transient events independent of timeline pagination and decryption.

use crate::{actor::Ctx, notes, rooms, session::Session};
use matrix_sdk::{Room, RoomState, ruma::events::typing::SyncTypingEvent};
use salve_api::{Event, RoomId};
use std::rc::Rc;

pub(crate) fn listen(ctx: &Ctx, session: &Rc<Session>) {
    // Typing is disposable. A burst from many rooms must not hold up sync or
    // consume unbounded memory. The UI also expires entries on its own.
    let (tx, mut rx) = tokio::sync::mpsc::channel(128);
    session.client.add_event_handler(move |event: SyncTypingEvent, room: Room| {
        if room.state() == RoomState::Joined && !notes::owned(&room) {
            let _ = tx.try_send((room, event.content.user_ids));
        }
        std::future::ready(())
    });
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        while let Some((room, users)) = rx.recv().await {
            if room.state() != RoomState::Joined {
                continue;
            }
            let mut people = Vec::new();
            for user in users.iter().filter(|id| *id != room.own_user_id() && !owner.is_ignored(id)).take(3) {
                people.push(rooms::person(&owner, &room, user).await);
            }
            owner.emit(Event::Typing { room: RoomId::new(room.room_id().as_str()), people: people.into() });
        }
    });
}
