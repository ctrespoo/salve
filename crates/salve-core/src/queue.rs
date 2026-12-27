//! Fila de envio: o que o provedor ainda não aceitou, o desfecho de cada pedido e o que fazer com as
//! recusas. Só mensagem fica na fila depois de recusada; o resto é desfeito para ela andar.

use crate::{
    error::{self, Result},
    session::Session,
};
use futures_channel::oneshot;
use futures_util::{FutureExt, StreamExt, select, stream::FuturesUnordered};
use matrix_sdk::{
    Room as SdkRoom,
    event_cache::{EventCacheDropHandles, EventCacheError, RoomEventCache},
    ruma::{
        OwnedTransactionId, TransactionId,
        events::{AnyMessageLikeEventContent, room::message::Relation},
    },
    send_queue::{LocalEcho, LocalEchoContent, RoomSendQueueUpdate, SendHandle, SendQueueUpdate},
    sleep::sleep,
    store::QueueWedgeError,
};
use salve_api::{Failure, FailureKind};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc, time::Duration};
use tokio::sync::broadcast::{Receiver, error::RecvError};

/// Pausa antes de religar a fila de uma sala depois de um erro passageiro.
const RESUME: Duration = Duration::from_secs(5);
/// Erros do provedor seguidos até desistir do que não é mensagem: sem isso, uma reação travada
/// seguraria para sempre tudo que está atrás dela.
const ATTEMPTS: u8 = 3;

/// Pedidos da interface que esperam o provedor responder.
#[derive(Default)]
pub(crate) struct Waiters(RefCell<HashMap<OwnedTransactionId, Vec<oneshot::Sender<Result<()>>>>>);

impl Waiters {
    /// Chamado logo depois de enfileirar, sem `await` no meio, para o desfecho não passar antes.
    pub(crate) fn wait(&self, handle: &SendHandle) -> impl Future<Output = Result<()>> + use<> {
        let (done, outcome) = oneshot::channel();
        // Duas edições do que ainda não saiu esperam o mesmo envio.
        self.0.borrow_mut().entry(handle.transaction_id().to_owned()).or_default().push(done);
        async move {
            let closed = |_| Err(Failure::new(FailureKind::Cancelled, "a conta saiu"));
            outcome.await.unwrap_or_else(closed)
        }
    }

    fn finish(&self, id: &TransactionId, result: Result<()>) {
        for done in self.0.borrow_mut().remove(id).unwrap_or_default() {
            // Quem pediu pode ter sido interrompido.
            let _ = done.send(result.clone());
        }
    }

    fn ids(&self) -> Vec<OwnedTransactionId> {
        self.0.borrow().keys().cloned().collect()
    }

    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

/// O que o aparelho guardou da sala, com o que mantém a leitura viva.
pub(crate) async fn event_cache(
    room: &SdkRoom,
) -> matrix_sdk::event_cache::Result<(RoomEventCache, Arc<EventCacheDropHandles>)> {
    let client = room.client();
    let cache = client
        .event_cache()
        .ok_or_else(|| EventCacheError::RoomNotFound { room_id: room.room_id().to_owned() })?;
    cache.room(room.room_id()).await
}

/// O que está na fila de uma sala, na ordem de envio.
pub(crate) async fn pending(room: &SdkRoom) -> Vec<LocalEcho> {
    match room.send_queue().subscribe().await {
        Ok((echoes, _)) => echoes,
        Err(error) => {
            log::warn!("fila de {} ilegível: {error}", room.room_id());
            Vec::new()
        }
    }
}

pub(crate) fn send_handle(echo: &LocalEcho) -> &SendHandle {
    match &echo.content {
        LocalEchoContent::Event { send_handle, .. }
        | LocalEchoContent::React { send_handle, .. }
        | LocalEchoContent::Redaction { send_handle, .. } => send_handle,
    }
}

/// Se o provedor recusou o pedido. Token vencido não conta: o SDK reenvia sozinho.
pub(crate) fn refused(echo: &LocalEcho) -> bool {
    match &echo.content {
        LocalEchoContent::Event { send_error, .. } | LocalEchoContent::Redaction { send_error, .. } => {
            send_error.as_ref().is_some_and(|error| !matches!(error, QueueWedgeError::ExpiredAccessToken))
        }
        LocalEchoContent::React { .. } => false,
    }
}

/// Mensagem nova: a única coisa que a pessoa pode tentar de novo ou descartar.
pub(crate) fn is_message(echo: &LocalEcho) -> bool {
    let LocalEchoContent::Event { serialized_event, .. } = &echo.content else { return false };
    match serialized_event.deserialize() {
        Ok(AnyMessageLikeEventContent::RoomMessage(message)) => {
            !matches!(message.relates_to, Some(Relation::Replacement(_)))
        }
        Ok(AnyMessageLikeEventContent::Sticker(_)) | Err(_) => true,
        Ok(_) => false,
    }
}

/// Falha se há uma mensagem recusada na frente: o que entrar na fila agora não sai dela.
pub(crate) async fn check_open(room: &SdkRoom) -> Result<()> {
    if pending(room).await.iter().any(refused) {
        let detail = "há uma mensagem recusada na frente, nesta conversa";
        return Err(Failure::new(FailureKind::Unexpected, detail));
    }
    Ok(())
}

/// Desfaz o que foi recusado e não é mensagem. Atrás de uma mensagem recusada nada sai: o que não é
/// mensagem também é desfeito, e os pedidos que esperavam falham.
async fn clear_refused(session: &Session, room: &SdkRoom, failure: &Failure) {
    let echoes = pending(room).await;
    let blocked = echoes.iter().any(|echo| refused(echo) && is_message(echo));
    for echo in &echoes {
        let waits_behind = blocked && !matches!(echo.content, LocalEchoContent::React { .. });
        if !refused(echo) && !waits_behind {
            continue;
        }
        if !is_message(echo)
            && let Err(error) = send_handle(echo).abort().await
        {
            log::warn!("pedido recusado continua na fila de {}: {error}", room.room_id());
        }
        session.waiters.finish(&echo.transaction_id, Err(failure.clone()));
    }
}

/// Desfaz um pedido que o provedor não consegue atender. Mensagem fica: a pessoa decide.
async fn give_up(session: &Session, room: &SdkRoom, id: &TransactionId, failure: Failure) {
    let echoes = pending(room).await;
    let Some(echo) = echoes.iter().find(|echo| echo.transaction_id == id && !is_message(echo)) else {
        return;
    };
    match send_handle(echo).abort().await {
        Ok(true) => session.waiters.finish(id, Err(failure)),
        Ok(false) => {}
        Err(error) => log::warn!("pedido sem resposta continua na fila de {}: {error}", room.room_id()),
    }
}

/// Confere a fila inteira, na abertura e depois de perder avisos: desfaz as recusas guardadas e
/// responde os pedidos cujo envio já saiu dela.
async fn reconcile(session: &Session) {
    // Antes de ler a fila: o que entrar depois não conta como entregue.
    let waiting = session.waiters.ids();
    let rooms = match session.client.send_queue().local_echoes().await {
        Ok(rooms) => rooms,
        Err(error) => return log::warn!("fila de envio ilegível: {error}"),
    };
    for id in waiting {
        if !rooms.values().flatten().any(|echo| echo.transaction_id == id) {
            session.waiters.finish(&id, Ok(()));
        }
    }
    let failure = Failure::new(FailureKind::Unexpected, "recusado pelo provedor");
    for room in rooms.keys().filter_map(|id| session.client.get_room(id)) {
        clear_refused(session, &room, &failure).await;
    }
}

pub(crate) async fn watch(session: Rc<Session>, mut updates: Receiver<SendQueueUpdate>) {
    reconcile(&session).await;
    // Salas com a fila desligada por um erro passageiro, à espera de religar.
    let mut paused = FuturesUnordered::new();
    let mut failures = HashMap::<OwnedTransactionId, u8>::new();
    loop {
        let update = select! {
            update = updates.recv().fuse() => update,
            room = paused.select_next_some() => {
                let room: SdkRoom = room;
                room.send_queue().set_enabled(true);
                // Em reenvio: o que mostrava a falha volta a "enviando".
                session.stopped.borrow_mut().remove(room.room_id());
                session.timelines.refresh();
                continue;
            }
        };
        let SendQueueUpdate { room_id, update } = match update {
            Ok(update) => update,
            Err(RecvError::Lagged(_)) => {
                reconcile(&session).await;
                continue;
            }
            Err(RecvError::Closed) => return,
        };
        match update {
            RoomSendQueueUpdate::SentEvent { transaction_id, .. }
            | RoomSendQueueUpdate::CancelledLocalEvent { transaction_id } => {
                failures.remove(&transaction_id);
                session.waiters.finish(&transaction_id, Ok(()));
            }
            RoomSendQueueUpdate::SendError { transaction_id, error, is_recoverable } => {
                log::warn!("envio pendente em {room_id}: {error}");
                let Some(room) = session.client.get_room(&room_id) else { continue };
                if is_recoverable {
                    session.stopped.borrow_mut().insert(room_id.clone());
                    if error::kind(&error) == FailureKind::ServerUnavailable {
                        let failed = failures.entry(transaction_id.clone()).or_default();
                        *failed = failed.saturating_add(1);
                        if *failed >= ATTEMPTS {
                            let failure = Failure::new(FailureKind::ServerUnavailable, error.to_string());
                            give_up(&session, &room, &transaction_id, failure).await;
                        }
                    }
                    paused.push(async move {
                        sleep(RESUME).await;
                        room
                    });
                } else {
                    let failure = Failure::new(error::kind(&error), error.to_string());
                    clear_refused(&session, &room, &failure).await;
                    session.waiters.finish(&transaction_id, Err(failure));
                }
            }
            RoomSendQueueUpdate::MediaUpload { .. } => continue,
            RoomSendQueueUpdate::NewLocalEvent(_)
            | RoomSendQueueUpdate::ReplacedLocalEvent { .. }
            | RoomSendQueueUpdate::RetryEvent { .. } => {}
        }
        // Retirar uma reação não muda item nenhum da linha do tempo, só a fila.
        session.timelines.refresh();
        let _ = session.rooms_dirty.unbounded_send(Some(room_id));
    }
}
