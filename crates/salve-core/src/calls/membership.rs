//! Read, validate and publish Element Call-compatible MatrixRTC memberships in
//! `org.matrix.msc3401.call.member` room state. Use delayed leaves (MSC4140) where supported.

use super::{lease, lease::Lease, transport};
use crate::error::{self, Result};
use matrix_sdk::{
    Client, Room,
    config::RequestConfig,
    deserialized_responses::RawAnySyncOrStrippedState,
    ruma::{
        MilliSecondsSinceUnixEpoch, OwnedDeviceId, OwnedUserId, UserId,
        api::client::delayed_events::{
            DelayParameters, delayed_state_event, update_delayed_event::UpdateAction,
        },
        events::{StateEventType, call::member::CallMemberEventContent, room::member::MembershipState},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashSet, rc::Rc, time::Duration};

pub(super) const EVENT_TYPE: &str = "org.matrix.msc3401.call.member";

/// Advertised lifetime when the server can remove stale memberships.
const EXPIRES_MS: i64 = 4 * 60 * 60 * 1000;
/// Keep lifetimes short without delayed events to prevent hours of stale presence.
const SHORT_EXPIRES_MS: i64 = 5 * 60 * 1000;
/// Renew this long before expiry.
const RENEW_MARGIN_MS: i64 = 2 * 60 * 1000;

pub(super) fn now_ms() -> i64 {
    i64::from(MilliSecondsSinceUnixEpoch::now().0)
}

/// Valid membership for one device.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Member {
    pub(super) user: OwnedUserId,
    pub(super) device: OwnedDeviceId,
    /// Join time changes when a device leaves and comes back.
    pub(super) joined_ts: i64,
    /// Membership expiry without an explicit leave.
    pub(super) expires_at: i64,
    /// Preferred SFU token service for this device.
    pub(super) focus: Option<String>,
    /// Publish to the earliest participant's SFU.
    follows_oldest: bool,
}

impl Member {
    pub(super) fn identity(&self) -> String {
        identity(&self.user, self.device.as_str())
    }
}

/// Identity assigned by the token service in compatibility mode.
pub(super) fn identity(user: &UserId, device: &str) -> String {
    format!("{user}:{device}")
}

/// SFU used by a device for publishing. Sort `members` by join time first.
pub(super) fn publishing_focus<'a>(member: &'a Member, members: &'a [Member]) -> Option<&'a str> {
    let source = if member.follows_oldest { members.first().unwrap_or(member) } else { member };
    source.focus.as_deref()
}

/// Required focus when the call follows the earliest device.
fn forced_focus(members: &[Member]) -> Option<&str> {
    members.first().filter(|oldest| oldest.follows_oldest)?.focus.as_deref()
}

/// Choose the publishing service, awaiting the account's `own` one only when needed. A participant's loopback
/// URL needs a local service of our own. Otherwise an untrusted room member could redirect a token to an
/// arbitrary local service.
pub(super) async fn join_focus(
    members: &[Member],
    own: impl Future<Output = Result<String>>,
) -> Result<String> {
    match forced_focus(members) {
        Some(service) if !transport::is_local(service) => Ok(service.to_owned()),
        forced => match own.await {
            Ok(own) => Ok(forced.filter(|_| transport::is_local(&own)).map_or(own, str::to_owned)),
            // This account's provider has no service. Try one advertised by a participant.
            Err(failure) => members
                .first()
                .and_then(|oldest| publishing_focus(oldest, members))
                .filter(|service| !transport::is_local(service))
                .map(str::to_owned)
                .ok_or(failure),
        },
    }
}

#[derive(Deserialize)]
struct StateEvent {
    sender: OwnedUserId,
    state_key: String,
    #[serde(default)]
    origin_server_ts: i64,
    content: Content,
}

#[derive(Deserialize)]
struct Content {
    application: Option<String>,
    call_id: Option<String>,
    device_id: Option<OwnedDeviceId>,
    created_ts: Option<i64>,
    expires: Option<i64>,
    focus_active: Option<Value>,
    #[serde(default)]
    foci_preferred: Vec<Value>,
}

fn parse(event: StateEvent, now: i64) -> Option<Member> {
    let StateEvent { sender, state_key, origin_server_ts, content } = event;
    let device = content.device_id?;
    let call = content.application.as_deref() == Some("m.call")
        && content.call_id.as_deref().is_none_or(str::is_empty);
    // The state key identifies the owner. A participant can only announce their own membership.
    let key = state_key.strip_prefix('_').unwrap_or(&state_key);
    let owned = key.strip_prefix(sender.as_str()).is_some_and(|rest| rest.starts_with('_'));
    let joined_ts = content.created_ts.unwrap_or(origin_server_ts);
    let expires_at = joined_ts.saturating_add(content.expires.unwrap_or(EXPIRES_MS));
    let expired = expires_at <= now;
    if !call || !owned || expired || device.as_str().is_empty() {
        return None;
    }
    let follows_oldest =
        content.focus_active.as_ref().and_then(|focus| focus.get("focus_selection")).and_then(Value::as_str)
            != Some("multi_sfu");
    let focus = content.foci_preferred.iter().find_map(|focus| {
        let kind = focus.get("type").and_then(Value::as_str)?;
        let url = focus.get("livekit_service_url").and_then(Value::as_str)?;
        matches!(kind, "livekit" | "m.livekit").then(|| url.to_owned())
    });
    Some(Member { user: sender, device, joined_ts, expires_at, focus, follows_oldest })
}

/// Valid memberships of users still in the room, from earliest to latest.
pub(super) async fn read(room: &Room) -> Result<Vec<Member>> {
    let events = room.get_state_events(StateEventType::CallMember).await.map_err(error::storage)?;
    let now = now_ms();
    let mut members: Vec<Member> = events
        .iter()
        .filter_map(|event| match event {
            RawAnySyncOrStrippedState::Sync(raw) => serde_json::from_str::<StateEvent>(raw.json().get()).ok(),
            RawAnySyncOrStrippedState::Stripped(_) => None,
        })
        .filter_map(|event| parse(event, now))
        .collect();
    members.sort_by(|a, b| (a.joined_ts, &a.user, &a.device).cmp(&(b.joined_ts, &b.user, &b.device)));
    // Count devices appearing under two state keys only once.
    let mut seen = HashSet::new();
    members.retain(|member| seen.insert((member.user.clone(), member.device.clone())));
    // Remove anyone who left the room even if their call membership has yet to expire.
    let mut joined = Vec::with_capacity(members.len());
    for member in members {
        let known = room.get_member_no_sync(&member.user).await.ok().flatten();
        if known.is_none_or(|known| *known.membership() == MembershipState::Join) {
            joined.push(member);
        }
    }
    Ok(joined)
}

/// `expires` counts from `created_ts`, which follows the server's clock. Ours may be `lag_ms` behind it.
fn expires_after(now: i64, lag_ms: i64, joined_ts: Option<i64>, lifetime: i64) -> i64 {
    let server_now = now.saturating_add(lag_ms);
    server_now.saturating_sub(joined_ts.unwrap_or(server_now)).max(0) + lifetime
}

/// Write this device's membership to the server.
#[derive(Clone)]
pub(super) struct Own {
    client: Client,
    pub(super) room: Room,
    device: OwnedDeviceId,
    state_key: String,
    /// Announced token service. Empty until selected.
    pub(super) focus: String,
    video: bool,
}

/// Published membership that will need renewal.
#[derive(Clone, Debug)]
pub(super) struct Published {
    pub(super) event_id: String,
    /// When to resend state to prevent expiration.
    pub(super) renew_at: i64,
}

/// Response to a request to restart a delayed leave.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Restart {
    Accepted,
    /// The delayed leave already fired or was canceled.
    Gone,
    /// No response. Keep tracking the scheduled leave.
    Lost,
}

impl Own {
    pub(super) fn new(client: Client, room: Room, video: bool) -> Result<Self> {
        let (Some(user), Some(device)) = (client.user_id(), client.device_id()) else {
            return Err(salve_api::Failure::new(salve_api::FailureKind::SessionExpired, "Signed out"));
        };
        let version = room.create_content().map(|content| content.room_version.to_string());
        let unprefixed = version.is_some_and(|v| v.contains("msc3757") || v.contains("msc3779"));
        let prefix = if unprefixed { "" } else { "_" };
        let state_key = format!("{prefix}{user}_{device}_m.call");
        let device = device.to_owned();
        Ok(Self { client, room, device, state_key, focus: String::new(), video })
    }

    fn content(&self, created_ts: Option<i64>, expires: i64) -> Value {
        let mut content = json!({
            "application": "m.call",
            "call_id": "",
            "scope": "m.room",
            "device_id": self.device,
            "expires": expires,
            "focus_active": { "type": "livekit", "focus_selection": "multi_sfu" },
            "foci_preferred": [{
                "type": "livekit",
                "livekit_service_url": self.focus,
                "livekit_alias": self.room.room_id(),
            }],
            "m.call.intent": if self.video { "video" } else { "audio" },
        });
        if let Some(created_ts) = created_ts {
            content["created_ts"] = created_ts.into();
        }
        content
    }

    /// Schedule a delayed leave. Return `None` for unsupported or unresponsive servers.
    async fn schedule_leave(&self) -> Option<String> {
        let request = delayed_state_event::msc4140::Request::new(
            self.room.room_id().to_owned(),
            self.state_key.clone(),
            DelayParameters::Timeout { timeout: Duration::from_millis(lease::LEAVE_DELAY_MS.unsigned_abs()) },
            &CallMemberEventContent::new_empty(None),
        );
        let response = match request {
            Ok(request) => self
                .client
                .send(request)
                .with_request_config(transport::request_config())
                .await
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        response
            .inspect_err(|error| log::info!(error:? = error; "Delayed call departures unavailable"))
            .ok()
            .map(|response| response.delay_id)
    }

    /// Send membership state. `leaves` indicates that a delayed leave protects against a lost connection.
    async fn publish(&self, joined_ts: Option<i64>, lag_ms: i64, leaves: bool) -> Result<Published> {
        let now = now_ms();
        let lifetime = if leaves { EXPIRES_MS } else { SHORT_EXPIRES_MS };
        let expires = expires_after(now, lag_ms, joined_ts, lifetime);
        let content = self.content(joined_ts, expires);
        let sent = self
            .room
            .send_state_event_raw(EVENT_TYPE, &self.state_key, content)
            .with_request_config(transport::request_config())
            .await;
        let event_id = sent.map_err(transport::sdk_failure)?.event_id.to_string();
        Ok(Published { event_id, renew_at: now + lifetime - RENEW_MARGIN_MS })
    }

    /// Restart the delayed leave timer.
    pub(super) async fn restart_delay(&self, delay_id: String) -> Restart {
        // Skip retries since another restart is due soon.
        let limit = Duration::from_millis(lease::LEAVE_DELAY_MS.unsigned_abs());
        let config = RequestConfig::new().timeout(limit).disable_retry();
        match self.client.update_delayed_event(delay_id, UpdateAction::Restart, Some(config)).await {
            Ok(_) => Restart::Accepted,
            Err(error) => {
                log::warn!(error:? = error; "Could not renew delayed departure");
                match error.client_api_error_kind() {
                    Some(matrix_sdk::ruma::api::error::ErrorKind::NotFound) => Restart::Gone,
                    _ => Restart::Lost,
                }
            }
        }
    }

    pub(super) async fn cancel(&self, delay_id: String) {
        let config = Some(transport::request_config());
        if let Err(error) = self.client.update_delayed_event(delay_id, UpdateAction::Cancel, config).await {
            log::debug!("Could not cancel delayed leave: {error}");
        }
    }

    pub(super) async fn remove(&self, delay_id: Option<String>) {
        let sent = self
            .room
            .send_state_event_raw(EVENT_TYPE, &self.state_key, json!({}))
            .with_request_config(transport::request_config())
            .await;
        match sent {
            Ok(_) => {
                if let Some(id) = delay_id {
                    self.cancel(id).await;
                }
            }
            Err(error) => {
                log::warn!(error:? = error; "Could not send call departure");
                if let Some(id) = delay_id {
                    // Without state, trigger the already scheduled leave.
                    let config = Some(transport::request_config());
                    let _ = self.client.update_delayed_event(id, UpdateAction::Send, config).await;
                }
            }
        }
    }
}

/// This device's current call membership, shared with the tasks that write it.
pub(super) struct Announcement {
    pub(super) own: Own,
    pub(super) published: Option<Published>,
    pub(super) lease: Option<Lease>,
    /// Membership was sent and must be removed on leave.
    pub(super) sent: bool,
    /// Stop publishing after leaving.
    pub(super) left: bool,
    /// Local send time of a fresh join that the server has yet to date.
    joined_at: Option<i64>,
    /// How far the server clock is ahead of ours.
    pub(super) lag_ms: i64,
}

pub(super) type Announced = Rc<RefCell<Announcement>>;

impl Announcement {
    pub(super) fn new(own: Own) -> Announced {
        let new =
            Self { own, published: None, lease: None, sent: false, left: false, joined_at: None, lag_ms: 0 };
        Rc::new(RefCell::new(new))
    }

    /// Measure the clock difference from the server's date for our latest fresh join.
    pub(super) fn observe(&mut self, joined_ts: i64) {
        if let Some(sent_at) = self.joined_at.take() {
            self.lag_ms = self.lag_ms.max(joined_ts.saturating_sub(sent_at));
        }
    }

    /// Membership is confirmed and unexpired, and the delayed leave cannot yet have fired.
    pub(super) fn holds(&self, now: i64) -> bool {
        self.published.as_ref().is_some_and(|published| now < published.renew_at + RENEW_MARGIN_MS)
            && self.lease.as_ref().is_none_or(|lease| lease.alive(now))
    }
}

/// Schedule and track the delayed leave.
pub(super) async fn arm(announced: &Announced) {
    let own = announced.borrow().own.clone();
    let asked = now_ms();
    let Some(id) = own.schedule_leave().await else { return };
    if announced.borrow().left {
        // An outstanding leave could otherwise remove a subsequent join.
        own.cancel(id).await;
    } else {
        announced.borrow_mut().lease = Some(Lease::new(id, asked));
    }
}

/// Publish or renew membership. Schedule the delayed leave first to cover a crash. Keep `joined_ts` stable
/// across renewals. The caller must serialize membership writes.
pub(super) async fn write(announced: &Announced, joined_ts: Option<i64>) -> Result<()> {
    if announced.borrow().lease.is_none() {
        arm(announced).await;
    }
    let (own, leaves, lag_ms) = {
        let mut current = announced.borrow_mut();
        if current.left {
            return Ok(());
        }
        current.sent = true;
        (current.own.clone(), current.lease.is_some(), current.lag_ms)
    };
    let sent_at = now_ms();
    let published = own.publish(joined_ts, lag_ms, leaves).await?;
    let mut current = announced.borrow_mut();
    if joined_ts.is_none() {
        current.joined_at = Some(sent_at);
    }
    // A delayed leave that fired in transit may have cleared the membership. Send it again.
    if !leaves || current.lease.is_some() {
        current.published = Some(published);
    }
    Ok(())
}

/// Remove published membership after the caller sets `left` and waits for pending writes.
pub(super) async fn withdraw(announced: &Announced) {
    let (own, delay_id, sent) = {
        let mut current = announced.borrow_mut();
        current.published = None;
        (current.own.clone(), current.lease.take().map(|lease| lease.id), current.sent)
    };
    if sent {
        own.remove(delay_id).await;
    } else if let Some(id) = delay_id {
        own.cancel(id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    use std::future::ready;

    fn event(sender: &str, state_key: &str, content: Value) -> StateEvent {
        let value = json!({
            "sender": sender,
            "state_key": state_key,
            "origin_server_ts": 1_000,
            "content": content,
        });
        serde_json::from_value(value).expect("Test event")
    }

    fn content(selection: &str) -> Value {
        json!({
            "application": "m.call",
            "call_id": "",
            "device_id": "DEV",
            "expires": 10_000,
            "focus_active": { "type": "livekit", "focus_selection": selection },
            "foci_preferred": [{ "type": "livekit", "livekit_service_url": "https://sfu.example" }],
        })
    }

    #[test]
    fn membership_is_validated() {
        let member = parse(event("@a:x", "_@a:x_DEV_m.call", content("multi_sfu")), 2_000);
        let member = member.expect("valid");
        assert_eq!(member.identity(), "@a:x:DEV");
        assert_eq!(member.focus.as_deref(), Some("https://sfu.example"));
        // Expired membership, impersonation and leave cases.
        assert!(parse(event("@a:x", "_@a:x_DEV_m.call", content("multi_sfu")), 20_000).is_none());
        assert!(parse(event("@b:x", "_@a:x_DEV_m.call", content("multi_sfu")), 2_000).is_none());
        assert!(parse(event("@a:x", "_@a:x_DEV_m.call", json!({})), 2_000).is_none());
    }

    #[test]
    fn oldest_membership_decides_the_focus_when_it_asks_to() {
        let mut oldest =
            parse(event("@a:x", "_@a:x_DEV_m.call", content("oldest_membership")), 2_000).expect("valid");
        oldest.focus = Some("https://old.example".into());
        let newer = parse(event("@b:x", "_@b:x_DEV_m.call", content("multi_sfu")), 2_000).expect("valid");
        let members = [oldest, newer];
        assert_eq!(forced_focus(&members), Some("https://old.example"));
        assert_eq!(publishing_focus(&members[1], &members), Some("https://sfu.example"));
    }

    #[test]
    fn a_participant_cannot_point_a_remote_account_at_this_machine() {
        let mut oldest =
            parse(event("@a:x", "_@a:x_DEV_m.call", content("oldest_membership")), 2_000).expect("valid");
        oldest.focus = Some("http://127.0.0.1:9999".into());
        let members = [oldest];
        let choose = |own| join_focus(&members, ready(own)).now_or_never().expect("ready");
        let remote = choose(Ok("https://own.example".into())).expect("focus");
        assert_eq!(remote, "https://own.example");
        let local = choose(Ok("http://localhost:18070".into())).expect("focus");
        assert_eq!(local, "http://127.0.0.1:9999");
        let none = salve_api::Failure::new(salve_api::FailureKind::CallsUnavailable, "No service");
        assert!(choose(Err(none)).is_err());
    }

    #[test]
    fn renewal_outlasts_a_slow_local_clock() {
        // Our clock is three minutes behind the server, and the renewal comes three minutes after joining.
        let (joined_ts, lag) = (1_000_000, 180_000);
        let now = joined_ts - lag + 180_000;
        let expires = expires_after(now, lag, Some(joined_ts), SHORT_EXPIRES_MS);
        assert_eq!(joined_ts + expires, now + lag + SHORT_EXPIRES_MS);
    }
}
