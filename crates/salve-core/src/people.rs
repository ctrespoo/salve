//! Encontrar pessoas e abrir conversas privadas e grupos, cifrados desde a criação.

use crate::{
    error::{self, Result},
    manage::{self, parse_user},
    session::Session,
};
use matrix_sdk::{
    RoomState,
    ruma::{
        OwnedRoomId, OwnedUserId, UserId as SdkUserId,
        api::client::room::create_room::{self, v3::RoomPreset},
        events::room::{encryption::RoomEncryptionEventContent, member::MembershipState},
    },
};
use salve_api::{Outcome, Person, RoomId, UserId};
use std::sync::Arc;

pub(crate) async fn find(session: &Session, query: &str) -> Result<Outcome> {
    let query = query.trim();
    let response = session.client.search_users(query, 20).await.map_err(error::http)?;
    let mut people: Vec<Person> = response
        .results
        .into_iter()
        .map(|user| Person {
            name: user.display_name.unwrap_or_else(|| user.user_id.localpart().to_owned()).into(),
            avatar: session.avatar_id(user.avatar_url.as_deref()),
            id: UserId::new(user.user_id.as_str()),
        })
        .collect();
    // O diretório não lista todos: um identificador completo vale por si, se existir.
    if let Ok(user) = SdkUserId::parse(query)
        && !people.iter().any(|person| person.id.as_str() == user.as_str())
        && let Ok(profile) = session.client.account().fetch_user_profile_of(&user).await
    {
        let name = profile.get("displayname").and_then(|value| value.as_str());
        people.insert(
            0,
            Person {
                id: UserId::new(user.as_str()),
                name: name.unwrap_or_else(|| user.localpart()).into(),
                avatar: None,
            },
        );
    }
    Ok(Outcome::People(Arc::from(people)))
}

/// Pedido comum a conversas e grupos: cifrado e com chamadas liberadas para todos.
fn private_room(invite: Vec<OwnedUserId>) -> Result<create_room::v3::Request> {
    let mut request = create_room::v3::Request::new();
    request.invite = invite;
    request.initial_state = vec![manage::state(RoomEncryptionEventContent::with_recommended_defaults())];
    request.power_level_content_override = Some(manage::power_levels(&[], false)?);
    Ok(request)
}

pub(crate) async fn start_direct(session: &Session, user: &UserId) -> Result<Outcome> {
    let user = parse_user(user)?;
    let mut created = session.directs.lock().await;
    if let Some(room) = existing_direct(session, &user, created.get(&user)).await? {
        return Ok(Outcome::Room(RoomId::new(room.as_str())));
    }
    let mut request = private_room(vec![user.clone()])?;
    request.is_direct = true;
    // Os dois com o mesmo poder, como em qualquer conversa privada.
    request.preset = Some(RoomPreset::TrustedPrivateChat);
    let room = session.client.create_room(request).await.map_err(error::sdk)?;
    created.insert(user, room.room_id().to_owned());
    let _ = session.rooms_dirty.unbounded_send(None);
    Ok(Outcome::Room(RoomId::new(room.room_id().as_str())))
}

/// A conversa que já existe com esta pessoa: a ativa, a recém-criada ou a de um convite pendente
/// em qualquer direção.
async fn existing_direct(
    session: &Session,
    user: &matrix_sdk::ruma::UserId,
    created: Option<&OwnedRoomId>,
) -> Result<Option<OwnedRoomId>> {
    let known = created.and_then(|id| session.client.get_room(id));
    for room in known.into_iter().chain(session.client.get_dm_rooms(user)) {
        if room.state() != RoomState::Joined || room.is_space() || room.joined_members_count() > 2 {
            continue;
        }
        // Quem recusou ou saiu volta a ser convidado, sem abrir uma segunda sala.
        let member = room.get_member_no_sync(user).await.ok().flatten();
        if member.is_some_and(|member| *member.membership() == MembershipState::Leave) {
            room.invite_user_by_id(user).await.map_err(error::sdk)?;
        }
        return Ok(Some(room.room_id().to_owned()));
    }
    // A pessoa já convidou esta conta: aceitar o convite em vez de criar outra conversa.
    for room in session.client.invited_rooms() {
        if room.is_space() || !room.is_direct().await.unwrap_or_default() {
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

pub(crate) async fn create_group(session: &Session, name: &str, invite: &[UserId]) -> Result<Outcome> {
    let invite = invite.iter().map(parse_user).collect::<Result<Vec<_>>>()?;
    let mut request = private_room(invite)?;
    request.name = Some(name.to_owned());
    request.preset = Some(RoomPreset::PrivateChat);
    let room = session.client.create_room(request).await.map_err(error::sdk)?;
    let _ = session.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
    Ok(Outcome::Room(RoomId::new(room.room_id().as_str())))
}
