//! An encrypted conversation with the current account. Identify the room by
//! its immutable creation event and check access again before writing to it.

use crate::{
    error::{self, Result},
    manage::state,
    session::Session,
};
use matrix_sdk::{
    Room, RoomState,
    ruma::{
        OwnedRoomId,
        api::client::room::create_room::v3::{CreationContent, Request, RoomPreset},
        events::room::{
            encryption::RoomEncryptionEventContent,
            history_visibility::{HistoryVisibility, RoomHistoryVisibilityEventContent},
            join_rules::JoinRule,
        },
        room::RoomType,
        serde::Raw,
    },
};
use salve_api::{Failure, FailureKind, Outcome, RoomId};

const TYPE: &str = "io.github.ctrespoo.salve.notes";

/// An invitation or a room created by someone else can never become our notebook.
pub(crate) fn owned(room: &Room) -> bool {
    room.state() == RoomState::Joined
        && room.room_type().as_ref().is_some_and(|kind| kind.as_str() == TYPE)
        && room.creators().is_some_and(|creators| {
            matches!(creators.as_slice(), [creator] if creator.as_str() == room.own_user_id().as_str())
        })
}

/// A second client might invite someone, open the room or relax history access.
/// Fail closed even when an update arrives while the user is composing a note.
pub(crate) fn isolated(room: &Room) -> bool {
    room.active_members_count() == 1
        && room.joined_members_count() == 1
        && room.encryption_state().is_encrypted()
        && room.join_rule() == Some(JoinRule::Invite)
        && room.history_visibility() == Some(HistoryVisibility::Joined)
}

impl Session {
    pub(crate) fn writable_room(&self, id: &RoomId) -> Result<Room> {
        let room = self.room(id)?;
        if owned(&room) && !isolated(&room) {
            return Err(Failure::new(FailureKind::PermissionDenied, "Notes access has changed"));
        }
        Ok(room)
    }

    /// The direct-chat lock also serializes double clicks on the current user.
    pub(crate) async fn open_notes(&self) -> Result<Outcome> {
        let me = self.own_user()?;
        let mut pending = self.directs.lock().await;
        let available = self
            .client
            .joined_rooms()
            .into_iter()
            .filter(|room| owned(room) && isolated(room))
            .min_by(|a, b| a.room_id().cmp(b.room_id()));
        if let Some(room) = available {
            pending.remove(me);
            return Ok(opened(room.room_id()));
        }
        // A create response can precede the first sync of the room. Wait for
        // it again on retry instead of creating a second encrypted notebook.
        let id = pending.get(me).filter(|id| {
            self.client
                .get_room(id)
                .is_none_or(|room| room.state() == RoomState::Joined && awaiting_state(&room))
        });
        let _creating = self.creating();
        let id = match id {
            Some(id) => id,
            None => {
                let id = self.create_notes().await?;
                pending.entry(me.to_owned()).insert_entry(id).into_mut()
            }
        };
        // The SDK may create a partial local echo with a creator and encryption
        // but without the join rules or history. Listen before inspecting it.
        let mut updates = self.client.subscribe_to_room_updates(id);
        let wait = async {
            loop {
                if let Some(room) = self.client.get_room(id)
                    && !awaiting_state(&room)
                {
                    return Some(room);
                }
                if updates.recv().await.is_err() {
                    return None;
                }
            }
        };
        let room = matrix_sdk::timeout::timeout(wait, std::time::Duration::from_secs(10))
            .await
            .ok()
            .flatten()
            .filter(|room| owned(room) && isolated(room))
            .ok_or_else(|| error::not_found("Waiting for encrypted notes to sync"))?;
        let _ = self.rooms_dirty.unbounded_send(Some(id.clone()));
        pending.remove(me);
        Ok(opened(room.room_id()))
    }

    async fn create_notes(&self) -> Result<OwnedRoomId> {
        let mut creation = CreationContent::new();
        creation.room_type = Some(RoomType::from(TYPE));
        creation.federate = false;
        let mut request = Request::new();
        request.preset = Some(RoomPreset::PrivateChat);
        request.creation_content = Some(Raw::new(&creation).map_err(error::unexpected)?);
        request.initial_state = vec![
            state(RoomEncryptionEventContent::with_recommended_defaults()),
            state(RoomHistoryVisibilityEventContent::new(HistoryVisibility::Joined)),
        ];
        let room = self.client.create_room(request).await.map_err(error::sdk)?;
        Ok(room.room_id().to_owned())
    }
}

fn awaiting_state(room: &Room) -> bool {
    room.create_content().is_none()
        || room.join_rule().is_none()
        || room.history_visibility().is_none()
        || room.encryption_state().is_unknown()
        || room.joined_members_count() == 0
}

fn opened(id: &matrix_sdk::ruma::RoomId) -> Outcome {
    Outcome::Room(RoomId::new(id.as_str()))
}
