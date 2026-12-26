//! Laço do núcleo: um único dono do estado, pedidos concorrentes na mesma thread.

use crate::{
    Config, account, auth,
    auth::Login,
    calls::Calls,
    error::Result,
    people, runtime, security,
    session::{self, Session, StoreRef},
};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures_util::{
    FutureExt, StreamExt,
    future::{AbortHandle, Abortable, LocalBoxFuture},
    select,
    stream::FuturesUnordered,
};
use matrix_sdk::sleep::sleep;
use salve_api::{Command, Event, Failure, FailureKind, Outcome, RequestId, SessionState};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    rc::Rc,
    time::Duration,
};

type Task = LocalBoxFuture<'static, ()>;

pub(crate) struct Ctx {
    pub(crate) config: Config,
    pub(crate) calls: Calls,
    events: UnboundedSender<Event>,
    spawner: UnboundedSender<Task>,
    session: RefCell<Option<Rc<Session>>>,
    /// Entrada em andamento, para `CancelSignIn`.
    signing_in: RefCell<Option<AbortHandle>>,
    /// A conta salva ainda está sendo reaberta.
    restoring: Cell<bool>,
    /// Banco de uma entrada que ainda não virou sessão: apagado se ela falhar ou for cancelada.
    pub(crate) pending_store: RefCell<Option<StoreRef>>,
    /// A conta salva existe mas não pôde ser lida: nada dela pode ser apagado.
    pub(crate) unreadable_record: Cell<bool>,
}

impl Ctx {
    pub(crate) fn event_sender(&self) -> UnboundedSender<Event> {
        self.events.clone()
    }

    pub(crate) fn emit(&self, event: Event) {
        // A interface pode já ter fechado; o núcleo encerra em seguida.
        let _ = self.events.unbounded_send(event);
    }

    /// Roda em paralelo aos pedidos até terminar ou ser abortada.
    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + 'static) -> AbortHandle {
        let (handle, registration) = AbortHandle::new_pair();
        let task = Abortable::new(task, registration);
        let task = Box::pin(async move {
            let _ = task.await;
        });
        let _ = self.spawner.unbounded_send(task);
        handle
    }

    pub(crate) fn session(&self) -> Result<Rc<Session>> {
        self.session
            .borrow()
            .clone()
            .ok_or_else(|| Failure::new(FailureKind::SessionExpired, "nenhuma conta conectada"))
    }

    pub(crate) fn set_session(&self, session: Rc<Session>) {
        let previous = self.session.replace(Some(session));
        if let Some(previous) = previous {
            previous.abort_tasks();
        }
    }

    pub(crate) fn take_session(&self) -> Option<Rc<Session>> {
        self.session.take()
    }

    /// Executa uma entrada de conta que `CancelSignIn` pode interromper.
    async fn sign_in(self: &Rc<Self>, flow: impl Future<Output = Result<Login>>) -> Result<Outcome> {
        if self.restoring.get() || self.session.borrow().is_some() || self.signing_in.borrow().is_some() {
            return Err(Failure::new(FailureKind::Unexpected, "já há uma conta ou entrada em uso"));
        }
        let (handle, registration) = AbortHandle::new_pair();
        self.signing_in.replace(Some(handle));
        self.emit(Event::Session(SessionState::SigningIn));
        let login = match Abortable::new(flow, registration).await {
            Ok(login) => login,
            Err(_) => Err(Failure::new(FailureKind::Cancelled, "entrada cancelada")),
        };
        // Com a sessão em mãos a ativação não é mais interrompida, para não ficar pela metade.
        let activated = login.is_ok();
        let result = match login {
            Ok(login) => session::activate(self, login.client, login.record, true).await,
            Err(failure) => Err(failure),
        };
        let store = self.pending_store.take();
        if result.is_err() {
            // Só a ativação grava o registro; uma entrada recusada não pode apagar o anterior.
            if activated {
                session::forget_record(self);
            }
            if let Some(store) = store {
                session::wipe_store(self, &store).await;
            }
        }
        self.signing_in.take();
        if let Err(failure) = &result {
            let reason = (failure.kind != FailureKind::Cancelled).then(|| failure.clone());
            self.emit(Event::Session(SessionState::SignedOut { reason }));
        }
        result.map(|()| Outcome::Done)
    }

    fn cancel_sign_in(&self) {
        if let Some(handle) = self.signing_in.borrow().as_ref() {
            handle.abort();
        }
    }
}

/// Garante exatamente um `Finished` por pedido, mesmo se a tarefa for descartada.
struct Reply {
    request: RequestId,
    events: UnboundedSender<Event>,
    sent: bool,
}

impl Reply {
    fn finish(mut self, result: Result<Outcome>) {
        self.sent = true;
        let _ = self.events.unbounded_send(Event::Finished { request: self.request, result });
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if !self.sent {
            let failure = Failure::new(FailureKind::Cancelled, "pedido interrompido");
            let _ =
                self.events.unbounded_send(Event::Finished { request: self.request, result: Err(failure) });
        }
    }
}

/// Pedido de encerramento: recebe o aviso de que terminou.
pub(crate) type Quit = std::sync::mpsc::Sender<()>;

/// Tempo dado aos pedidos já aceitos antes de parar, para um envio chegar à fila persistente.
const SETTLE: Duration = Duration::from_millis(400);

pub(crate) async fn run(
    mut config: Config,
    mut commands: UnboundedReceiver<(RequestId, Command)>,
    events: UnboundedSender<Event>,
    mut quit: UnboundedReceiver<Quit>,
) {
    let (spawner, mut spawned) = mpsc::unbounded::<Task>();
    let secrets = std::sync::Arc::clone(&config.secrets);
    let (calls, call_loop) = Calls::new(config.calls.take(), events.clone(), secrets);
    let ctx = Rc::new(Ctx {
        config,
        calls,
        events: events.clone(),
        spawner,
        session: RefCell::new(None),
        signing_in: RefCell::new(None),
        restoring: Cell::new(false),
        pending_store: RefCell::new(None),
        unreadable_record: Cell::new(false),
    });

    #[cfg(target_family = "wasm")]
    let locked_out = {
        let name = format!("salve-account-{}", ctx.config.data_dir.display());
        let got = runtime::browser::resolve(runtime::browser::acquire_tab_lock(&name)).await;
        got.and_then(|value| value.as_bool()) == Some(false)
    };
    #[cfg(not(target_family = "wasm"))]
    let locked_out = false;

    let mut tasks = FuturesUnordered::<Task>::new();
    tasks.extend(call_loop);
    if locked_out {
        ctx.emit(Event::Session(SessionState::SignedOut { reason: Some(tab_locked()) }));
    } else if let Some(record) = auth::saved_account(&ctx) {
        // Lido antes do primeiro pedido: uma entrada nova não pode disputar com a restauração.
        ctx.restoring.set(true);
        let ctx = Rc::clone(&ctx);
        tasks.push(Box::pin(async move {
            auth::restore(&ctx, record).await;
            ctx.restoring.set(false);
        }));
    }

    let request_task = |ctx: &Rc<Ctx>, request: RequestId, command: Command| -> Task {
        let reply = Reply { request, events: events.clone(), sent: false };
        let ctx = Rc::clone(ctx);
        Box::pin(async move {
            let result = if locked_out { Err(tab_locked()) } else { execute(&ctx, command).await };
            reply.finish(result);
        })
    };

    let mut finished = None;
    loop {
        select! {
            command = commands.next() => {
                let Some((request, command)) = command else { break };
                tasks.push(request_task(&ctx, request, command));
            }
            done = quit.select_next_some() => {
                // O que a interface pediu antes de fechar ainda é atendido.
                while let Some(Some((request, command))) = commands.next().now_or_never() {
                    tasks.push(request_task(&ctx, request, command));
                }
                finished = Some(done);
                break;
            }
            task = spawned.next() => {
                if let Some(task) = task {
                    tasks.push(task);
                }
            }
            () = tasks.select_next_some() => {}
        }
    }

    // A interface soltou o núcleo: sai da chamada e para a sincronização sem apagar a sessão.
    let quitting = finished.is_some();
    let leaving = async {
        ctx.calls.detach().await;
        if quitting {
            sleep(SETTLE).await;
        }
    }
    .fuse();
    futures_util::pin_mut!(leaving);
    loop {
        select! {
            () = leaving => break,
            task = spawned.next() => {
                if let Some(task) = task {
                    tasks.push(task);
                }
            }
            () = tasks.select_next_some() => {}
        }
    }
    if let Some(session) = ctx.take_session() {
        session.shutdown().await;
    }
    if let Some(done) = finished {
        // Quem pediu pode ter desistido de esperar.
        let _ = done.send(());
    }
}

fn tab_locked() -> Failure {
    Failure::new(FailureKind::Storage, runtime::TAB_LOCKED)
}

async fn execute(ctx: &Rc<Ctx>, command: Command) -> Result<Outcome> {
    use Command as C;
    match command {
        C::DiscoverProvider { server } => auth::discover(ctx, &server).await.map(Outcome::Provider),
        C::SignInWithPassword { server, user, password } => {
            ctx.sign_in(auth::with_password(ctx, &server, &user, password)).await
        }
        C::SignInWithBrowser { server, register } => {
            ctx.sign_in(auth::with_browser(ctx, &server, register)).await
        }
        C::Register { server, user, password, token } => {
            ctx.sign_in(auth::register(ctx, &server, &user, password, token.as_deref())).await
        }
        C::CancelSignIn => {
            ctx.cancel_sign_in();
            Ok(Outcome::Done)
        }
        C::SignOut => auth::sign_out(ctx).await,

        C::SetDisplayName(name) => account::set_display_name(ctx, &name).await,
        C::SetAvatar(avatar) => account::set_avatar(ctx, avatar).await,
        C::RenameDevice { device, name } => account::rename_device(ctx, &device, &name).await,

        C::StartVerification { with } => security::start(&*ctx.session()?, with).await,
        C::AcceptVerification(id) => security::accept(&*ctx.session()?, &id).await,
        C::ConfirmVerification { id, matches } => security::confirm(&*ctx.session()?, &id, matches).await,
        C::CancelVerification(id) => security::cancel(ctx, &*ctx.session()?, &id).await,
        C::EnableRecovery => security::enable_recovery(&*ctx.session()?).await,
        C::Recover { key } => security::recover(&*ctx.session()?, key).await,

        C::FindPeople { query } => people::find(&*ctx.session()?, &query).await,
        C::StartDirect(user) => people::start_direct(&*ctx.session()?, &user).await,
        C::CreateGroup { name, avatar, invite } => {
            people::create_group(&*ctx.session()?, &name, avatar, &invite).await
        }
        C::CreateCommunity { name, avatar, with_default_channels } => {
            let session = ctx.session()?;
            let defaults = with_default_channels.then_some(&ctx.config.default_channels);
            session.create_community(&name, avatar, defaults).await
        }
        C::CreateCategory { community, name } => ctx.session()?.create_category(&community, &name).await,
        C::CreateChannel { community, category, name, kind, access } => {
            let session = ctx.session()?;
            session.create_channel(&community, category.as_ref(), &name, kind, access).await
        }
        C::Join(room) => ctx.session()?.join(&room).await,
        C::JoinByAddress(address) => ctx.session()?.join_address(&address).await,
        C::Leave(room) => ctx.session()?.leave(&room).await,
        C::MakeInviteLink(room) => ctx.session()?.invite_link(&room).await,
        C::Invite { room, users } => ctx.session()?.invite(&room, &users).await,
        C::UpdateRoom { room, name, topic, access } => {
            ctx.session()?.update_room(&room, name, topic, access).await
        }
        C::SetRoomAvatar { room, image } => ctx.session()?.set_room_avatar(&room, image).await,
        C::EnableEncryption(room) => ctx.session()?.enable_encryption(&room).await,
        C::SetHistoryAccess { room, history } => ctx.session()?.set_history_access(&room, history).await,
        C::SetNotifications { room, mode } => ctx.session()?.set_notifications(&room, mode).await,
        C::SetFavourite { room, favourite } => ctx.session()?.set_favourite(&room, favourite).await,
        C::SetUnread { room, unread } => ctx.session()?.set_unread(&room, unread).await,
        C::Report { room, event, reason } => ctx.session()?.report(&room, event.as_ref(), &reason).await,
        C::SetIgnored { user, ignored } => people::set_ignored(&ctx.session()?, &user, ignored).await,
        C::LoadProfile(user) => people::load_profile(&*ctx.session()?, &user).await,
        C::WatchMembers(room) => ctx.session()?.watch_members(ctx, &room),
        C::UnwatchMembers(room) => ctx.session()?.unwatch_members(&room),
        C::SetRole { room, user, role } => ctx.session()?.set_role(&room, &user, role).await,
        C::Kick { room, user, reason } => ctx.session()?.kick(&room, &user, reason.as_deref()).await,
        C::Ban { room, user, reason } => ctx.session()?.ban(&room, &user, reason.as_deref()).await,
        C::Unban { room, user } => ctx.session()?.unban(&room, &user).await,

        C::OpenTimeline(room) => ctx.session()?.open_timeline(ctx, &room).await,
        C::CloseTimeline(room) => ctx.session()?.close_timeline(&room).await,
        C::LoadOlder(room) => ctx.session()?.load_older(&room).await,
        C::LoadNewer(room) => ctx.session()?.load_newer(ctx, &room).await,
        C::FocusMessage { room, event } => ctx.session()?.focus_message(ctx, &room, &event).await,
        C::FocusLatest(room) => ctx.session()?.focus_latest(ctx, &room).await,
        C::SearchMessages { room, query, from } => {
            ctx.session()?.search_messages(&room, &query, from.as_deref()).await
        }
        C::LoadPinned(room) => ctx.session()?.load_pinned(&room).await,
        C::SetPinned { room, event, pinned } => ctx.session()?.set_pinned(&room, &event, pinned).await,
        C::MakeMessageLink { room, event } => ctx.session()?.message_link(&room, &event).await,
        C::Forward { from, message, to } => ctx.session()?.forward(ctx, &from, &message, &to).await,
        C::MarkRead(room) => ctx.session()?.mark_read(&room).await,
        C::SetTyping { room, typing } => ctx.session()?.set_typing(&room, typing).await,
        C::SendText { room, text, mentions, reply_to } => {
            ctx.session()?.send_text(ctx, &room, &text, &mentions, reply_to.as_ref()).await
        }
        C::SendFile { room, file, caption, reply_to } => {
            let session = ctx.session()?;
            session.send_file(ctx, &room, file, caption.as_deref(), reply_to.as_ref()).await
        }
        C::SendVoice { room, recording, reply_to } => {
            ctx.session()?.send_voice(ctx, &room, recording, reply_to.as_ref()).await
        }
        C::EditMessage { room, message, text, mentions } => {
            ctx.session()?.edit_message(&room, &message, &text, &mentions).await
        }
        C::DeleteMessage { room, message, reason } => {
            ctx.session()?.delete_message(&room, &message, reason.as_deref()).await
        }
        C::ToggleReaction { room, message, key } => {
            ctx.session()?.toggle_reaction(&room, &message, &key).await
        }
        C::RetrySend { room, message } => ctx.session()?.retry_send(&room, &message).await,
        C::DiscardFailed { room, message } => ctx.session()?.discard_failed(&room, &message).await,
        C::LoadMedia(id) => ctx.session()?.load_media(&id).await,

        command @ (C::JoinCall { .. }
        | C::LeaveCall
        | C::DeclineCall(_)
        | C::SetMicrophone(_)
        | C::SetCamera(_)
        | C::SetDeafened(_)
        | C::RefreshShareSources
        | C::StartShare { .. }
        | C::StopShare
        | C::Watch(_)
        | C::StopWatching
        | C::SetParticipantVolume { .. }
        | C::SetShareVolume { .. }
        | C::RefreshMediaDevices
        | C::SelectMicrophone(_)
        | C::SelectSpeaker(_)
        | C::SelectCamera(_)) => ctx.calls.handle(command).await,
    }
}
