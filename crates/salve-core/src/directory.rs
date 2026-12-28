//! Opt-in discovery via the user's Matrix homeserver. Public results are
//! untrusted text. Browsing never joins rooms or contacts advertised websites.

use crate::{
    error::{self, Result},
    manage::{parse_room, parse_user},
    session::Session,
};
use matrix_sdk::{
    RoomState,
    ruma::{
        UInt,
        api::client::{directory::get_public_rooms_filtered, state::get_state_event_for_key},
        events::{StateEventType, room::member::MembershipState},
        room::{JoinRuleKind, RoomType},
    },
};
use salve_api::{DirectoryAction, DirectoryPage, DirectoryRoom, Outcome, RoomId, UserId};
use std::sync::Arc;

const LIMIT: u32 = 16;

fn label(text: &str, max: usize) -> Arc<str> {
    text.trim()
        .chars()
        .take(max)
        .map(|c| {
            if c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .into()
}

fn action(state: Option<RoomState>, rule: &JoinRuleKind) -> DirectoryAction {
    match state {
        Some(RoomState::Joined) => DirectoryAction::Open,
        Some(RoomState::Knocked) => DirectoryAction::Requested,
        Some(RoomState::Invited) => DirectoryAction::Join,
        Some(RoomState::Banned) => DirectoryAction::Unavailable,
        _ => match rule {
            JoinRuleKind::Public => DirectoryAction::Join,
            JoinRuleKind::Knock | JoinRuleKind::KnockRestricted => DirectoryAction::RequestInvite,
            _ => DirectoryAction::Unavailable,
        },
    }
}

impl Session {
    pub(crate) async fn browse_directory(&self, query: &str, from: Option<&str>) -> Result<Outcome> {
        let mut request = get_public_rooms_filtered::v3::Request::new();
        request.limit = Some(UInt::from(LIMIT));
        request.since = from.map(str::to_owned);
        let query = query.trim();
        if !query.is_empty() {
            request.filter.generic_search_term = Some(query.to_owned());
        }
        let result = self.client.public_rooms_filtered(request).await.map_err(error::http)?;
        let items = result
            .chunk
            .into_iter()
            .take(LIMIT as usize)
            .map(|entry| {
                let state = self.client.get_room(&entry.room_id).map(|r| r.state());
                DirectoryRoom {
                    id: RoomId::new(entry.room_id.as_str()),
                    name: label(entry.name.as_deref().unwrap_or_default(), 100),
                    alias: entry.canonical_alias.as_deref().map(|a| a.as_str().into()),
                    topic: label(entry.topic.as_deref().unwrap_or_default(), 200),
                    members: u32::try_from(u64::from(entry.num_joined_members)).unwrap_or(u32::MAX),
                    space: entry.room_type == Some(RoomType::Space),
                    action: action(state, &entry.join_rule),
                }
            })
            .collect();
        let next = result.next_batch.filter(|v| !v.is_empty() && Some(v.as_str()) != from).map(Into::into);
        Ok(Outcome::Directory(DirectoryPage { items, next }))
    }

    pub(crate) async fn set_invite_request(&self, room: &RoomId, requested: bool) -> Result<Outcome> {
        let id = parse_room(room)?;
        if requested {
            let via = self.via(&id).await;
            self.client.knock(id.clone().into(), None, via).await.map_err(error::sdk)?;
        } else {
            let room = self.room(room)?;
            if room.state() != RoomState::Knocked {
                return Err(error::not_found("This invite request is no longer pending"));
            }
            room.leave().await.map_err(error::sdk)?;
        }
        let _ = self.rooms_dirty.unbounded_send(Some(id));
        Ok(Outcome::Done)
    }

    pub(crate) async fn respond_to_request(
        &self,
        room: &RoomId,
        user: &UserId,
        accept: bool,
    ) -> Result<Outcome> {
        let room = self.room(room)?;
        let user = parse_user(user)?;
        // Matrix declines a knock via the kick endpoint. Never use a stale
        // member list as permission to kick an active or invited member.
        let request = get_state_event_for_key::v3::Request::new(
            room.room_id().to_owned(),
            StateEventType::RoomMember,
            user.to_string(),
        );
        let current = self.client.send(request).await.map_err(error::http)?.into_content();
        if current.get_field::<MembershipState>("membership").map_err(error::unexpected)?
            != Some(MembershipState::Knock)
        {
            return Err(error::not_found("This invite request is no longer pending"));
        }
        if accept {
            room.invite_user_by_id(&user).await.map_err(error::sdk)?;
        } else {
            room.kick_user(&user, None).await.map_err(error::sdk)?;
        }
        Ok(Outcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_takes_priority_over_directory_rules() {
        assert_eq!(action(Some(RoomState::Joined), &JoinRuleKind::Knock), DirectoryAction::Open);
        assert_eq!(action(Some(RoomState::Invited), &JoinRuleKind::Knock), DirectoryAction::Join);
        assert_eq!(action(Some(RoomState::Knocked), &JoinRuleKind::Public), DirectoryAction::Requested);
        assert_eq!(action(None, &JoinRuleKind::Invite), DirectoryAction::Unavailable);
        assert_eq!(action(None, &JoinRuleKind::Knock), DirectoryAction::RequestInvite);
        assert_eq!(action(None, &JoinRuleKind::Public), DirectoryAction::Join);
    }

    #[test]
    fn directory_text_is_bounded_and_single_line() {
        assert_eq!(&*label("  Ação\nna\u{202e}rua! ", 11), "Ação na rua");
    }
}
