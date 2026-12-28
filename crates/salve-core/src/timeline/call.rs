//! Outcome of a ringing call, whether answered, missed or declined.

use crate::queue;
use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        UserId,
        events::receipt::{ReceiptThread, ReceiptType},
    },
};
use matrix_sdk_ui::{
    eyeball_im::Vector,
    timeline::{EventTimelineItem, TimelineItem, TimelineItemContent},
};
use salve_api::CallOutcome;
use serde_json::Value;
use std::sync::Arc;

/// Default ring duration when the notification omits it.
const LIFETIME_MS: i64 = 30_000;

/// What a subsequent event tells us about the call.
enum Signal {
    /// Later events belong to a different call.
    Ring,
    Joined(bool),
    Declined,
    Other,
}

fn signal(event: &Value) -> Signal {
    match event["type"].as_str().unwrap_or_default() {
        "m.rtc.notification" | "org.matrix.msc4075.rtc.notification" => Signal::Ring,
        "org.matrix.msc3401.call.member" | "m.call.member" => {
            Signal::Joined(event["content"].as_object().is_some_and(|content| !content.is_empty()))
        }
        "m.rtc.decline" | "org.matrix.msc4310.rtc.decline" => Signal::Declined,
        _ => Signal::Other,
    }
}

fn raw(event: &EventTimelineItem) -> Option<Value> {
    serde_json::from_str(event.original_json()?.json().get()).ok()
}

struct Ring<'a> {
    caller: &'a str,
    content: &'a Value,
    sent_ms: i64,
    declined: bool,
}

/// Call outcome and expiry if still ringing.
fn resolve<'a>(
    ring: Ring<'_>,
    later: impl Iterator<Item = (&'a str, Signal)>,
    now_ms: i64,
) -> (CallOutcome, Option<i64>) {
    let started = (CallOutcome::Started, None);
    // A silent notification requires no answer.
    if ring.content["notification_type"] != "ring" {
        return started;
    }
    let lifetime = ring.content["lifetime"].as_i64().unwrap_or(LIFETIME_MS).clamp(0, 2 * LIFETIME_MS);
    let until = ring.sent_ms.saturating_add(lifetime);
    let mut gave_up = false;
    let mut declined = ring.declined;
    for (sender, signal) in later {
        match signal {
            Signal::Ring => break,
            Signal::Joined(true) if sender != ring.caller => return started,
            // The ring ends when the caller leaves. Later joins and declines belong to a call back.
            Signal::Joined(false) if sender == ring.caller => {
                gave_up = true;
                break;
            }
            Signal::Declined if sender != ring.caller => declined = true,
            Signal::Joined(_) | Signal::Declined | Signal::Other => {}
        }
    }
    if declined {
        (CallOutcome::Declined, None)
    } else if !gave_up && now_ms < until {
        (CallOutcome::Started, Some(until))
    } else {
        (CallOutcome::Missed, None)
    }
}

/// Resolve a ringing notification on the timeline.
pub(super) fn outcome(
    items: &Vector<Arc<TimelineItem>>,
    ring: &EventTimelineItem,
    declined: bool,
    now_ms: i64,
) -> (CallOutcome, Option<i64>) {
    let content = raw(ring).map(|raw| raw["content"].clone()).unwrap_or_default();
    let later = items
        .iter()
        .filter_map(|item| item.as_event())
        .skip_while(|event| event.event_id() != ring.event_id())
        .skip(1)
        .map(|event| {
            let signal = match event.content() {
                TimelineItemContent::RtcNotification { .. } => Signal::Ring,
                // Check state first to avoid parsing every message after the call.
                TimelineItemContent::OtherState(_) => raw(event).map_or(Signal::Other, |raw| signal(&raw)),
                _ => Signal::Other,
            };
            (event.sender().as_str(), signal)
        });
    let ring = Ring {
        caller: ring.sender().as_str(),
        content: &content,
        sent_ms: i64::from(ring.timestamp().0),
        declined,
    };
    resolve(ring, later, now_ms)
}

/// Room call information for the conversation list.
#[derive(Default)]
pub(crate) struct Calls {
    /// Outcome of the latest call.
    pub(crate) latest: Option<CallOutcome>,
    /// Missed calls since the last read.
    pub(crate) missed: u32,
    /// When the active ring expires.
    pub(crate) expires: Option<i64>,
}

/// Read cached room events. Calls before `since_ms` are already seen.
pub(crate) async fn calls(room: &SdkRoom, me: &UserId, since_ms: i64, now_ms: i64) -> Calls {
    let mut calls = Calls::default();
    let Ok((cache, _handles)) = queue::event_cache(room).await else { return calls };
    let Ok(events) = cache.events().await else { return calls };
    let is_ring = |kind: &str| kind.ends_with("rtc.notification");
    if !events.iter().any(|event| event.raw().get_field::<&str>("type").ok().flatten().is_some_and(is_ring)) {
        return calls;
    }
    let events: Vec<Value> =
        events.iter().filter_map(|event| serde_json::from_str(event.raw().json().get()).ok()).collect();

    let mut read = Vec::new();
    let mut read_ms = since_ms;
    for kind in [ReceiptType::Read, ReceiptType::ReadPrivate] {
        for thread in [ReceiptThread::Unthreaded, ReceiptThread::Main] {
            if let Ok(Some((event, receipt))) = room.load_user_receipt(kind.clone(), &thread, me).await {
                read.push(event);
                read_ms = read_ms.max(receipt.ts.map_or(0, |ts| i64::from(ts.0)));
            }
        }
    }

    let mut unread = true;
    for (index, event) in events.iter().enumerate().rev() {
        let id = event["event_id"].as_str().unwrap_or_default();
        unread &= !read.iter().any(|read| read == id);
        if !matches!(signal(event), Signal::Ring) {
            continue;
        }
        let sent_ms = event["origin_server_ts"].as_i64().unwrap_or_default();
        let caller = event["sender"].as_str().unwrap_or_default();
        let later = events[index + 1..].iter().map(|event| {
            let signal = match signal(event) {
                // Only a rejection of this ring counts.
                Signal::Declined if event["content"]["m.relates_to"]["event_id"] != id => Signal::Other,
                signal => signal,
            };
            (event["sender"].as_str().unwrap_or_default(), signal)
        });
        let ring = Ring { caller, content: &event["content"], sent_ms, declined: false };
        let (outcome, until) = resolve(ring, later, now_ms);
        calls.latest.get_or_insert(outcome);
        calls.expires = calls.expires.into_iter().chain(until).min();
        if outcome == CallOutcome::Missed && caller != me && unread && sent_ms > read_ms {
            calls.missed += 1;
        }
    }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_back_does_not_answer_the_missed_ring() {
        let content = serde_json::json!({ "notification_type": "ring" });
        for declined in [false, true] {
            let ring = Ring { caller: "@a:x", content: &content, sent_ms: 0, declined };
            let later =
                [("@a:x", Signal::Joined(false)), ("@b:x", Signal::Joined(true)), ("@b:x", Signal::Ring)];
            let expected = if declined { CallOutcome::Declined } else { CallOutcome::Missed };
            assert_eq!(resolve(ring, later.into_iter(), 60_000), (expected, None));
        }
    }
}
