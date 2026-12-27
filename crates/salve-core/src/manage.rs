//! Criar, entrar, sair, configurar e moderar salas e comunidades.

use crate::{
    DefaultChannels,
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
        UserId as SdkUserId,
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
                power_levels::UserPowerLevel,
            },
            space::{child::SpaceChildEventContent, parent::SpaceParentEventContent},
        },
        matrix_uri::MatrixId,
        room::RoomType,
        serde::Raw,
    },
};
use salve_api::{
    Access, ChannelKind, Event, EventId, Failure, FailureKind, HistoryAccess, Member, MemberState,
    Membership, NotifyMode, Outcome, Role, RoomId, Upload, UserId,
};
use serde_json::json;
use std::{rc::Rc, sync::Arc, time::Duration};
use tokio::sync::broadcast::error::RecvError;

const ADMIN: i64 = 100;
const MODERATOR: i64 = 50;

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

/// Permissões de partida: qualquer membro entra em chamadas; o resto segue o padrão.
pub(crate) fn power_levels<T>(users: &[(OwnedUserId, i64)], announcements: bool) -> Result<Raw<T>> {
    let users: serde_json::Map<String, serde_json::Value> =
        users.iter().map(|(user, level)| (user.to_string(), json!(level))).collect();
    let mut content = json!({
        "events": {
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

    async fn create(&self, request: create_room::v3::Request) -> Result<OwnedRoomId> {
        let room = self.client.create_room(request).await.map_err(error::sdk)?;
        // Sem o estado sincronizado não se sabe quem criou, o que as salas filhas precisam saber.
        self.await_sync(room.room_id()).await;
        let _ = self.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
        Ok(room.room_id().to_owned())
    }

    /// Segura as salas novas fora da lista até a criação dizer o que elas são.
    pub(crate) fn creating(&self) -> Creating<'_> {
        self.creating.set(self.creating.get() + 1);
        Creating(self)
    }

    /// Espera a sala chegar pela sincronização.
    pub(crate) async fn await_sync(&self, room: &SdkRoomId) {
        let echo = self.client.await_room_remote_echo(room);
        if matrix_sdk::timeout::timeout(echo, Duration::from_secs(10)).await.is_err() {
            log::debug!("{room} ainda não sincronizada");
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

    /// Liga `child` ao fim da lista de `parent`.
    async fn add_child(
        &self,
        parent: &SdkRoom,
        child: &SdkRoomId,
        announcements: bool,
        order: u64,
    ) -> Result<()> {
        let mut content = SpaceChildEventContent::new(vec![self.server_name()?]);
        // Tempo de criação em largura fixa: ordena como texto.
        let order = format!("{order:016}");
        content.order = Some(order.try_into().map_err(error::unexpected)?);
        let mut content = serde_json::to_value(&content).map_err(error::unexpected)?;
        // Quem ainda não entrou não enxerga as permissões do canal: a hierarquia leva esta marca.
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
            // Juntos, para um provedor lento não triplicar a espera; a ordem vai no `order`.
            let first = now_order();
            let created = future::join_all(channels.iter().zip(first..).map(|(&(name, kind), order)| {
                let id = &id;
                async move { self.new_channel(id, None, name, kind, Access::Community, order).await }
            }))
            .await;
            for ((name, _), result) in channels.into_iter().zip(created) {
                if let Err(failure) = result {
                    log::warn!("canal {name} não criado: {failure}");
                    missing.push(name.clone());
                }
            }
        }
        Ok(Outcome::Community { id, missing: missing.into() })
    }

    pub(crate) async fn create_category(&self, community: &RoomId, name: &str) -> Result<Outcome> {
        let community = self.room(community)?;
        let mut creation = CreationContent::new();
        creation.room_type = Some(RoomType::Space);
        let _creating = self.creating();
        let mut request = create_room::v3::Request::new();
        request.creation_content = Some(Raw::new(&creation).map_err(error::unexpected)?);
        request.name = Some(name.to_owned());
        request.preset = Some(RoomPreset::PrivateChat);
        request.initial_state =
            vec![self.parent_state(community.room_id())?, state(restricted_to(community.room_id()))];
        request.power_level_content_override = Some(power_levels(&self.staff(&community).await?, false)?);
        let id = self.create(request).await?;
        self.add_child(&community, &id, false, now_order()).await?;
        Ok(Outcome::Room(RoomId::new(id.as_str())))
    }

    /// Cargos da comunidade, copiados para as salas novas. Cada sala continua com os seus.
    async fn staff(&self, community: &SdkRoom) -> Result<Vec<(OwnedUserId, i64)>> {
        self.await_sync(community.room_id()).await;
        let creators = community
            .creators()
            .ok_or_else(|| Failure::new(FailureKind::Unexpected, "a comunidade ainda não sincronizou"))?;
        let levels = rooms::power_levels(community).await;
        let mut users: Vec<(OwnedUserId, i64)> =
            levels.users.iter().map(|(user, level)| (user.clone(), i64::from(*level))).collect();
        if let Ok(me) = self.own_user()
            && !users.iter().any(|(user, _)| user == me)
        {
            users.push((me.to_owned(), ADMIN));
        }
        // Criadores (sala versão 12+) já têm poder total e não podem constar na lista.
        users.retain(|(user, _)| {
            !creators.contains(user) || levels.for_user(user) != UserPowerLevel::Infinite
        });
        Ok(users)
    }

    pub(crate) async fn create_channel(
        &self,
        community: &RoomId,
        category: Option<&RoomId>,
        name: &str,
        kind: ChannelKind,
        access: Access,
    ) -> Result<Outcome> {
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
            Access::Public => RoomJoinRulesEventContent::new(JoinRule::Public),
        };
        request.initial_state = vec![
            self.parent_state(parent.room_id())?,
            state(rule),
            state(RoomHistoryVisibilityEventContent::new(HistoryVisibility::Shared)),
        ];
        // Canal fechado é conversa privada: cifrado. Canal aberto mantém o histórico legível
        // para quem chega depois.
        if access == Access::InviteOnly {
            request.initial_state.push(state(RoomEncryptionEventContent::with_recommended_defaults()));
        }
        request.power_level_content_override =
            Some(power_levels(&self.staff(&community).await?, kind == ChannelKind::Announcements)?);
        let room = self.client.create_room(request).await.map_err(error::sdk)?;
        let id = room.room_id().to_owned();
        let announcements = kind == ChannelKind::Announcements;
        if let Err(failure) = self.add_child(&parent, &id, announcements, order).await {
            // Fora da comunidade sobraria uma conversa solta que ninguém pediu.
            if let Err(error) = room.leave().await {
                log::warn!("canal órfão {id} não abandonado: {error}");
            }
            return Err(failure);
        }
        self.unlisted.borrow_mut().insert(id.clone());
        // Sem o estado sincronizado não se abre o canal.
        self.await_sync(&id).await;
        let _ = self.rooms_dirty.unbounded_send(Some(id.clone()));
        Ok(id)
    }

    pub(crate) async fn join(&self, id: &RoomId) -> Result<Outcome> {
        let id = parse_room(id)?;
        let via = self.via(&id).await;
        self.join_with(id.as_str(), &via).await
    }

    /// Servidores pelos quais dá para alcançar a sala.
    async fn via(&self, id: &SdkRoomId) -> Vec<OwnedServerName> {
        for space in self.client.rooms() {
            if space.is_space() && space.state() == RoomState::Joined {
                let children = spaces::local_children(&space).await;
                if let Some(child) = children.into_iter().find(|child| child.id == id) {
                    return child.via;
                }
            }
        }
        // Salas até a versão 11 trazem o servidor no próprio ID.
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
        // A comunidade só deixa os convites quando já houver o que mostrar.
        let joining = match &invited {
            Some(room) if room.is_space() => {
                Some(self.joining(room.room_id(), rooms::membership(self, room).await))
            }
            _ => None,
        };
        // Sabido antes de entrar: senão a conversa passa um instante com cara de grupo.
        if direct
            && let Some(room) = &invited
            && let Some(inviter) = room.invite_details().await.ok().and_then(|invite| invite.inviter)
        {
            let user = inviter.user_id().to_owned();
            self.direct_hints.borrow_mut().insert(room.room_id().to_owned(), user);
        }
        // O IndexedDB do SDK nunca apaga o estado do convite, que passa a valer mais que o da sala:
        // quem aceitou seguiria "convidado" e sem os outros membros. Apagado antes de entrar.
        #[cfg(target_family = "wasm")]
        if let Some(room) = &invited
            && let Err(error) = self.client.state_store().remove_room(room.room_id()).await
        {
            log::warn!("estado do convite não apagado: {error}");
        }
        let joined = self.client.join_room_by_id_or_alias(&address, via).await;
        // Sem a entrada, o convite apagado volta: senão sumiria ao recarregar a página.
        #[cfg(target_family = "wasm")]
        if let Some(room) = &invited
            && joined.is_err()
        {
            let mut changes = matrix_sdk::StateChanges::default();
            changes.add_room(room.clone_info());
            if let Err(error) = self.client.state_store().save_changes(&changes).await {
                log::warn!("convite não regravado: {error}");
            }
        }
        let room = joined.map_err(error::sdk)?;
        if direct && let Err(error) = room.set_is_direct(true).await {
            log::warn!("conversa não marcada como direta: {error}");
        }
        // Para saber o tipo dela.
        self.await_sync(room.room_id()).await;
        if joining.is_some() || room.is_space() {
            // A entrada na comunidade já aconteceu; um canal que falhe pode ser aberto depois.
            if let Err(failure) = spaces::join_open_rooms(self, room.room_id()).await {
                log::warn!("canais de {} não abertos: {failure}", room.room_id());
            }
        }
        drop(joining);
        let id = RoomId::new(room.room_id().as_str());
        self.await_listed(&id).await;
        Ok(Outcome::Room(id))
    }

    /// Mantém o convite no que a interface recebe, e os canais fora da lista de conversas, enquanto
    /// se entra em uma comunidade.
    fn joining<'a>(&'a self, space: &'a SdkRoomId, invite: Membership) -> Joining<'a> {
        self.joining.borrow_mut().insert(space.to_owned(), invite);
        Joining { space, _creating: self.creating() }
    }

    /// O pedido de entrada só termina quando a sala já deixou de ser convite no que a interface vê.
    async fn await_listed(&self, id: &RoomId) {
        let mut listed = self.listed.subscribe();
        let _ = self.rooms_dirty.unbounded_send(None);
        let published = listed.wait_for(|listed| listed.contains(id));
        if matrix_sdk::timeout::timeout(published, Duration::from_secs(10)).await.is_err() {
            log::warn!("a entrada em {id:?} ainda não apareceu nas listas");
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
            _ => Err(error::not_found("o endereço não é de uma sala")),
        }
    }

    pub(crate) async fn leave(&self, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        let mut leaving = if room.is_space() { spaces::descendants(self, &room).await } else { Vec::new() };
        leaving.retain(|room| matches!(room.state(), RoomState::Joined | RoomState::Invited));
        for child in leaving {
            if let Err(error) = child.leave().await {
                log::warn!("não saiu de {}: {error}", child.room_id());
            }
        }
        room.leave().await.map_err(error::sdk)?;
        self.timelines.remove(room.room_id());
        if let Err(error) = room.forget().await {
            log::debug!("sala não esquecida: {error}");
        }
        let _ = self.rooms_dirty.unbounded_send(None);
        Ok(Outcome::Done)
    }

    pub(crate) async fn invite_link(&self, id: &RoomId) -> Result<Outcome> {
        let link = self.room(id)?.matrix_to_permalink().await.map_err(error::sdk)?;
        Ok(Outcome::Link(link.to_string().into()))
    }

    pub(crate) async fn invite(&self, id: &RoomId, users: &[UserId]) -> Result<Outcome> {
        let room = self.room(id)?;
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
        let room = self.room(id)?;
        // A tela manda nome e assunto mesmo sem mudança: repetir o valor viraria um aviso na conversa.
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
                Access::Public => RoomJoinRulesEventContent::new(JoinRule::Public),
            };
            // Canal fechado é conversa privada: cifrado antes de fechar, como na criação.
            if access == Access::InviteOnly
                && !room.latest_encryption_state().await.map_err(error::sdk)?.is_encrypted()
            {
                room.enable_encryption().await.map_err(error::sdk)?;
            }
            room.send_state_event(content).await.map_err(error::sdk)?;
        }
        Ok(Outcome::Done)
    }

    /// Comunidade do canal: sobe de pai em pai até o topo.
    async fn community_of(&self, room: &SdkRoom) -> Result<OwnedRoomId> {
        let mut current = room.room_id().to_owned();
        // Categorias têm um nível; o limite evita ciclos.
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
            return Err(Failure::new(FailureKind::NotFound, "a sala não pertence a uma comunidade"));
        }
        Ok(current)
    }

    pub(crate) async fn set_room_avatar(&self, id: &RoomId, image: Option<Upload>) -> Result<Outcome> {
        let room = self.room(id)?;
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
        self.room(id)?.send_state_event(content).await.map_err(error::sdk)?;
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

    /// Salas em que uma ação sobre a comunidade também vale.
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
                // A comunidade é o pedido; nas salas dela vai até onde houver autoridade.
                Err(error) if index == 0 => return Err(error::sdk(error)),
                Err(error) => log::warn!("cargo não aplicado em {}: {error}", room.room_id()),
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
        for (index, room) in targets.iter().enumerate() {
            if index > 0 {
                let member = room.get_member_no_sync(&user).await.ok().flatten();
                if member.is_none() {
                    continue;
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
                Err(error) => log::warn!("moderação não aplicada em {}: {error}", room.room_id()),
            }
        }
        Ok(Outcome::Done)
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
        let memberships = RoomMemberships::JOIN | RoomMemberships::INVITE | RoomMemberships::BAN;
        let members = room.members(memberships).await.map_err(error::sdk)?;
        let me = self.own_user()?;
        let levels = rooms::power_levels(room).await;
        let my_level = levels.for_user(me);
        let can_remove = levels.user_can_kick(me) || levels.user_can_ban(me);
        let mut list: Vec<Member> = members
            .iter()
            .map(|member| {
                let level = levels.for_user(member.user_id());
                Member {
                    person: salve_api::Person {
                        id: UserId::new(member.user_id().as_str()),
                        name: member.display_name().unwrap_or_else(|| member.user_id().localpart()).into(),
                        avatar: self.avatar_id(member.avatar_url()),
                    },
                    role: role(level),
                    presence: self.presence.get(member.user_id()),
                    state: match member.membership().as_str() {
                        "ban" => MemberState::Banned,
                        "invite" => MemberState::Invited,
                        _ => MemberState::Joined,
                    },
                    can_moderate: can_remove && member.user_id() != me && my_level > level,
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

/// Uma criação em andamento; ao terminar, a lista de salas é refeita.
pub(crate) struct Creating<'a>(&'a Session);

impl Drop for Creating<'_> {
    fn drop(&mut self) {
        self.0.creating.set(self.0.creating.get() - 1);
        let _ = self.0.rooms_dirty.unbounded_send(None);
    }
}

/// Uma comunidade em que se está entrando.
struct Joining<'a> {
    space: &'a SdkRoomId,
    _creating: Creating<'a>,
}

impl Drop for Joining<'_> {
    fn drop(&mut self) {
        // Antes de `_creating`, que refaz a lista.
        self._creating.0.joining.borrow_mut().remove(self.space);
    }
}

/// Posição de um canal novo: o tempo de criação.
fn now_order() -> u64 {
    MilliSecondsSinceUnixEpoch::now().0.into()
}

#[derive(Clone, Copy)]
enum Moderation {
    Kick,
    Ban,
    Unban,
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
            Err(failure) => log::warn!("membros de {} indisponíveis: {failure}", room.room_id()),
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
