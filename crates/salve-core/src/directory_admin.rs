//! Directory listing, address registration and room state are separate Matrix
//! operations. A user must explicitly request each change. All writes target
//! the signed-in account's provider.

use crate::{
    error::{self, Result},
    session::Session,
};
use matrix_sdk::{
    Room, RoomState,
    ruma::{
        OwnedRoomAliasId, RoomAliasId, ServerName,
        api::client::{
            room::{Visibility, aliases},
            state::get_state_event_for_key,
        },
        api::error::ErrorKind,
        events::{
            StateEventType,
            room::{
                canonical_alias::RoomCanonicalAliasEventContent as Canonical,
                join_rules::{JoinRule, RoomJoinRulesEventContent},
            },
        },
    },
};
use salve_api::{
    DirectoryChange, Failure, FailureKind, LocalAlias, Outcome, RoomDirectory, RoomId, valid_alias_name,
};

fn denied() -> Failure {
    Failure::new(FailureKind::PermissionDenied, "Room or provider does not allow this directory change")
}

fn invalid_alias() -> Failure {
    Failure::new(FailureKind::InvalidAlias, "Invalid or stale local room address")
}

fn local_address(address: &str, server: &ServerName) -> Result<OwnedRoomAliasId> {
    let alias = RoomAliasId::parse(address).map_err(|_| invalid_alias())?;
    if alias.server_name() != server {
        return Err(invalid_alias());
    }
    Ok(alias)
}

impl Session {
    /// Consult the provider at confirmation time. The cached room may still be
    /// showing a previous join rule, particularly after editing access.
    async fn check_publishable(&self, room: &Room) -> Result<()> {
        let request = get_state_event_for_key::v3::Request::new(
            room.room_id().to_owned(),
            StateEventType::RoomJoinRules,
            String::new(),
        );
        let state = self.client.send(request).await.map_err(error::http)?.into_content();
        let content = serde_json::from_str::<RoomJoinRulesEventContent>(state.json().get())
            .map_err(error::unexpected)?;
        match content.join_rule {
            JoinRule::Public | JoinRule::Knock => Ok(()),
            _ => Err(denied()),
        }
    }

    async fn canonical_addresses(&self, room: &Room) -> Result<Canonical> {
        let request = get_state_event_for_key::v3::Request::new(
            room.room_id().to_owned(),
            StateEventType::RoomCanonicalAlias,
            String::new(),
        );
        match self.client.send(request).await {
            Ok(response) => serde_json::from_str::<Canonical>(response.into_content().json().get())
                .map_err(error::unexpected),
            Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => Ok(Canonical::new()),
            Err(e) => Err(error::http(e)),
        }
    }

    async fn check_mapping(&self, room: &Room, address: &str) -> Result<OwnedRoomAliasId> {
        let alias = local_address(address, self.own_user()?.server_name())?;
        let mapping = self.client.resolve_room_alias(&alias).await.map_err(error::http)?;
        if mapping.room_id != room.room_id() {
            return Err(invalid_alias());
        }
        Ok(alias)
    }

    async fn directory_details(&self, room: &Room) -> Result<Outcome> {
        let server = self.own_user()?.server_name();
        let privacy = room.privacy_settings();
        let request = aliases::v3::Request::new(room.room_id().to_owned());
        let (visibility, canonical, local) = futures_util::join!(
            privacy.get_room_visibility(),
            self.canonical_addresses(room),
            self.client.send(request).into_future()
        );
        let listed = match visibility.map_err(error::sdk)? {
            Visibility::Public => true,
            Visibility::Private => false,
            _ => return Err(error::unexpected("Unrecognized directory visibility")),
        };
        let canonical = canonical?;
        // Listing controls are still useful on servers without alias enumeration.
        let aliases = local.ok().map(|response| {
            let mut addresses = response.aliases;
            addresses.sort_unstable();
            addresses.dedup();
            addresses
                .into_iter()
                .filter(|alias| alias.server_name() == server)
                .map(|alias| LocalAlias {
                    address: alias.as_str().into(),
                    alternate: canonical.alt_aliases.contains(&alias),
                })
                .collect()
        });
        Ok(Outcome::RoomDirectory(RoomDirectory {
            server: server.as_str().into(),
            listed,
            primary: canonical.alias.map(|a| a.as_str().into()),
            aliases,
        }))
    }

    pub(crate) async fn manage_directory(&self, id: &RoomId, change: DirectoryChange) -> Result<Outcome> {
        let room = self.group_room(id)?;
        if room.state() != RoomState::Joined
            || !room
                .power_levels_or_default()
                .await
                .user_can_send_state(self.own_user()?, StateEventType::RoomCanonicalAlias)
        {
            return Err(denied());
        }
        let privacy = room.privacy_settings();
        match change {
            DirectoryChange::Inspect => {}
            DirectoryChange::CopyAlias(address) => {
                self.check_mapping(&room, &address).await?;
                return Ok(Outcome::Link(address));
            }
            DirectoryChange::SetListed(listed) => {
                let visibility = if listed {
                    self.check_publishable(&room).await?;
                    Visibility::Public
                } else {
                    Visibility::Private
                };
                privacy.update_room_visibility(visibility).await.map_err(error::sdk)?;
            }
            DirectoryChange::AddAlias(name) => {
                if !valid_alias_name(&name) {
                    return Err(invalid_alias());
                }
                let server = self.own_user()?.server_name();
                let alias = local_address(&format!("#{name}:{server}"), server)?;
                self.check_publishable(&room).await?;
                if !privacy.publish_room_alias_in_room_directory(&alias).await.map_err(error::sdk)? {
                    return Err(Failure::new(FailureKind::AliasTaken, "Room address already registered"));
                }
            }
            DirectoryChange::SetPrimary { address, primary } => {
                let alias = self.check_mapping(&room, &address).await?;
                let mut current = self.canonical_addresses(&room).await?;
                if primary {
                    self.check_publishable(&room).await?;
                    current.alt_aliases.retain(|old| *old != alias);
                    current.alias = Some(alias);
                } else if current.alias.as_ref() == Some(&alias) {
                    current.alias = None;
                } else {
                    return Err(invalid_alias());
                }
                privacy
                    .update_canonical_alias(current.alias, current.alt_aliases)
                    .await
                    .map_err(error::sdk)?;
            }
            DirectoryChange::RemoveAlias(address) => {
                let current = self.canonical_addresses(&room).await?;
                let alias = self.check_mapping(&room, &address).await?;
                if current.alias.as_ref() == Some(&alias) || current.alt_aliases.contains(&alias) {
                    return Err(invalid_alias());
                }
                self.client.remove_room_alias(&alias).await.map_err(error::http)?;
            }
        }
        self.directory_details(&room).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_names_are_short_and_only_the_current_server_can_be_edited() {
        for name in ["garden", "wheel-2", "chat.on_beach"] {
            assert!(valid_alias_name(name));
        }
        for name in ["", "---", "mixedCase", "a:b", "#room", "@user", "aa\nbb", "a/b", "🌍", &"a".repeat(65)]
        {
            assert!(!valid_alias_name(name), "{name}");
        }
        let server = ServerName::parse("example.org").unwrap();
        assert!(local_address("#room:example.org", &server).is_ok());
        assert!(local_address("#room:example.org:8448", &server).is_err());
        assert!(local_address("#room:another.org", &server).is_err());
    }
}
