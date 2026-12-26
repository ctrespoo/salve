//! Chamadas: sinalização MatrixRTC sobre o motor de mídia de `salve-calls`.
//!
//! Um único dono ([`actor`]) guarda o estado da chamada e recebe pedidos, eventos do motor e do
//! Matrix por uma fila. A participação fica em [`membership`], os tokens em [`transport`], as chaves
//! em [`keys`] e o toque em [`ring`].

mod actor;
mod devices;
mod keys;
mod lease;
mod membership;
mod ring;
mod state;
mod transport;

use crate::{CallSetup, SecretStore, error::Result, session::Session};
use futures_channel::{
    mpsc::{self, UnboundedSender},
    oneshot,
};
use futures_util::future::LocalBoxFuture;
use matrix_sdk::{
    Room,
    deserialized_responses::EncryptionInfo,
    ruma::events::{
        OriginalSyncMessageLikeEvent, OriginalSyncStateEvent, ToDeviceEvent,
        call::member::CallMemberEventContent,
    },
};
use salve_api::{Command, Event, Failure, FailureKind, Outcome, RoomCallMember, RoomId, UserId};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

enum Msg {
    Command(Command, oneshot::Sender<Result<Outcome>>),
    Attach(Rc<Session>),
    Detach(oneshot::Sender<()>),
}

/// O que chega do Matrix. Os tratadores de eventos do SDK exigem `Send`, por isso a fila própria.
enum Signal {
    MembersChanged(matrix_sdk::ruma::OwnedRoomId),
    Key(keys::Received),
    Ring(Box<ring::Ring>),
    Declined {
        room: matrix_sdk::ruma::OwnedRoomId,
        sender: matrix_sdk::ruma::OwnedUserId,
        notification: Option<matrix_sdk::ruma::OwnedEventId>,
    },
}

pub(crate) struct Occupants {
    pub(crate) started_ms: i64,
    /// Quando a primeira participação vence e o retrato precisa ser refeito.
    pub(crate) expires_ms: i64,
    pub(crate) users: Vec<matrix_sdk::ruma::OwnedUserId>,
}

/// Quem está na chamada de uma sala e desde quando, para o retrato de quem está fora dela.
pub(crate) async fn occupants(room: &Room) -> Option<Occupants> {
    let members = membership::read(room)
        .await
        .inspect_err(|failure| log::warn!("participantes ilegíveis: {failure}"))
        .ok()?;
    let started_ms = members.first()?.joined_ts;
    let expires_ms = members.iter().map(|member| member.expires_at).min()?;
    let mut users: Vec<_> = members.into_iter().map(|member| member.user).collect();
    users.sort();
    users.dedup();
    Some(Occupants { started_ms, expires_ms, users })
}

/// Quem transmite na chamada em curso, para o retrato das salas.
pub(crate) type Sharing = Rc<RefCell<Option<(RoomId, HashMap<UserId, bool>)>>>;

/// Preenche `sharing` na sala da chamada em curso; fora dela só se conhece a presença.
pub(crate) fn mark_sharing(sharing: &Sharing, room: &mut salve_api::Room) {
    let sharing = sharing.borrow();
    let Some((_, users)) = sharing.as_ref().filter(|(current, _)| *current == room.id) else { return };
    let Some(call) = &mut room.call else { return };
    call.participants = call
        .participants
        .iter()
        .map(|member| RoomCallMember { sharing: users.get(&member.person.id).copied(), ..member.clone() })
        .collect();
}

pub(crate) struct Calls {
    /// `None` sem motor de mídia.
    inbox: Option<(UnboundedSender<Msg>, UnboundedSender<Signal>)>,
    pub(crate) sharing: Sharing,
}

impl Calls {
    /// O futuro devolvido é o laço das chamadas e precisa rodar junto com o núcleo.
    pub(crate) fn new(
        setup: Option<CallSetup>,
        events: UnboundedSender<Event>,
        secrets: Arc<dyn SecretStore>,
    ) -> (Self, Option<LocalBoxFuture<'static, ()>>) {
        let sharing = Sharing::default();
        let Some(setup) = setup else { return (Self { inbox: None, sharing }, None) };
        let (inbox, queue) = mpsc::unbounded();
        let (signals, signal_queue) = mpsc::unbounded();
        let task: LocalBoxFuture<'static, ()> =
            Box::pin(actor::run(setup, secrets, events, Rc::clone(&sharing), queue, signal_queue));
        (Self { inbox: Some((inbox, signals)), sharing }, Some(task))
    }

    /// Recebe só os pedidos da seção "Chamadas" de [`Command`].
    pub(crate) async fn handle(&self, command: Command) -> Result<Outcome> {
        let unavailable = || Failure::new(FailureKind::CallsUnavailable, "sem motor de chamadas");
        let (inbox, _) = self.inbox.as_ref().ok_or_else(unavailable)?;
        let (reply, answer) = oneshot::channel();
        inbox.unbounded_send(Msg::Command(command, reply)).map_err(|_| unavailable())?;
        answer.await.map_err(|_| Failure::new(FailureKind::Cancelled, "pedido de chamada interrompido"))?
    }

    /// Passa a acompanhar as chamadas desta conta. Chame antes de a sincronização começar.
    pub(crate) fn attach(&self, session: &Rc<Session>) {
        let Some((inbox, signals)) = &self.inbox else { return };
        let client = &session.client;
        let tx = signals.clone();
        client.add_event_handler(move |_: OriginalSyncStateEvent<CallMemberEventContent>, room: Room| {
            let _ = tx.unbounded_send(Signal::MembersChanged(room.room_id().to_owned()));
            async {}
        });
        let tx = signals.clone();
        client.add_event_handler(
            move |event: ToDeviceEvent<keys::CallKeysEventContent>, encryption: Option<EncryptionInfo>| {
                if let Some(received) = keys::accept(event, encryption) {
                    let _ = tx.unbounded_send(Signal::Key(received));
                }
                async {}
            },
        );
        macro_rules! ring_handler {
            ($content:ty) => {
                let tx = signals.clone();
                client.add_event_handler(move |event: OriginalSyncMessageLikeEvent<$content>, room: Room| {
                    let content = event.content;
                    let rings = content.notification_type.or(content.notify_type).as_deref() == Some("ring");
                    let me = room.own_user_id();
                    let mentioned = content
                        .mentions
                        .is_some_and(|mentions| mentions.room || mentions.user_ids.contains(me));
                    if rings && mentioned {
                        let server_ts = i64::from(event.origin_server_ts.0);
                        let legacy = content.lifetime.is_none() && content.sender_ts.is_none();
                        let _ = tx.unbounded_send(Signal::Ring(Box::new(ring::Ring {
                            from: event.sender,
                            notification: (!legacy).then_some(event.event_id),
                            expires_ms: ring::expiry(
                                server_ts,
                                content.sender_ts,
                                content.lifetime,
                                membership::now_ms(),
                            ),
                            received_ms: membership::now_ms(),
                            video: content.intent.as_deref() == Some("video"),
                            room,
                        })));
                    }
                    async {}
                });
            };
        }
        ring_handler!(ring::RtcNotificationEventContent);
        ring_handler!(ring::StableNotificationEventContent);
        ring_handler!(ring::CallNotifyEventContent);
        let tx = signals.clone();
        client.add_event_handler(
            move |event: OriginalSyncMessageLikeEvent<ring::DeclineEventContent>, room: Room| {
                let room = room.room_id().to_owned();
                let notification = event.content.relates_to.map(|relation| relation.event_id);
                let _ = tx.unbounded_send(Signal::Declined { room, sender: event.sender, notification });
                async {}
            },
        );
        let _ = inbox.unbounded_send(Msg::Attach(Rc::clone(session)));
    }

    /// Sai da chamada, se houver, e esquece a conta. Termina depois de a saída ser enviada.
    pub(crate) async fn detach(&self) {
        let Some((inbox, _)) = &self.inbox else { return };
        let (done, finished) = oneshot::channel();
        if inbox.unbounded_send(Msg::Detach(done)).is_ok() {
            // O erro só acontece se o laço já acabou.
            let _ = finished.await;
        }
    }
}
