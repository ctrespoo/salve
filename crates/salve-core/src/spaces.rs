//! Communities are Spaces with child Spaces as categories and rooms as channels, ordered by
//! `m.space.child`.

use crate::{
    error::{self, Result},
    rooms,
    session::Session,
};
use futures_util::{StreamExt, stream};
use matrix_sdk::{
    Room as SdkRoom, RoomState,
    deserialized_responses::{RawSyncOrStrippedState, SyncOrStrippedState},
    ruma::{
        OwnedRoomId, OwnedServerName, RoomId as SdkRoomId, UInt,
        api::client::space::get_hierarchy,
        events::{SyncStateEvent, space::child::SpaceChildEventContent},
        room::{JoinRuleSummary, RoomType},
    },
};
use salve_api::{Category, Channel, ChannelAccess, ChannelKind, Community, Permissions, RoomId};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Match Element's voice room type (MSC3417) when creating and identifying rooms.
pub(crate) const CALL_ROOM_TYPE: &str = "org.matrix.msc3417.call";

/// Concurrent joins when accepting a community invitation.
const PARALLEL_JOINS: usize = 4;

/// Salve's `m.space.child` field for announcement channels.
pub(crate) const ANNOUNCEMENTS_HINT: &str = "chat.salve.announcements";

fn announces(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .is_ok_and(|event| event["content"][ANNOUNCEMENTS_HINT] == true)
}

pub(crate) fn is_call_type(kind: Option<&RoomType>) -> bool {
    kind.is_some_and(|kind| kind.as_str() == CALL_ROOM_TYPE)
}

#[derive(Clone)]
pub(crate) struct Child {
    pub(crate) id: OwnedRoomId,
    pub(crate) order: Option<String>,
    pub(crate) added_ms: u64,
    pub(crate) via: Vec<OwnedServerName>,
    pub(crate) announcements: bool,
}

fn sort(children: &mut [Child]) {
    // The specification puts entries without `order` last.
    children.sort_by(|a, b| {
        (a.order.is_none(), &a.order, a.added_ms, &a.id).cmp(&(
            b.order.is_none(),
            &b.order,
            b.added_ms,
            &b.id,
        ))
    });
}

/// Children from local state for a joined Space.
pub(crate) async fn local_children(room: &SdkRoom) -> Vec<Child> {
    let events = match room.get_state_events_static::<SpaceChildEventContent>().await {
        Ok(events) => events,
        Err(error) => {
            log::warn!(error:? = error; "Could not read child rooms");
            return Vec::new();
        }
    };
    let mut children: Vec<Child> = events
        .into_iter()
        .filter_map(|raw| match raw.deserialize() {
            Ok(SyncOrStrippedState::Sync(SyncStateEvent::Original(event))) => Some(Child {
                announcements: matches!(&raw, RawSyncOrStrippedState::Sync(raw) if announces(raw.json().get())),
                order: event.content.order.as_ref().map(|order| order.to_string()),
                added_ms: event.origin_server_ts.0.into(),
                via: event.content.via,
                id: event.state_key,
            }),
            _ => None,
        })
        // An empty `via` marks a removed child.
        .filter(|child| !child.via.is_empty())
        .collect();
    sort(&mut children);
    children
}

/// Room details from the provider's hierarchy, available even before joining.
struct Summary {
    name: Option<String>,
    space: bool,
    call: bool,
    join_rule: JoinRuleSummary,
    children: Vec<Child>,
}

/// Request a Space hierarchy and its visible descendants from the provider.
async fn fetch_hierarchy(session: &Session, space: &SdkRoomId) -> Result<Vec<(OwnedRoomId, Summary)>> {
    let mut found = Vec::new();
    let mut from = None;
    // Bound pagination in case the provider never finishes.
    for _ in 0..10 {
        let mut request = get_hierarchy::v1::Request::new(space.to_owned());
        request.limit = Some(UInt::from(100_u32));
        request.from = from;
        let response = session.client.send(request).await.map_err(error::http)?;
        for chunk in response.rooms {
            let mut children: Vec<Child> = chunk
                .children_state
                .iter()
                .filter_map(|raw| Some((raw.deserialize().ok()?, announces(raw.json().get()))))
                .map(|(event, announcements)| Child {
                    announcements,
                    order: event.content.order.as_ref().map(|order| order.to_string()),
                    added_ms: event.origin_server_ts.0.into(),
                    via: event.content.via,
                    id: event.state_key,
                })
                .filter(|child| !child.via.is_empty())
                .collect();
            sort(&mut children);
            let summary = chunk.summary;
            found.push((
                summary.room_id,
                Summary {
                    name: summary.name,
                    space: summary.room_type == Some(RoomType::Space),
                    call: is_call_type(summary.room_type.as_ref()),
                    join_rule: summary.join_rule,
                    children,
                },
            ));
        }
        from = response.next_batch;
        if from.is_none() {
            break;
        }
    }
    Ok(found)
}

#[derive(Default)]
pub(crate) struct SpaceTree {
    /// Cached hierarchies per community. Refresh when the Space changes.
    hierarchies: HashMap<OwnedRoomId, HashMap<OwnedRoomId, Summary>>,
    /// Channel to parent community.
    channels: HashMap<OwnedRoomId, OwnedRoomId>,
    /// Channels added to or removed from the tree in the last update.
    moved: HashSet<OwnedRoomId>,
    /// Categories this session has already tried to join.
    tried: HashSet<OwnedRoomId>,
}

impl SpaceTree {
    pub(crate) fn is_channel(&self, room: &SdkRoomId) -> bool {
        self.channels.contains_key(room)
    }

    /// Channel name from the hierarchy until room state arrives.
    pub(crate) fn name_of(&self, room: &SdkRoomId) -> Option<&str> {
        let hierarchy = self.hierarchies.get(self.channels.get(room)?)?;
        hierarchy.get(room)?.name.as_deref()
    }

    pub(crate) fn is_stale(&self, room: &SdkRoomId) -> bool {
        self.moved.contains(room)
    }

    pub(crate) async fn refresh(
        &mut self,
        session: &Session,
        all: bool,
        dirty: &HashSet<OwnedRoomId>,
    ) -> Arc<[Arc<Community>]> {
        let spaces: Vec<SdkRoom> = session
            .client
            .rooms()
            .into_iter()
            .filter(|room| matches!(room.state(), RoomState::Joined | RoomState::Invited))
            // The first sync after joining may not yet identify this as a Space.
            .filter(|room| room.is_space() || session.joining.borrow().contains_key(room.room_id()))
            .collect();
        let mut children = HashMap::new();
        for space in spaces.iter().filter(|space| space.state() == RoomState::Joined) {
            children.insert(space.room_id().to_owned(), local_children(space).await);
        }
        let nested: HashSet<&OwnedRoomId> = children.values().flatten().map(|c| &c.id).collect();

        let mut channels = HashMap::new();
        let mut communities = Vec::new();
        let mut roots: Vec<&SdkRoom> =
            spaces.iter().filter(|space| !nested.contains(&space.room_id().to_owned())).collect();
        roots.sort_by_key(|space| space.room_id());
        for root in roots {
            let id = root.room_id().to_owned();
            // The invitation remains visible until the join completes.
            let joined = root.state() == RoomState::Joined && !session.joining.borrow().contains_key(&id);
            let own = children.get(&id).map_or(&[][..], Vec::as_slice);
            if joined && self.needs_hierarchy(&id, own, &children, all, dirty) {
                match fetch_hierarchy(session, &id).await {
                    Ok(rooms) => {
                        self.hierarchies.insert(id.clone(), rooms.into_iter().collect());
                    }
                    Err(failure) => log::warn!(error:? = failure; "Space hierarchy unavailable"),
                }
            }
            let categories = self.categories(session, &id, own, &children, &mut channels).await;
            communities.push(Arc::new(community(session, root, categories).await));
        }
        communities.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));

        self.moved = channels
            .keys()
            .filter(|id| !self.channels.contains_key(*id))
            .chain(self.channels.keys().filter(|id| !channels.contains_key(*id)))
            .cloned()
            .collect();
        self.channels = channels;
        communities.into()
    }

    fn needs_hierarchy(
        &self,
        root: &OwnedRoomId,
        own: &[Child],
        children: &HashMap<OwnedRoomId, Vec<Child>>,
        all: bool,
        dirty: &HashSet<OwnedRoomId>,
    ) -> bool {
        let Some(known) = self.hierarchies.get(root) else { return true };
        let nested = own.iter().filter_map(|child| children.get(&child.id)).flatten();
        all || dirty.contains(root)
            || own.iter().any(|child| dirty.contains(&child.id) && children.contains_key(&child.id))
            || own.iter().chain(nested).any(|child| !known.contains_key(&child.id))
    }

    async fn categories(
        &mut self,
        session: &Session,
        root: &OwnedRoomId,
        own: &[Child],
        children: &HashMap<OwnedRoomId, Vec<Child>>,
        channels: &mut HashMap<OwnedRoomId, OwnedRoomId>,
    ) -> Vec<Category> {
        let mut loose = Vec::new();
        let mut categories = Vec::new();
        for child in own {
            let local = session.client.get_room(&child.id);
            let summary = self.hierarchies.get(root).and_then(|rooms| rooms.get(&child.id));
            let is_category = local.as_ref().is_some_and(|room| room.is_space())
                || summary.is_some_and(|summary| summary.space);
            if !is_category {
                channels.insert(child.id.clone(), root.clone());
                if let Some(channel) = self.channel(session, root, child).await {
                    loose.push(channel);
                }
                continue;
            }
            let joined = local.as_ref().is_some_and(|room| room.state() == RoomState::Joined);
            // Join organizational categories to discover their contents.
            if !joined
                && summary.is_some_and(|summary| joinable(session, &summary.join_rule))
                && self.tried.insert(child.id.clone())
                && let Err(error) =
                    session.client.join_room_by_id_or_alias((&*child.id).into(), &child.via).await
            {
                log::warn!(error:? = error; "Could not open category");
            }
            let name = match (&local, summary) {
                (Some(room), _) if joined => rooms::room_name(room).await,
                (_, Some(summary)) => summary.name.clone().unwrap_or_default().into(),
                _ => continue,
            };
            let nested = match children.get(&child.id) {
                Some(nested) => nested.clone(),
                None => summary.map(|summary| summary.children.clone()).unwrap_or_default(),
            };
            let mut inside = Vec::new();
            for channel in nested {
                channels.insert(channel.id.clone(), root.clone());
                inside.extend(self.channel(session, root, &channel).await);
            }
            categories.push(Category {
                id: Some(RoomId::new(child.id.as_str())),
                name,
                channels: inside.into(),
            });
        }
        if !loose.is_empty() {
            categories.insert(0, Category { id: None, name: "".into(), channels: loose.into() });
        }
        categories
    }

    /// `None` when this account cannot see the room name.
    async fn channel(&self, session: &Session, root: &OwnedRoomId, child: &Child) -> Option<Channel> {
        let id = &child.id;
        let local = session.client.get_room(id);
        let summary = self.hierarchies.get(root).and_then(|rooms| rooms.get(id));
        let joined = local.as_ref().is_some_and(|room| room.state() == RoomState::Joined);
        let invited = local.as_ref().is_some_and(|room| room.state() == RoomState::Invited);
        // Use the hierarchy's name and type for a newly joined channel until it syncs.
        let synced = joined && local.as_ref().is_some_and(|room| room.create_content().is_some());
        let (name, kind, restricted, open) = match (&local, summary) {
            (Some(room), _) if synced || (joined && summary.is_none()) => {
                let levels = rooms::power_levels(room).await;
                let kind = if is_call_type(room.room_type().as_ref()) {
                    ChannelKind::Voice
                } else if levels.events_default > levels.users_default {
                    ChannelKind::Announcements
                } else {
                    ChannelKind::Text
                };
                let restricted = matches!(
                    room.join_rule(),
                    Some(
                        matrix_sdk::ruma::events::room::join_rules::JoinRule::Invite
                            | matrix_sdk::ruma::events::room::join_rules::JoinRule::Knock
                    )
                );
                (rooms::room_name(room).await, kind, restricted, false)
            }
            (_, Some(summary)) => {
                let kind = if summary.call {
                    ChannelKind::Voice
                } else if child.announcements {
                    ChannelKind::Announcements
                } else {
                    ChannelKind::Text
                };
                let restricted =
                    matches!(summary.join_rule, JoinRuleSummary::Invite | JoinRuleSummary::Knock);
                let name = summary.name.clone().unwrap_or_default().into();
                (name, kind, restricted, joinable(session, &summary.join_rule))
            }
            (Some(room), None) if invited => (rooms::room_name(room).await, ChannelKind::Text, true, true),
            _ => return None,
        };
        let access = if joined {
            ChannelAccess::Joined
        } else if open || invited {
            ChannelAccess::CanJoin
        } else if local.as_ref().is_some_and(|r| r.state() == RoomState::Knocked) {
            ChannelAccess::Requested
        } else if summary.is_some_and(|s| {
            matches!(s.join_rule, JoinRuleSummary::Knock | JoinRuleSummary::KnockRestricted(_))
        }) {
            ChannelAccess::CanRequest
        } else {
            ChannelAccess::NeedsInvite
        };
        Some(Channel { id: RoomId::new(id.as_str()), name, kind, access, restricted })
    }
}

/// Whether this account can join without an invitation.
fn joinable(session: &Session, rule: &JoinRuleSummary) -> bool {
    match rule {
        JoinRuleSummary::Public => true,
        JoinRuleSummary::Restricted(restricted) | JoinRuleSummary::KnockRestricted(restricted) => restricted
            .allowed_room_ids
            .iter()
            .any(|id| session.client.get_room(id).is_some_and(|room| room.state() == RoomState::Joined)),
        _ => false,
    }
}

async fn community(session: &Session, room: &SdkRoom, categories: Vec<Category>) -> Community {
    let levels = rooms::power_levels(room).await;
    let joining = session.joining.borrow().get(room.room_id()).cloned();
    let permissions = match session.client.user_id() {
        Some(me) if joining.is_none() && room.state() == RoomState::Joined => {
            rooms::permissions(&levels, me, true)
        }
        _ => Permissions::default(),
    };
    Community {
        id: RoomId::new(room.room_id().as_str()),
        name: rooms::room_name(room).await,
        topic: room.topic().map(Into::into),
        avatar: session.avatar_id(room.avatar_url().as_deref()),
        membership: match joining {
            Some(invite) => invite,
            None => rooms::membership(session, room).await,
        },
        access: rooms::access(room),
        member_count: u32::try_from(room.joined_members_count()).unwrap_or(u32::MAX),
        permissions,
        categories: categories.into(),
    }
}

/// Categories and channels at any depth, as seen in local Space state.
pub(crate) async fn descendants(session: &Session, space: &SdkRoom) -> Vec<SdkRoom> {
    let mut seen = HashSet::new();
    let mut queue = vec![space.clone()];
    let mut found = Vec::new();
    while let Some(parent) = queue.pop() {
        for child in local_children(&parent).await {
            if !seen.insert(child.id.clone()) {
                continue;
            }
            if let Some(room) = session.client.get_room(&child.id) {
                if room.is_space() {
                    queue.push(room.clone());
                }
                found.push(room);
            }
        }
    }
    found
}

/// Join the categories and open channels of a newly accepted community.
pub(crate) async fn join_open_rooms(session: &Session, space: &SdkRoomId) -> Result<()> {
    let rooms = fetch_hierarchy(session, space).await?;
    let via: HashMap<OwnedRoomId, Vec<OwnedServerName>> = rooms
        .iter()
        .flat_map(|(_, summary)| &summary.children)
        .map(|child| (child.id.clone(), child.via.clone()))
        .collect();
    // Independent joins can run concurrently to reduce delays on slow providers.
    let missing = rooms.iter().filter(|(id, summary)| {
        let joined = session.client.get_room(id).is_some_and(|room| room.state() == RoomState::Joined);
        id != space && !joined && joinable(session, &summary.join_rule)
    });
    let via = &via;
    stream::iter(missing)
        .for_each_concurrent(PARALLEL_JOINS, async |(id, _)| {
            let servers = via.get(id).map_or(&[][..], Vec::as_slice);
            match session.client.join_room_by_id_or_alias((&**id).into(), servers).await {
                Ok(_) => session.await_sync(id).await,
                Err(error) => log::warn!(error:? = error; "Could not open channel"),
            }
        })
        .await;
    Ok(())
}
