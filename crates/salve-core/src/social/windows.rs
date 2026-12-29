//! Bounded, in-memory interest windows. Both clocks must agree a lease is live.
use super::transport::{Endpoint, Incoming, Kind, Packet, WINDOW};
use matrix_sdk::ruma::{OwnedRoomId, OwnedUserId};
use salve_api::{Availability, ContactSignal, FailureKind, Presence, ProfileStyle, SocialSharing, UserId};

pub(super) const MAX_FOCUS: usize = 5;
const MAX_WATCHERS: usize = 10;
const MAX_REQUESTS: usize = 20;
const MAX_SENDS: usize = 40;

#[derive(Clone, Copy)]
pub(super) struct Now {
    pub wall: i64,
    pub tick: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Peer {
    pub user: OwnedUserId,
    pub room: OwnedRoomId,
}

struct Lease {
    id: String,
    issued: i64,
    expires: i64,
    until: i64,
}

impl Lease {
    fn new(packet: &Packet, now: Now) -> Self {
        Self {
            id: packet.request_id.clone(),
            issued: packet.issued_at_ms,
            expires: packet.expires_at_ms,
            until: now.tick + packet.expires_at_ms.saturating_sub(now.wall).clamp(0, WINDOW),
        }
    }

    fn live(&self, now: Now) -> bool {
        now.tick < self.until && now.wall < self.expires
    }
}

struct Observation {
    origin: Endpoint,
    issued: i64,
    observed: i64,
    expires: i64,
    until: i64,
    value: Value,
}

enum Value {
    Presence(Presence),
    Profile(ProfileStyle),
}

pub(super) struct Query {
    pub request: Kind,
    pub peer: Peer,
    user: UserId,
    lease: Lease,
    targets: Vec<Endpoint>,
    replies: Vec<Observation>,
}

impl Query {
    pub fn accepts(&self, incoming: &Incoming, now: Now) -> bool {
        let packet = &incoming.packet;
        self.peer.user == incoming.sender
            && self.lease.live(now)
            && matches!(
                (self.request, incoming.kind),
                (Kind::PresenceRequest, Kind::PresenceSnapshot)
                    | (Kind::ProfileRequest, Kind::ProfileSnapshot)
            )
            && packet.valid(incoming.kind, now.wall)
            && packet.request_id == self.lease.id
            && packet.issued_at_ms >= self.lease.issued
            && packet.expires_at_ms <= self.lease.expires
            && self.targets.contains(&incoming.endpoint)
            && !self.replies.iter().any(|old| {
                old.origin == incoming.endpoint
                    && (self.request == Kind::ProfileRequest || old.issued >= packet.issued_at_ms)
            })
    }

    pub fn apply(&mut self, incoming: Incoming, now: Now) {
        if !self.accepts(&incoming, now) {
            return;
        }
        let value = match incoming.packet.availability {
            Some(Availability::Busy) => Value::Presence(Presence::Busy),
            Some(Availability::Online) => Value::Presence(Presence::Online),
            Some(Availability::Away) => Value::Presence(Presence::Away),
            Some(Availability::Invisible) => return,
            None => {
                let style = crate::profile::parse(incoming.packet.profile.as_ref());
                if style == ProfileStyle::default() {
                    return;
                }
                Value::Profile(style)
            }
        };
        let lease = Lease::new(&incoming.packet, now);
        self.replies.retain(|r| r.origin != incoming.endpoint);
        self.replies.push(Observation {
            origin: incoming.endpoint,
            issued: lease.issued,
            // Skew tolerance must not let a future sender timestamp override
            // a subsequent explicit native offline observation.
            observed: lease.issued.min(now.wall),
            expires: lease.expires,
            until: lease.until,
            value,
        });
    }

    pub fn signal(&self, now: Now, native: Option<(Presence, i64)>) -> Option<ContactSignal> {
        if !self.lease.live(now) {
            return None;
        }
        let newest = self
            .replies
            .iter()
            .filter(|r| r.until > now.tick && r.expires > now.wall)
            .max_by_key(|r| (r.issued, &r.origin))?;
        let user = self.user.clone();
        let value = match &newest.value {
            Value::Presence(value) => *value,
            Value::Profile(style) => {
                return Some(ContactSignal { user, presence: None, style: Some(style.clone()) });
            }
        };
        if let Some((state, stamp)) = native
            && state != Presence::Unknown
            && stamp >= newest.observed
            && !(state == Presence::Online && value == Presence::Busy)
        {
            return None;
        }
        Some(ContactSignal { user, presence: Some(value), style: None })
    }
}

pub(super) struct Watcher {
    pub peer: Peer,
    pub origin: Endpoint,
    lease: Lease,
    sent: Option<(Availability, i64)>,
}

impl Watcher {
    pub fn sent(&mut self, mode: Availability, packet: &Packet) {
        self.sent = Some((mode, packet.issued_at_ms));
    }

    fn next_stamp(&self, now: Now, mode: Availability) -> Option<i64> {
        if !self.lease.live(now) || mode == Availability::Invisible {
            return None;
        }
        let mut issued = now.wall.max(self.lease.issued);
        if let Some((last, stamp)) = self.sent {
            if last == mode {
                return None;
            }
            // A requester's clock may be a few seconds ahead of ours. Keep
            // rapid updates ordered without waiting for our clock to catch up.
            issued = issued.max(stamp.saturating_add(1));
        }
        (issued < self.lease.expires && issued <= now.wall.saturating_add(super::transport::SKEW))
            .then_some(issued)
    }

    pub fn needs_update(&self, now: Now, mode: Availability) -> bool {
        self.next_stamp(now, mode).is_some()
    }

    pub fn update(&self, now: Now, mode: Availability) -> Option<Packet> {
        let issued = self.next_stamp(now, mode)?;
        Some(Packet {
            v: 1,
            request_id: self.lease.id.clone(),
            issued_at_ms: issued,
            expires_at_ms: self.lease.expires,
            room_id: None,
            availability: Some(mode),
            profile: None,
        })
    }
}

struct Admission {
    sender: OwnedUserId,
    endpoint: Endpoint,
    kind: Kind,
    until: i64,
    expires: i64,
}

#[derive(Default)]
pub(super) struct Book {
    pub queries: Vec<Query>,
    pub watchers: Vec<Watcher>,
    // Keep only rate-limit metadata across focus changes. No cached answers.
    requests: Vec<(OwnedUserId, Kind, i64)>,
    pub visited: Vec<Peer>,
    received: Vec<Admission>,
    sends: Vec<i64>,
    retry: i64,
    failures: u8,
}

impl Book {
    /// Revoke both halves of a lease even if a disconnect and reconnect
    /// were delivered before the task could observe the intermediate state.
    pub fn sharing(&mut self, current: SocialSharing, reset: SocialSharing) {
        self.queries.retain(|q| q.request.permitted(current) && !q.request.permitted(reset));
        if !current.presence || reset.presence {
            self.watchers.clear();
        }
        if !current.profile || reset.profile {
            self.visited.clear();
        }
    }

    pub fn prune(&mut self, now: Now, focused: impl Fn(&Peer) -> bool, eligible: impl Fn(&Peer) -> bool) {
        self.queries.retain(|q| {
            q.lease.live(now)
                && (focused(&q.peer) || (q.request == Kind::ProfileRequest && !q.replies.is_empty()))
                && eligible(&q.peer)
        });
        self.watchers.retain(|w| w.lease.live(now) && eligible(&w.peer));
        self.requests.retain(|(_, _, until)| *until > now.tick);
        // An expired monotonic lease cannot be recreated by replaying the
        // same packet while a slow or rolled-back wall clock still accepts it.
        self.received.retain(|item| item.until > now.tick || item.expires > now.wall);
        self.sends.retain(|until| *until > now.tick);
    }

    pub fn ready(&self, now: Now) -> bool {
        now.tick >= self.retry && self.sends.len() < MAX_SENDS
    }

    fn requested(&self, user: &matrix_sdk::ruma::UserId, kind: Kind) -> bool {
        self.requests.iter().any(|(id, k, _)| id == user && *k == kind)
    }

    /// Check interest before reading membership from the store. An existing
    /// profile request counts as a visit even if the card outlives its cache.
    pub fn pending(&mut self, peer: &Peer, kind: Kind, now: Now) -> bool {
        match kind {
            Kind::ProfileRequest if self.visited.contains(peer) => return false,
            Kind::ProfileRequest | Kind::PresenceRequest => {}
            Kind::PresenceSnapshot | Kind::ProfileSnapshot => return false,
        }
        if self.requested(&peer.user, kind) {
            if kind == Kind::ProfileRequest {
                self.visited.push(peer.clone());
            }
            return false;
        }
        self.ready(now) && self.requests.len() < MAX_REQUESTS
    }

    /// Commit only after checking membership. A missing member must not
    /// spend the window, mark a new card visited or evict a previous reply.
    pub fn reserve(&mut self, peer: &Peer, kind: Kind, now: Now) -> bool {
        if !self.pending(peer, kind, now) {
            return false;
        }
        if self.queries.iter().filter(|q| q.request == kind).count() >= MAX_FOCUS {
            if kind != Kind::ProfileRequest {
                return false;
            }
            let Some(index) = self
                .queries
                .iter()
                .position(|q| q.request == Kind::ProfileRequest && !self.visited.contains(&q.peer))
            else {
                return false;
            };
            self.queries.remove(index);
        }
        if kind == Kind::ProfileRequest {
            self.visited.push(peer.clone());
        }
        self.requests.push((peer.user.clone(), kind, now.tick + WINDOW));
        true
    }

    pub fn open(&mut self, peer: Peer, request: Kind, packet: &Packet, targets: Vec<Endpoint>, now: Now) {
        self.queries.push(Query {
            user: UserId::new(peer.user.as_str()),
            peer,
            request,
            lease: Lease::new(packet, now),
            targets,
            replies: Vec::new(),
        });
    }

    pub fn admit(&mut self, incoming: &Incoming, now: Now) -> bool {
        if !self.ready(now)
            || !matches!(incoming.kind, Kind::PresenceRequest | Kind::ProfileRequest)
            || !incoming.packet.valid(incoming.kind, now.wall)
            || self.watchers.len() >= MAX_WATCHERS
            || self.received.len() >= MAX_REQUESTS
            || self.received.iter().any(|item| {
                item.sender == incoming.sender
                    && item.endpoint == incoming.endpoint
                    && item.kind == incoming.kind
            })
        {
            return false;
        }
        self.received.push(Admission {
            sender: incoming.sender.clone(),
            endpoint: incoming.endpoint.clone(),
            kind: incoming.kind,
            // A short or almost-expired packet cannot shorten the rate limit.
            until: now.tick + incoming.packet.issued_at_ms.saturating_sub(now.wall).clamp(-5000, 0) + WINDOW,
            expires: incoming.packet.expires_at_ms,
        });
        true
    }

    pub fn subscribe(&mut self, incoming: Incoming, now: Now) {
        if incoming.kind != Kind::PresenceRequest || !self.admit(&incoming, now) {
            return;
        }
        let lease = Lease::new(&incoming.packet, now);
        let Some(room) = incoming.packet.room_id else { return };
        self.watchers.push(Watcher {
            peer: Peer { user: incoming.sender, room },
            origin: incoming.endpoint,
            lease,
            sent: None,
        });
    }

    pub fn record_send(&mut self, now: Now) {
        self.sends.push(now.tick + WINDOW);
    }

    pub fn outcome(&mut self, result: Result<(), FailureKind>, now: Now) {
        if let Err(kind) = result {
            self.failures = (self.failures + 1).min(6);
            let delay = match kind {
                FailureKind::RateLimited { retry_after_secs: Some(seconds) } => i64::from(seconds) * 1000,
                _ => 0,
            };
            let jitter = getrandom::u32().unwrap_or_default() % 1500;
            self.retry = now.tick + delay.max(1000 << self.failures) + i64::from(jitter);
        } else {
            self.failures = 0;
        }
    }

    /// Never poll an idle screen. Only wake on expiry or on new input.
    pub fn next(&self, now: Now, focused: bool) -> Option<i64> {
        self.queries
            .iter()
            .flat_map(|q| std::iter::once(q.lease.until).chain(q.replies.iter().map(|r| r.until)))
            .chain(self.watchers.iter().map(|w| w.lease.until))
            .chain(self.requests.iter().filter(|_| focused).map(|(_, _, t)| *t))
            .chain(
                self.sends
                    .first()
                    .copied()
                    .filter(|_| (focused || !self.watchers.is_empty()) && self.sends.len() >= MAX_SENDS),
            )
            .chain((focused || !self.watchers.is_empty()).then_some(self.retry))
            .filter(|t| *t > now.tick)
            .min()
    }
}

#[cfg(test)]
mod tests;
