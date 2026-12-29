//! Community recognition belongs to a Space and its current authorities.
//! Never accept a personal profile field, stripped state or content-only reply
//! as evidence. Look up just the open member and their Space, never the roster.
mod catalog;
use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::parse_user,
    session::Session,
};
use matrix_sdk::{
    Room, RoomState,
    deserialized_responses::RawAnySyncOrStrippedState,
    ruma::{
        OwnedEventId, OwnedRoomId, OwnedUserId, UserId,
        api::{client::state::get_state_event_for_key::v3, error::ErrorKind},
        events::{
            StateEventType,
            room::power_levels::{RoomPowerLevels, RoomPowerLevelsEventContent, UserPowerLevel},
        },
        serde::Raw,
    },
    sync::{RoomUpdate, State},
};
use salve_api::{
    CommunityBadge, CommunityMember, CommunityTag, Event, EventId, Failure, FailureKind, Outcome,
    Recognition, RecognitionAccess, RecognitionChange,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::VecDeque, rc::Rc, sync::Arc, time::Duration};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

#[cfg(test)]
mod tests;

const IDENTITY: &str = "io.github.ctrespoo.salve.community.identity";
const BADGES: &str = "io.github.ctrespoo.salve.community.badges";
const CATALOG: &str = "catalog";
const POWER: &str = "m.room.power_levels";
const MEMBER: &str = "m.room.member";
const ADMIN: i64 = 100;
const REUSE_MS: i64 = 30_000;
const RECENT: usize = 6;

/// A passive cursor on the SDK's existing Space updates. No task or HTTP
/// polling after close. Before reuse the watcher must drain this cursor,
/// including gaps, just as it would for an in-flight network response.
struct Proof {
    member: CommunityMember,
    value: Arc<Recognition>,
    issuers: Issuers,
    checked: i64,
    updates: Receiver<RoomUpdate>,
}

#[derive(Default)]
pub(crate) struct Recent(VecDeque<Proof>);

impl Recent {
    pub(crate) fn expire(&mut self) {
        if !self.0.is_empty() {
            let now = crate::rooms::now_ms();
            self.0.retain(|p| (0..REUSE_MS).contains(&now.saturating_sub(p.checked)));
        }
    }

    fn take(&mut self, member: &CommunityMember) -> Option<Proof> {
        self.expire();
        let index = self.0.iter().position(|p| p.member == *member)?;
        self.0.remove(index)
    }

    fn remember(&mut self, proof: Proof) {
        self.0.retain(|p| p.member != proof.member);
        if self.0.len() == RECENT {
            self.0.pop_front();
        }
        self.0.push_back(proof);
    }
}

fn denied() -> Failure {
    Failure::new(FailureKind::PermissionDenied, "Unverified community authority or membership")
}
fn changed() -> Failure {
    Failure::new(FailureKind::SpaceChanged, "Community recognition has changed")
}

fn key(user: &UserId) -> Result<String> {
    // Matrix reserves state keys starting with '@' for their own sender.
    let key = format!("member:{user}");
    if key.len() > 255 {
        return Err(denied());
    }
    Ok(key)
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    state_key: String,
    room_id: Option<OwnedRoomId>,
    sender: OwnedUserId,
    event_id: OwnedEventId,
    content: Value,
    #[serde(default)]
    unsigned: Value,
}

impl Record {
    fn parse(raw: &str, room: &matrix_sdk::ruma::RoomId, kind: &str, key: &str) -> Result<Self> {
        let event: Self = serde_json::from_str(raw).map_err(|_| denied())?;
        if event.kind != kind
            || event.state_key != key
            || event.room_id.as_ref().is_some_and(|id| id != room)
            || !event.content.is_object()
            || event.unsigned.get("redacted_because").is_some()
        {
            return Err(denied());
        }
        Ok(event)
    }
    fn id(&self) -> EventId {
        EventId::new(self.event_id.as_str())
    }
}

/// Full events are required to verify the actual issuer. Sliding sync does
/// not include these custom event types in its default required state.
async fn fetch(room: &Room, kind: &str, key: &str) -> Result<Option<Record>> {
    let mut request = v3::Request::new(room.room_id().to_owned(), StateEventType::from(kind), key.to_owned());
    request.format = v3::StateEventFormat::Event;
    match room.client().send(request).await {
        Ok(response) => Record::parse(response.event_or_content.get(), room.room_id(), kind, key).map(Some),
        Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => Ok(None),
        Err(e) => Err(error::http(e)),
    }
}

fn admin(levels: &RoomPowerLevels, user: &UserId) -> bool {
    match levels.for_user(user) {
        UserPowerLevel::Infinite => true,
        UserPowerLevel::Int(n) => i64::from(n) >= ADMIN,
        _ => false,
    }
}

fn threshold(levels: &RoomPowerLevels, kind: &str) -> i64 {
    i64::from(levels.for_state(StateEventType::from(kind)))
}

fn policy(levels: &RoomPowerLevels) -> bool {
    i64::from(levels.users_default) < ADMIN
        && [IDENTITY, BADGES].into_iter().all(|kind| threshold(levels, kind) >= ADMIN)
}

fn issuer(levels: &RoomPowerLevels, kind: &str, user: &UserId) -> bool {
    policy(levels) && admin(levels, user) && levels.user_can_send_state(user, StateEventType::from(kind))
}

fn permissions(levels: &RoomPowerLevels, me: &UserId) -> RecognitionAccess {
    if i64::from(levels.users_default) >= ADMIN || !admin(levels, me) {
        return RecognitionAccess::View;
    }
    if !policy(levels) {
        return if levels.user_can_send_state(me, StateEventType::RoomPowerLevels) {
            RecognitionAccess::Configure
        } else {
            RecognitionAccess::View
        };
    }
    RecognitionAccess::Manage { identity: issuer(levels, IDENTITY, me), badges: issuer(levels, BADGES, me) }
}

fn restrict(content: &mut Value, levels: &RoomPowerLevels) -> Result<()> {
    let events = content
        .as_object_mut()
        .ok_or_else(denied)?
        .entry("events")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(denied)?;
    for kind in [IDENTITY, BADGES] {
        if threshold(levels, kind) < ADMIN {
            events.insert(kind.to_owned(), json!(ADMIN));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    v: u8,
    tag: String,
    policy: OwnedEventId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    v: u8,
    identity: OwnedEventId,
    membership: OwnedEventId,
    badges: Vec<CommunityBadge>,
}

fn tag(event: &Record, levels: &RoomPowerLevels, power: &Record) -> Option<CommunityTag> {
    if !issuer(levels, IDENTITY, &event.sender) {
        return None;
    }
    let identity = Identity::deserialize(&event.content).ok()?;
    if identity.v != 1 || identity.policy != power.event_id {
        return None;
    }
    let tag = CommunityTag::parse(&identity.tag)?;
    (identity.tag == tag.as_str()).then_some(tag)
}

fn badges(
    event: &Record,
    levels: &RoomPowerLevels,
    identity: &Record,
    member: &Record,
) -> Option<Arc<[CommunityBadge]>> {
    if !issuer(levels, BADGES, &event.sender) {
        return None;
    }
    let claim = Assignment::deserialize(&event.content).ok()?;
    (claim.v == 1
        && claim.identity == identity.event_id
        && claim.membership == member.event_id
        && member.content["membership"] == "join"
        && CommunityBadge::valid_list(&claim.badges))
    .then(|| claim.badges.into())
}

async fn joined(room: &Room, user: &UserId) -> Result<Record> {
    let member = fetch(room, MEMBER, user.as_str()).await?.ok_or_else(denied)?;
    if member.content["membership"] != "join" || member.sender != user {
        return Err(denied());
    }
    Ok(member)
}

async fn authority(room: &Room) -> Result<(Record, RoomPowerLevels)> {
    let Some(RawAnySyncOrStrippedState::Sync(raw)) =
        room.get_state_event(StateEventType::RoomPowerLevels, "").await.map_err(error::sdk)?
    else {
        return Err(denied());
    };
    let power = Record::parse(raw.json().get(), room.room_id(), POWER, "")?;
    let rules = room.version().and_then(|id| id.rules()).ok_or_else(denied)?;
    let content = RoomPowerLevelsEventContent::deserialize(&power.content).map_err(|_| denied())?;
    let levels =
        RoomPowerLevels::new(content.into(), &rules.authorization, room.creators().ok_or_else(denied)?);
    Ok((power, levels))
}

fn applicable(session: &Session, room: &Room, user: &UserId) -> bool {
    session.online.get()
        && !session.closed.get()
        && room.is_space()
        && room.state() == RoomState::Joined
        && !session.is_ignored(user)
}

/// Only state relevant to the open proof may trigger another lookup.
#[derive(Clone, Default)]
struct Issuers {
    identity: Option<OwnedUserId>,
    assignment: Option<OwnedUserId>,
    catalog: Option<OwnedUserId>,
}

impl Issuers {
    fn affected<T>(&self, raw: &Raw<T>, me: &UserId, user: &UserId) -> bool {
        let key = || raw.get_field::<&str>("state_key").ok().flatten();
        match raw.get_field::<&str>("type") {
            Ok(Some(BADGES)) => {
                key().is_none_or(|k| k == CATALOG || k.strip_prefix("member:") == Some(user.as_str()))
            }
            Ok(Some(MEMBER)) => key().is_none_or(|k| {
                k == me.as_str()
                    || k == user.as_str()
                    || self
                        .identity
                        .iter()
                        .chain(&self.assignment)
                        .chain(&self.catalog)
                        .any(|id| k == id.as_str())
            }),
            Ok(Some(POWER | IDENTITY | "m.room.redaction")) | Ok(None) | Err(_) => true,
            Ok(Some(_)) => false,
        }
    }
}

async fn inspect(
    session: &Session,
    room: &Room,
    user: &UserId,
    issuers: &mut Issuers,
) -> Result<Recognition> {
    if !applicable(session, room, user) {
        return Err(denied());
    }
    let me = session.own_user()?;
    let (power, levels) = authority(room).await?;
    let access = permissions(&levels, me);
    let mut value = Recognition {
        access,
        catalog: Arc::default(),
        catalog_event: None,
        catalog_unverified: false,
        policy: power.id(),
        identity: None,
        assignment: None,
        membership: None,
        tag: None,
        badges: Arc::default(),
    };
    if !policy(&levels) {
        // A regular, unconfigured Space needs no extra HTTP traffic.
        if access == RecognitionAccess::Configure
            && room.get_member_no_sync(user).await.map_err(error::sdk)?.is_some_and(|member| {
                *member.membership() == matrix_sdk::ruma::events::room::member::MembershipState::Join
            })
        {
            return Ok(value);
        }
        return Err(denied());
    }
    let (identity, membership) = if access == RecognitionAccess::View {
        (fetch(room, IDENTITY, "").await?, None)
    } else {
        // Administrators need both results even before a tag exists.
        let (identity, membership) =
            futures_util::future::try_join(fetch(room, IDENTITY, ""), joined(room, user)).await?;
        (identity, Some(membership))
    };
    let Some(identity) = identity else {
        return if access == RecognitionAccess::View {
            Err(denied())
        } else {
            value.membership = membership.map(|m| m.id());
            Ok(value)
        };
    };
    value.identity = Some(identity.id());
    let member = match membership {
        Some(member) => member,
        None => joined(room, user).await?,
    };
    value.membership = Some(member.id());
    let Some(valid) = tag(&identity, &levels, &power) else {
        return Ok(value);
    };
    if identity.sender != user && identity.sender != me && joined(room, &identity.sender).await.is_err() {
        issuers.identity = Some(identity.sender);
        return Ok(value);
    }
    let member_key = key(user)?;
    let manage = matches!(access, RecognitionAccess::Manage { badges: true, .. });
    let (assignment, mut catalog) = if manage {
        futures_util::future::try_join(fetch(room, BADGES, &member_key), fetch(room, BADGES, CATALOG)).await?
    } else {
        (fetch(room, BADGES, &member_key).await?, None)
    };
    if let Some(event) = assignment {
        value.assignment = Some(event.id());
        if let Some(list) = badges(&event, &levels, &identity, &member)
            && (event.sender == user
                || event.sender == me
                || event.sender == identity.sender
                || joined(room, &event.sender).await.is_ok())
        {
            value.badges = list;
        }
        issuers.assignment = Some(event.sender);
    }
    issuers.identity = Some(identity.sender);
    // Unassigned viewers and legacy-only profiles do not need the catalog.
    let custom = value.badges.iter().any(|badge| matches!(badge, CommunityBadge::Custom(_)));
    if !manage && custom {
        catalog = fetch(room, BADGES, CATALOG).await?;
    }
    if let Some(event) = catalog {
        value.catalog_event = Some(event.id());
        match catalog::load(session, room, &event, &levels, &power).await {
            Ok(items) => value.catalog = items,
            Err(e) if e.kind == FailureKind::PermissionDenied => value.catalog_unverified = true,
            Err(e) => return Err(e),
        }
        issuers.catalog = Some(event.sender);
    }
    if custom {
        value.badges = value.badges.iter().copied().filter(|badge| value.available(*badge)).collect();
    }
    // The power state may have changed during the preceding reads.
    let current = fetch(room, POWER, "").await?.ok_or_else(denied)?;
    if current.event_id != power.event_id
        || current.content != power.content
        || !applicable(session, room, user)
    {
        return Err(changed());
    }
    value.tag = Some(valid);
    Ok(value)
}

/// Re-read the reviewed state and preserve every unrelated power-level field.
pub(crate) async fn edit(
    session: &Session,
    member: &CommunityMember,
    expected: &Recognition,
    change: RecognitionChange,
) -> Result<Outcome> {
    let room = session.room(&member.space)?;
    let user = parse_user(&member.user)?;
    let current = inspect(session, &room, &user, &mut Issuers::default()).await?;
    if &current != expected {
        return Err(changed());
    }
    let (power, levels) = authority(&room).await?;
    let mut latest = fetch(&room, POWER, "").await?.ok_or_else(denied)?;
    if latest.event_id != power.event_id
        || latest.content != power.content
        || latest.id() != current.policy
        || !applicable(session, &room, &user)
    {
        return Err(changed());
    }
    let (kind, state_key, content) = match (current.access, change) {
        (RecognitionAccess::Configure, RecognitionChange::RestrictToAdmins) => {
            restrict(&mut latest.content, &levels)?;
            (POWER, String::new(), latest.content)
        }
        (RecognitionAccess::Manage { identity: true, .. }, RecognitionChange::SetTag(tag)) => {
            let content = tag
                .map_or_else(|| json!({}), |tag| json!({"v":1,"policy":power.event_id,"tag":tag.as_str()}));
            (IDENTITY, String::new(), content)
        }
        (RecognitionAccess::Manage { badges: true, .. }, RecognitionChange::SetBadges(values))
            if current.tag.is_some()
                && !current.catalog_unverified
                && CommunityBadge::valid_list(&values)
                && values.iter().all(|b| current.available(*b)) =>
        {
            let membership = current.membership.ok_or_else(denied)?;
            let identity = current.identity.ok_or_else(denied)?;
            let content = if values.is_empty() {
                json!({})
            } else {
                json!({"v":1,"identity":identity.as_str(),"membership":membership.as_str(),"badges":values})
            };
            (BADGES, key(&user)?, content)
        }
        (RecognitionAccess::Manage { badges: true, .. }, RecognitionChange::ResetCatalog)
            if current.tag.is_some() && current.catalog_unverified =>
        {
            if fetch(&room, BADGES, CATALOG).await?.as_ref().map(Record::id) != current.catalog_event {
                return Err(changed());
            }
            (BADGES, CATALOG.to_owned(), json!({"v":1,"policy":power.event_id,"items":[]}))
        }
        (RecognitionAccess::Manage { badges: true, .. }, RecognitionChange::Catalog(change))
            if current.tag.is_some() && !current.catalog_unverified =>
        {
            let content = catalog::update(session, &room, &user, &current, &change, &levels, &power).await?;
            (BADGES, CATALOG.to_owned(), content)
        }
        _ => return Err(denied()),
    };
    room.send_state_event_raw(kind, &state_key, content).await.map_err(error::sdk)?;
    session.recent_recognition.borrow_mut().0.retain(|p| p.member.space != member.space);
    Ok(Outcome::Done)
}

/// Leaving and forgetting a Space can remove it from the list without a
/// final per-room update. Do not leave the previous proof in the open card.
pub(crate) fn clear_if(session: &Session, invalid: impl Fn(&CommunityMember) -> bool) {
    session.recent_recognition.borrow_mut().0.retain(|p| !invalid(&p.member));
    let stale = session.recognition.borrow().as_ref().is_some_and(|(member, _)| invalid(member));
    if stale && let Some((member, task)) = session.recognition.take() {
        task.abort();
        session.emit(Event::Recognition { member, value: None });
    }
}

pub(crate) fn watch(ctx: &Ctx, session: &Rc<Session>, target: Option<CommunityMember>) -> Result<Outcome> {
    if let Some((_, task)) = session.recognition.take() {
        task.abort();
    }
    let Some(member) = target else {
        return Ok(Outcome::Done);
    };
    let room = session.room(&member.space)?;
    let user = parse_user(&member.user)?;
    let me = session.own_user()?.to_owned();
    let subject = member.clone();
    let owner = Rc::clone(session);
    let old = session.recent_recognition.borrow_mut().take(&member);
    let (mut updates, mut cached) = match old {
        Some(proof) => (proof.updates, Some((proof.value, proof.issuers, proof.checked))),
        None => (session.client.subscribe_to_room_updates(room.room_id()), None),
    };
    let handle = ctx.spawn(async move {
        let publish = |value| owner.emit(Event::Recognition { member: member.clone(), value });
        loop {
            let (value, issuers, checked) = match cached.take() {
                Some((value, issuers, at)) => (Some(value), issuers, at),
                None => {
                    let mut issuers = Issuers::default();
                    let result = inspect(&owner, &room, &user, &mut issuers).await;
                    (result.ok().map(Arc::new), issuers, crate::rooms::now_ms())
                }
            };
            if !applicable(&owner, &room, &user) {
                publish(None);
                return;
            }
            // Take the passive cursor before draining, so an update racing
            // the empty check cannot fall between it and a quick close.
            let mut pending = Some((value, updates.resubscribe()));
            loop {
                // Discard obsolete proofs if state changed mid-read. Unrelated
                // messages, receipts and typing must not suppress publication.
                let update = match updates.try_recv() {
                    Ok(update) => Ok(update),
                    Err(TryRecvError::Lagged(skipped)) => Err(RecvError::Lagged(skipped)),
                    Err(TryRecvError::Closed) => Err(RecvError::Closed),
                    Err(TryRecvError::Empty) => {
                        if let Some((value, cursor)) = pending.take() {
                            if let Some(valid) = &value {
                                owner.recent_recognition.borrow_mut().remember(Proof {
                                    member: member.clone(),
                                    value: Arc::clone(valid),
                                    issuers: issuers.clone(),
                                    checked,
                                    updates: cursor,
                                });
                            }
                            publish(value);
                        }
                        updates.recv().await
                    }
                };
                match update {
                    Ok(RoomUpdate::Joined { updates, .. }) => {
                        let (State::Before(state) | State::After(state)) = &updates.state;
                        if !updates.timeline.limited
                            && !state.iter().any(|ev| issuers.affected(ev, &me, &user))
                            && !updates
                                .timeline
                                .events
                                .iter()
                                .any(|ev| issuers.affected(ev.raw(), &me, &user))
                        {
                            continue;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Ok(RoomUpdate::Left { .. } | RoomUpdate::Invited { .. } | RoomUpdate::Knocked { .. })
                    | Err(RecvError::Closed) => {
                        publish(None);
                        return;
                    }
                }
                break;
            }
            owner.recent_recognition.borrow_mut().take(&member);
            publish(None);
            matrix_sdk::sleep::sleep(Duration::from_millis(250)).await;
            loop {
                match updates.try_recv() {
                    Ok(RoomUpdate::Joined { .. }) | Err(TryRecvError::Lagged(_)) => {}
                    Err(TryRecvError::Empty) => break,
                    Ok(RoomUpdate::Left { .. } | RoomUpdate::Invited { .. } | RoomUpdate::Knocked { .. })
                    | Err(TryRecvError::Closed) => return,
                }
            }
        }
    });
    session.recognition.replace(Some((subject, handle)));
    Ok(Outcome::Done)
}
