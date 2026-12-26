//! Presença das conversas privadas e dos membros visíveis, consultada com moderação, e a própria.

use crate::{actor::Ctx, session::Session};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures_util::{FutureExt, StreamExt, select, stream};
use matrix_sdk::{
    Client,
    ruma::{OwnedRoomId, OwnedUserId, UserId, presence::PresenceState},
    sleep::sleep,
    timeout::timeout,
};
use salve_api::Presence;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};
use tokio::sync::broadcast;

/// Também mantém a própria presença: sem sinal o servidor passa a conta para ausente.
const INTERVAL: Duration = Duration::from_secs(25);
/// Membros consultados por sala aberta na tela.
pub(crate) const MAX_MEMBERS: usize = 50;
const PARALLEL: usize = 4;

pub(crate) struct Presences {
    known: RefCell<HashMap<OwnedUserId, Presence>>,
    /// Pessoas das conversas privadas.
    direct: RefCell<HashSet<OwnedUserId>>,
    members: RefCell<HashMap<OwnedRoomId, Vec<OwnedUserId>>>,
    poke: UnboundedSender<()>,
    pub(crate) changed: broadcast::Sender<()>,
}

impl Presences {
    pub(crate) fn new() -> (Self, UnboundedReceiver<()>) {
        let (poke, pokes) = mpsc::unbounded();
        let presences = Self {
            known: RefCell::default(),
            direct: RefCell::default(),
            members: RefCell::default(),
            poke,
            changed: broadcast::channel(1).0,
        };
        (presences, pokes)
    }

    pub(crate) fn get(&self, user: &UserId) -> Presence {
        self.known.borrow().get(user).copied().unwrap_or(Presence::Unknown)
    }

    /// Presença da outra pessoa de uma conversa, que passa a ser acompanhada.
    pub(crate) fn direct(&self, user: &UserId) -> Presence {
        if self.direct.borrow_mut().insert(user.to_owned()) {
            let _ = self.poke.unbounded_send(());
        }
        self.get(user)
    }

    pub(crate) fn watch(&self, room: OwnedRoomId, users: Vec<OwnedUserId>) {
        let previous = self.members.borrow_mut().insert(room.clone(), users);
        if previous.as_ref() != self.members.borrow().get(&room) {
            let _ = self.poke.unbounded_send(());
        }
    }

    pub(crate) fn unwatch(&self, room: &matrix_sdk::ruma::RoomId) {
        self.members.borrow_mut().remove(room);
    }

    fn targets(&self) -> HashSet<OwnedUserId> {
        let mut targets = self.direct.borrow().clone();
        targets.extend(self.members.borrow().values().flatten().cloned());
        targets
    }
}

pub(crate) async fn fetch(client: &Client, user: &UserId) -> Presence {
    match client.fetch_presence(user).await {
        Ok(response) => match response.presence {
            PresenceState::Online => Presence::Online,
            PresenceState::Unavailable => Presence::Away,
            PresenceState::Offline => Presence::Offline,
            _ => Presence::Unknown,
        },
        Err(_) => Presence::Unknown,
    }
}

/// Anuncia esta conta e diz se o provedor de fato guarda presença.
async fn announce(client: &Client, me: &UserId) -> bool {
    if let Err(error) = client.set_presence(PresenceState::Online, None, true).await {
        log::debug!("presença não anunciada: {error}");
        return false;
    }
    // Com a presença desligada o servidor aceita o anúncio e continua respondendo "offline".
    matches!(fetch(client, me).await, Presence::Online | Presence::Away)
}

/// Ao sair ou fechar.
pub(crate) async fn leave(client: &Client) {
    let offline = client.set_presence(PresenceState::Offline, None, true);
    if !matches!(timeout(offline, Duration::from_secs(1)).await, Ok(Ok(()))) {
        log::debug!("presença de saída não enviada");
    }
}

pub(crate) fn watch(ctx: &Ctx, session: &Rc<Session>, pokes: UnboundedReceiver<()>) {
    session.spawn(ctx, run(Rc::clone(session), pokes));
}

async fn run(session: Rc<Session>, mut pokes: UnboundedReceiver<()>) {
    loop {
        if session.online.get()
            && let Ok(me) = session.own_user()
        {
            let supported = announce(&session.client, me).await;
            let client = &session.client;
            let mut found: HashMap<OwnedUserId, Presence> = stream::iter(session.presence.targets())
                .map(|user| async move {
                    let presence = if supported { fetch(client, &user).await } else { Presence::Unknown };
                    (user, presence)
                })
                .buffer_unordered(PARALLEL)
                .collect()
                .await;
            found.insert(me.to_owned(), if supported { Presence::Online } else { Presence::Unknown });
            if *session.presence.known.borrow() != found {
                session.presence.known.replace(found);
                let _ = session.presence.changed.send(());
                let _ = session.rooms_dirty.unbounded_send(None);
            }
        }
        // Sem conexão tenta de novo logo; pedidos seguidos viram uma consulta só.
        let wait = if session.online.get() { INTERVAL } else { Duration::from_secs(1) };
        let mut timer = Box::pin(sleep(wait)).fuse();
        select! {
            () = timer => {}
            poke = pokes.next() => {
                if poke.is_none() {
                    return;
                }
                sleep(Duration::from_millis(500)).await;
                while let Some(Some(())) = pokes.next().now_or_never() {}
            }
        }
    }
}
