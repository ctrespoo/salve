//! Manage pending sends and their outcomes. Keep rejected messages for user intervention and roll back
//! other operations so the queue can advance.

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

/// Delay before restarting a room queue after a transient error.
const RESUME: Duration = Duration::from_secs(5);
/// Limit consecutive failures for non-message operations so a stuck reaction cannot block all later sends.
const ATTEMPTS: u8 = 3;

/// UI requests awaiting a response from the provider.
#[derive(Default)]
pub(crate) struct Waiters(RefCell<HashMap<OwnedTransactionId, Vec<oneshot::Sender<Result<()>>>>>);

impl Waiters {
    /// Register immediately after enqueueing, without yielding, to avoid missing the outcome.
    pub(crate) fn wait(&self, handle: &SendHandle) -> impl Future<Output = Result<()>> + use<> {
        let (done, outcome) = oneshot::channel();
        // Two edits to a pending message wait for the same send.
        self.0.borrow_mut().entry(handle.transaction_id().to_owned()).or_default().push(done);
        async move {
            let closed = |_| Err(Failure::new(FailureKind::Cancelled, "Signed out"));
            outcome.await.unwrap_or_else(closed)
        }
    }

    fn finish(&self, id: &TransactionId, result: Result<()>) {
        for done in self.0.borrow_mut().remove(id).unwrap_or_default() {
            // The caller may have been canceled.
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

/// Local room state and the handles that keep its subscription alive.
pub(crate) async fn event_cache(
    room: &SdkRoom,
) -> matrix_sdk::event_cache::Result<(RoomEventCache, Arc<EventCacheDropHandles>)> {
    let client = room.client();
    let cache = client
        .event_cache()
        .ok_or_else(|| EventCacheError::RoomNotFound { room_id: room.room_id().to_owned() })?;
    cache.room(room.room_id()).await
}

/// Queued room operations in send order.
pub(crate) async fn pending(room: &SdkRoom) -> Vec<LocalEcho> {
    match room.send_queue().subscribe().await {
        Ok((echoes, _)) => echoes,
        Err(error) => {
            log::warn!(error:? = error; "Could not read room queue");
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

/// The SDK retries expired tokens automatically. Exclude these from provider rejections.
pub(crate) fn refused(echo: &LocalEcho) -> bool {
    match &echo.content {
        LocalEchoContent::Event { send_error, .. } | LocalEchoContent::Redaction { send_error, .. } => {
            send_error.as_ref().is_some_and(|error| !matches!(error, QueueWedgeError::ExpiredAccessToken))
        }
        LocalEchoContent::React { .. } => false,
    }
}

/// Only new messages can be retried or discarded by the user.
pub(crate) fn is_message(echo: &LocalEcho) -> bool {
    let LocalEchoContent::Event { serialized_event, .. } = &echo.content else { return false };
    match serialized_event.deserialize() {
        Ok(AnyMessageLikeEventContent::RoomMessage(message)) => {
            !matches!(message.relates_to, Some(Relation::Replacement(_)))
        }
        Ok(AnyMessageLikeEventContent::UnstablePollStart(
            matrix_sdk::ruma::events::poll::unstable_start::UnstablePollStartEventContent::New(_),
        ))
        | Ok(AnyMessageLikeEventContent::Sticker(_))
        | Err(_) => true,
        Ok(_) => false,
    }
}

/// Fail if a rejected message would block every new operation.
pub(crate) async fn check_open(room: &SdkRoom) -> Result<()> {
    if pending(room).await.iter().any(refused) {
        let detail = "A rejected message is blocking this room's queue";
        return Err(Failure::new(FailureKind::Unexpected, detail));
    }
    Ok(())
}

/// Roll back rejected non-message operations, including those blocked by a rejected message. Fail their
/// waiting requests.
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
            log::warn!(error:? = error; "Rejected request is still in the queue");
        }
        session.waiters.finish(&echo.transaction_id, Err(failure.clone()));
    }
}

/// Roll back a rejected request unless the user needs to decide what to do with the message.
async fn give_up(session: &Session, room: &SdkRoom, id: &TransactionId, failure: Failure) {
    let echoes = pending(room).await;
    let Some(echo) = echoes.iter().find(|echo| echo.transaction_id == id && !is_message(echo)) else {
        return;
    };
    match send_handle(echo).abort().await {
        Ok(true) => session.waiters.finish(id, Err(failure)),
        Ok(false) => {}
        Err(error) => log::warn!(error:? = error; "Unanswered request is still in the queue"),
    }
}

/// Reconcile the queue at startup and after missed updates. Handle stored rejections and complete requests
/// that left the queue.
async fn reconcile(session: &Session) {
    // Snapshot pending IDs first to avoid treating newly queued operations as delivered.
    let waiting = session.waiters.ids();
    let rooms = match session.client.send_queue().local_echoes().await {
        Ok(rooms) => rooms,
        Err(error) => return log::warn!(error:? = error; "Could not read send queue"),
    };
    for id in waiting {
        if !rooms.values().flatten().any(|echo| echo.transaction_id == id) {
            session.waiters.finish(&id, Ok(()));
        }
    }
    let failure = Failure::new(FailureKind::Unexpected, "Rejected by the provider");
    for room in rooms.keys().filter_map(|id| session.client.get_room(id)) {
        clear_refused(session, &room, &failure).await;
    }
}

pub(crate) async fn watch(session: Rc<Session>, mut updates: Receiver<SendQueueUpdate>) {
    reconcile(&session).await;
    // Rooms waiting to resume after a transient queue error.
    let mut paused = FuturesUnordered::new();
    let mut failures = HashMap::<OwnedTransactionId, u8>::new();
    loop {
        let update = select! {
            update = updates.recv().fuse() => update,
            room = paused.select_next_some() => {
                let room: SdkRoom = room;
                room.send_queue().set_enabled(true);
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
                session.stopped.borrow_mut().remove(&room_id);
                session.waiters.finish(&transaction_id, Ok(()));
            }
            RoomSendQueueUpdate::SendError { transaction_id, error, is_recoverable } => {
                log::warn!(error:? = error; "Could not resume pending send");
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
        // Removing a reaction can update only the queue without changing timeline items.
        session.timelines.refresh();
        let _ = session.rooms_dirty.unbounded_send(Some(room_id));
    }
}
