//! Current call state and the snapshot sent to the UI.

use super::{
    keys::MediaKey,
    membership::{self, Announced, Member, now_ms},
};
use futures_channel::oneshot;
use matrix_sdk::{
    Room,
    ruma::{OwnedEventId, OwnedRoomId, OwnedUserId},
};
use salve_api::{
    Call, CallPhase, CallQuality, DeviceId, Failure, Outcome, Participant, Person, RemoteShare, RoomId,
    ShareState, TrackId, UserId,
};
use salve_calls::TrackSource;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

pub(super) type Reply = oneshot::Sender<Result<Outcome, Failure>>;

/// SFU connection identified by the token service URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Link {
    Fetching,
    Connecting,
    Connected,
    Reconnecting,
    /// Disconnected. Retry at this time.
    Waiting {
        at: i64,
    },
    /// Keep this alias closed to prevent two connections to the same SFU from evicting one another.
    Alias,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Retry {
    pub(super) attempts: u32,
}

impl Retry {
    /// Increase the retry delay up to 30 seconds.
    pub(super) fn next_delay_ms(&mut self) -> i64 {
        self.attempts = self.attempts.saturating_add(1);
        (1_000_i64 << self.attempts.min(5)).min(30_000)
    }
}

pub(super) struct Track {
    pub(super) connection: String,
    pub(super) identity: String,
    pub(super) source: TrackSource,
    pub(super) muted: bool,
    pub(super) activity: Option<bool>,
    pub(super) encrypted: bool,
}

/// Time since a device key went missing and number of exchange retries.
#[derive(Default)]
pub(super) struct Missing {
    /// `None` once the key arrives.
    pub(super) since: Option<i64>,
    pub(super) retries: usize,
}

/// Deadline and retry count for initial connection.
const CONNECT_LIMIT_MS: i64 = 30_000;
const CONNECT_ATTEMPTS: u32 = 3;
/// Allow more time to recover an established call.
const RECONNECT_LIMIT_MS: i64 = 2 * 60_000;
/// Grace period before displaying missing media as a disconnect. Membership may precede the SFU connection,
/// and reconnects can temporarily remove existing participants.
pub(super) const ARRIVAL_MS: i64 = 5_000;
/// Only show a missing key when it persists beyond the normal initial exchange.
const MISSING_AFTER_MS: i64 = 2_000;

/// Default volume for a participant without a preference. Mute other devices on this account initially to
/// avoid echo.
pub(super) fn default_volume(user: &OwnedUserId, me: &OwnedUserId) -> u16 {
    if user == me { 0 } else { 100 }
}

pub(super) struct Active {
    pub(super) generation: u64,
    pub(super) room: Room,
    pub(super) direct: bool,
    pub(super) encrypted: bool,
    pub(super) video: bool,
    pub(super) identity: String,
    /// Requested ring awaiting dispatch.
    pub(super) ring: bool,
    pub(super) ringing_until: Option<i64>,
    /// A rejection must reference the notification this device sent.
    pub(super) notification: Rc<RefCell<Option<OwnedEventId>>>,
    pub(super) join_reply: Option<Reply>,
    pub(super) announced: Announced,
    /// A membership write is in progress.
    pub(super) writing: bool,
    /// Earliest retry time after a failed write.
    pub(super) write_at: i64,
    /// Why membership is unpublished.
    pub(super) write_failure: Option<Failure>,
    /// Local join time from room state.
    pub(super) joined_ts: Option<i64>,
    /// Start time for the initial connection deadline.
    pub(super) started_ms: i64,
    /// Start of the current interruption to an established call.
    pub(super) lost_since: Option<i64>,
    /// Most recent connection error.
    pub(super) link_failure: Option<Failure>,
    /// Devices sending media for which a key is missing.
    pub(super) missing: HashMap<String, Missing>,

    /// Token service for the local publishing SFU.
    pub(super) focus: Option<String>,
    pub(super) links: BTreeMap<String, (Link, Retry)>,
    /// Map each service to its SFU to recognize URL aliases.
    pub(super) sfus: HashMap<String, String>,
    /// Number of duplicate identity disconnects by the SFU.
    pub(super) duplicates: u32,
    /// Connection, identity and arrival time of participants reported by the SFU.
    pub(super) present: HashMap<(String, String), i64>,
    /// Participants temporarily absent from the SFU, with a grace period after joining or disconnecting.
    pub(super) arriving: HashMap<String, i64>,
    /// Devices reporting that they are deafened.
    pub(super) deaf_peers: HashSet<String>,
    pub(super) connected_at_ms: Option<i64>,

    /// Other devices in join order.
    pub(super) members: Vec<Member>,
    pub(super) people: HashMap<OwnedUserId, Person>,
    pub(super) had_peers: bool,

    pub(super) key: Option<MediaKey>,
    pub(super) activate_key_at: Option<i64>,
    /// Membership and key index already sent to each device.
    pub(super) delivered: HashMap<String, (i64, u8)>,
    pub(super) sending_keys: bool,
    pub(super) keys_retry_at: i64,

    /// Actual mic state or `None` pending the engine response. `microphone_wanted` holds the user's
    /// request.
    pub(super) microphone: Option<bool>,
    pub(super) microphone_wanted: bool,
    /// Separate from the permanent microphone preference so a reconnect can
    /// never promote a momentary press to an open microphone.
    pub(super) talk_until: Option<i64>,
    pub(super) deafened: bool,
    /// Restore a mic that was muted by deafening when audio is restored.
    pub(super) muted_by_deafen: bool,
    pub(super) camera: Option<TrackId>,
    pub(super) camera_wanted: bool,
    pub(super) share: ShareState,
    pub(super) watching: Option<TrackId>,
    pub(super) tracks: HashMap<TrackId, Track>,
    pub(super) local_activity: Option<bool>,
    pub(super) speaking: HashSet<Arc<str>>,
    pub(super) share_volumes: HashMap<String, u16>,
    pub(super) quality: CallQuality,
    pub(super) problem: Option<Failure>,
    pub(super) published: Option<Arc<Call>>,
}

/// A local observation, including silence, takes precedence over a delayed SFU update.
fn speaking(microphone: Option<bool>, measured: Option<bool>, server: bool) -> bool {
    microphone == Some(true) && measured.unwrap_or(server)
}

impl Active {
    pub(super) fn room_id(&self) -> OwnedRoomId {
        self.room.room_id().to_owned()
    }

    fn focus_link(&self) -> Option<&(Link, Retry)> {
        self.focus.as_ref().and_then(|focus| self.links.get(focus))
    }

    /// The local publishing SFU is connected.
    pub(super) fn linked(&self) -> bool {
        self.focus_link().is_some_and(|(link, _)| *link == Link::Connected)
    }

    /// The device can publish and other participants can see its membership.
    pub(super) fn connected(&self, now: i64) -> bool {
        self.linked() && self.announced.borrow().holds(now)
    }

    /// Media has opened on this connection. A transient membership failure keeps it open.
    pub(super) fn live(&self) -> bool {
        self.linked() && self.connected_at_ms.is_some()
    }

    /// Whether the SFU can report this participant's presence. A local connection is required.
    fn reaches(&self, member: &Member) -> bool {
        let service = membership::publishing_focus(member, &self.members);
        let link = service.and_then(|service| self.links.get(service));
        self.linked() && link.is_some_and(|(link, _)| matches!(link, Link::Connected | Link::Alias))
    }

    /// Deadline for the local publishing connection has passed.
    pub(super) fn gave_up(&mut self, now: i64) -> bool {
        if self.connected(now) {
            self.lost_since = None;
            return false;
        }
        // Once the SFU is connected, allow the reconnect timeout to confirm membership.
        if self.connected_at_ms.is_none() && !self.linked() {
            // Request timeouts apply until a token arrives.
            if self.focus.is_none() {
                return false;
            }
            let attempts = self.focus_link().map_or(0, |(_, retry)| retry.attempts);
            return now - self.started_ms >= CONNECT_LIMIT_MS || attempts >= CONNECT_ATTEMPTS;
        }
        now - *self.lost_since.get_or_insert(now) >= RECONNECT_LIMIT_MS
    }

    /// Whether this connection is receiving media.
    fn flows(&self, connection: &str) -> bool {
        self.linked() && self.links.get(connection).is_some_and(|(link, _)| *link == Link::Connected)
    }

    /// Return `None` while uncertain. After an SFU grace period, treat a missing track as muted. New
    /// participants need time to publish.
    fn remote_microphone(&self, identity: &str, now: i64) -> (Option<bool>, Option<bool>) {
        match self.track_of(identity, TrackSource::Microphone) {
            Some((_, track)) => (self.flows(&track.connection).then_some(!track.muted), track.activity),
            None => {
                let settled = self.present.iter().any(|((connection, who), since)| {
                    who == identity && now - since >= ARRIVAL_MS && self.flows(connection)
                });
                (settled.then_some(false), None)
            }
        }
    }

    fn undecryptable(&self, identity: &str, now: i64) -> bool {
        let since = self.missing.get(identity).and_then(|missing| missing.since);
        let missing = since.is_some_and(|since| now - since >= MISSING_AFTER_MS);
        let in_clear = || self.tracks.values().any(|track| track.identity == identity && !track.encrypted);
        self.encrypted && (missing || in_clear())
    }

    pub(super) fn phase(&self) -> CallPhase {
        match self.focus_link().map(|(link, _)| *link) {
            // A reconnect requires a previously established connection.
            _ if self.connected_at_ms.is_none() => CallPhase::Connecting,
            Some(Link::Connected) if !self.connected(now_ms()) => CallPhase::Reconnecting,
            Some(Link::Connected) if self.ringing_until.is_some() && self.members.is_empty() => {
                CallPhase::Ringing
            }
            Some(Link::Connected) => CallPhase::Connected,
            Some(Link::Reconnecting | Link::Waiting { .. } | Link::Fetching) => CallPhase::Reconnecting,
            // The publishing address always takes priority over its aliases.
            Some(Link::Connecting | Link::Alias) | None => CallPhase::Connecting,
        }
    }

    pub(super) fn track_of(&self, identity: &str, source: TrackSource) -> Option<(&TrackId, &Track)> {
        self.tracks.iter().find(|(_, track)| track.identity == identity && track.source == source)
    }

    fn participant(
        &self,
        person: Person,
        device: &str,
        identity: &str,
        volumes: &HashMap<OwnedUserId, u16>,
        (user, own_user): (&OwnedUserId, &OwnedUserId),
        known: bool,
    ) -> Participant {
        let me = identity == self.identity;
        let (microphone, measured) = if me {
            let requested = self.microphone_wanted || self.talk_until.is_some();
            (
                self.microphone.filter(|_| self.connected(now_ms())),
                if requested { self.local_activity } else { Some(false) },
            )
        } else {
            self.remote_microphone(identity, now_ms())
        };
        let camera = if me {
            self.camera.clone()
        } else {
            self.track_of(identity, TrackSource::Camera)
                .filter(|(_, track)| !track.muted)
                .map(|(id, _)| id.clone())
        };
        let default = default_volume(user, own_user);
        // Show another person's share while its track is arriving.
        let share = (!me)
            .then(|| self.track_of(identity, TrackSource::Screen))
            .flatten()
            .filter(|(_, track)| self.flows(&track.connection))
            .map(|(id, _)| RemoteShare {
                track: id.clone(),
                has_audio: self.track_of(identity, TrackSource::ScreenAudio).is_some(),
                volume_percent: self.share_volumes.get(identity).copied().unwrap_or(default),
            });
        Participant {
            person,
            device: DeviceId::new(device),
            me,
            speaking: speaking(microphone, measured, self.speaking.contains(identity)),
            microphone,
            camera,
            share,
            deafened: if me { self.deafened } else { self.deaf_peers.contains(identity) },
            connected: if me {
                self.connected(now_ms())
            } else {
                !known
                    || self.present.keys().any(|(_, who)| who == identity)
                    || self.arriving.get(identity).is_some_and(|until| now_ms() < *until)
            },
            undecryptable: !me && self.undecryptable(identity, now_ms()),
            // Exclude the local device from volume changes for this account's other devices.
            volume_percent: if me { 100 } else { volumes.get(user).copied().unwrap_or(default) },
        }
    }

    pub(super) fn snapshot(&self, me: (&OwnedUserId, &str), volumes: &HashMap<OwnedUserId, u16>) -> Call {
        let person = |user: &OwnedUserId| {
            self.people.get(user).cloned().unwrap_or_else(|| Person {
                id: UserId::new(user.as_str()),
                name: user.localpart().into(),
                avatar: None,
            })
        };
        let own = self.participant(person(me.0), me.1, &self.identity, volumes, (me.0, me.0), true);
        let others = self.members.iter().map(|member| {
            let identity = member.identity();
            let users = (&member.user, me.0);
            let (device, known) = (member.device.as_str(), self.reaches(member));
            self.participant(person(&member.user), device, &identity, volumes, users, known)
        });
        Call {
            room: RoomId::new(self.room.room_id().as_str()),
            phase: self.phase(),
            connected_at_ms: self.connected_at_ms,
            participants: std::iter::once(own).chain(others).collect(),
            quality: self.quality,
            encrypted: self.encrypted,
            microphone: self.microphone_wanted || self.talk_until.is_some(),
            deafened: self.deafened,
            share: match &self.share {
                // Nobody can watch without a connection.
                ShareState::On { .. } if !self.connected(now_ms()) => ShareState::Interrupted,
                share => share.clone(),
            },
            watching: self
                .watching
                .clone()
                .filter(|id| self.tracks.get(id).is_some_and(|track| self.flows(&track.connection))),
            problem: self.problem.clone(),
        }
    }
}

#[test]
fn a_live_meter_has_priority_and_a_muted_or_pending_mic_never_lights_up() {
    assert!(speaking(Some(true), Some(true), false));
    assert!(!speaking(Some(true), Some(false), true));
    assert!(speaking(Some(true), None, true));
    assert!(!speaking(Some(true), None, false));
    for microphone in [None, Some(false)] {
        assert!(!speaking(microphone, Some(true), true));
        assert!(!speaking(microphone, None, true));
    }
}
