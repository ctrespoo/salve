//! Create, join, leave, configure and moderate rooms and communities.

use crate::{
    actor::Ctx,
    error::{self, Result},
    media, presence, rooms,
    session::Session,
    spaces::{self, CALL_ROOM_TYPE},
};
use futures_util::{FutureExt, future, select};
use matrix_sdk::{
    Room as SdkRoom, RoomMemberships, RoomState,
    notification_settings::RoomNotificationMode,
    ruma::{
        EventId as SdkEventId, Int, MatrixToUri, MatrixUri, MilliSecondsSinceUnixEpoch, OwnedEventId,
        OwnedRoomId, OwnedServerName, OwnedUserId, RoomAliasId, RoomId as SdkRoomId, RoomOrAliasId,
        RoomVersionId, UserId as SdkUserId,
        api::client::room::{
            Visibility,
            create_room::{self, v3::CreationContent, v3::RoomPreset},
        },
        events::{
            EmptyStateKey, InitialStateEvent,
            room::{
                avatar::RoomAvatarEventContent,
                encryption::RoomEncryptionEventContent,
                history_visibility::{HistoryVisibility, RoomHistoryVisibilityEventContent},
                join_rules::{AllowRule, JoinRule, RoomJoinRulesEventContent},
                member::MembershipState,
                power_levels::UserPowerLevel,
            },
            space::{child::SpaceChildEventContent, parent::SpaceParentEventContent},
        },
        matrix_uri::MatrixId,
        room::RoomType,
        serde::Raw,
    },
};
use salve_api::DefaultChannels;
use salve_api::{
    Access, ChannelKind, Event, EventId, Failure, FailureKind, HistoryAccess, Member, MemberState,
    Membership, NotifyMode, Outcome, Role, RoomId, RoomNickname, Upload, UserId,
};
use serde_json::json;
use std::{rc::Rc, sync::Arc, time::Duration};
use tokio::sync::broadcast::error::RecvError;

const ADMIN: i64 = 100;
const MODERATOR: i64 = 50;
/// Out of reach of admins where creators are privileged.
const CREATORS_ONLY: i64 = 150;

pub(crate) fn parse_room(id: &RoomId) -> Result<OwnedRoomId> {
    SdkRoomId::parse(id.as_str()).map_err(error::not_found)
}

pub(crate) fn parse_event(id: &EventId) -> Result<OwnedEventId> {
    SdkEventId::parse(id.as_str()).map_err(error::not_found)
}

pub(crate) fn parse_user(id: &UserId) -> Result<OwnedUserId> {
    SdkUserId::parse(id.as_str()).map_err(error::not_found)
}

pub(crate) fn state<C>(content: C) -> Raw<matrix_sdk::ruma::events::AnyInitialStateEvent>
where
    C: matrix_sdk::ruma::events::StaticStateEventContent<StateKey = EmptyStateKey> + serde::Serialize,
{
    InitialStateEvent::new(EmptyStateKey, content).to_raw_any()
}

/// Allow all members to join calls. Keep the remaining default permissions.
pub(crate) fn power_levels<T>(
    users: &[(OwnedUserId, i64)],
    announcements: bool,
    privileged_creator: bool,
) -> Result<Raw<T>> {
    let users: serde_json::Map<String, serde_json::Value> =
        users.iter().map(|(user, level)| (user.to_string(), json!(level))).collect();
    let mut content = json!({
        // The server replaces its whole default map with this one. Repeat the defaults that are stricter
        // than `state_default`.
        "events": {
            "m.room.power_levels": ADMIN,
            "m.room.history_visibility": ADMIN,
            // An upgrade makes its author the creator of the replacement room.
            "m.room.tombstone": if privileged_creator { CREATORS_ONLY } else { ADMIN },
            "m.room.server_acl": ADMIN,
            "m.room.encryption": ADMIN,
            "org.matrix.msc3401.call.member": 0,
            "org.matrix.msc4143.rtc.member": 0,
            "m.reaction": 0,
        },
    });
    if !users.is_empty() {
        content["users"] = users.into();
    }
    if announcements {
        content["events_default"] = json!(MODERATOR);
    }
    let raw = serde_json::value::to_raw_value(&content).map_err(error::unexpected)?;
    Ok(Raw::from_json(raw))
}

impl Session {
    pub(crate) fn room(&self, id: &RoomId) -> Result<SdkRoom> {
        let id = parse_room(id)?;
        self.client.get_room(&id).ok_or_else(|| error::not_found(id))
    }

    fn server_name(&self) -> Result<OwnedServerName> {
        Ok(self.own_user()?.server_name().to_owned())
    }

    /// Ask for the server's default room version and return whether it privileges creators. Power levels
    /// built for one version can be rejected or too weak in another, and the cached default can be stale.
    pub(crate) async fn pin_room_version(&self, request: &mut create_room::v3::Request) -> Result<bool> {
        let versions = self.client.homeserver_capabilities().room_versions().await.map_err(error::sdk)?;
        let version = versions.default;
        let privileged_creator =
            version.rules().is_some_and(|rules| rules.authorization.explicitly_privilege_room_creators);
        // A server that omits the capability reads as version 1. Leave the choice to it.
        request.room_version = (version != RoomVersionId::V1).then_some(version);
        Ok(privileged_creator)
    }

    async fn create(&self, request: create_room::v3::Request) -> Result<OwnedRoomId> {
        let room = self.client.create_room(request).await.map_err(error::sdk)?;
        // Child rooms need creator information that is unavailable until state syncs.
        self.await_sync(room.room_id()).await;
        let _ = self.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
        Ok(room.room_id().to_owned())
    }

    /// Withhold new rooms from the list until their creation requests establish their type.
    pub(crate) fn creating(&self) -> Creating<'_> {
        self.creating.set(self.creating.get() + 1);
        Creating(self)
    }

    /// Wait for sync to deliver the room.
    pub(crate) async fn await_sync(&self, room: &SdkRoomId) {
        let echo = self.client.await_room_remote_echo(room);
        if matrix_sdk::timeout::timeout(echo, Duration::from_secs(10)).await.is_err() {
            log::debug!("Room {room} has not synced yet");
        }
    }

    pub(crate) async fn avatar_state(
        &self,
        avatar: &Upload,
    ) -> Result<Raw<matrix_sdk::ruma::events::AnyInitialStateEvent>> {
        let mut content = RoomAvatarEventContent::new();
        content.url = Some(media::upload(&self.client, avatar).await?);
        Ok(state(content))
    }

    /// Append `child` to the list of rooms under `parent`.
    async fn add_child(
        &self,
        parent: &SdkRoom,
        child: &SdkRoomId,
        announcements: bool,
        order: u64,
    ) -> Result<()> {
        let mut content = SpaceChildEventContent::new(vec![self.server_name()?]);
        // Format creation timestamps at a fixed width for lexical sorting.
        let order = format!("{order:016}");
        content.order = Some(order.try_into().map_err(error::unexpected)?);
        let mut content = serde_json::to_value(&content).map_err(error::unexpected)?;
        // People outside the channel cannot read its permissions. Include a hint in the hierarchy.
        if announcements {
            content[spaces::ANNOUNCEMENTS_HINT] = true.into();
        }
        parent.send_state_event_raw("m.space.child", child.as_str(), content).await.map_err(error::sdk)?;
        let _ = self.rooms_dirty.unbounded_send(Some(parent.room_id().to_owned()));
        Ok(())
    }

    fn parent_state(
        &self,
        parent: &SdkRoomId,
    ) -> Result<Raw<matrix_sdk::ruma::events::AnyInitialStateEvent>> {
        let mut content = SpaceParentEventContent::new(vec![self.server_name()?]);
        content.canonical = true;
        Ok(InitialStateEvent::new(parent.to_owned(), content).to_raw_any())
    }

    pub(crate) async fn create_community(
        &self,
        name: &str,
        avatar: Option<Upload>,
        defaults: Option<&DefaultChannels>,
    ) -> Result<Outcome> {
        let mut creation = CreationContent::new();
        creation.room_type = Some(RoomType::Space);
        let mut request = create_room::v3::Request::new();
        request.creation_content = Some(Raw::new(&creation).map_err(error::unexpected)?);
        request.name = Some(name.to_owned());
        request.preset = Some(RoomPreset::PrivateChat);
        request.visibility = Visibility::Private;
        if let Some(avatar) = avatar {
            request.initial_state.push(self.avatar_state(&avatar).await?);
        }
        let _creating = self.creating();
        let community = self.create(request).await?;
        let id = RoomId::new(community.as_str());
        let mut missing = Vec::new();
        if let Some(names) = defaults {
            let channels = [
                (&names.general, ChannelKind::Text),
                (&names.announcements, ChannelKind::Announcements),
                (&names.voice, ChannelKind::Voice),
            ];
            // Create channels concurrently on slow providers and preserve their display order through
            // `order`.
            let first = now_order();
            let created = future::join_all(channels.iter().zip(first..).map(|(&(name, kind), order)| {
                let id = &id;
                async move { self.new_channel(id, None, name, kind, Access::Community, order).await }
            }))
            .await;
            for ((name, _), result) in channels.into_iter().zip(created) {
                if let Err(failure) = result {
                    log::warn!(error:? = failure; "Could not create a default channel");
                    missing.push(name.clone());
                }
            }
        }
        Ok(Outcome::Community { id, missing: missing.into() })
    }

    pub(crate) async fn create_category(&self, community: &RoomId, name: &str) -> Result<Outcome> {
        let community = self.editable_space(community).await?;
        let mut creation = CreationContent::new();
        creation.room_type = Some(RoomType::Space);
        let _creating = self.creating();
        let mut request = create_room::v3::Request::new();
        request.creation_content = Some(Raw::new(&creation).map_err(error::unexpected)?);
        request.name = Some(name.to_owned());
        request.preset = Some(RoomPreset::PrivateChat);
        request.initial_state =
            vec![self.parent_state(community.room_id())?, state(restricted_to(community.room_id()))];
        let privileged_creator = self.pin_room_version(&mut request).await?;
        request.power_level_content_override =
            Some(self.staff_power_levels(&community, false, privileged_creator).await?);
        let id = self.create(request).await?;
        if let Err(failure) = self.add_child(&community, &id, false, now_order()).await {
            if let Some(category) = self.client.get_room(&id)
                && let Err(error) = category.leave().await
            {
                log::warn!(error:? = error; "Could not leave an unlinked category");
            }
            return Err(failure);
        }
        Ok(Outcome::Room(RoomId::new(id.as_str())))
    }

    /// Copy community roles into new rooms. Each room retains its own roles afterwards.
    async fn staff_power_levels<T>(
        &self,
        community: &SdkRoom,
        announcements: bool,
        privileged_creator: bool,
    ) -> Result<Raw<T>> {
        self.await_sync(community.room_id()).await;
        let creators = community
            .creators()
            .ok_or_else(|| Failure::new(FailureKind::Unexpected, "The community has not synced yet"))?;
        let levels = rooms::power_levels(community).await;
        let users =
            levels.users.iter().map(|(user, level)| (user.clone(), i64::from(*level))).collect::<Vec<_>>();
        // Creators with full power are missing from the community's explicit list.
        let full_power =
            creators.into_iter().filter(|user| levels.for_user(user) == UserPowerLevel::Infinite);
        let users = new_room_users(users, full_power, self.own_user()?, privileged_creator);
        power_levels(&users, announcements, privileged_creator)
    }

    pub(crate) async fn create_channel(
        &self,
        community: &RoomId,
        category: Option<&RoomId>,
        name: &str,
        kind: ChannelKind,
        access: Access,
    ) -> Result<Outcome> {
        let root = self.editable_space(community).await?;
        self.category_in(&root, category).await?;
        let _creating = self.creating();
        let id = self.new_channel(community, category, name, kind, access, now_order()).await?;
        Ok(Outcome::Room(RoomId::new(id.as_str())))
    }

    async fn new_channel(
        &self,
        community: &RoomId,
        category: Option<&RoomId>,
        name: &str,
        kind: ChannelKind,
        access: Access,
        order: u64,
    ) -> Result<OwnedRoomId> {
        let community = self.room(community)?;
        let parent = match category {
            Some(category) => self.room(category)?,
            None => community.clone(),
        };
        let mut request = create_room::v3::Request::new();
        request.name = Some(name.to_owned());
        request.preset = Some(RoomPreset::PrivateChat);
        if kind == ChannelKind::Voice {
            let mut creation = CreationContent::new();
            creation.room_type = Some(RoomType::from(CALL_ROOM_TYPE));
            request.creation_content = Some(Raw::new(&creation).map_err(error::unexpected)?);
        }
        let rule = match access {
            Access::Community => restricted_to(community.room_id()),
            Access::InviteOnly => RoomJoinRulesEventContent::new(JoinRule::Invite),
            Access::Request => RoomJoinRulesEventContent::new(JoinRule::Knock),
            Access::Public => RoomJoinRulesEventContent::new(JoinRule::Public),
        };
        request.initial_state = vec![
            self.parent_state(parent.room_id())?,
            state(rule),
            state(RoomHistoryVisibilityEventContent::new(HistoryVisibility::Shared)),
        ];
        // Encrypt private channels. Keep public channel history readable for newcomers.
        if matches!(access, Access::InviteOnly | Access::Request) {
            request.initial_state.push(state(RoomEncryptionEventContent::with_recommended_defaults()));
        }
        let privileged_creator = self.pin_room_version(&mut request).await?;
        let announcements = kind == ChannelKind::Announcements;
        request.power_level_content_override =
            Some(self.staff_power_levels(&community, announcements, privileged_creator).await?);
        let room = self.client.create_room(request).await.map_err(error::sdk)?;
        let id = room.room_id().to_owned();
        if let Err(failure) = self.add_child(&parent, &id, announcements, order).await {
            // A channel unattached to its community would appear as an unexpected standalone chat.
            if let Err(error) = room.leave().await {
                log::warn!(error:? = error; "Could not leave orphaned channel");
            }
            return Err(failure);
        }
        self.unlisted.borrow_mut().insert(id.clone());
        // Wait for room state before opening the channel.
        self.await_sync(&id).await;
        let _ = self.rooms_dirty.unbounded_send(Some(id.clone()));
        Ok(id)
    }

    pub(crate) async fn join(&self, id: &RoomId) -> Result<Outcome> {
        let id = parse_room(id)?;
        let via = self.via(&id).await;
        self.join_with(id.as_str(), &via).await
    }

    /// Servers through which the room can be reached.
    pub(crate) async fn via(&self, id: &SdkRoomId) -> Vec<OwnedServerName> {
        for space in self.client.rooms() {
            if space.is_space() && space.state() == RoomState::Joined {
                let children = spaces::local_children(&space).await;
                if let Some(child) = children.into_iter().find(|child| child.id == id) {
                    return child.via;
                }
            }
        }
        // Room IDs up to version 11 include a server name.
        let own = self.client.user_id().map(|user| user.server_name().to_owned());
        id.server_name().map(ToOwned::to_owned).into_iter().chain(own).collect()
    }

    async fn join_with(&self, address: &str, via: &[OwnedServerName]) -> Result<Outcome> {
        let address = RoomOrAliasId::parse(address).map_err(error::not_found)?;
        let invited = <&SdkRoomId>::try_from(&*address)
            .ok()
            .and_then(|id| self.client.get_room(id))
            .filter(|room| room.state() == RoomState::Invited);
        let direct = match &invited {
            Some(room) => room.is_direct().await.unwrap_or_default(),
            None => false,
        };
        // Show the invitation until the community has something to display.
        let joining = match &invited {
            Some(room) if room.is_space() => {
                Some(self.joining(room.room_id(), rooms::membership(self, room).await))
            }
            _ => None,
        };
        // Record the direct chat partner before joining to prevent a brief appearance as a group.
        if direct
            && let Some(room) = &invited
            && let Some(inviter) = room.invite_details().await.ok().and_then(|invite| invite.inviter)
        {
            let user = inviter.user_id().to_owned();
            self.direct_hints.borrow_mut().insert(room.room_id().to_owned(), user);
        }
        // Clear stale invitation state before joining on IndexedDB. Otherwise the invitation can overshadow
        // joined room state, hiding other members and leaving the room displayed as invited.
        #[cfg(target_family = "wasm")]
        if let Some(room) = &invited
            && let Err(error) = self.client.state_store().remove_room(room.room_id()).await
        {
            log::warn!(error:? = error; "Could not clear the saved invitation");
        }
        let joined = self.client.join_room_by_id_or_alias(&address, via).await;
        // If joining fails, restore the invitation so it survives a page reload.
        #[cfg(target_family = "wasm")]
        if let Some(room) = &invited
            && joined.is_err()
        {
            let mut changes = matrix_sdk::StateChanges::default();
            changes.add_room(room.clone_info());
            if let Err(error) = self.client.state_store().save_changes(&changes).await {
                log::warn!(error:? = error; "Could not restore the invitation");
            }
        }
        let room = joined.map_err(error::sdk)?;
        if direct && let Err(error) = room.set_is_direct(true).await {
            log::warn!(error:? = error; "Could not mark chat as direct");
        }
        // Wait until the room type is known.
        self.await_sync(room.room_id()).await;
        if joining.is_some() || room.is_space() {
            // The community is joined. Failed channels can still be opened individually later.
            if let Err(failure) = spaces::join_open_rooms(self, room.room_id()).await {
                log::warn!(error:? = failure; "Could not open all community channels");
            }
        }
        drop(joining);
        let id = RoomId::new(room.room_id().as_str());
        self.await_listed(&id).await;
        Ok(Outcome::Room(id))
    }

    /// Keep the invitation visible and child channels out of the chat list while joining a community.
    fn joining<'a>(&'a self, space: &'a SdkRoomId, invite: Membership) -> Joining<'a> {
        self.joining.borrow_mut().insert(space.to_owned(), invite);
        Joining { space, _creating: self.creating() }
    }

    /// Finish joining only after the UI receives the change from invited to joined.
    async fn await_listed(&self, id: &RoomId) {
        let mut listed = self.listed.subscribe();
        let _ = self.rooms_dirty.unbounded_send(None);
        let published = listed.wait_for(|listed| listed.contains(id));
        if matrix_sdk::timeout::timeout(published, Duration::from_secs(10)).await.is_err() {
            log::warn!("Joined room has not appeared in the room lists");
        }
    }

    pub(crate) async fn join_address(&self, address: &str) -> Result<Outcome> {
        let address = address.trim();
        if address.starts_with('#') {
            let alias = RoomAliasId::parse(address).map_err(error::not_found)?;
            return self.join_with(alias.as_str(), &[]).await;
        }
        if address.starts_with('!') {
            let id = SdkRoomId::parse(address).map_err(error::not_found)?;
            let via = self.via(&id).await;
            return self.join_with(id.as_str(), &via).await;
        }
        let (id, via) = MatrixToUri::parse(address)
            .map(|uri| (uri.id().clone(), uri.via().to_vec()))
            .or_else(|_| MatrixUri::parse(address).map(|uri| (uri.id().clone(), uri.via().to_vec())))
            .map_err(error::not_found)?;
        match id {
            MatrixId::Room(id) => self.join_with(id.as_str(), &via).await,
            MatrixId::RoomAlias(alias) => self.join_with(alias.as_str(), &via).await,
            MatrixId::Event(room, _) => self.join_with(room.as_str(), &via).await,
            _ => Err(error::not_found("Expected a room address")),
        }
    }

    pub(crate) async fn leave(&self, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        let mut leaving = if room.is_space() { spaces::descendants(self, &room).await } else { Vec::new() };
        leaving.retain(|room| matches!(room.state(), RoomState::Joined | RoomState::Invited));
        for child in leaving {
            if let Err(error) = child.leave().await {
                log::warn!(error:? = error; "Could not leave a child room");
            }
        }
        room.leave().await.map_err(error::sdk)?;
        self.timelines.remove(room.room_id());
        if let Err(error) = room.forget().await {
            log::debug!("Could not forget room: {error}");
        }
        let _ = self.rooms_dirty.unbounded_send(None);
        Ok(Outcome::Done)
    }

    pub(crate) async fn invite_link(&self, id: &RoomId) -> Result<Outcome> {
        let link = self.room(id)?.matrix_to_permalink().await.map_err(error::sdk)?;
        Ok(Outcome::Link(link.to_string().into()))
    }

    /// Users with admin rights in a trusted direct chat should still get
    /// a separate room when starting a group. Check here as well as in the UI.
    pub(crate) fn group_room(&self, id: &RoomId) -> Result<SdkRoom> {
        let room = self.room(id)?;
        if rooms::direct_room(self, &room) || crate::notes::owned(&room) {
            return Err(Failure::new(
                FailureKind::PermissionDenied,
                "Create a separate group for more people",
            ));
        }
        Ok(room)
    }

    pub(crate) async fn invite(&self, id: &RoomId, users: &[UserId]) -> Result<Outcome> {
        let room = self.group_room(id)?;
        for user in users {
            room.invite_user_by_id(&parse_user(user)?).await.map_err(error::sdk)?;
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn update_room(
        &self,
        id: &RoomId,
        name: Option<Arc<str>>,
        topic: Option<Arc<str>>,
        access: Option<Access>,
    ) -> Result<Outcome> {
        let room = self.group_room(id)?;
        // Avoid emitting redundant notices when a form submits an unchanged name or topic.
        if let Some(name) = name
            && room.name().as_deref() != Some(&*name)
        {
            room.set_name(name.to_string()).await.map_err(error::sdk)?;
        }
        if let Some(topic) = topic
            && room.topic().unwrap_or_default() != *topic
        {
            room.set_room_topic(&topic).await.map_err(error::sdk)?;
        }
        if let Some(access) = access {
            let content = match access {
                Access::Community => restricted_to(&self.community_of(&room).await?),
                Access::InviteOnly => RoomJoinRulesEventContent::new(JoinRule::Invite),
                Access::Request => RoomJoinRulesEventContent::new(JoinRule::Knock),
                Access::Public => RoomJoinRulesEventContent::new(JoinRule::Public),
            };
            // Encrypt a channel before restricting access, as on creation.
            if matches!(access, Access::InviteOnly | Access::Request)
                && !room.latest_encryption_state().await.map_err(error::sdk)?.is_encrypted()
            {
                room.enable_encryption().await.map_err(error::sdk)?;
            }
            room.send_state_event(content).await.map_err(error::sdk)?;
        }
        Ok(Outcome::Done)
    }

    /// Walk up through parents to find the channel's top-level community.
    async fn community_of(&self, room: &SdkRoom) -> Result<OwnedRoomId> {
        let mut current = room.room_id().to_owned();
        // Categories have one level. Bound the walk to handle cycles.
        for _ in 0..8 {
            let mut parent = None;
            for space in self.client.rooms() {
                if space.is_space()
                    && space.state() == RoomState::Joined
                    && spaces::local_children(&space).await.iter().any(|c| c.id == current)
                {
                    parent = Some(space.room_id().to_owned());
                    break;
                }
            }
            match parent {
                Some(parent) => current = parent,
                None => break,
            }
        }
        if current == room.room_id() {
            return Err(Failure::new(FailureKind::NotFound, "This room does not belong to a community"));
        }
        Ok(current)
    }

    pub(crate) async fn set_room_avatar(&self, id: &RoomId, image: Option<Upload>) -> Result<Outcome> {
        let room = self.group_room(id)?;
        match image {
            Some(image) => {
                let url = media::upload(&self.client, &image).await?;
                room.set_avatar_url(&url, None).await.map_err(error::sdk)?;
            }
            None => {
                room.remove_avatar().await.map_err(error::sdk)?;
            }
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn enable_encryption(&self, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        if !room.latest_encryption_state().await.map_err(error::sdk)?.is_encrypted() {
            room.enable_encryption().await.map_err(error::sdk)?;
        }
        let _ = self.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_history_access(&self, id: &RoomId, history: HistoryAccess) -> Result<Outcome> {
        let visibility = match history {
            HistoryAccess::Everything => HistoryVisibility::Shared,
            HistoryAccess::SinceInvited => HistoryVisibility::Invited,
            HistoryAccess::SinceJoined => HistoryVisibility::Joined,
            HistoryAccess::Anyone => HistoryVisibility::WorldReadable,
        };
        let content = RoomHistoryVisibilityEventContent::new(visibility);
        self.group_room(id)?.send_state_event(content).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_nickname(&self, id: &RoomId, name: &RoomNickname) -> Result<Outcome> {
        let room = self.group_room(id)?;
        if room.state() != RoomState::Joined || room.is_space() {
            return Err(Failure::new(FailureKind::PermissionDenied, "Choose a joined group or channel"));
        }
        // The SDK copies our own membership event, retaining the avatar and other fields.
        room.set_own_member_display_name(Some(name.as_str().to_owned())).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_notifications(&self, id: &RoomId, mode: NotifyMode) -> Result<Outcome> {
        let id = parse_room(id)?;
        let mode = match mode {
            NotifyMode::All => RoomNotificationMode::AllMessages,
            NotifyMode::MentionsOnly => RoomNotificationMode::MentionsAndKeywordsOnly,
            NotifyMode::Muted => RoomNotificationMode::Mute,
        };
        let settings = self.client.notification_settings().await;
        settings.set_room_notification_mode(&id, mode).await.map_err(error::unexpected)?;
        let _ = self.rooms_dirty.unbounded_send(Some(id));
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_favourite(&self, id: &RoomId, favourite: bool) -> Result<Outcome> {
        self.room(id)?.set_is_favourite(favourite, None).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_chat_tag(&self, id: &RoomId, key: &str, enabled: bool) -> Result<Outcome> {
        use matrix_sdk::ruma::events::tag::{TagInfo, TagName};

        let room = self.room(id)?;
        let tag = TagName::from(key);
        if enabled {
            room.set_tag(tag, TagInfo::new()).await.map_err(error::sdk)?;
        } else {
            room.remove_tag(tag).await.map_err(error::sdk)?;
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn edit_chat_list(
        &self,
        list: &salve_api::ChatList,
        add: &[RoomId],
        remove: &[RoomId],
    ) -> Result<Outcome> {
        // Preflight the whole diff. A stale picker must never modify a room
        // we've left, or issue conflicting operations for the same tag.
        let mut seen = std::collections::HashSet::new();
        for id in add.iter().chain(remove) {
            if !seen.insert(id) {
                return Err(error::unexpected("Duplicate chat list operation"));
            }
            if self.room(id)?.state() != RoomState::Joined {
                return Err(error::not_found("Chat is no longer joined"));
            }
        }
        let key = format!("u.{}", list.name());
        for (rooms, enabled) in [(add, true), (remove, false)] {
            for id in rooms {
                self.set_chat_tag(id, &key, enabled).await?;
            }
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_unread(&self, id: &RoomId, unread: bool) -> Result<Outcome> {
        self.room(id)?.set_unread_flag(unread).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn report(&self, id: &RoomId, event: Option<&EventId>, reason: &str) -> Result<Outcome> {
        let room = self.room(id)?;
        match event {
            Some(event) => {
                let event = parse_event(event)?;
                room.report_content(event, Some(reason.to_owned())).await.map_err(error::sdk)?;
            }
            None => {
                room.report_room(reason.to_owned()).await.map_err(error::sdk)?;
            }
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_pinned(&self, id: &RoomId, event: &EventId, pinned: bool) -> Result<Outcome> {
        let room = self.room(id)?;
        let event = parse_event(event)?;
        let result = if pinned { room.pin_event(&event).await } else { room.unpin_event(&event).await };
        result.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn message_link(&self, id: &RoomId, event: &EventId) -> Result<Outcome> {
        let event = parse_event(event)?;
        let link = self.room(id)?.matrix_to_event_permalink(event).await.map_err(error::sdk)?;
        Ok(Outcome::Link(link.to_string().into()))
    }

    /// Child rooms to which a community action also applies.
    async fn with_descendants(&self, room: SdkRoom) -> Vec<SdkRoom> {
        let mut all = if room.is_space() { spaces::descendants(self, &room).await } else { Vec::new() };
        all.retain(|room| room.state() == RoomState::Joined);
        all.insert(0, room);
        all
    }

    pub(crate) async fn set_role(&self, id: &RoomId, user: &UserId, role: Role) -> Result<Outcome> {
        let user = parse_user(user)?;
        let level = match role {
            Role::Member => 0,
            Role::Moderator => MODERATOR,
            Role::Admin => ADMIN,
        };
        let level = Int::new(level).unwrap_or_default();
        let targets = self.with_descendants(self.room(id)?).await;
        for (index, room) in targets.iter().enumerate() {
            let result = room.update_power_levels(vec![(&user, level)]).await;
            match result {
                Ok(_) => {}
                // Apply the requested change to the community first, then to child rooms where permitted.
                Err(error) if index == 0 => return Err(error::sdk(error)),
                Err(error) => log::warn!(error:? = error; "Role change failed in one room"),
            }
        }
        Ok(Outcome::Done)
    }

    async fn moderate(
        &self,
        id: &RoomId,
        user: &UserId,
        action: Moderation,
        reason: Option<&str>,
    ) -> Result<Outcome> {
        let user = parse_user(user)?;
        let targets = self.with_descendants(self.room(id)?).await;
        let mut failed = None;
        for (index, room) in targets.iter().enumerate() {
            // A ban also covers rooms the person never joined. A kick or unban needs a membership to
            // change, and lazy sync may not have loaded it yet.
            if index > 0 && !matches!(action, Moderation::Ban) {
                match room.get_member(&user).await {
                    Ok(member) if member.as_ref().is_some_and(|m| action.changes(m.membership())) => {}
                    Ok(_) => continue,
                    Err(error) => {
                        log::warn!(error:? = error; "Could not check membership in one room");
                        failed.get_or_insert(error::sdk(error));
                        continue;
                    }
                }
            }
            let result = match action {
                Moderation::Kick => room.kick_user(&user, reason).await,
                Moderation::Ban => room.ban_user(&user, reason).await,
                Moderation::Unban => room.unban_user(&user, reason).await,
            };
            match result {
                Ok(()) => {}
                Err(error) if index == 0 => return Err(error::sdk(error)),
                Err(error) => {
                    log::warn!(error:? = error; "Moderation failed in one room");
                    let failure = error::sdk(error);
                    // The action only covers the channels this account can manage.
                    if failure.kind != FailureKind::PermissionDenied {
                        failed.get_or_insert(failure);
                    }
                }
            }
        }
        failed.map_or(Ok(Outcome::Done), Err)
    }

    pub(crate) async fn kick(&self, room: &RoomId, user: &UserId, reason: Option<&str>) -> Result<Outcome> {
        self.moderate(room, user, Moderation::Kick, reason).await
    }

    pub(crate) async fn ban(&self, room: &RoomId, user: &UserId, reason: Option<&str>) -> Result<Outcome> {
        self.moderate(room, user, Moderation::Ban, reason).await
    }

    pub(crate) async fn unban(&self, room: &RoomId, user: &UserId) -> Result<Outcome> {
        self.moderate(room, user, Moderation::Unban, None).await
    }

    pub(crate) fn watch_members(self: &Rc<Self>, ctx: &Ctx, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        let session = Rc::clone(self);
        let task = ctx.spawn(async move { publish_members(&session, &room).await });
        let previous = self.members.borrow_mut().insert(parse_room(id)?, task);
        if let Some(previous) = previous {
            previous.abort();
        }
        Ok(Outcome::Done)
    }

    pub(crate) fn unwatch_members(&self, id: &RoomId) -> Result<Outcome> {
        let id = parse_room(id)?;
        if let Some(task) = self.members.borrow_mut().remove(&id) {
            task.abort();
        }
        self.presence.unwatch(&id);
        Ok(Outcome::Done)
    }

    async fn members_of(&self, room: &SdkRoom) -> Result<Arc<[Member]>> {
        let memberships =
            RoomMemberships::JOIN | RoomMemberships::INVITE | RoomMemberships::BAN | RoomMemberships::KNOCK;
        let members = room.members(memberships).await.map_err(error::sdk)?;
        let me = self.own_user()?;
        let levels = rooms::power_levels(room).await;
        let my_level = levels.for_user(me);
        let can_remove = levels.user_can_kick(me) || levels.user_can_ban(me);
        let can_review = levels.user_can_invite(me) || levels.user_can_kick(me);
        let mut list: Vec<Member> = members
            .iter()
            .map(|member| {
                let level = levels.for_user(member.user_id());
                Member {
                    person: rooms::person_from_member(self, member.user_id(), Some(member)),
                    role: role(level),
                    presence: self.presence.get(member.user_id()),
                    state: match member.membership().as_str() {
                        "ban" => MemberState::Banned,
                        "invite" => MemberState::Invited,
                        "knock" => MemberState::Requesting,
                        _ => MemberState::Joined,
                    },
                    can_moderate: if member.membership().as_str() == "knock" {
                        can_review
                    } else {
                        can_remove && member.user_id() != me && my_level > level
                    },
                }
            })
            .collect();
        list.sort_by(|a, b| b.role.cmp(&a.role).then_with(|| a.person.name.cmp(&b.person.name)));
        let watched = list
            .iter()
            .filter(|member| member.state == MemberState::Joined)
            .take(presence::MAX_MEMBERS)
            .filter_map(|member| SdkUserId::parse(member.person.id.as_str()).ok())
            .collect();
        self.presence.watch(room.room_id().to_owned(), watched);
        Ok(list.into())
    }
}

fn role(level: UserPowerLevel) -> Role {
    match level {
        UserPowerLevel::Infinite => Role::Admin,
        UserPowerLevel::Int(level) if i64::from(level) >= ADMIN => Role::Admin,
        UserPowerLevel::Int(level) if i64::from(level) >= MODERATOR => Role::Moderator,
        _ => Role::Member,
    }
}

/// Refresh the room list when creation finishes.
pub(crate) struct Creating<'a>(&'a Session);

impl Drop for Creating<'_> {
    fn drop(&mut self) {
        self.0.creating.set(self.0.creating.get() - 1);
        let _ = self.0.rooms_dirty.unbounded_send(None);
    }
}

/// Track the community being joined.
struct Joining<'a> {
    space: &'a SdkRoomId,
    _creating: Creating<'a>,
}

impl Drop for Joining<'_> {
    fn drop(&mut self) {
        // Drop before `_creating` refreshes the list.
        self._creating.0.joining.borrow_mut().remove(self.space);
    }
}

/// Use creation time as the position of a new channel.
fn now_order() -> u64 {
    MilliSecondsSinceUnixEpoch::now().0.into()
}

#[derive(Clone, Copy)]
enum Moderation {
    Kick,
    Ban,
    Unban,
}

impl Moderation {
    fn changes(self, membership: &MembershipState) -> bool {
        match self {
            Self::Kick => {
                matches!(membership, MembershipState::Join | MembershipState::Invite | MembershipState::Knock)
            }
            Self::Ban => true,
            Self::Unban => *membership == MembershipState::Ban,
        }
    }
}

/// Explicit power levels for a community room that `me` is about to create.
fn new_room_users(
    mut users: Vec<(OwnedUserId, i64)>,
    full_power: impl IntoIterator<Item = OwnedUserId>,
    me: &SdkUserId,
    privileged_creator: bool,
) -> Vec<(OwnedUserId, i64)> {
    users.extend(full_power.into_iter().map(|user| (user, ADMIN)));
    users.retain(|(user, _)| user != me);
    // Room versions 12 and later give the creator full power and reject it in this list. Earlier
    // versions need it here to send the initial state.
    if !privileged_creator {
        users.push((me.to_owned(), ADMIN));
    }
    users
}

fn restricted_to(space: &SdkRoomId) -> RoomJoinRulesEventContent {
    RoomJoinRulesEventContent::restricted(vec![AllowRule::room_membership(space.to_owned())])
}

async fn publish_members(session: &Session, room: &SdkRoom) {
    let mut updates = session.client.subscribe_to_room_updates(room.room_id());
    let mut presence = session.presence.changed.subscribe();
    let mut published = None;
    loop {
        match session.members_of(room).await {
            Ok(members) => {
                if published.as_ref() != Some(&members) {
                    published = Some(Arc::clone(&members));
                    let room = RoomId::new(room.room_id().as_str());
                    session.emit(Event::Members { room, members });
                }
            }
            Err(failure) => log::warn!(error:? = failure; "Member list unavailable"),
        }
        select! {
            update = updates.recv().fuse() => match update {
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            },
            _ = presence.recv().fuse() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overriding_event_levels_keeps_the_protected_defaults() {
        for (privileged_creator, tombstone) in [(false, ADMIN), (true, CREATORS_ONLY)] {
            let raw: Raw<serde_json::Value> = power_levels(&[], false, privileged_creator).unwrap();
            let content: serde_json::Value = serde_json::from_str(raw.json().get()).unwrap();
            for kind in ["power_levels", "history_visibility", "server_acl", "encryption"] {
                assert_eq!(content["events"][format!("m.room.{kind}")], ADMIN, "{kind}");
            }
            assert_eq!(content["events"]["m.room.tombstone"], tombstone);
        }
    }

    #[test]
    fn a_new_room_lists_its_creator_only_before_version_12() {
        let alice = SdkUserId::parse("@alice:example.org").unwrap();
        let bob = SdkUserId::parse("@bob:example.org").unwrap();
        let levels = vec![(bob.clone(), MODERATOR)];
        assert_eq!(new_room_users(levels.clone(), [alice.clone()], &bob, true), [(alice.clone(), ADMIN)]);
        assert_eq!(new_room_users(levels, [alice.clone()], &bob, false), [(alice, ADMIN), (bob, ADMIN)]);
    }
}
