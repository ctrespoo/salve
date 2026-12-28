//! matrix-sdk-ui moves a local, implicit read position when a user posts an
//! event. That is useful for unread counts, but is not consent to send a read
//! receipt. Only consult the SDK's persisted m.read positions for check marks.

use super::{Open, SdkItem, Session, Timelines, View, rooms};
use futures_util::{StreamExt, stream};
use matrix_sdk::{
    Room,
    ruma::{
        EventId, OwnedEventId, OwnedUserId, UserId,
        events::{
            AnySyncEphemeralRoomEvent,
            receipt::{ReceiptThread, ReceiptType},
        },
        serde::Raw,
    },
    sync::{RoomUpdates, State},
};
use matrix_sdk_ui::timeline::TimelineItemContent;
use salve_api::{Person, ReadReceipt};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct Changes {
    users: HashSet<OwnedUserId>,
    /// Members whose name or avatar may have changed.
    members: HashSet<OwnedUserId>,
    reset: bool,
}

impl Timelines {
    /// A receipt on an older message can be hidden behind a more recent
    /// implicit receipt, and a reader's profile can change without any.
    /// Wake an open view even if its SDK items did not move.
    pub(crate) fn receipt_changes(&self, updates: &RoomUpdates) {
        for map in [&self.open, &self.threads] {
            for (room, open) in map.borrow().iter() {
                let Some(update) = updates.joined.get(room) else { continue };
                let mut changes = open.receipt_changes.borrow_mut();
                let before = (changes.users.len(), changes.members.len());
                let (State::Before(state) | State::After(state)) = &update.state;
                let timeline = update.timeline.events.iter().filter_map(|event| member(event.raw()));
                changes.members.extend(state.iter().filter_map(member).chain(timeline));
                for raw in &update.ephemeral {
                    let Ok(AnySyncEphemeralRoomEvent::Receipt(event)) = raw.deserialize() else { continue };
                    for (_, mut kinds) in event.content {
                        if let Some(receipts) = kinds.remove(&ReceiptType::Read) {
                            for (user, receipt) in receipts {
                                if applies(&open.view, &receipt.thread) {
                                    changes.users.insert(user);
                                }
                            }
                        }
                    }
                }
                if before != (changes.users.len(), changes.members.len()) {
                    let _ = open.refresh.unbounded_send(());
                }
            }
        }
    }

    pub(crate) fn reset_receipts(&self) {
        for map in [&self.open, &self.threads] {
            for open in map.borrow().values() {
                open.receipt_changes.borrow_mut().reset = true;
                let _ = open.refresh.unbounded_send(());
            }
        }
    }
}

/// The account described by an `m.room.member` event.
fn member<T>(event: &Raw<T>) -> Option<OwnedUserId> {
    if event.get_field::<&str>("type").ok()?? != "m.room.member" {
        return None;
    }
    event.get_field("state_key").ok()?
}

fn applies(view: &View, scope: &ReceiptThread) -> bool {
    match view {
        View::Thread(root) => matches!(scope, ReceiptThread::Thread(id) if id == root),
        View::Context(_) | View::Live => matches!(scope, ReceiptThread::Unthreaded | ReceiptThread::Main),
    }
}

struct Marker {
    event: OwnedEventId,
    timestamp_ms: Option<i64>,
}

struct Position {
    person: Person,
    markers: [Option<Marker>; 2],
}

async fn load(
    session: &Session,
    room: &Room,
    view: &View,
    user: &UserId,
) -> matrix_sdk::Result<Option<Position>> {
    let lookup = async |scope: ReceiptThread| {
        room.load_user_receipt(ReceiptType::Read, &scope, user)
            .await
            .map(|data| data.map(|(event, r)| Marker { event, timestamp_ms: r.ts.map(|at| i64::from(at.0)) }))
    };
    let markers = match view {
        View::Thread(root) => [lookup(ReceiptThread::Thread(root.clone())).await?, None],
        View::Live | View::Context(_) => {
            [lookup(ReceiptThread::Unthreaded).await?, lookup(ReceiptThread::Main).await?]
        }
    };
    if markers.iter().all(Option::is_none) {
        return Ok(None);
    }
    Ok(Some(Position { person: rooms::person(session, room, user).await, markers }))
}

#[derive(Default)]
pub(super) struct Positions {
    // Cache negative lookups too. Typing, reactions and media progress do
    // not require another storage read. Drop the cache with this timeline.
    known: BTreeMap<OwnedUserId, Option<Position>>,
}

pub(super) struct Readers {
    pub counts: Vec<u32>,
    pub anchors: HashMap<usize, Arc<[ReadReceipt]>>,
}

impl Positions {
    pub(super) async fn resolve(
        &mut self,
        session: &Session,
        room: &Room,
        open: &Open,
        items: &matrix_sdk_ui::eyeball_im::Vector<Arc<SdkItem>>,
    ) -> Readers {
        let Changes { mut users, members, reset } = open.receipt_changes.take();
        if reset {
            self.known.clear();
        }
        // Load known readers again so their name and avatar stay current.
        users.extend(members.into_iter().filter(|user| self.known.get(user).is_some_and(Option::is_some)));
        let me = room.own_user_id();
        let mut indexes = HashMap::<&EventId, usize>::new();
        let mut last_message = None;
        for (index, item) in items.iter().enumerate() {
            let Some(event) = item.as_event() else { continue };
            if let Some(id) = event.event_id() {
                if !session.is_ignored(event.sender())
                    && matches!(
                        event.content(),
                        TimelineItemContent::MsgLike(_)
                            | TimelineItemContent::FailedToParseMessageLike { .. }
                    )
                {
                    last_message = Some(index);
                }
                if let Some(anchor) = last_message {
                    indexes.insert(id, anchor);
                }
            }
            // SDK hints identify candidates, never their read position.
            for user in event.read_receipts().keys() {
                if *user != me && !self.known.contains_key(user) {
                    users.insert(user.clone());
                }
            }
        }

        let mut pending = stream::iter(users.into_iter().filter(|id| *id != me && !session.is_ignored(id)))
            .map(|user| async move {
                let result = load(session, room, &open.view, &user).await;
                (user, result)
            })
            .buffer_unordered(8);
        while let Some((user, result)) = pending.next().await {
            if let Ok(position) = result {
                self.known.insert(user, position);
            }
        }

        let mut anchors = HashMap::<usize, Vec<ReadReceipt>>::new();
        let mut counts = vec![0u32; items.len()];
        for (user, position) in &self.known {
            let Some(position) = position else { continue };
            if session.is_ignored(user) {
                continue;
            }
            // Choose by position in this timeline, never by a remote clock.
            if let Some((index, timestamp_ms)) = position
                .markers
                .iter()
                .flatten()
                .filter_map(|marker| Some((*indexes.get(&*marker.event)?, marker.timestamp_ms)))
                .max()
            {
                counts[index] = counts[index].saturating_add(1);
                anchors
                    .entry(index)
                    .or_default()
                    .push(ReadReceipt { person: position.person.clone(), timestamp_ms });
            }
        }
        let mut total = 0u32;
        for count in counts.iter_mut().rev() {
            total = total.saturating_add(*count);
            *count = total;
        }
        Readers { counts, anchors: anchors.into_iter().map(|(i, people)| (i, people.into())).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_member_events_name_a_profile_to_reload() {
        let read = |json: &str| member(&Raw::<()>::from_json_string(json.to_owned()).unwrap());
        let ana = OwnedUserId::try_from("@ana:x").unwrap();
        assert_eq!(read(r#"{"type":"m.room.member","state_key":"@ana:x"}"#), Some(ana));
        assert_eq!(read(r#"{"type":"m.room.topic","state_key":""}"#), None);
    }

    #[test]
    fn threads_never_turn_the_main_chat_gold() {
        let root = OwnedEventId::try_from("$thread").unwrap();
        let thread = View::Thread(root.clone());
        assert!(applies(&View::Live, &ReceiptThread::Unthreaded));
        assert!(applies(&View::Live, &ReceiptThread::Main));
        assert!(!applies(&thread, &ReceiptThread::Main));
        assert!(!applies(&thread, &ReceiptThread::Unthreaded));
        assert!(!applies(&View::Live, &ReceiptThread::Thread(root.clone())));
        assert!(applies(&thread, &ReceiptThread::Thread(root)));
    }
}
