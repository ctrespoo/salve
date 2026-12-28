//! Device delivery for direct messages. The public m.read event only indicates reading.
//! A receipt travels to the sender's devices via Olm, outside the room timeline.
use crate::{actor::Ctx, session::Session};
use futures_channel::mpsc;
use futures_util::{FutureExt, StreamExt};
use matrix_sdk::{
    Client, Room, RoomState,
    deserialized_responses::EncryptionInfo,
    ruma::{
        EventId, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId,
        events::{AnyToDeviceEventContent, ToDeviceEvent, macros::EventContent},
        serde::Raw,
    },
    sleep::sleep,
};
use matrix_sdk_base::crypto::CollectStrategy;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    time::Duration,
};

const TYPE: &str = "io.github.ctrespoo.salve.delivered";
const BATCH: usize = 64;
const LIMIT: usize = 2048;
type Acknowledgement = (OwnedRoomId, OwnedUserId, OwnedEventId);

#[derive(Clone, Deserialize, Serialize, EventContent)]
#[ruma_event(type = "io.github.ctrespoo.salve.delivered", kind = ToDevice)]
struct DeliveredEventContent {
    room_id: OwnedRoomId,
    event_ids: Vec<OwnedEventId>,
}

const CACHE: &[u8] = b"io.github.ctrespoo.salve.delivery-cache.v1";
const SAVED: usize = 512;
type Fingerprint = [u8; blake3::OUT_LEN];

#[derive(Default)]
struct Recent {
    events: HashSet<Fingerprint>,
    order: VecDeque<Fingerprint>,
}

impl Recent {
    fn insert(&mut self, fingerprint: Fingerprint) -> bool {
        if !self.events.insert(fingerprint) {
            return false;
        }
        if self.order.len() >= LIMIT
            && let Some(old) = self.order.pop_front()
        {
            self.events.remove(&old);
        }
        self.order.push_back(fingerprint);
        true
    }

    fn encode(&self) -> Vec<u8> {
        let count = SAVED.min(self.order.len());
        let mut bytes = Vec::with_capacity(count * blake3::OUT_LEN);
        for item in self.order.range(self.order.len() - count..) {
            bytes.extend_from_slice(item);
        }
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        let mut recent = Self::default();
        if bytes.len() <= SAVED * blake3::OUT_LEN && bytes.len().is_multiple_of(blake3::OUT_LEN) {
            for chunk in bytes.as_chunks::<{ blake3::OUT_LEN }>().0 {
                recent.insert(*chunk);
            }
        }
        recent
    }
}

pub(crate) struct Receipts {
    key: Fingerprint,
    recent: RefCell<Recent>,
}

impl Receipts {
    pub(crate) async fn restore(client: &Client, passphrase: &str) -> Self {
        // SDK custom state-store values can be raw bytes. Store only per-account
        // fingerprints. Neither Matrix IDs nor message text needs to be persisted here.
        let key = blake3::derive_key("io.github.ctrespoo.salve delivery cache v1", passphrase.as_bytes());
        let recent = match client.state_store().get_custom_value(CACHE).await {
            Ok(Some(bytes)) => Recent::decode(&bytes),
            Ok(None) => Recent::default(),
            Err(error) => {
                log::debug!("Delivery history unavailable: {error}");
                Recent::default()
            }
        };
        Self { key, recent: RefCell::new(recent) }
    }

    fn fingerprint(&self, room: &RoomId, event: &EventId) -> Fingerprint {
        let mut digest = blake3::Hasher::new_keyed(&self.key);
        digest.update(&(room.as_str().len() as u64).to_le_bytes());
        digest.update(room.as_bytes());
        digest.update(event.as_bytes());
        *digest.finalize().as_bytes()
    }

    pub(crate) fn contains(&self, room: &RoomId, event: &EventId) -> bool {
        let recent = self.recent.borrow();
        !recent.events.is_empty() && recent.events.contains(&self.fingerprint(room, event))
    }

    fn insert(&self, content: DeliveredEventContent) -> bool {
        let mut recent = self.recent.borrow_mut();
        let mut changed = false;
        for event in content.event_ids {
            changed |= recent.insert(self.fingerprint(&content.room_id, &event));
        }
        changed
    }

    async fn save(&self, client: &Client) {
        let bytes = self.recent.borrow().encode();
        if let Err(error) = client.state_store().set_custom_value_no_read(CACHE, bytes).await {
            log::debug!("Could not persist delivery history: {error}");
        }
    }
}

pub(crate) fn partner(session: &Session, room: &Room, user: &UserId) -> bool {
    room.state() == RoomState::Joined
        && session.client.user_id() != Some(user)
        && !session.is_ignored(user)
        && crate::rooms::one_to_one(room)
        && (room.direct_targets().into_iter().any(|target| target.into_user_id().as_deref() == Some(user))
            || session.direct_hints.borrow().get(room.room_id()).is_some_and(|id| id == user))
}

#[derive(Default)]
pub(crate) struct Outgoing {
    tx: Option<mpsc::Sender<Acknowledgement>>,
    seen: Recent,
}

// A sync event and its decrypted inbox preview can arrive in either order.
// Remember a suppressed acknowledgement as well, so enabling the preference
// later cannot disclose a message received with it switched off.
pub(crate) fn acknowledge(session: &Session, room: &Room, user: &UserId, event: &EventId) {
    let mut queue = session.acknowledgements.borrow_mut();
    if queue.seen.insert(session.delivered.fingerprint(room.room_id(), event))
        && session.privacy.get().acknowledge_delivery
        && partner(session, room, user)
        && let Some(sender) = &mut queue.tx
    {
        let _ = sender.try_send((room.room_id().to_owned(), user.to_owned(), event.to_owned()));
    }
}

pub(crate) fn listen(ctx: &Ctx, session: &Rc<Session>) {
    let (tx, mut rx) = tokio::sync::mpsc::channel(128);
    session.client.add_event_handler(
        move |event: ToDeviceEvent<DeliveredEventContent>, info: Option<EncryptionInfo>| {
            if info.is_some_and(|info| info.sender == event.sender)
                && (1..=BATCH).contains(&event.content.event_ids.len())
            {
                let _ = tx.try_send(event);
            }
            async {}
        },
    );
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        while let Some(event) = rx.recv().await {
            let Some(room) = owner.client.get_room(&event.content.room_id) else { continue };
            if partner(&owner, &room, &event.sender) && owner.delivered.insert(event.content) {
                owner.delivered.save(&owner.client).await;
                owner.timelines.refresh_room(room.room_id());
                let _ = owner.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
            }
        }
    });

    let (tx, mut rx) = mpsc::channel::<Acknowledgement>(512);
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        let mut lookups = DeviceLookups::default();
        while let Some(first) = rx.next().await {
            sleep(Duration::from_millis(120)).await;
            let mut batch = HashMap::new();
            for (room, user, id) in std::iter::once(first)
                .chain(std::iter::from_fn(|| rx.next().now_or_never().flatten()))
                .take(BATCH)
            {
                batch.entry((room, user)).or_insert_with(Vec::new).push(id);
            }
            for ((room_id, user), event_ids) in batch {
                if owner.privacy.get().acknowledge_delivery
                    && owner.client.get_room(&room_id).is_some_and(|room| partner(&owner, &room, &user))
                {
                    send(&owner, &user, DeliveredEventContent { room_id, event_ids }, &mut lookups).await;
                }
            }
        }
    });
    session.acknowledgements.borrow_mut().tx = Some(tx);
}

// Some clients never publish any device keys. Avoid querying them for every message.
#[derive(Default)]
struct DeviceLookups(HashMap<OwnedUserId, i64>);

impl DeviceLookups {
    fn begin(&mut self, user: &UserId, now: i64) -> bool {
        self.0.retain(|_, last| (0..60_000).contains(&now.saturating_sub(*last)));
        if self.0.contains_key(user) || self.0.len() >= 128 {
            return false;
        }
        self.0.insert(user.to_owned(), now);
        true
    }
}

async fn send(session: &Session, user: &UserId, content: DeliveredEventContent, lookups: &mut DeviceLookups) {
    let encryption = session.client.encryption();
    let Ok(mut devices) = encryption.get_user_devices(user).await else { return };
    if devices.devices().next().is_none() {
        // A new installation can receive a DM in the inbox before the SDK
        // tracks the sender. Refresh the device list without opening the room.
        if !session.privacy.get().acknowledge_delivery
            || !lookups.begin(user, crate::rooms::now_ms())
            || encryption.request_user_identity(user).await.is_err()
        {
            return;
        }
        let Ok(updated) = encryption.get_user_devices(user).await else { return };
        devices = updated;
    }
    // The conversation or privacy settings may have changed during discovery.
    let devices: Vec<_> = devices.devices().collect();
    if devices.is_empty()
        || !session.privacy.get().acknowledge_delivery
        || !session.client.get_room(&content.room_id).is_some_and(|room| partner(session, &room, user))
    {
        return;
    }
    let Ok(json) = serde_json::value::to_raw_value(&content) else { return };
    let raw = Raw::<AnyToDeviceEventContent>::from_json(json);
    if let Err(error) = encryption
        .encrypt_and_send_raw_to_device(devices.iter().collect(), TYPE, raw, CollectStrategy::AllDevices)
        .await
    {
        log::debug!("Delivery receipt unavailable: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::{event_id, room_id, user_id};

    #[test]
    fn missing_device_queries_have_a_per_sender_cooldown() {
        let mut lookups = DeviceLookups::default();
        let ana = user_id!("@ana:example.org");
        let bia = user_id!("@bia:example.org");
        assert!(lookups.begin(ana, 100));
        assert!(lookups.begin(bia, 200));
        assert!(!lookups.begin(ana, 60_099));
        assert!(lookups.begin(ana, 60_100));
        assert!(!lookups.begin(bia, 60_100));
        assert!(lookups.begin(ana, 0));
    }

    #[test]
    fn duplicates_and_another_room_cannot_change_a_receipt() {
        let state = Receipts { key: [0; 32], recent: RefCell::default() };
        let room = room_id!("!a:example.org");
        let other = room_id!("!b:example.org");
        let id = event_id!("$event");
        let content = DeliveredEventContent { room_id: room.to_owned(), event_ids: vec![id.to_owned()] };
        assert!(state.insert(content.clone()));
        assert!(!state.insert(content));
        assert!(state.contains(room, id));
        assert!(!state.contains(other, id));
        let cache = state.recent.borrow().encode();
        assert_eq!(cache.len(), blake3::OUT_LEN);
        let restored = Receipts { key: state.key, recent: RefCell::new(Recent::decode(&cache)) };
        assert!(restored.contains(room, id));
        let different = Receipts { key: [1; 32], recent: RefCell::new(Recent::decode(&cache)) };
        assert!(!different.contains(room, id));
    }

    #[test]
    fn storage_is_bounded_and_handles_truncated_data() {
        let mut recent = Recent::default();
        for index in 0..=LIMIT {
            recent.insert(*blake3::hash(&index.to_le_bytes()).as_bytes());
        }
        assert_eq!(recent.events.len(), LIMIT);
        let bytes = recent.encode();
        let restored = Recent::decode(&bytes);
        assert_eq!(restored.events.len(), SAVED);
        assert_eq!(restored.order.back(), recent.order.back());
        assert_eq!(restored.order.front(), recent.order.get(LIMIT - SAVED));
        assert!(Recent::decode(&bytes[1..]).events.is_empty());
        assert!(Recent::decode(&[0; (SAVED + 1) * blake3::OUT_LEN]).events.is_empty());
    }
}
