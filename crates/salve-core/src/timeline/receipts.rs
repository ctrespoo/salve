//! The SDK also infers positions from ordinary messages. Only the confirmed
//! DM partner's persisted public receipt can turn checks gold.

use super::{Open, SdkItem, Session, Timelines, View};
use matrix_sdk::{
    Room,
    ruma::{
        OwnedEventId, UserId,
        api::client::receipt::create_receipt::v3::ReceiptType as SendReceipt,
        events::{
            AnySyncEphemeralRoomEvent,
            receipt::{ReceiptThread, ReceiptType},
        },
    },
    sync::RoomUpdates,
};
use matrix_sdk_ui::timeline::TimelineItemContent;
use salve_api::{Person, ReadReceipt, RoomId};
use std::{collections::HashMap, sync::Arc};

impl Session {
    /// Use the inbox classification (including Space links), then recheck
    /// membership and room access. Unknown or stale rooms stay private.
    fn receipt_peer(&self, room: &Room) -> Option<Person> {
        let listed = self.listed.borrow();
        let person = listed.get(room.room_id().as_str())?.as_ref()?;
        let user = <&UserId>::try_from(person.id.as_str()).ok()?;
        crate::delivery::partner(self, room, user).then(|| person.clone())
    }

    pub(super) fn share_read(&self, room: &Room) -> bool {
        self.privacy.get().public_read && self.receipt_peer(room).is_some()
    }

    pub(super) fn read_receipt(&self, room: &Room) -> SendReceipt {
        if self.share_read(room) { SendReceipt::Read } else { SendReceipt::ReadPrivate }
    }

    /// A room can stop being a DM with no new message. A profile
    /// change can also update the reader's name or avatar.
    pub(crate) fn refresh_receipt_peers(&self, previous: &HashMap<RoomId, Option<Person>>) {
        let listed = self.listed.borrow();
        for map in [&self.timelines.open, &self.timelines.threads] {
            for (room, open) in map.borrow().iter() {
                let id = room.as_str();
                if previous.get(id).and_then(Option::as_ref) != listed.get(id).and_then(Option::as_ref) {
                    open.refresh_receipt();
                }
            }
        }
    }

    /// A public receipt behind an implicit position can leave SDK items unchanged.
    pub(crate) fn receipt_changes(&self, updates: &RoomUpdates) {
        let listed = self.listed.borrow();
        for map in [&self.timelines.open, &self.timelines.threads] {
            for (room, open) in map.borrow().iter() {
                let Some(Some(peer)) = listed.get(room.as_str()) else { continue };
                let Some(update) = updates.joined.get(room) else { continue };
                let changed = update.ephemeral.iter().any(|raw| {
                    let Ok(AnySyncEphemeralRoomEvent::Receipt(event)) = raw.deserialize() else {
                        return false;
                    };
                    event.content.values().any(|kinds| {
                        kinds.get(&ReceiptType::Read).is_some_and(|receipts| {
                            receipts.iter().any(|(user, receipt)| {
                                user.as_str() == peer.id.as_str() && applies(&open.view, &receipt.thread)
                            })
                        })
                    })
                });
                if changed {
                    open.refresh_receipt();
                }
            }
        }
    }
}

impl Open {
    fn refresh_receipt(&self) {
        self.receipt_dirty.set(true);
        let _ = self.refresh.unbounded_send(());
    }
}

impl Timelines {
    pub(crate) fn reset_receipts(&self) {
        for map in [&self.open, &self.threads] {
            for open in map.borrow().values() {
                open.refresh_receipt();
            }
        }
    }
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

/// At most one peer and two receipt scopes per view. Cache negative
/// lookups too. No reader list or per-message allocation for shared rooms.
#[derive(Default)]
pub(super) struct Positions {
    known: Option<(salve_api::UserId, [Option<Marker>; 2])>,
}

async fn load(room: &Room, view: &View, user: &UserId) -> matrix_sdk::Result<[Option<Marker>; 2]> {
    let lookup = async |scope: ReceiptThread| {
        room.load_user_receipt(ReceiptType::Read, &scope, user)
            .await
            .map(|data| data.map(|(event, r)| Marker { event, timestamp_ms: r.ts.map(|at| i64::from(at.0)) }))
    };
    Ok(match view {
        View::Thread(root) => [lookup(ReceiptThread::Thread(root.clone())).await?, None],
        View::Live | View::Context(_) => {
            [lookup(ReceiptThread::Unthreaded).await?, lookup(ReceiptThread::Main).await?]
        }
    })
}

impl Positions {
    pub(super) async fn resolve(
        &mut self,
        session: &Session,
        room: &Room,
        open: &Open,
        items: &matrix_sdk_ui::eyeball_im::Vector<Arc<SdkItem>>,
    ) -> Option<(usize, Arc<[ReadReceipt]>)> {
        let Some(person) = session.receipt_peer(room) else {
            self.known = None;
            return None;
        };
        if open.receipt_dirty.replace(false) || self.known.as_ref().is_none_or(|(id, _)| *id != person.id) {
            self.known = None;
            let user = <&UserId>::try_from(person.id.as_str()).ok()?;
            let positions = load(room, &open.view, user).await.ok()?;
            self.known = Some((person.id.clone(), positions));
        }
        let (_, markers) = self.known.as_ref()?;
        if markers.iter().all(Option::is_none) {
            return None;
        }
        // Find the newest marker by timeline order, never by remote clock.
        // A state event anchors the receipt to the preceding visible message.
        let mut reached = None;
        for (index, item) in items.iter().enumerate().rev() {
            let Some(event) = item.as_event() else { continue };
            let Some(id) = event.event_id() else { continue };
            if reached.is_none() {
                reached = markers
                    .iter()
                    .flatten()
                    .filter(|marker| marker.event == id)
                    .max_by_key(|marker| marker.timestamp_ms);
            }
            if let Some(marker) = reached
                && !session.is_ignored(event.sender())
                && !super::verification_content(event.content())
                && matches!(
                    event.content(),
                    TimelineItemContent::MsgLike(_) | TimelineItemContent::FailedToParseMessageLike { .. }
                )
            {
                return Some((index, Arc::from([ReadReceipt { person, timestamp_ms: marker.timestamp_ms }])));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::OwnedEventId;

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
