//! Ring with `m.rtc.notification` (MSC4075) and handle rejection (MSC4310). Accept legacy `call.notify` on
//! receipt. Sending both would create duplicate mentions.

use matrix_sdk::{
    Room,
    ruma::{OwnedEventId, OwnedUserId},
};
use serde_json::{Value, json};
use std::cell::RefCell;

/// Ring lifetime.
pub(super) const LIFETIME_MS: i64 = 30_000;
const NOTIFICATION: &str = "org.matrix.msc4075.rtc.notification";
const DECLINE: &str = "org.matrix.msc4310.rtc.decline";

/// Incoming event shapes. Ruma's `EventContent` generates unused aliases and tests a `cfg` local to its own
/// crate.
#[allow(dead_code, unexpected_cfgs)]
pub(super) mod wire {
    use matrix_sdk::ruma::events::{Mentions, macros::EventContent};
    use serde::{Deserialize, Serialize};

    macro_rules! ring_content {
        ($name:ident, $kind:literal) => {
            #[derive(Clone, Debug, Deserialize, Serialize, EventContent)]
            #[ruma_event(type = $kind, kind = MessageLike)]
            pub(in super::super) struct $name {
                pub(in super::super) notification_type: Option<String>,
                pub(in super::super) notify_type: Option<String>,
                pub(in super::super) sender_ts: Option<i64>,
                pub(in super::super) lifetime: Option<i64>,
                #[serde(rename = "m.mentions")]
                pub(in super::super) mentions: Option<Mentions>,
                #[serde(rename = "m.call.intent")]
                pub(in super::super) intent: Option<String>,
            }
        };
    }

    ring_content!(RtcNotificationEventContent, "org.matrix.msc4075.rtc.notification");
    ring_content!(StableNotificationEventContent, "m.rtc.notification");
    ring_content!(CallNotifyEventContent, "org.matrix.msc4075.call.notify");

    #[derive(Clone, Debug, Deserialize, Serialize, EventContent)]
    #[ruma_event(type = "org.matrix.msc4310.rtc.decline", kind = MessageLike)]
    pub(in super::super) struct DeclineEventContent {
        #[serde(rename = "m.relates_to")]
        pub(in super::super) relates_to: Option<Relation>,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    pub(in super::super) struct Relation {
        pub(in super::super) event_id: matrix_sdk::ruma::OwnedEventId,
    }
}

pub(super) use wire::*;

/// Incoming ring.
pub(super) struct Ring {
    pub(super) room: Room,
    pub(super) from: OwnedUserId,
    /// Event referenced by a rejection. The older format has no rejection event.
    pub(super) notification: Option<OwnedEventId>,
    pub(super) expires_ms: i64,
    pub(super) received_ms: i64,
    pub(super) video: bool,
}

/// Ring expiry. Only trust a sender timestamp close to the server's time. Bound future server timestamps by
/// the maximum duration from now.
pub(super) fn expiry(server_ts: i64, sender_ts: Option<i64>, lifetime: Option<i64>, now_ms: i64) -> i64 {
    let start = sender_ts.filter(|ts| ts.abs_diff(server_ts) <= 20_000).unwrap_or(server_ts);
    let end = start.saturating_add(lifetime.unwrap_or(LIFETIME_MS).clamp(0, 2 * LIFETIME_MS));
    end.min(now_ms.saturating_add(2 * LIFETIME_MS))
}

/// Ring the room and record the notification ID in `sent`. Continue silently if the server does not
/// respond.
pub(super) async fn send(
    room: &Room,
    membership: &str,
    video: bool,
    now_ms: i64,
    sent: &RefCell<Option<OwnedEventId>>,
) {
    let intent = if video { "video" } else { "audio" };
    let notification = json!({
        "notification_type": "ring",
        "sender_ts": now_ms,
        "lifetime": LIFETIME_MS,
        "m.mentions": { "room": true },
        "m.relates_to": { "rel_type": "m.reference", "event_id": membership },
        "m.call.intent": intent,
    });
    let mut result = room.send_raw(NOTIFICATION, notification.clone()).await;
    // On the Web, an IndexedDB `TransactionInactiveError` can cause the first encryption attempt to fail.
    if result.is_err() {
        result = room.send_raw(NOTIFICATION, notification).await;
    }
    match result {
        Ok(response) => {
            sent.replace(Some(response.response.event_id));
        }
        Err(error) => log::warn!(error:? = error; "Could not send incoming call notification"),
    }
}

pub(super) async fn decline(room: &Room, notification: &OwnedEventId) {
    let content: Value = json!({
        "m.relates_to": { "rel_type": "m.reference", "event_id": notification },
    });
    if let Err(error) = room.send_raw(DECLINE, content).await {
        log::warn!(error:? = error; "Could not decline call");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_distrusts_a_wrong_clock() {
        assert_eq!(expiry(100_000, Some(99_000), Some(30_000), 100_000), 129_000);
        assert_eq!(expiry(100_000, Some(9_000_000), Some(30_000), 100_000), 130_000);
        assert_eq!(expiry(100_000, None, Some(i64::MAX), 100_000), 160_000);
        // Server clock ahead of local time.
        assert_eq!(expiry(9_000_000, None, None, 100_000), 160_000);
    }
}
