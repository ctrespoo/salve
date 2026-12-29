//! Core event loop. One owner manages the state while executing concurrent requests on the same thread.

use crate::{
    Config, account, auth,
    auth::Login,
    calls::Calls,
    error::Result,
    people, security,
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
    pub(crate) privacy: Rc<Cell<salve_api::ChatPrivacy>>,
    events: UnboundedSender<Event>,
    spawner: UnboundedSender<Task>,
    session: RefCell<Option<Rc<Session>>>,
    /// Current sign-in operation for `CancelSignIn`.
    signing_in: RefCell<Option<AbortHandle>>,
    /// The saved session is still being restored.
    restoring: Cell<bool>,
    /// Temporary store for an incomplete sign-in. Remove it if sign-in fails or is cancelled.
    pub(crate) pending_store: RefCell<Option<StoreRef>>,
    /// A saved account exists but could not be read. Preserve all of its data.
    pub(crate) unreadable_record: Cell<bool>,
}

impl Ctx {
    pub(crate) fn event_sender(&self) -> UnboundedSender<Event> {
        self.events.clone()
    }

    pub(crate) fn emit(&self, event: Event) {
        // The interface may already have closed. The core will shut down next.
        let _ = self.events.unbounded_send(event);
    }

    /// Run alongside command processing until completion or cancellation.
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
            .ok_or_else(|| Failure::new(FailureKind::SessionExpired, "No account signed in"))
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

    /// Run a sign-in operation that `CancelSignIn` can interrupt.
    async fn sign_in(self: &Rc<Self>, flow: impl Future<Output = Result<Login>>) -> Result<Outcome> {
        if self.restoring.get() || self.session.borrow().is_some() || self.signing_in.borrow().is_some() {
            return Err(Failure::new(FailureKind::Unexpected, "An account or a sign-in is already active"));
        }
        let (handle, registration) = AbortHandle::new_pair();
        self.signing_in.replace(Some(handle));
        self.emit(Event::Session(SessionState::SigningIn));
        let login = match Abortable::new(flow, registration).await {
            Ok(login) => login,
            Err(_) => Err(Failure::new(FailureKind::Cancelled, "Sign-in canceled")),
        };
        // Finish activating an established session to avoid leaving it partially initialized.
        let activated = login.is_ok();
        let result = match login {
            Ok(login) => session::activate(self, login.client, login.record, true).await,
            Err(failure) => Err(failure),
        };
        let store = self.pending_store.take();
        if result.is_err() {
            // Only activation writes the record. A failed sign-in must leave the previous one intact.
            if activated {
                session::forget_record(self);
            }
            if let Some(store) = store {
                session::wipe_store(self, &store).await;
                #[cfg(not(target_family = "wasm"))]
                if !activated {
                    self.sweep_store(store);
                }
            }
        }
        self.signing_in.take();
        if let Err(failure) = &result {
            let reason = (failure.kind != FailureKind::Cancelled).then(|| failure.clone());
            self.emit(Event::Session(SessionState::SignedOut { reason }));
        }
        result.map(|()| Outcome::Done)
    }

    /// A database call already running on a blocking thread outlives the canceled sign-in and can
    /// recreate the directory. Every sign-in uses a new one, so removing it later is safe.
    #[cfg(not(target_family = "wasm"))]
    fn sweep_store(self: &Rc<Self>, store: session::StoreRef) {
        let ctx = Rc::clone(self);
        self.spawn(async move {
            for _ in 0..STORE_SWEEPS {
                sleep(STORE_SWEEP_INTERVAL).await;
                session::wipe_store(&ctx, &store).await;
            }
        });
    }

    fn cancel_sign_in(&self) {
        if let Some(handle) = self.signing_in.borrow().as_ref() {
            handle.abort();
        }
    }
}

/// Send exactly one `Finished` per request even when its task is dropped.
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
            let failure = Failure::new(FailureKind::Cancelled, "Request canceled");
            let _ =
                self.events.unbounded_send(Event::Finished { request: self.request, result: Err(failure) });
        }
    }
}

/// Shutdown request with a completion sender.
pub(crate) type Quit = std::sync::mpsc::Sender<()>;

/// Outlast interrupted database calls, including key derivation on a slow machine.
#[cfg(not(target_family = "wasm"))]
const STORE_SWEEPS: usize = 30;
#[cfg(not(target_family = "wasm"))]
const STORE_SWEEP_INTERVAL: Duration = Duration::from_secs(1);

/// Give accepted commands time to reach the persistent send queue before shutdown.
const SETTLE: Duration = Duration::from_millis(400);

pub(crate) async fn run(
    mut config: Config,
    mut commands: UnboundedReceiver<(RequestId, Command)>,
    events: UnboundedSender<Event>,
    mut quit: UnboundedReceiver<Quit>,
) -> Option<Quit> {
    let (spawner, mut spawned) = mpsc::unbounded::<Task>();
    let secrets = std::sync::Arc::clone(&config.secrets);
    let (calls, call_loop) = Calls::new(config.calls.take(), events.clone(), secrets);
    let ctx = Rc::new(Ctx {
        privacy: Rc::new(Cell::new(config.privacy)),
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
        use crate::runtime::browser;
        let name = format!("salve-account-{}", ctx.config.data_dir.display());
        let got = browser::resolve(browser::acquire_tab_lock(&name)).await;
        got.and_then(|value| value.as_bool()) == Some(false)
    };
    #[cfg(not(target_family = "wasm"))]
    let locked_out = false;

    let mut tasks = FuturesUnordered::<Task>::new();
    tasks.extend(call_loop);
    if locked_out {
        ctx.emit(Event::Session(SessionState::SignedOut { reason: Some(tab_locked()) }));
    } else if let Some(record) = auth::saved_account(&ctx) {
        // Read before processing requests to avoid racing a new sign-in with restoration.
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
                // Drain commands the interface sent before closing.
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

    // The interface dropped its connection. Leave the call and stop sync while preserving the session.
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
    finished
}

fn tab_locked() -> Failure {
    Failure::new(FailureKind::OpenInAnotherTab, "Another tab holds the account lock")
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
        C::UploadProfileImage { slot, file } => {
            crate::profile_media::upload(&*ctx.session()?, slot, file).await
        }
        C::LoadProfileImage { slot, id } => crate::profile_media::load(&*ctx.session()?, slot, &id).await,
        C::RefreshSecurity => {
            let _ = ctx.session()?.security_dirty.unbounded_send(());
            Ok(Outcome::Done)
        }
        C::SignOutDevice { device, password } => {
            account::sign_out_device(ctx, &device, password.as_ref()).await
        }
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
        C::CreateCommunity { name, avatar, default_channels } => {
            ctx.session()?.create_community(&name, avatar, default_channels.as_ref()).await
        }
        C::OrganizeSpace { community, change } => ctx.session()?.organize_space(&community, change).await,
        C::CreateCategory { community, name } => ctx.session()?.create_category(&community, &name).await,
        C::CreateChannel { community, category, name, kind, access } => {
            let session = ctx.session()?;
            session.create_channel(&community, category.as_ref(), &name, kind, access).await
        }
        C::Join(room) => ctx.session()?.join(&room).await,
        C::ManageDirectory { room, change } => ctx.session()?.manage_directory(&room, change).await,
        C::BrowseDirectory { query, from } => ctx.session()?.browse_directory(&query, from.as_deref()).await,
        C::SetInviteRequest { room, requested } => ctx.session()?.set_invite_request(&room, requested).await,
        C::RespondToRequest { room, user, accept } => {
            ctx.session()?.respond_to_request(&room, &user, accept).await
        }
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
        C::SetRoomNickname { room, name } => ctx.session()?.set_nickname(&room, &name).await,
        C::KeywordAlerts(change) => crate::keywords::apply(&*ctx.session()?, change).await,
        C::SetNotifications { room, mode } => ctx.session()?.set_notifications(&room, mode).await,
        C::SetFavourite { room, favourite } => ctx.session()?.set_favourite(&room, favourite).await,
        C::SetArchived { room, archived } => {
            ctx.session()?.set_chat_tag(&room, crate::rooms::ARCHIVED, archived).await
        }
        C::SetChatPinned { room, pinned } => {
            ctx.session()?.set_chat_tag(&room, crate::rooms::PINNED_CHAT, pinned).await
        }
        C::EditChatList { list, add, remove } => ctx.session()?.edit_chat_list(&list, &add, &remove).await,
        C::SetUnread { room, unread } => ctx.session()?.set_unread(&room, unread).await,
        C::Report { room, event, reason } => ctx.session()?.report(&room, event.as_ref(), &reason).await,
        C::SetContact { user, saved } => ctx.session()?.set_contact(&user, saved).await,
        C::SetIgnored { user, ignored } => people::set_ignored(&ctx.session()?, &user, ignored).await,
        C::SetSocialSharing(settings) => ctx.session()?.save_sharing(ctx, settings),
        C::SocialFocus { foreground, targets } => ctx.session()?.social.focus(foreground, &targets),
        C::SetPresence { mode, status } => {
            let session = ctx.session()?;
            session.presence.set(&session.social, mode, status).await
        }
        C::LoadProfileStyle => crate::profile::load(&*ctx.session()?).await,
        C::LoadDeviceStyle => crate::profile::local(&*ctx.session()?).await.map(Outcome::DeviceStyle),
        C::SetDeviceStyle(style) => crate::profile::save_local(&*ctx.session()?, style).await,
        C::SetProfileStyle(style) => crate::profile::save(&*ctx.session()?, style).await,
        C::LoadProfile(user) => people::load_profile(&*ctx.session()?, &user).await,
        C::WatchRecognition(member) => crate::recognition::watch(ctx, &ctx.session()?, member),
        C::UpdateRecognition { member, expected, change } => {
            crate::recognition::edit(&*ctx.session()?, &member, &expected, change).await
        }
        C::WatchMembers(room) => ctx.session()?.watch_members(ctx, &room),
        C::UnwatchMembers(room) => ctx.session()?.unwatch_members(&room),
        C::SetRole { room, user, role } => ctx.session()?.set_role(&room, &user, role).await,
        C::Kick { room, user, reason } => ctx.session()?.kick(&room, &user, reason.as_deref()).await,
        C::Ban { room, user, reason } => ctx.session()?.ban(&room, &user, reason.as_deref()).await,
        C::Unban { room, user } => ctx.session()?.unban(&room, &user).await,

        C::LoadTextDrafts => ctx.session()?.load_text_drafts().await,
        C::SaveTextDraft(draft) => ctx.session()?.save_text_draft(draft).await,
        C::OpenTimeline(room) => ctx.session()?.open_timeline(ctx, &room).await,
        C::CloseTimeline(room) => ctx.session()?.close_timeline(&room).await,
        C::ListThreads { room, filter, from } => {
            ctx.session()?.list_threads(&room, filter, from.as_deref()).await
        }
        C::OpenThread(id) => ctx.session()?.open_thread(ctx, &id).await,
        C::LoadThreadHistory(id) => ctx.session()?.thread_history(&id).await,
        C::CloseThread(id) => ctx.session()?.close_thread(&id),
        C::ReplyInThread { thread, text } => ctx.session()?.reply_in_thread(&thread, &text).await,
        C::ReadThread { thread, event } => ctx.session()?.read_thread(&thread, &event).await,
        C::LoadOlder(room) => ctx.session()?.load_older(&room).await,
        C::LoadNewer(room) => ctx.session()?.load_newer(ctx, &room).await,
        C::FocusMessage { room, event } => ctx.session()?.focus_message(ctx, &room, &event).await,
        C::FocusLatest(room) => ctx.session()?.focus_latest(ctx, &room).await,
        C::FindMessages(request) => ctx.session()?.find_messages(request).await,
        C::SearchMessages { room, query, from } => {
            ctx.session()?.search_messages(&room, crate::search::Query::Text(&query), from.as_deref()).await
        }
        C::BrowseShared { room, filter, from } => {
            ctx.session()?.search_messages(&room, crate::search::Query::Shared(filter), from.as_deref()).await
        }
        C::LoadActivity { from } => ctx.session()?.activity(from).await,
        C::LoadBookmarks { room, from } => ctx.session()?.load_bookmarks(&room, from.as_deref()).await,
        C::SetBookmarks { room, events, saved } => ctx.session()?.set_bookmarks(&room, &events, saved).await,
        C::FindByDate { room, timestamp_ms } => ctx.session()?.find_by_date(&room, timestamp_ms).await,
        C::LoadPinned(room) => ctx.session()?.load_pinned(&room).await,
        C::SetPinned { room, event, pinned } => ctx.session()?.set_pinned(&room, &event, pinned).await,
        C::MakeMessageLink { room, event } => ctx.session()?.message_link(&room, &event).await,
        C::Forward { from, messages, to } => ctx.session()?.forward(ctx, &from, &messages, &to).await,
        C::SetChatPrivacy(options) => {
            ctx.privacy.set(options);
            Ok(Outcome::Done)
        }
        C::CreatePoll { room, poll } => ctx.session()?.create_poll(ctx, &room, poll).await,
        C::Vote { room, event, answers } => ctx.session()?.vote(&room, &event, &answers).await,
        C::EndPoll { room, event, fallback } => ctx.session()?.end_poll(&room, &event, &fallback).await,
        C::ReadThrough { room, event } => ctx.session()?.read_through(&room, &event).await,
        C::MarkRead(room) => ctx.session()?.mark_read(&room).await,
        C::SetTyping { room, typing } => ctx.session()?.set_typing(&room, typing).await,
        C::SendText { room, text, mentions, reply_to } => {
            ctx.session()?
                .send_line(ctx, &room, crate::messages::Line::Text(&text, &mentions), reply_to.as_ref())
                .await
        }
        C::SendEmote { room, text, mentions, reply_to } => {
            ctx.session()?
                .send_line(ctx, &room, crate::messages::Line::Emote(&text, &mentions), reply_to.as_ref())
                .await
        }
        C::SendLocation { room, place, reply_to } => {
            ctx.session()?
                .send_line(ctx, &room, crate::messages::Line::Location(&place), reply_to.as_ref())
                .await
        }
        C::SendFile { room, file, caption, reply_to } => {
            let session = ctx.session()?;
            session.send_file(ctx, &room, file, caption.as_deref(), reply_to.as_ref()).await
        }
        C::LoadStickerPacks(room) => ctx.session()?.sticker_packs(&room).await,
        C::SetStickerPackEnabled { room, pack, enabled } => {
            ctx.session()?.enable_sticker_pack(&room, &pack, enabled).await
        }
        C::SendSticker { room, source, reply_to } => {
            ctx.session()?.send_sticker(ctx, &room, source, reply_to.as_ref()).await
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
        | C::SetMicrophoneProcessing(_)
        | C::PushToTalk { .. }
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
