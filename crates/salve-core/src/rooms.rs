//! Retratos de salas e comunidades: recalcula só o que mudou e junta rajadas em um evento.

use crate::{
    actor::Ctx,
    calls,
    formatted::Names,
    mentions, queue,
    session::Session,
    spaces::{SpaceTree, is_call_type},
    timeline,
};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures_util::{FutureExt, StreamExt, future::OptionFuture, select};
use matrix_sdk::{
    Room as SdkRoom, RoomDisplayName, RoomState,
    notification_settings::{IsEncrypted, IsOneToOne, NotificationSettings, RoomNotificationMode},
    ruma::{
        MilliSecondsSinceUnixEpoch, OwnedRoomId, OwnedUserId, UserId,
        events::{
            AnyMessageLikeEventContent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, MessageLikeEventType,
            StateEventType, SyncMessageLikeEvent,
            room::{
                history_visibility::HistoryVisibility,
                join_rules::JoinRule,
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
    Access, CallOutcome, Community, Encryption, Event, EventId, HistoryAccess, Membership, NotifyMode,
    Permissions, Person, Presence, Preview, PreviewContent, Room, RoomCall, RoomCallMember, RoomId, RoomKind,
    UserId as PersonId,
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

/// Intervalo em que mudanças seguidas viram um único retrato.
const COALESCE: Duration = Duration::from_millis(80);
/// Espera antes de ir ao histórico atrás da prévia.
const LATEST_WAIT: Duration = Duration::from_secs(2);
/// Salas buscando histórico ao mesmo tempo: no primeiro login são todas de uma vez.
const BACKFILLS: usize = 4;

pub(crate) fn watch(ctx: &Ctx, session: &Rc<Session>, changes: UnboundedReceiver<Option<OwnedRoomId>>) {
    // Assinados aqui, antes de a sincronização começar.
    let info = session.client.room_info_notable_update_receiver();
    let updates = session.client.subscribe_to_all_room_updates();
    let sharing = Rc::clone(&ctx.calls.sharing);
    // Em tarefa própria: a paginação trava o cache de eventos, que a lista lê para montar as prévias.
    let (backfills, rooms) = mpsc::unbounded();
    session.spawn(ctx, backfill(rooms, session.rooms_dirty.clone()));
    session.spawn(ctx, run(Rc::clone(session), sharing, changes, info, updates, backfills));
}

#[derive(Default)]
struct Dirty {
    all: bool,
    rooms: HashSet<OwnedRoomId>,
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
    // Salas com chamada e quando o retrato de cada uma vence.
    let mut expiring = HashMap::<OwnedRoomId, i64>::new();
    let mut dirty = Dirty { all: true, ..Dirty::default() };
    // Um só para todos os retratos; também avisa silenciar feito em outro aparelho.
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
                    Ok(update) => dirty.rooms.extend(update.iter_all_room_ids().cloned()),
                    Err(RecvError::Lagged(_)) => dirty.all = true,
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
                Ok(update) => dirty.rooms.extend(update.iter_all_room_ids().cloned()),
                Err(TryRecvError::Lagged(_)) => dirty.all = true,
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
                // A tarefa só acaba com a sessão.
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
                    // O aviso de uma chamada vira o último evento sem ter prévia: a última mensagem
                    // continua na lista, em vez de a conversa esvaziar e ir para o fim.
                    if built.latest.is_none()
                        && built.membership == Membership::Joined
                        && let Some(cached) = cached
                    {
                        built.latest.clone_from(&cached.latest);
                    }
                    built.active_ms = match (&built.latest, cached) {
                        (Some(latest), _) => latest.timestamp_ms,
                        // Uma troca de perfil regrava o evento de membro: a sala não muda de lugar.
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
        // Quem sai e volta a uma sala precisa assinar a prévia outra vez.
        listening.retain(|id| alive.contains(id));
        rooms.sort_by(|a, b| {
            b.active_ms.cmp(&a.active_ms).then_with(|| a.name.cmp(&b.name)).then_with(|| a.id.cmp(&b.id))
        });

        let new_communities = published_communities.as_ref() != Some(&communities);
        if new_communities {
            published_communities = Some(Arc::clone(&communities));
            session.emit(Event::Communities(communities));
        }
        let unchanged = published_rooms.as_ref().is_some_and(|old| {
            old.len() == rooms.len() && old.iter().zip(&rooms).all(|(a, b)| Arc::ptr_eq(a, b))
        });
        if !unchanged {
            let rooms: Arc<[Arc<Room>]> = rooms.into();
            published_rooms = Some(Arc::clone(&rooms));
            session.emit(Event::Rooms(rooms));
        }
        if new_communities || !unchanged {
            publish_listed(&session, published_rooms.as_deref(), published_communities.as_deref());
        }
    }
}

/// Avisa quem espera uma entrada aparecer. Depois dos eventos, para o pedido terminar atrás deles.
fn publish_listed(session: &Session, rooms: Option<&[Arc<Room>]>, communities: Option<&[Arc<Community>]>) {
    let rooms = rooms.into_iter().flatten().map(|room| (&room.id, &room.membership));
    let communities = communities.into_iter().flatten().map(|space| (&space.id, &space.membership));
    let joined = rooms.chain(communities).filter(|(_, membership)| **membership == Membership::Joined);
    session.listed.send_replace(joined.map(|(id, _)| id.clone()).collect());
}

/// Quando esta conta entrou. O convite chega sem hora: vale o momento em que apareceu.
async fn since(session: &Session, room: &SdkRoom) -> i64 {
    let member = match session.client.user_id() {
        Some(me) => room.get_member_no_sync(me).await.ok().flatten(),
        None => None,
    };
    member.and_then(|member| member.event().timestamp()).map_or_else(now_ms, i64::from)
}

/// Faz o SDK calcular a última mensagem desta sala.
async fn listen_latest(session: &Session, room: &SdkRoom) {
    if let Some(latest) = session.client.latest_events().await
        && let Err(error) = latest.listen_to_room(room.room_id()).await
    {
        log::debug!("sem prévia para {}: {error}", room.room_id());
    }
}

async fn backfill(rooms: UnboundedReceiver<SdkRoom>, dirty: UnboundedSender<Option<OwnedRoomId>>) {
    let permits = Semaphore::new(BACKFILLS);
    rooms.for_each_concurrent(None, |room| backfill_latest(room, &permits, dirty.clone())).await;
}

/// O SDK só procura a última mensagem no que já carregou: se os últimos eventos da sala não são
/// mensagens, busca um pouco do histórico para a lista não ficar sem prévia.
async fn backfill_latest(room: SdkRoom, permits: &Semaphore, dirty: UnboundedSender<Option<OwnedRoomId>>) {
    for _ in 0..3 {
        // Tempo para a prévia do que já está no aparelho ser calculada.
        sleep(LATEST_WAIT).await;
        let Ok(_permit) = permits.acquire().await else { return };
        // A própria entrada ou o convite ocupam a última posição do SDK sem serem mensagem.
        if last_message(&room).await.is_some() {
            let _ = dirty.unbounded_send(Some(room.room_id().to_owned()));
            return;
        }
        let client = room.client();
        let Some(cache) = client.event_cache() else { return };
        let Ok((events, _handles)) = cache.room(room.room_id()).await else { return };
        match events.pagination().run_backwards_once(50).await {
            Ok(outcome) if !outcome.reached_start => {}
            Ok(_) => {
                let _ = dirty.unbounded_send(Some(room.room_id().to_owned()));
                return;
            }
            Err(error) => {
                log::debug!("histórico de {} indisponível: {error}", room.room_id());
                return;
            }
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    i64::from(MilliSecondsSinceUnixEpoch::now().0)
}

/// Pessoa como aparece nesta sala.
pub(crate) async fn person(session: &Session, room: &SdkRoom, user: &UserId) -> Person {
    let member = room.get_member_no_sync(user).await.ok().flatten();
    let name = member.as_ref().and_then(|member| member.display_name());
    Person {
        id: PersonId::new(user.as_str()),
        name: name.unwrap_or_else(|| user.localpart()).into(),
        avatar: session.avatar_id(member.as_ref().and_then(|member| member.avatar_url())),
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

pub(crate) async fn power_levels(room: &SdkRoom) -> RoomPowerLevels {
    room.power_levels_or_default().await
}

pub(crate) fn permissions(levels: &RoomPowerLevels, me: &UserId, space: bool) -> Permissions {
    let state = |kind| levels.user_can_send_state(me, kind);
    Permissions {
        send: levels.user_can_send_message(me, MessageLikeEventType::RoomMessage),
        invite: levels.user_can_invite(me),
        redact_others: levels.user_can_redact_event_of_other(me),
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
    let by = inviter.map(|member| Person {
        id: PersonId::new(member.user_id().as_str()),
        name: member.display_name().unwrap_or_else(|| member.user_id().localpart()).into(),
        avatar: session.avatar_id(member.avatar_url()),
    });
    Membership::Invited { by }
}

/// O retrato da sala e, se houver chamada nela, quando ele vence.
async fn build(
    session: &Session,
    room: &SdkRoom,
    tree: &SpaceTree,
    settings: &NotificationSettings,
) -> (Room, Option<i64>) {
    let id = room.room_id();
    let joined = room.state() == RoomState::Joined;
    let levels = power_levels(room).await;
    let me = session.client.user_id();
    let kind = kind(session, room, tree, &levels).await;
    let calls = match me {
        Some(me) if joined => timeline::call::calls(room, me, since(session, room).await, now_ms()).await,
        _ => timeline::call::Calls::default(),
    };
    let server_counts = room.unread_notification_counts();
    let permissions = match me {
        Some(me) if joined => permissions(&levels, me, false),
        _ => Permissions::default(),
    };
    let count = |value: u64| u32::try_from(value).unwrap_or(u32::MAX);
    let encryption = room.encryption_state();
    let (call, expires) = active_call(session, room).await.unzip();
    let mut latest = if joined { preview(session, room).await } else { None };
    if let Some(Preview { content: PreviewContent::Call(outcome), .. }) = &mut latest
        && let Some(latest) = calls.latest
    {
        *outcome = latest;
    }
    // Com mensagem, a hora é a dela.
    let active_ms = match &latest {
        Some(latest) => latest.timestamp_ms,
        None => since(session, room).await,
    };
    let snapshot = Room {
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
        // O SDK não conta ligações; o provedor às vezes conta o toque: o maior evita somar duas vezes.
        unread: count(
            (room.num_unread_messages() + u64::from(calls.missed)).max(server_counts.notification_count),
        ),
        mentions: count(room.num_unread_mentions().max(server_counts.highlight_count)),
        marked_unread: room.is_marked_unread(),
        favourite: room.is_favourite(),
        notify: notify_mode(room, settings).await,
        access: access(room),
        history: room.history_visibility().and_then(|visibility| match visibility {
            HistoryVisibility::Shared => Some(HistoryAccess::Everything),
            HistoryVisibility::Invited => Some(HistoryAccess::SinceInvited),
            HistoryVisibility::Joined => Some(HistoryAccess::SinceJoined),
            HistoryVisibility::WorldReadable => Some(HistoryAccess::Anyone),
            _ => None,
        }),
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

/// Se a sala ainda não pode ir para a interface: um canal em criação não é uma conversa solta.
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
        JoinRule::Public => Some(Access::Public),
        _ => None,
    }
}

/// O modo em vigor: o da sala ou, sem regra própria, o padrão da conta.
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

async fn kind(session: &Session, room: &SdkRoom, tree: &SpaceTree, levels: &RoomPowerLevels) -> RoomKind {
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
        RoomState::Invited => room.is_direct().await.unwrap_or_default(),
        _ => room.direct_targets_length() > 0 || session.direct_hints.borrow().contains_key(room.room_id()),
    };
    if direct && let Some(with) = direct_partner(session, room).await {
        let presence = match matrix_sdk::ruma::UserId::parse(with.id.as_str()) {
            Ok(user) => session.presence.direct(&user),
            Err(_) => Presence::Unknown,
        };
        return RoomKind::Direct { with, presence };
    }
    if call_room { RoomKind::Voice } else { RoomKind::Group }
}

async fn direct_partner(session: &Session, room: &SdkRoom) -> Option<Person> {
    let target = room.direct_targets().into_iter().find_map(|target| target.into_user_id());
    let target = target.or_else(|| session.direct_hints.borrow().get(room.room_id()).cloned());
    let target = match target {
        Some(target) => target,
        None => room.invite_details().await.ok()?.inviter?.user_id().to_owned(),
    };
    Some(person(session, room, &target).await)
}

/// Nomes de quem uma mensagem cita só pelo identificador.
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

/// A prévia de um item da linha do tempo, com os nomes resolvidos.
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

/// A última mensagem na fila de envio e se ela está parada atrás de uma recusa. Vale sobre o que o
/// SDK guarda, que ao reabrir o aplicativo esquece o que ainda não saiu.
async fn unsent(session: &Session, room: &SdkRoom, me: &UserId) -> Option<(Preview, bool)> {
    let echoes = queue::pending(room).await;
    let echo = echoes.iter().rev().find(|echo| queue::is_message(echo))?;
    let LocalEchoContent::Event { serialized_event, .. } = &echo.content else { return None };
    let content = match serialized_event.deserialize().ok()? {
        AnyMessageLikeEventContent::RoomMessage(message) => {
            let names = link_names(session, room, &message.msgtype).await;
            timeline::message_preview(&message.msgtype, &names)
        }
        AnyMessageLikeEventContent::Sticker(_) => PreviewContent::Image,
        _ => return None,
    };
    let preview = Preview {
        mine: true,
        sender: Some(person(session, room, me).await),
        content,
        timestamp_ms: i64::from(queue::send_handle(echo).created_at.0),
        pending: true,
    };
    Some((preview, echoes.iter().any(queue::refused)))
}

/// A mensagem mais nova entre os eventos carregados, com a última edição dela.
async fn last_message(room: &SdkRoom) -> Option<(OwnedUserId, MilliSecondsSinceUnixEpoch, Last)> {
    use AnySyncMessageLikeEvent as Like;
    let (cache, _handles) = queue::event_cache(room).await.ok()?;
    let mut edits = HashMap::new();
    for event in cache.events().await.ok()?.iter().rev() {
        let Ok(AnySyncTimelineEvent::MessageLike(like)) = event.raw().deserialize() else { continue };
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
            Like::Sticker(SyncMessageLikeEvent::Original(_)) => Last::Other(PreviewContent::Image),
            Like::CallInvite(_) | Like::RtcNotification(_) => {
                Last::Other(PreviewContent::Call(CallOutcome::Started))
            }
            _ => continue,
        };
        return Some((like.sender().to_owned(), like.origin_server_ts(), last));
    }
    None
}

enum Last {
    Message(MessageType),
    Other(PreviewContent),
}

/// A prévia tirada dos eventos carregados, para quando o que o SDK guarda não serve.
async fn loaded(session: &Session, room: &SdkRoom, me: &UserId) -> Option<Preview> {
    let (sender, timestamp, last) = last_message(room).await?;
    let content = match last {
        Last::Message(kind) => {
            let names = link_names(session, room, &kind).await;
            timeline::message_preview(&kind, &names)
        }
        Last::Other(content) => content,
    };
    Some(Preview {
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
        // Uma recusada fica na fila até a pessoa decidir: o que chegou depois dela vale mais.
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
    // Entrada na sala e outros eventos de estado: vale a mensagem anterior.
    let Some(content) = preview_of(session, room, &content).await else {
        return loaded(session, room, me).await;
    };
    // O enviado há pouco ainda leva a hora deste aparelho; o que voltou do provedor, a dele.
    if local
        && let Some(echoed) = loaded(session, room, me).await
        && echoed.mine
        && echoed.content == content
    {
        return Some(echoed);
    }
    Some(Preview {
        mine: sender == me,
        sender: Some(person(session, room, &sender).await),
        content,
        timestamp_ms: i64::from(timestamp.0),
        pending: false,
    })
}

async fn active_call(session: &Session, room: &SdkRoom) -> Option<(RoomCall, i64)> {
    if !room.has_active_room_call() {
        return None;
    }
    let calls::Occupants { started_ms, expires_ms, users } = calls::occupants(room).await?;
    let mut participants = Vec::with_capacity(users.len());
    for user in users {
        let person = person(session, room, &user).await;
        participants.push(RoomCallMember { person, sharing: None });
    }
    Some((RoomCall { started_ms: Some(started_ms), participants: participants.into() }, expires_ms))
}
