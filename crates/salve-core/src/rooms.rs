//! Recompute changed room and community snapshots and batch bursts of updates into a single event.

use crate::{
    actor::Ctx,
    calls,
    formatted::Names,
    mentions, notes, queue,
    session::Session,
    spaces::{SpaceTree, is_call_type},
    timeline,
};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures_util::{FutureExt, StreamExt, future::OptionFuture, select};
use matrix_sdk::{
    Room as SdkRoom, RoomDisplayName, RoomState,
    notification_settings::{IsEncrypted, IsOneToOne, NotificationSettings, RoomNotificationMode},
    room::RoomMember,
    ruma::{
        MilliSecondsSinceUnixEpoch, OwnedRoomId, OwnedUserId, UserId,
        events::{
            AnyMessageLikeEventContent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, MessageLikeEventType,
            StateEventType, SyncMessageLikeEvent,
            receipt::{ReceiptThread, ReceiptType},
            room::{
                history_visibility::HistoryVisibility,
                join_rules::JoinRule,
                member::MembershipState,
                message::{MessageType, Relation},
                power_levels::RoomPowerLevels,
            },
        },
    },
    send_queue::LocalEchoContent,
    sleep::sleep,
};
use matrix_sdk_ui::timeline::{LatestEventValue, RoomExt, TimelineItemContent};
use salve_api::{
    Access, CallOutcome, Community, Delivery, Encryption, Event, EventId, HistoryAccess, Membership,
    NotifyMode, Permissions, Person, Preview, PreviewContent, Room, RoomCall, RoomCallMember, RoomId,
    RoomKind, UserId as PersonId,
};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::{
    Semaphore,
    broadcast::error::{RecvError, TryRecvError},
};

/// Window for combining consecutive changes into a snapshot.
const COALESCE: Duration = Duration::from_millis(80);
/// Delay before looking for a preview in room history.
const LATEST_WAIT: Duration = Duration::from_secs(2);
/// Limit concurrent history requests, particularly during first sign-in.
const BACKFILLS: usize = 4;

/// Private room account data. Other clients may use m.lowpriority for visible rooms.
pub(crate) const ARCHIVED: &str = "io.github.ctrespoo.salve.archived";
pub(crate) const PINNED_CHAT: &str = "io.github.ctrespoo.salve.pinned";

pub(crate) fn watch(ctx: &Ctx, session: &Rc<Session>, changes: UnboundedReceiver<Option<OwnedRoomId>>) {
    // Subscribe before starting sync.
    let info = session.client.room_info_notable_update_receiver();
    let updates = session.client.subscribe_to_all_room_updates();
    let sharing = Rc::clone(&ctx.calls.sharing);
    // Paginate in a separate task. Pagination locks the event cache used by the list for previews.
    let (backfills, rooms) = mpsc::unbounded();
    session.spawn(ctx, backfill(rooms, session.rooms_dirty.clone()));
    session.spawn(ctx, run(Rc::clone(session), sharing, changes, info, updates, backfills));
}

#[derive(Default)]
struct Dirty {
    all: bool,
    rooms: HashSet<OwnedRoomId>,
}

impl Dirty {
    fn sync(&mut self, session: &Session, updates: matrix_sdk::sync::RoomUpdates) {
        // Release expired passive Space cursors as sync advances. No timer
        // or extra network activity when the client is idle.
        session.recent_recognition.borrow_mut().expire();
        session.receipt_changes(&updates);
        self.rooms.extend(updates.iter_all_room_ids().cloned());
    }

    fn missed_sync(&mut self, session: &Session) {
        session.timelines.reset_receipts();
        self.all = true;
    }
}

async fn run(
    session: Rc<Session>,
    sharing: calls::Sharing,
    mut changes: UnboundedReceiver<Option<OwnedRoomId>>,
    mut info: tokio::sync::broadcast::Receiver<matrix_sdk_base::RoomInfoNotableUpdate>,
    mut updates: tokio::sync::broadcast::Receiver<matrix_sdk::sync::RoomUpdates>,
    backfills: UnboundedSender<SdkRoom>,
) {
    let mut cache = HashMap::<OwnedRoomId, Arc<Room>>::new();
    let mut tree = SpaceTree::default();
    let mut published_rooms: Option<Arc<[Arc<Room>]>> = None;
    let mut published_communities = None;
    let mut listening = HashSet::new();
    // Track active calls and their snapshot expiration times.
    let mut expiring = HashMap::<OwnedRoomId, i64>::new();
    let mut dirty = Dirty { all: true, ..Dirty::default() };
    // Share one subscription across snapshots to receive mute changes made on other devices.
    let settings = session.client.notification_settings().await;
    let mut rules = settings.subscribe_to_changes();
    loop {
        if !dirty.all && dirty.rooms.is_empty() {
            let expiry = expiring.values().min().map(|at| {
                let wait = u64::try_from(at - now_ms()).unwrap_or(0);
                Box::pin(sleep(Duration::from_millis(wait.saturating_add(50)))).fuse()
            });
            let mut expiry: OptionFuture<_> = expiry.into();
            select! {
                _ = expiry => {
                    let now = now_ms();
                    expiring.retain(|room, at| {
                        let due = *at <= now;
                        if due {
                            dirty.rooms.insert(room.clone());
                        }
                        !due
                    });
                }
                change = changes.next() => match change {
                    Some(Some(room)) => { dirty.rooms.insert(room); }
                    Some(None) => dirty.all = true,
                    None => return,
                },
                update = info.recv().fuse() => match update {
                    Ok(update) => { dirty.rooms.insert(update.room_id); }
                    Err(RecvError::Lagged(_)) => dirty.all = true,
                    Err(RecvError::Closed) => return,
                },
                update = updates.recv().fuse() => match update {
                    Ok(update) => dirty.sync(&session, update),
                    Err(RecvError::Lagged(_)) => dirty.missed_sync(&session),
                    Err(RecvError::Closed) => return,
                },
                change = rules.recv().fuse() => match change {
                    Ok(()) | Err(RecvError::Lagged(_)) => dirty.all = true,
                    Err(RecvError::Closed) => return,
                },
            }
            sleep(COALESCE).await;
        }
        while let Some(Some(change)) = changes.next().now_or_never() {
            match change {
                Some(room) => {
                    dirty.rooms.insert(room);
                }
                None => dirty.all = true,
            }
        }
        loop {
            match info.try_recv() {
                Ok(update) => {
                    dirty.rooms.insert(update.room_id);
                }
                Err(TryRecvError::Lagged(_)) => dirty.all = true,
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            }
        }
        loop {
            match updates.try_recv() {
                Ok(update) => dirty.sync(&session, update),
                Err(TryRecvError::Lagged(_)) => dirty.missed_sync(&session),
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            }
        }
        while rules.try_recv().is_ok() {
            dirty.all = true;
        }
        let current = std::mem::take(&mut dirty);

        let communities = tree.refresh(&session, current.all, &current.rooms).await;

        let sdk_rooms = session.client.rooms();
        let mut rooms = Vec::with_capacity(sdk_rooms.len());
        let mut alive = HashSet::with_capacity(sdk_rooms.len());
        for room in &sdk_rooms {
            if !matches!(room.state(), RoomState::Joined | RoomState::Invited)
                || room.is_space()
                || session.joining.borrow().contains_key(room.room_id())
            {
                continue;
            }
            let id = room.room_id();
            alive.insert(id.to_owned());
            if room.state() == RoomState::Joined && !listening.contains(id) {
                listen_latest(&session, room).await;
                listening.insert(id.to_owned());
                // Run until the session ends.
                let _ = backfills.unbounded_send(room.clone());
            }
            if room.state() == RoomState::Joined && held_back(&session, &tree, id, cache.contains_key(id)) {
                continue;
            }
            let stale = current.all || current.rooms.contains(id) || tree.is_stale(id);
            let snapshot = match cache.get(id) {
                Some(cached) if !stale => Arc::clone(cached),
                cached => {
                    let (mut built, expires) = build(&session, room, &tree, &settings).await;
                    calls::mark_sharing(&sharing, &mut built);
                    // A call notification can become the last event without providing a preview. Retain the
                    // last message to preserve the chat's position and content. A pending one that is gone
                    // was discarded.
                    if built.latest.is_none()
                        && built.membership == Membership::Joined
                        && let Some(cached) = cached
                    {
                        built.latest = cached.latest.clone().filter(|latest| !latest.pending);
                    }
                    built.active_ms = match (&built.latest, cached) {
                        (Some(latest), _) => latest.timestamp_ms,
                        // A profile update rewrites membership state. Keep the room in its original
                        // position.
                        (None, Some(cached)) if cached.membership == built.membership => cached.active_ms,
                        (None, _) => built.active_ms,
                    };
                    match expires {
                        Some(at) => expiring.insert(id.to_owned(), at),
                        None => expiring.remove(id),
                    };
                    match cached {
                        Some(cached) if **cached == built => Arc::clone(cached),
                        _ => {
                            let built = Arc::new(built);
                            cache.insert(id.to_owned(), Arc::clone(&built));
                            built
                        }
                    }
                }
            };
            rooms.push(snapshot);
        }
        cache.retain(|id, _| alive.contains(id));
        expiring.retain(|id, _| alive.contains(id));
        // A room rejoined after leaving needs a fresh preview subscription.
        listening.retain(|id| alive.contains(id));
        rooms.sort_by(|a, b| {
            b.active_ms.cmp(&a.active_ms).then_with(|| a.name.cmp(&b.name)).then_with(|| a.id.cmp(&b.id))
        });

        let new_communities = published_communities.as_ref() != Some(&communities);
        if new_communities {
            crate::recognition::clear_if(&session, |member| {
                !communities.iter().any(|s| s.id == member.space && s.membership == Membership::Joined)
            });
            published_communities = Some(Arc::clone(&communities));
            session.emit(Event::Communities(communities));
        }
        let unchanged = published_rooms.as_ref().is_some_and(|old| {
            old.len() == rooms.len() && old.iter().zip(&rooms).all(|(a, b)| Arc::ptr_eq(a, b))
        });
        if !unchanged {
            let rooms: Arc<[Arc<Room>]> = rooms.into();
            session.presence.track_chats(&rooms);
            session.social.revalidate(&session);
            published_rooms = Some(Arc::clone(&rooms));
            session.emit(Event::Rooms(rooms));
        }
        if new_communities || !unchanged {
            publish_listed(&session, published_rooms.as_deref(), published_communities.as_deref());
        }
    }
}

/// Notify callers waiting for a joined room only after the UI events have been queued.
fn publish_listed(session: &Session, rooms: Option<&[Arc<Room>]>, communities: Option<&[Arc<Community>]>) {
    let rooms = rooms.into_iter().flatten().filter(|r| r.membership == Membership::Joined).map(|room| {
        let peer = match &room.kind {
            RoomKind::Direct { with, .. } => Some(with.clone()),
            _ => None,
        };
        (room.id.clone(), peer)
    });
    let spaces = communities
        .into_iter()
        .flatten()
        .filter(|s| s.membership == Membership::Joined)
        .map(|space| (space.id.clone(), None));
    let previous = session.listed.send_replace(rooms.chain(spaces).collect());
    session.refresh_receipt_peers(&previous);
}

/// Read the current membership once for the last active time and the local nickname.
async fn own_membership(room: &SdkRoom) -> (i64, Option<Arc<str>>) {
    let member = room.get_member_no_sync(room.own_user_id()).await.ok().flatten();
    let since = member.as_ref().and_then(|m| m.event().timestamp()).map_or_else(now_ms, i64::from);
    (since, member.as_ref().and_then(|m| m.display_name()).map(Arc::from))
}

/// Ask the SDK to compute the room's latest message.
async fn listen_latest(session: &Session, room: &SdkRoom) {
    if let Some(latest) = session.client.latest_events().await
        && let Err(error) = latest.listen_to_room(room.room_id()).await
    {
        log::debug!("No preview for {}: {error}", room.room_id());
    }
}

async fn backfill(rooms: UnboundedReceiver<SdkRoom>, dirty: UnboundedSender<Option<OwnedRoomId>>) {
    let permits = Semaphore::new(BACKFILLS);
    rooms.for_each_concurrent(None, |room| backfill_latest(room, &permits, dirty.clone())).await;
}

/// The SDK only considers loaded events. If recent events are all state changes, load enough history to
/// populate a preview.
async fn backfill_latest(room: SdkRoom, permits: &Semaphore, dirty: UnboundedSender<Option<OwnedRoomId>>) {
    for _ in 0..3 {
        // Allow time to compute previews from the local store.
        sleep(LATEST_WAIT).await;
        let Ok(_permit) = permits.acquire().await else { return };
        // Our own join or invitation may be the latest event in place of a message.
        if last_message(&room).await.is_some() {
            let _ = dirty.unbounded_send(Some(room.room_id().to_owned()));
            return;
        }
        let Ok((events, _handles)) = queue::event_cache(&room).await else { return };
        match events.pagination().run_backwards_once(50).await {
            Ok(outcome) if !outcome.reached_start => {}
            Ok(_) => {
                let _ = dirty.unbounded_send(Some(room.room_id().to_owned()));
                return;
            }
            Err(error) => {
                log::debug!("History for {} unavailable: {error}", room.room_id());
                return;
            }
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    i64::from(MilliSecondsSinceUnixEpoch::now().0)
}

/// Person as displayed in this room.
pub(crate) async fn person(session: &Session, room: &SdkRoom, user: &UserId) -> Person {
    let member = room.get_member_no_sync(user).await.ok().flatten();
    person_from_member(session, user, member.as_ref())
}

/// Preserve the visible name while making a known collision distinguishable.
pub(crate) fn visible_name(user: &UserId, name: Option<&str>, ambiguous: bool) -> Arc<str> {
    let name = name.map(str::trim).filter(|s| !s.is_empty()).unwrap_or_else(|| user.localpart());
    if ambiguous && name != user.as_str() { format!("{name} ({user})").into() } else { name.into() }
}

pub(crate) fn person_from_member(session: &Session, user: &UserId, member: Option<&RoomMember>) -> Person {
    let name = member.and_then(|member| member.display_name());
    Person {
        id: PersonId::new(user.as_str()),
        name: visible_name(user, name, member.is_some_and(|m| m.name_ambiguous())),
        avatar: session.avatar_id(member.and_then(|member| member.avatar_url())),
    }
}

pub(crate) async fn room_name(room: &SdkRoom) -> Arc<str> {
    match room.display_name().await {
        Ok(RoomDisplayName::Empty) => "".into(),
        Ok(
            RoomDisplayName::Named(name)
            | RoomDisplayName::Aliased(name)
            | RoomDisplayName::Calculated(name)
            | RoomDisplayName::EmptyWas(name),
        ) => name.into(),
        Err(_) => room.name().unwrap_or_default().into(),
    }
}

pub(crate) fn permissions(levels: &RoomPowerLevels, me: &UserId, space: bool) -> Permissions {
    let state = |kind| levels.user_can_send_state(me, kind);
    Permissions {
        send: levels.user_can_send_message(me, MessageLikeEventType::RoomMessage),
        invite: levels.user_can_invite(me),
        kick: levels.user_can_kick(me),
        ban: levels.user_can_ban(me),
        change_roles: state(StateEventType::RoomPowerLevels),
        change_settings: state(StateEventType::RoomName),
        manage_channels: space && state(StateEventType::SpaceChild),
        join_call: state(StateEventType::CallMember),
        enable_encryption: state(StateEventType::RoomEncryption),
        pin: state(StateEventType::RoomPinnedEvents),
        mention_everyone: levels.user_can_trigger_room_notification(me),
    }
}

pub(crate) async fn membership(session: &Session, room: &SdkRoom) -> Membership {
    if room.state() != RoomState::Invited {
        return Membership::Joined;
    }
    let inviter = room.invite_details().await.ok().and_then(|invite| invite.inviter);
    let by = inviter.map(|member| person_from_member(session, member.user_id(), Some(&member)));
    Membership::Invited { by }
}

/// Room snapshot and its expiration when a call is active.
async fn build(
    session: &Session,
    room: &SdkRoom,
    tree: &SpaceTree,
    settings: &NotificationSettings,
) -> (Room, Option<i64>) {
    let id = room.room_id();
    let joined = room.state() == RoomState::Joined;
    let levels = room.power_levels_or_default().await;
    let me = session.client.user_id();
    let kind = kind(session, room, tree, &levels).await;
    let (since, nickname) = own_membership(room).await;
    let calls = match me {
        Some(me) if joined => timeline::call::calls(room, me, since, now_ms()).await,
        _ => timeline::call::Calls::default(),
    };
    let server_counts = room.unread_notification_counts();
    let mut permissions = match me {
        Some(me) if joined => permissions(&levels, me, false),
        _ => Permissions::default(),
    };
    if let RoomKind::Notes { isolated } = kind {
        permissions = Permissions {
            send: isolated && permissions.send,
            pin: isolated && permissions.pin,
            ..Default::default()
        };
    } else if matches!(kind, RoomKind::Direct { .. }) {
        // A trusted private chat can give both participants admin rights.
        // Adding a third person in Salve starts a separate, empty group.
        permissions.invite = false;
        permissions.change_settings = false;
        permissions.change_roles = false;
    }
    let count = |value: u64| u32::try_from(value).unwrap_or(u32::MAX);
    let encryption = room.encryption_state();
    let (call, expires) =
        if kind.is_notes() { (None, None) } else { active_call(session, room).await.unzip() };
    let mut latest = if joined { preview(session, room).await } else { None };
    // After a new device signs in, the room key can arrive after the original sync
    // event. The first decrypted preview is then the first usable delivery signal.
    // Never backfill old chats or advance the read position from the inbox.
    if let (RoomKind::Direct { with, .. }, Some(item)) = (&kind, &latest)
        && !item.mine
        && !item.pending
        && item.timestamp_ms >= i64::from(session.started.0)
        && !matches!(
            item.content,
            PreviewContent::Call(_)
                | PreviewContent::Deleted
                | PreviewContent::Undecryptable
                | PreviewContent::Other
        )
        && item.sender.as_ref().is_some_and(|person| person.id == with.id)
        && let Some(event) = &item.event
        && let Ok(event) = matrix_sdk::ruma::EventId::parse(event.as_str())
        && let Ok(user) = UserId::parse(with.id.as_str())
    {
        crate::delivery::acknowledge(session, room, &user, &event);
    }
    if let (RoomKind::Direct { with, .. }, Some(item)) = (&kind, &mut latest)
        && item.mine
        && !item.pending
        && !matches!(item.content, PreviewContent::Call(_))
        && let Some(id) = &item.event
    {
        item.receipt = preview_receipt(session, room, &with.id, id).await;
    }
    if let Some(Preview { content: PreviewContent::Call(outcome), .. }) = &mut latest
        && let Some(latest) = calls.latest
    {
        *outcome = latest;
    }
    let active_ms = match &latest {
        Some(latest) => latest.timestamp_ms,
        None => since,
    };
    let tags = if joined && kind.is_chat() { room.tags().await.ok().flatten() } else { None };
    let has_tag = |name: &str| tags.as_ref().is_some_and(|tags| tags.keys().any(|tag| tag.as_ref() == name));
    let snapshot = Room {
        nickname,
        id: RoomId::new(id.as_str()),
        name: match tree.name_of(id) {
            Some(name) if room.create_content().is_none() => name.into(),
            _ => room_name(room).await,
        },
        topic: room.topic().map(Into::into),
        avatar: session.avatar_id(room.avatar_url().as_deref()),
        kind,
        membership: membership(session, room).await,
        encryption: if encryption.is_unknown() {
            Encryption::Unknown
        } else if encryption.is_encrypted() {
            Encryption::Encrypted
        } else {
            Encryption::NotEncrypted
        },
        // The SDK omits calls but some providers count rings. Take the larger value to avoid double
        // counting.
        unread: count(
            (room.num_unread_messages() + u64::from(calls.missed)).max(server_counts.notification_count),
        ),
        mentions: count(room.num_unread_mentions().max(server_counts.highlight_count)),
        marked_unread: room.is_marked_unread(),
        favourite: room.is_favourite(),
        archived: has_tag(ARCHIVED),
        chat_pinned: has_tag(PINNED_CHAT),
        lists: tags
            .iter()
            .flat_map(|tags| tags.keys())
            .filter_map(|tag| salve_api::ChatList::new(tag.as_ref().strip_prefix("u.")?))
            .collect(),
        notify: notify_mode(room, settings).await,
        access: access(room),
        history: room.history_visibility().and_then(|visibility| match visibility {
            HistoryVisibility::Shared => Some(HistoryAccess::Everything),
            HistoryVisibility::Invited => Some(HistoryAccess::SinceInvited),
            HistoryVisibility::Joined => Some(HistoryAccess::SinceJoined),
            HistoryVisibility::WorldReadable => Some(HistoryAccess::Anyone),
            _ => None,
        }),
        bookmarks: if joined { crate::bookmarks::snapshot(room).await } else { Arc::default() },
        pinned: room
            .pinned_event_ids()
            .unwrap_or_default()
            .iter()
            .map(|event| EventId::new(event.as_str()))
            .collect(),
        latest,
        active_ms,
        member_count: count(room.joined_members_count()),
        permissions,
        call,
    };
    (snapshot, expires.into_iter().chain(calls.expires).min())
}

/// Withhold an unfinished channel from the chat list until the community link is available.
fn held_back(session: &Session, tree: &SpaceTree, room: &matrix_sdk::ruma::RoomId, listed: bool) -> bool {
    let mut unlisted = session.unlisted.borrow_mut();
    if tree.is_channel(room) {
        unlisted.remove(room);
        return false;
    }
    unlisted.contains(room) || (session.creating.get() > 0 && !listed)
}

pub(crate) fn access(room: &SdkRoom) -> Option<Access> {
    match room.join_rule()? {
        JoinRule::Restricted(_) => Some(Access::Community),
        JoinRule::Invite => Some(Access::InviteOnly),
        JoinRule::Knock => Some(Access::Request),
        JoinRule::Public => Some(Access::Public),
        _ => None,
    }
}

/// Effective notification mode from the room override or account default.
async fn notify_mode(room: &SdkRoom, settings: &NotificationSettings) -> NotifyMode {
    let mode = match settings.get_user_defined_room_notification_mode(room.room_id()).await {
        Some(mode) => mode,
        None => {
            let encrypted = IsEncrypted::from(room.encryption_state().is_encrypted());
            let one_to_one = IsOneToOne::from(room.active_members_count() == 2);
            settings.get_default_room_notification_mode(encrypted, one_to_one).await
        }
    };
    match mode {
        RoomNotificationMode::AllMessages => NotifyMode::All,
        RoomNotificationMode::MentionsAndKeywordsOnly => NotifyMode::MentionsOnly,
        RoomNotificationMode::Mute => NotifyMode::Muted,
    }
}

/// The m.direct tag can outlive a room's original membership and join rules.
/// Never present a public or multi-party room as a private conversation.
pub(crate) fn one_to_one(room: &SdkRoom) -> bool {
    !room.is_space()
        && room.active_members_count() <= 2
        && room.direct_targets_length() <= 1
        && matches!(room.join_rule(), None | Some(JoinRule::Invite))
        && room.history_visibility() != Some(HistoryVisibility::WorldReadable)
}

pub(crate) fn direct_room(session: &Session, room: &SdkRoom) -> bool {
    one_to_one(room)
        && (room.direct_targets_length() > 0 || session.direct_hints.borrow().contains_key(room.room_id()))
}

async fn kind(session: &Session, room: &SdkRoom, tree: &SpaceTree, levels: &RoomPowerLevels) -> RoomKind {
    if notes::owned(room) {
        return RoomKind::Notes { isolated: notes::isolated(room) };
    }
    let call_room = is_call_type(room.room_type().as_ref());
    if tree.is_channel(room.room_id()) {
        return if call_room {
            RoomKind::Voice
        } else if levels.events_default > levels.users_default {
            RoomKind::Announcements
        } else {
            RoomKind::Text
        };
    }
    let direct = match room.state() {
        RoomState::Invited => one_to_one(room) && room.is_direct().await.unwrap_or_default(),
        _ => direct_room(session, room),
    };
    if direct && let Some((with, user)) = direct_partner(session, room).await {
        let (presence, status) = session.presence.snapshot(&user);
        return RoomKind::Direct { with, presence, status };
    }
    if call_room { RoomKind::Voice } else { RoomKind::Group }
}

async fn direct_partner(session: &Session, room: &SdkRoom) -> Option<(Person, OwnedUserId)> {
    let target = room.direct_targets().into_iter().find_map(|target| target.into_user_id());
    let target = target.or_else(|| session.direct_hints.borrow().get(room.room_id()).cloned());
    let target = match target {
        Some(target) => target,
        None => room.invite_details().await.ok()?.inviter?.user_id().to_owned(),
    };
    let member = room.get_member_no_sync(&target).await.ok().flatten();
    if room.state() == RoomState::Joined && room.active_members_count() >= 2 {
        // The original contact may have left and been replaced. On a new
        // device the room summary can arrive before individual member events.
        let active = match &member {
            Some(v) => matches!(v.membership(), MembershipState::Invite | MembershipState::Join),
            None => room.heroes().await.iter().any(|hero| hero.user_id == target),
        };
        if !active {
            return None;
        }
    }
    Some((person_from_member(session, &target, member.as_ref()), target))
}

/// Resolve names for mentions that contain only an identifier.
pub(crate) async fn link_names(session: &Session, room: &SdkRoom, kind: &MessageType) -> Names {
    let mut names = Names::new();
    for (user, label) in mentions::linked(kind) {
        if user.as_str().strip_prefix('@') == Some(label.trim_start_matches('@')) {
            let name = person(session, room, &user).await.name.to_string();
            names.insert(user, name);
        }
    }
    names
}

/// Create a timeline preview with resolved names.
pub(crate) async fn preview_of(
    session: &Session,
    room: &SdkRoom,
    content: &TimelineItemContent,
) -> Option<PreviewContent> {
    let names = match content.as_message() {
        Some(message) => link_names(session, room, message.msgtype()).await,
        None => Names::new(),
    };
    timeline::preview_content(content, &names)
}

/// Last queued message and whether a rejected send is blocking it. Prefer the queue over a cached SDK
/// preview when reopening the app.
async fn unsent(session: &Session, room: &SdkRoom, me: &UserId) -> Option<(Preview, bool)> {
    let echoes = queue::pending(room).await;
    let echo = echoes.iter().rev().find(|echo| queue::is_message(echo))?;
    let LocalEchoContent::Event { serialized_event, .. } = &echo.content else { return None };
    let content = match serialized_event.deserialize().ok()? {
        AnyMessageLikeEventContent::RoomMessage(message)
            if !matches!(message.msgtype, MessageType::VerificationRequest(_)) =>
        {
            let names = link_names(session, room, &message.msgtype).await;
            timeline::message_preview(&message.msgtype, &names)
        }
        AnyMessageLikeEventContent::UnstablePollStart(poll) => {
            crate::polls::preview(&poll.poll_start().question.text)
        }
        AnyMessageLikeEventContent::Sticker(_) => PreviewContent::Sticker,
        _ => return None,
    };
    let preview = Preview {
        event: None,
        receipt: None,
        mine: true,
        sender: Some(person(session, room, me).await),
        content,
        timestamp_ms: i64::from(queue::send_handle(echo).created_at.0),
        pending: true,
    };
    Some((preview, echoes.iter().any(queue::refused)))
}

/// Latest loaded message with its newest edit.
async fn last_message(room: &SdkRoom) -> Option<(OwnedUserId, MilliSecondsSinceUnixEpoch, EventId, Last)> {
    use AnySyncMessageLikeEvent as Like;
    let (cache, _handles) = queue::event_cache(room).await.ok()?;
    let mut edits = HashMap::new();
    for event in cache.events().await.ok()?.iter().rev() {
        let Ok(AnySyncTimelineEvent::MessageLike(like)) = event.raw().deserialize() else { continue };
        if timeline::verification_request(&like) {
            continue;
        }
        let last = match &like {
            Like::RoomMessage(SyncMessageLikeEvent::Original(message)) => {
                if let Some(Relation::Replacement(edit)) = &message.content.relates_to {
                    let key = (edit.event_id.clone(), message.sender.clone());
                    edits.entry(key).or_insert_with(|| edit.new_content.msgtype.clone());
                    continue;
                }
                let key = (message.event_id.clone(), message.sender.clone());
                Last::Message(edits.remove(&key).unwrap_or_else(|| message.content.msgtype.clone()))
            }
            Like::RoomMessage(SyncMessageLikeEvent::Redacted(_)) => Last::Other(PreviewContent::Deleted),
            Like::RoomEncrypted(SyncMessageLikeEvent::Original(_)) => {
                Last::Other(PreviewContent::Undecryptable)
            }
            Like::UnstablePollStart(SyncMessageLikeEvent::Original(poll)) => {
                Last::Other(crate::polls::preview(&poll.content.poll_start().question.text))
            }
            Like::UnstablePollStart(SyncMessageLikeEvent::Redacted(_)) => {
                Last::Other(PreviewContent::Deleted)
            }
            Like::Sticker(SyncMessageLikeEvent::Original(_)) => Last::Other(PreviewContent::Sticker),
            Like::CallInvite(_) | Like::RtcNotification(_) => {
                Last::Other(PreviewContent::Call(CallOutcome::Started))
            }
            _ => continue,
        };
        return Some((
            like.sender().to_owned(),
            like.origin_server_ts(),
            EventId::new(like.event_id().as_str()),
            last,
        ));
    }
    None
}

enum Last {
    Message(MessageType),
    Other(PreviewContent),
}

/// Compute a preview from loaded events when the SDK's cached value is unsuitable.
async fn loaded(session: &Session, room: &SdkRoom, me: &UserId) -> Option<Preview> {
    let (sender, timestamp, event, last) = last_message(room).await?;
    let content = match last {
        Last::Message(kind) => {
            let names = link_names(session, room, &kind).await;
            timeline::message_preview(&kind, &names)
        }
        Last::Other(content) => content,
    };
    Some(Preview {
        event: Some(event),
        receipt: None,
        mine: sender == me,
        sender: Some(person(session, room, &sender).await),
        content,
        timestamp_ms: i64::from(timestamp.0),
        pending: false,
    })
}

async fn preview(session: &Session, room: &SdkRoom) -> Option<Preview> {
    let me = session.client.user_id()?;
    if let Some((mine, stuck)) = unsent(session, room, me).await {
        // A rejected send remains queued until the user acts. Prefer newer incoming messages.
        let newer = if stuck { loaded(session, room, me).await } else { None };
        return Some(newer.filter(|newer| newer.timestamp_ms > mine.timestamp_ms).unwrap_or(mine));
    }
    let (sender, content, timestamp, local) = match RoomExt::latest_event(room).await {
        LatestEventValue::Remote { sender, content, timestamp, .. } => (sender, content, timestamp, false),
        LatestEventValue::Local { sender, content, timestamp, .. } => (sender, content, timestamp, true),
        LatestEventValue::RemoteInvite { .. } | LatestEventValue::None => {
            return loaded(session, room, me).await;
        }
    };
    // For joins and other state events, keep the previous message.
    let Some(content) = preview_of(session, room, &content).await else {
        return loaded(session, room, me).await;
    };
    // Pending messages use the local clock. Acknowledged messages use server time.
    if local
        && let Some(echoed) = loaded(session, room, me).await
        && echoed.mine
        && echoed.content == content
    {
        return Some(echoed);
    }
    // The UI adapter omits the event ID. Check the matching SDK snapshot before using it.
    let latest = (**room).latest_event();
    let event = if latest.timestamp() == Some(timestamp) && latest.is_local() == local {
        latest.event_id().map(|id| EventId::new(id.as_str()))
    } else {
        None
    };
    Some(Preview {
        event,
        receipt: None,
        mine: sender == me,
        sender: Some(person(session, room, &sender).await),
        content,
        timestamp_ms: i64::from(timestamp.0),
        pending: false,
    })
}

// Matrix read receipts are local store reads. Only look up our last outgoing DM,
// never infer a receipt from the other person's online state or the message's age.
async fn preview_receipt(
    session: &Session,
    room: &SdkRoom,
    partner: &PersonId,
    event: &EventId,
) -> Option<Delivery> {
    let user = UserId::parse(partner.as_str()).ok()?;
    let id = matrix_sdk::ruma::EventId::parse(event.as_str()).ok()?;
    for thread in [ReceiptThread::Unthreaded, ReceiptThread::Main] {
        if let Ok(Some((read, _))) = room.load_user_receipt(ReceiptType::Read, &thread, &user).await
            && read == id
        {
            return Some(Delivery::Read { by: 1 });
        }
    }
    session.delivered.contains(room.room_id(), &id).then_some(Delivery::Delivered)
}

async fn active_call(session: &Session, room: &SdkRoom) -> Option<(RoomCall, i64)> {
    if !room.has_active_room_call() {
        return None;
    }
    let calls::Occupants { expires_ms, users } = calls::occupants(room).await?;
    let mut participants = Vec::with_capacity(users.len());
    for user in users {
        let person = person(session, room, &user).await;
        participants.push(RoomCallMember { person, sharing: None });
    }
    Some((RoomCall { participants: participants.into() }, expires_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disambiguate_identical_names_with_the_full_address() {
        let user = matrix_sdk::ruma::user_id!("@bia:rio.example");
        assert_eq!(&*visible_name(user, Some("Bia"), false), "Bia");
        assert_eq!(&*visible_name(user, Some("Bia"), true), "Bia (@bia:rio.example)");
        assert_eq!(&*visible_name(user, Some(user.as_str()), true), user.as_str());
    }
}
