//! Find people and start direct chats or groups with encryption enabled at creation.

use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::{self, parse_user},
    rooms,
    session::Session,
};
use futures_util::{StreamExt, stream};
use matrix_sdk::{
    RoomState,
    ruma::{
        MxcUri, OwnedRoomId, OwnedUserId, UserId as SdkUserId,
        api::client::room::create_room::{self, v3::RoomPreset},
        events::{
            ignored_user_list::{IgnoredUser, IgnoredUserListEventContent},
            room::{encryption::RoomEncryptionEventContent, member::MembershipState},
        },
    },
};
use salve_api::{Event, Failure, FailureKind, Outcome, Person, Presence, Profile, RoomId, Upload, UserId};
use std::{collections::BTreeSet, rc::Rc, sync::Arc};

/// Build the person's identity from a public profile outside a room.
async fn profile_of(session: &Session, user: &SdkUserId) -> Result<(Person, salve_api::ProfileStyle)> {
    let profile = session.client.account().fetch_user_profile_of(user).await.map_err(error::sdk)?;
    let name = profile.get("displayname").and_then(|value| value.as_str());
    let avatar = profile.get("avatar_url").and_then(|value| value.as_str());
    let person = Person {
        id: UserId::new(user.as_str()),
        name: name.unwrap_or_else(|| user.localpart()).into(),
        avatar: session.avatar_id(avatar.map(<&MxcUri>::from)),
    };
    Ok((person, crate::profile::parse(profile.get(crate::profile::FIELD))))
}

pub(crate) async fn load_profile(session: &Session, user: &UserId) -> Result<Outcome> {
    let user = parse_user(user)?;
    // These lookups are independent. A slow presence server should not
    // add its round trip to the profile request and every local room read.
    let common = async {
        if session.client.user_id() == Some(user.as_ref()) {
            return Vec::new();
        }
        let user = &user;
        stream::iter(session.client.joined_rooms())
            .map(|room| async move {
                let member = room.get_member_no_sync(user).await.ok().flatten()?;
                (*member.membership() == MembershipState::Join).then(|| RoomId::new(room.room_id().as_str()))
            })
            .buffered(8)
            .filter_map(std::future::ready)
            .collect::<Vec<_>>()
            .await
    };
    let availability = async {
        if session.is_ignored(&user) {
            (Presence::Unknown, None)
        } else {
            session.presence.profile(&session.client, &user).await
        }
    };
    let encryption = session.client.encryption();
    let (profile, identity, shared, observed) = futures_util::future::join4(
        profile_of(session, &user),
        encryption.get_user_identity(&user),
        common,
        availability,
    )
    .await;
    let (person, style) = profile?;
    let ignored = session.is_ignored(&user);
    let (presence, status) = if ignored { (Presence::Unknown, None) } else { observed };
    session.social.observe(&user, presence);
    Ok(Outcome::Profile(Profile {
        person,
        style,
        presence,
        status,
        ignored,
        verified: identity.ok().flatten().is_some_and(|identity| identity.is_verified()),
        shared_rooms: shared.into(),
    }))
}

pub(crate) async fn set_ignored(session: &Rc<Session>, user: &UserId, ignored: bool) -> Result<Outcome> {
    let user = parse_user(user)?;
    if ignored && session.own_user()? == user {
        return Err(Failure::new(FailureKind::PermissionDenied, "You cannot ignore your own account"));
    }
    // The SDK's `ignore_user` reads a stored list that changes only after sync. Consecutive requests could
    // lose the first change.
    let _order = session.ignoring.lock().await;
    let mut list = session.ignored.borrow().clone();
    if ignored {
        list.insert(user);
    } else {
        list.remove(&user);
    }
    let users = list.iter().map(|user| (user.clone(), IgnoredUser::new())).collect();
    let content = IgnoredUserListEventContent::new(users);
    session.client.account().set_account_data(content).await.map_err(error::sdk)?;
    apply_ignored(session, list).await;
    Ok(Outcome::Done)
}

async fn apply_ignored(session: &Rc<Session>, list: BTreeSet<OwnedUserId>) {
    if *session.ignored.borrow() == list {
        return;
    }
    crate::recognition::clear_if(session, |member| list.iter().any(|id| id.as_str() == member.user.as_str()));
    session.social.revoke(list.difference(&session.ignored.borrow()));
    session.ignored.replace(list);
    session.social.wake();
    session.timelines.refresh();
    let _ = session.rooms_dirty.unbounded_send(None);
    publish_ignored(session).await;
}

async fn publish_ignored(session: &Session) {
    let users = session.ignored.borrow().clone();
    let mut people = Vec::with_capacity(users.len());
    for user in users {
        let person = profile_of(session, &user)
            .await
            .map(|(person, _)| person)
            .unwrap_or_else(|_| rooms::person_from_member(session, &user, None));
        people.push(person);
    }
    session.emit(Event::Ignored(people.into()));
}

/// Publish ignored users, including changes from other devices.
pub(crate) async fn watch_ignored(ctx: &Ctx, session: &Rc<Session>) {
    let mut changes = session.client.subscribe_to_ignore_user_list_changes();
    let stored = session.client.account().account_data::<IgnoredUserListEventContent>().await;
    let stored = stored.ok().flatten().and_then(|raw| raw.deserialize().ok());
    let stored: BTreeSet<OwnedUserId> =
        stored.map(|list| list.ignored_users.into_keys().collect()).unwrap_or_default();
    session.ignored.replace(stored);
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        publish_ignored(&owner).await;
        while let Some(list) = changes.next().await {
            apply_ignored(&owner, list.into_iter().collect()).await;
            // Wait for the server echo that triggers the SDK's timeline reset.
            owner.reload_timelines().await;
        }
    });
}

pub(crate) async fn find(session: &Session, query: &str) -> Result<Outcome> {
    let query = query.trim();
    // A full ID works even on providers that restrict the public directory.
    if let Ok(user) = SdkUserId::parse(query)
        && let Ok((person, _)) = profile_of(session, &user).await
    {
        return Ok(Outcome::People(Arc::from([person])));
    }
    let response = session.client.search_users(query, 20).await.map_err(error::http)?;
    let people: Vec<Person> = response
        .results
        .into_iter()
        .map(|user| Person {
            name: user.display_name.unwrap_or_else(|| user.user_id.localpart().to_owned()).into(),
            avatar: session.avatar_id(user.avatar_url.as_deref()),
            id: UserId::new(user.user_id.as_str()),
        })
        .collect();
    Ok(Outcome::People(Arc::from(people)))
}

/// Shared settings for direct and group chats. Enable encryption and allow anyone in the room to call.
async fn private_room(session: &Session, invite: Vec<OwnedUserId>) -> Result<create_room::v3::Request> {
    let mut request = create_room::v3::Request::new();
    request.invite = invite;
    request.initial_state = vec![manage::state(RoomEncryptionEventContent::with_recommended_defaults())];
    let privileged_creator = session.pin_room_version(&mut request).await?;
    request.power_level_content_override = Some(manage::power_levels(&[], false, privileged_creator)?);
    Ok(request)
}

pub(crate) async fn start_direct(session: &Session, user: &UserId) -> Result<Outcome> {
    let user = parse_user(user)?;
    if user == session.own_user()? {
        return session.open_notes().await;
    }
    let mut created = session.directs.lock().await;
    if let Some(room) = existing_direct(session, &user, created.get(&user)).await? {
        return Ok(Outcome::Room(RoomId::new(room.as_str())));
    }
    let mut request = private_room(session, vec![user.clone()]).await?;
    request.is_direct = true;
    // Give both participants equal power levels.
    request.preset = Some(RoomPreset::TrustedPrivateChat);
    let _creating = session.creating();
    let room = session.client.create_room(request).await.map_err(error::sdk)?;
    session.direct_hints.borrow_mut().insert(room.room_id().to_owned(), user.clone());
    created.insert(user, room.room_id().to_owned());
    let _ = session.rooms_dirty.unbounded_send(None);
    Ok(Outcome::Room(RoomId::new(room.room_id().as_str())))
}

/// Find an existing direct chat, including recently created rooms and pending invitations from either side.
async fn existing_direct(
    session: &Session,
    user: &matrix_sdk::ruma::UserId,
    created: Option<&OwnedRoomId>,
) -> Result<Option<OwnedRoomId>> {
    let known = created.and_then(|id| session.client.get_room(id));
    for room in known.into_iter().chain(session.client.get_dm_rooms(user)) {
        if room.state() != RoomState::Joined || !rooms::one_to_one(&room) || crate::notes::owned(&room) {
            continue;
        }
        // Reinvite a peer who left or declined without creating another room.
        let mut member = room.get_member_no_sync(user).await.map_err(error::sdk)?;
        // Lazy sync can omit the requested person's membership. Confirm the
        // identity of a second participant before opening an existing DM.
        if room.active_members_count() >= 2 && member.is_none() {
            member = room.get_member(user).await.map_err(error::sdk)?;
        }
        if room.active_members_count() >= 2
            && member
                .as_ref()
                .is_none_or(|v| !matches!(v.membership(), MembershipState::Invite | MembershipState::Join))
        {
            continue;
        }
        if member.is_some_and(|member| *member.membership() == MembershipState::Leave) {
            room.invite_user_by_id(user).await.map_err(error::sdk)?;
        }
        return Ok(Some(room.room_id().to_owned()));
    }
    // Accept an existing invitation from this person instead of creating another room.
    for room in session.client.invited_rooms() {
        if !rooms::one_to_one(&room) || !room.is_direct().await.unwrap_or_default() {
            continue;
        }
        let inviter = room.invite_details().await.ok().and_then(|invite| invite.inviter);
        if inviter.is_some_and(|inviter| inviter.user_id() == user) {
            session.join(&RoomId::new(room.room_id().as_str())).await?;
            return Ok(Some(room.room_id().to_owned()));
        }
    }
    Ok(None)
}

pub(crate) async fn create_group(
    session: &Session,
    name: &str,
    avatar: Option<Upload>,
    invite: &[UserId],
) -> Result<Outcome> {
    let invite = invite.iter().map(parse_user).collect::<Result<Vec<_>>>()?;
    let mut request = private_room(session, invite).await?;
    request.name = Some(name.to_owned());
    request.preset = Some(RoomPreset::PrivateChat);
    if let Some(avatar) = avatar {
        request.initial_state.push(session.avatar_state(&avatar).await?);
    }
    let room = session.client.create_room(request).await.map_err(error::sdk)?;
    let _ = session.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
    Ok(Outcome::Room(RoomId::new(room.room_id().as_str())))
}
