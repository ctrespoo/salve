//! Open timelines and conversion from SDK items to API types.

use crate::{
    actor::Ctx,
    error::{self, Result},
    formatted::{self, Names, Style},
    manage::{parse_event, parse_room},
    mentions, queue, reaction,
    rooms::{self, now_ms},
    session::Session,
};
use futures_channel::mpsc::{self, UnboundedSender};
use futures_util::{
    FutureExt, StreamExt,
    future::{self, AbortHandle, OptionFuture},
    lock::Mutex,
    pin_mut, select,
};
use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        EventId, OwnedEventId, OwnedRoomId, OwnedUserId, UserId,
        api::client::receipt::create_receipt::v3::ReceiptType,
        events::{
            AnySyncMessageLikeEvent, AnySyncTimelineEvent, Mentions, RedactContent,
            RedactedStateEventContent, StateEventContentChange, StaticStateEventContent,
            relation::RelationType,
            room::{
                MediaSource,
                message::{MessageType, Relation},
            },
        },
    },
    sleep::sleep,
};
use matrix_sdk_ui::{
    eyeball_im::Vector,
    timeline::{
        AnyOtherStateEventContentChange, EmbeddedEvent, EventSendState, EventTimelineItem, MembershipChange,
        MsgLikeKind, Profile, RoomExt, Timeline, TimelineDetails, TimelineEventFocusThreadMode,
        TimelineFocus, TimelineItem as SdkItem, TimelineItemContent, TimelineItemKind, VirtualTimelineItem,
    },
};
use salve_api::{
    Body, CallOutcome, Change, Delivery, Event, Failure, FailureKind, History, Media, Message, MessageId,
    Notice, Outcome, Person, PreviewContent, Reaction, Reply, RoomId, TimelineItem, UserId as PersonId,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    pin::pin,
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::watch;

pub(crate) mod call;
mod receipts;
mod threads;

enum View {
    Live,
    Context(OwnedEventId),
    Thread(OwnedEventId),
}

impl View {
    fn focus(&self) -> Option<&EventId> {
        match self {
            Self::Context(event) => Some(event),
            Self::Live | Self::Thread(_) => None,
        }
    }
}

const PAGE: u16 = 30;
/// Reply targets fetched at once.
const REPLY_FETCHES: usize = 4;
/// Maximum history requests per action.
const ROUNDS: u8 = 6;
const COALESCE: Duration = Duration::from_millis(50);
/// Longest wait for a sent message to appear.
const ECHO: Duration = Duration::from_secs(2);
/// Messages to load around a focused event.
const CONTEXT: u16 = 40;

/// Messages from this account in the last snapshot sent to the UI. None before the first one.
type Mine = Option<HashSet<MessageId>>;

pub(crate) struct Open {
    timeline: Rc<Timeline>,
    view: View,
    receipt_dirty: Cell<bool>,
    history: RefCell<History>,
    newer: RefCell<History>,
    refresh: UnboundedSender<()>,
    mine: watch::Sender<Mine>,
    task: RefCell<Option<AbortHandle>>,
}

#[derive(Default)]
pub(crate) struct Timelines {
    open: RefCell<HashMap<OwnedRoomId, Rc<Open>>>,
    threads: RefCell<HashMap<OwnedRoomId, Rc<Open>>>,
    loading_threads: RefCell<HashMap<OwnedRoomId, (salve_api::EventId, AbortHandle)>>,
    /// Jumps still waiting for the provider.
    focusing: RefCell<HashMap<OwnedRoomId, AbortHandle>>,
    /// Callers requesting a room that is opening wait for it to become ready.
    opening: Mutex<()>,
    built: Cell<u32>,
}

impl Timelines {
    pub(crate) fn clear(&self) {
        for (_, (_, pending)) in self.loading_threads.borrow_mut().drain() {
            pending.abort();
        }
        for (_, pending) in self.focusing.borrow_mut().drain() {
            pending.abort();
        }
        // The task holds a reference to its own `Open`. Abort it explicitly on close.
        for map in [&self.open, &self.threads] {
            for (_, open) in map.borrow_mut().drain() {
                abort(&open);
            }
        }
    }

    pub(crate) fn remove(&self, room: &matrix_sdk::ruma::RoomId) {
        if let Some((_, pending)) = self.loading_threads.borrow_mut().remove(room) {
            pending.abort();
        }
        self.cancel_focus(room);
        for map in [&self.open, &self.threads] {
            if let Some(open) = map.borrow_mut().remove(room) {
                abort(&open);
            }
        }
    }

    fn cancel_focus(&self, room: &matrix_sdk::ruma::RoomId) {
        if let Some(pending) = self.focusing.borrow_mut().remove(room) {
            pending.abort();
        }
    }

    pub(crate) fn refresh_room(&self, room: &matrix_sdk::ruma::RoomId) {
        for map in [&self.open, &self.threads] {
            if let Some(open) = map.borrow().get(room) {
                let _ = open.refresh.unbounded_send(());
            }
        }
    }

    pub(crate) fn refresh(&self) {
        for map in [&self.open, &self.threads] {
            for open in map.borrow().values() {
                let _ = open.refresh.unbounded_send(());
            }
        }
    }

    pub(crate) fn rooms(&self) -> Vec<OwnedRoomId> {
        self.open.borrow().keys().cloned().collect()
    }

    fn get(&self, room: &matrix_sdk::ruma::RoomId) -> Option<Rc<Open>> {
        self.open.borrow().get(room).cloned()
    }
}

async fn messages(timeline: &Timeline) -> usize {
    timeline.items().await.iter().filter(|item| item.as_event().is_some()).count()
}

fn own_message(item: &TimelineItem) -> Option<&MessageId> {
    match item {
        TimelineItem::Message(message) if message.mine => Some(&message.id),
        _ => None,
    }
}

fn abort(open: &Open) {
    if let Some(task) = open.task.borrow_mut().take() {
        task.abort();
    }
}

/// Messages already visible before a send.
pub(crate) struct Shown(Option<(watch::Receiver<Mine>, HashSet<MessageId>)>);

impl Shown {
    /// Wait briefly for the sent message to replace the placeholder without flicker. Continue on timeout.
    pub(crate) async fn wait(self) {
        let Some((mut now, before)) = self.0 else { return };
        let appeared = pin!(now.wait_for(|mine| mine.as_ref().is_some_and(|mine| !mine.is_subset(&before))));
        future::select(appeared, pin!(sleep(ECHO))).await;
    }
}

impl Session {
    pub(crate) fn shown(&self, id: &RoomId) -> Result<Shown> {
        Ok(Shown(self.timelines.get(&parse_room(id)?).map(|open| {
            let now = open.mine.subscribe();
            let before = now.borrow().clone().unwrap_or_default();
            (now, before)
        })))
    }

    /// Timeline opened by the UI.
    pub(crate) async fn open(&self, id: &RoomId) -> Result<Rc<Timeline>> {
        Ok(Rc::clone(&self.opened(&parse_room(id)?).await?.timeline))
    }

    async fn opened(&self, id: &matrix_sdk::ruma::RoomId) -> Result<Rc<Open>> {
        let _guard = self.timelines.opening.lock().await;
        self.timelines.get(id).ok_or_else(|| error::not_found(format!("Chat {id} is closed")))
    }

    async fn subscribe_open_rooms(&self) {
        let rooms = self.timelines.rooms();
        let rooms: Vec<&matrix_sdk::ruma::RoomId> = rooms.iter().map(AsRef::as_ref).collect();
        self.sync.room_list_service().reset_and_add_room_subscriptions(&rooms).await;
    }

    async fn build_timeline(&self, room: &SdkRoom, view: &View) -> Result<Timeline> {
        // Prefix IDs to prevent reuse of a `MessageId` from a previous timeline.
        let number = self.timelines.built.get().wrapping_add(1);
        self.timelines.built.set(number);
        let focus = match view {
            // Keep replies visible in the chronological room history too.
            View::Live => TimelineFocus::Live { hide_threaded_events: false },
            View::Thread(root) => TimelineFocus::Thread { thread_id: root.clone() },
            View::Context(target) => TimelineFocus::Event {
                target: target.clone(),
                num_context_events: CONTEXT,
                thread_mode: TimelineEventFocusThreadMode::Automatic { hide_threaded_events: false },
            },
        };
        room.timeline_builder()
            .with_internal_id_prefix(format!("{number}-"))
            .with_focus(focus)
            // Keep protocol traffic in the SDK's verification flow. Filtering
            // before layout also avoids date dividers for invisible requests.
            .event_filter(|event, rules| {
                !matches!(event, AnySyncTimelineEvent::MessageLike(e) if verification_request(e))
                    && matrix_sdk_ui::timeline::default_event_filter(event, rules)
            })
            .build()
            .await
            .map_err(error::unexpected)
    }

    /// Replace the previous timeline and start publishing the new one.
    fn install(
        self: &Rc<Self>,
        ctx: &Ctx,
        room: SdkRoom,
        timeline: Timeline,
        view: View,
    ) -> Result<Rc<Open>> {
        if self.closed.get() {
            return Err(Failure::new(FailureKind::Cancelled, "Signed out"));
        }
        let (refresh, refreshes) = mpsc::unbounded();
        let open = Rc::new(Open {
            timeline: Rc::new(timeline),
            view,
            receipt_dirty: Cell::new(true),
            history: RefCell::new(History::Idle),
            newer: RefCell::new(History::Idle),
            refresh,
            mine: watch::Sender::default(),
            task: RefCell::new(None),
        });
        let timelines = match open.view {
            View::Thread(_) => &self.timelines.threads,
            View::Live | View::Context(_) => &self.timelines.open,
        };
        let previous = timelines.borrow_mut().insert(room.room_id().to_owned(), Rc::clone(&open));
        if let Some(previous) = previous {
            abort(&previous);
        }
        let task = ctx.spawn(publish(Rc::clone(self), room, Rc::clone(&open), refreshes));
        open.task.replace(Some(task));
        Ok(open)
    }

    /// Fill the first page when the local cache contains few messages.
    async fn first_page(self: &Rc<Self>, ctx: &Ctx, open: Rc<Open>) {
        if !open.has_thread_root().await && messages(&open.timeline).await < 20 {
            let session = Rc::clone(self);
            self.spawn(ctx, async move { session.paginate(&open).await });
        }
    }

    pub(crate) async fn open_timeline(self: &Rc<Self>, ctx: &Ctx, id: &RoomId) -> Result<Outcome> {
        let room_id = parse_room(id)?;
        let guard = self.timelines.opening.lock().await;
        if let Some(open) = self.timelines.get(&room_id) {
            let _ = open.refresh.unbounded_send(());
            return Ok(Outcome::Done);
        }
        let room = self.room(id)?;
        let timeline = self.build_timeline(&room, &View::Live).await?;
        let open = self.install(ctx, room, timeline, View::Live)?;
        drop(guard);
        self.subscribe_open_rooms().await;
        self.first_page(ctx, open).await;
        Ok(Outcome::Done)
    }

    pub(crate) async fn close_timeline(&self, id: &RoomId) -> Result<Outcome> {
        let id = parse_room(id)?;
        let _guard = self.timelines.opening.lock().await;
        self.timelines.remove(&id);
        self.subscribe_open_rooms().await;
        Ok(Outcome::Done)
    }

    pub(crate) async fn focus_message(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        event: &salve_api::EventId,
    ) -> Result<Outcome> {
        let target = parse_event(event)?;
        let room = self.room(id)?;
        let room_id = room.room_id().to_owned();
        let guard = self.timelines.opening.lock().await;
        self.timelines.cancel_focus(&room_id);
        let open = self.timelines.get(&room_id);
        let open = open.ok_or_else(|| error::not_found("This chat is closed"))?;
        // Already loaded. The UI only needs to scroll to it.
        if open.timeline.item_by_event_id(&target).await.is_some() {
            return Ok(Outcome::Done);
        }
        // A slow provider must not block other commands, so the request runs without the lock. Closing
        // the chat, sending or jumping elsewhere aborts it.
        let (focus, cancel) = future::abortable(async move {
            // This fails for missing or inaccessible messages.
            let view = View::Context(target.clone());
            let timeline = self.build_timeline(&room, &view).await?;
            if timeline.item_by_event_id(&target).await.is_none() {
                return Err(error::not_found("The message is outside this chat"));
            }
            let _guard = self.timelines.opening.lock().await;
            self.install(ctx, room, timeline, view)?;
            Ok(Outcome::Done)
        });
        self.timelines.focusing.borrow_mut().insert(room_id, cancel);
        drop(guard);
        focus.await.map_err(|_| Failure::new(FailureKind::Cancelled, "Jump canceled"))?
    }

    pub(crate) async fn focus_latest(self: &Rc<Self>, ctx: &Ctx, id: &RoomId) -> Result<Outcome> {
        self.go_latest(ctx, id, None, None).await?;
        Ok(Outcome::Done)
    }

    /// Return to the latest messages before sending.
    pub(crate) async fn show_latest(self: &Rc<Self>, ctx: &Ctx, id: &RoomId) -> Result<()> {
        self.go_latest(ctx, id, None, None).await?;
        // `shown` needs the messages from before the send, so wait for a new timeline to publish them.
        if let Some(open) = self.timelines.get(&parse_room(id)?) {
            let mut mine = open.mine.subscribe();
            future::select(pin!(mine.wait_for(Option::is_some)), pin!(sleep(ECHO))).await;
        }
        Ok(())
    }

    /// Replace the focused timeline with the live timeline. Load back to `anchor` if supplied. If `only` is
    /// set, stop when the user navigates elsewhere.
    async fn go_latest(
        self: &Rc<Self>,
        ctx: &Ctx,
        id: &RoomId,
        only: Option<&Rc<Open>>,
        anchor: Option<&EventId>,
    ) -> Result<()> {
        let room_id = parse_room(id)?;
        let guard = self.timelines.opening.lock().await;
        // Returning on request overrides a pending jump. Reaching the present by scrolling does not.
        if only.is_none() {
            self.timelines.cancel_focus(&room_id);
        }
        let wanted =
            |open: &Rc<Open>| open.view.focus().is_some() && only.is_none_or(|only| Rc::ptr_eq(only, open));
        if !self.timelines.get(&room_id).is_some_and(|open| wanted(&open)) {
            return Ok(());
        }
        let room = self.room(id)?;
        let timeline = self.build_timeline(&room, &View::Live).await?;
        if let Some(anchor) = anchor {
            for _ in 0..10 {
                if timeline.item_by_event_id(anchor).await.is_some()
                    || timeline.paginate_backwards(50).await.unwrap_or(true)
                {
                    break;
                }
            }
        }
        let open = self.install(ctx, room, timeline, View::Live)?;
        drop(guard);
        self.first_page(ctx, open).await;
        Ok(())
    }

    async fn paginate(&self, open: &Open) {
        if matches!(*open.history.borrow(), History::Loading | History::Complete) {
            return;
        }
        open.history.replace(History::Loading);
        let _ = open.refresh.unbounded_send(());
        // The first request may consume only local history, and the provider may signal the start on the
        // next request. Continue until half a page arrives or history runs out to keep pagination
        // responsive.
        let wanted = messages(&open.timeline).await + usize::from(PAGE / 2);
        let mut history = History::Idle;
        for _ in 0..ROUNDS {
            match open.timeline.paginate_backwards(PAGE).await {
                Ok(true) => history = History::Complete,
                Ok(false) if open.has_thread_root().await => history = History::Complete,
                Ok(false) if messages(&open.timeline).await < wanted => continue,
                Ok(false) => {}
                Err(failure) => history = History::Failed(self.pagination_failure(&failure)),
            }
            break;
        }
        open.history.replace(history);
        let _ = open.refresh.unbounded_send(());
    }

    fn pagination_failure(&self, error: &matrix_sdk_ui::timeline::Error) -> Failure {
        // The connection is up, so report a provider error loading history.
        let kind = if self.online.get() { FailureKind::ServerUnavailable } else { FailureKind::Offline };
        Failure::new(kind, error.to_string())
    }

    pub(crate) async fn load_older(&self, id: &RoomId) -> Result<Outcome> {
        let open = self.opened(&parse_room(id)?).await?;
        self.paginate(&open).await;
        match &*open.history.borrow() {
            History::Failed(failure) => Err(failure.clone()),
            History::Idle | History::Loading | History::Complete => Ok(Outcome::Done),
        }
    }

    pub(crate) async fn load_newer(self: &Rc<Self>, ctx: &Ctx, id: &RoomId) -> Result<Outcome> {
        let open = self.opened(&parse_room(id)?).await?;
        if open.view.focus().is_none() || *open.newer.borrow() == History::Loading {
            return Ok(Outcome::Done);
        }
        open.newer.replace(History::Loading);
        let _ = open.refresh.unbounded_send(());
        // Load back to the last visible message to avoid a gap in the live timeline.
        let items = open.timeline.items().await;
        let seen = items.iter().rev().find_map(|item| item.as_event()?.event_id().map(ToOwned::to_owned));
        match open.timeline.paginate_forwards(PAGE).await {
            Ok(false) => {
                open.newer.replace(History::Idle);
            }
            // Switch back at the present, since focused timelines receive no new messages.
            Ok(true) => {
                open.newer.replace(History::Idle);
                self.go_latest(ctx, id, Some(&open), seen.as_deref()).await?;
            }
            Err(error) => {
                let failure = self.pagination_failure(&error);
                open.newer.replace(History::Failed(failure.clone()));
                let _ = open.refresh.unbounded_send(());
                return Err(failure);
            }
        }
        let _ = open.refresh.unbounded_send(());
        Ok(Outcome::Done)
    }

    /// Restore the timeline cleared by the SDK after a change to ignored users.
    pub(crate) async fn reload_timelines(&self) {
        sleep(Duration::from_millis(500)).await;
        let open: Vec<Rc<Open>> = self
            .timelines
            .open
            .borrow()
            .values()
            .chain(self.timelines.threads.borrow().values())
            .cloned()
            .collect();
        for open in open {
            if open.view.focus().is_none() {
                open.history.replace(History::Idle);
                self.paginate(&open).await;
            }
        }
    }

    pub(crate) async fn read_through(&self, id: &RoomId, event: &salve_api::EventId) -> Result<Outcome> {
        let room = self.room(id)?;
        let open = self.opened(room.room_id()).await?;
        let event = parse_event(event)?;
        if open.view.focus().is_some() || open.timeline.item_by_event_id(&event).await.is_none() {
            return Err(error::not_found("The message has left the current timeline"));
        }
        let receipts = matrix_sdk::room::Receipts::new().fully_read_marker(event.clone());
        let receipts = if self.share_read(&room) {
            receipts.public_read_receipt(event)
        } else {
            receipts.private_read_receipt(event)
        };
        open.timeline.send_multiple_receipts(receipts).await.map_err(error::sdk)?;
        let _ = self.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
        Ok(Outcome::Done)
    }

    pub(crate) async fn mark_read(&self, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        let open = self.opened(room.room_id()).await.ok().filter(|open| open.view.focus().is_none());
        let timeline = match open {
            Some(open) => Rc::clone(&open.timeline),
            None => Rc::new(self.build_timeline(&room, &View::Live).await?),
        };
        // The receipt resets unread counts. `m.fully_read` moves the new message divider.
        let read = self.read_receipt(&room);
        for receipt in [read, ReceiptType::FullyRead] {
            timeline.mark_as_read(receipt).await.map_err(error::sdk)?;
        }
        room.set_unread_flag(false).await.map_err(error::sdk)?;
        let _ = self.rooms_dirty.unbounded_send(Some(room.room_id().to_owned()));
        Ok(Outcome::Done)
    }

    pub(crate) async fn set_typing(&self, id: &RoomId, typing: bool) -> Result<Outcome> {
        if !typing || self.privacy.get().show_typing {
            let room = self.room(id)?;
            if !crate::notes::owned(&room) {
                room.typing_notice(typing).await.map_err(error::sdk)?;
            }
        }
        Ok(Outcome::Done)
    }
}

/// Reuse converted entries while the SDK item stays unchanged.
struct Cached {
    source: Arc<SdkItem>,
    online: bool,
    readers: u32,
    delivered: bool,
    can_redact: bool,
    pinned: bool,
    /// An earlier rejection prevents this message from leaving the queue.
    blocked: bool,
    /// The room queue is paused and no retries are running.
    stopped: bool,
    /// Keys for reactions this account is removing from the event.
    leaving: Vec<String>,
    item: TimelineItem,
}

async fn publish(
    session: Rc<Session>,
    room: SdkRoom,
    open: Rc<Open>,
    mut refreshes: mpsc::UnboundedReceiver<()>,
) {
    let (_, changes) = open.timeline.subscribe().await;
    let changes = changes.fuse();
    pin_mut!(changes);
    let mut cache = HashMap::<String, Cached>::new();
    let mut positions = receipts::Positions::default();
    let mut thread_order = threads::Order::default();
    let mut fetched = HashSet::new();
    let mut published: Option<salve_api::Timeline> = None;
    // Reply targets may need the provider. Fetch them beside the loop, so that no request holds back the
    // next snapshot.
    let (wanted, unfetched) = mpsc::unbounded::<OwnedEventId>();
    let timeline = &open.timeline;
    let replies = unfetched.for_each_concurrent(REPLY_FETCHES, |event| async move {
        if let Err(error) = timeline.fetch_details_for_event(&event).await {
            log::debug!("Reply target unavailable: {error}");
        }
    });
    // Resolve names for readers and reactors. The SDK supplies senders. Poll alongside the loop to avoid
    // holding a lock needed by the next snapshot.
    let named = Cell::new(false);
    let members = async {
        open.timeline.fetch_members().await;
        session.social.members_loaded(&session, room.room_id());
        named.set(true);
        let _ = open.refresh.unbounded_send(());
    };
    let publishing = async {
        loop {
            if named.replace(false) {
                cache.clear();
                positions = receipts::Positions::default();
            }
            let (snapshot, missing, expires) =
                snapshot(&session, &room, &open, &mut cache, &mut positions, &mut thread_order).await;
            if published.as_ref() != Some(&snapshot) {
                published = Some(snapshot.clone());
                let mine = snapshot.items.iter().filter_map(own_message).cloned().collect();
                let timeline = Arc::new(snapshot);
                session.emit(match &open.view {
                    View::Live | View::Context(_) => Event::Timeline(timeline),
                    View::Thread(root) => {
                        Event::Thread { root: salve_api::EventId::new(root.as_str()), timeline }
                    }
                });
                open.mine.send_replace(Some(mine));
            }
            for event in missing {
                if fetched.insert(event.clone()) {
                    let _ = wanted.unbounded_send(event);
                }
            }
            let expiry = expires.map(|at| {
                let wait = u64::try_from(at - now_ms()).unwrap_or(0);
                Box::pin(sleep(Duration::from_millis(wait.saturating_add(50)))).fuse()
            });
            let mut expiry: OptionFuture<_> = expiry.into();
            select! {
                _ = expiry => {}
                change = changes.next() => if change.is_none() { break },
                _ = refreshes.next() => {}
            }
            sleep(COALESCE).await;
            while let Some(Some(_)) = changes.next().now_or_never() {}
            while let Some(Some(())) = refreshes.next().now_or_never() {}
        }
        wanted.close_channel();
    };
    futures_util::future::join3(members, replies, publishing).await;
}

/// Full snapshot plus the replies whose original messages still need fetching.
async fn snapshot(
    session: &Session,
    room: &SdkRoom,
    open: &Open,
    cache: &mut HashMap<String, Cached>,
    positions: &mut receipts::Positions,
    thread_order: &mut threads::Order,
) -> (salve_api::Timeline, Vec<OwnedEventId>, Option<i64>) {
    let items = open.timeline.items().await;
    // Capture history alongside the items, before any other await. Pagination
    // can finish while we resolve members, receipts or edits. Its new state
    // belongs to the next snapshot, not the current (shorter) page.
    let history = open.history.borrow().clone();
    let newer = if open.view.focus().is_some() { open.newer.borrow().clone() } else { History::Complete };
    let me = session.client.user_id();
    let can_redact = match me {
        Some(me) => room.power_levels_or_default().await.user_can_redact_event_of_other(me),
        None => false,
    };
    let online = session.online.get();
    let pinned = room.pinned_event_ids().unwrap_or_default();

    let items = match &open.view {
        View::Thread(root) => thread_order.restore(room, root, items, online).await,
        View::Live | View::Context(_) => items,
    };
    let receipt = positions.resolve(session, room, open, &items).await;

    let mut translated = Vec::with_capacity(items.len());
    let mut next_cache = HashMap::with_capacity(items.len());
    let mut missing = Vec::new();
    // SDK thread pagination inserts the root when /relations has no next
    // token. It may still return false for reached_start on a filled gap.
    let mut reached_start = matches!(&open.view, View::Thread(root)
        if items.iter().any(|item| item.as_event().and_then(EventTimelineItem::event_id) == Some(&**root)));
    let pending = queue::pending(room).await;
    let leaving = match me {
        Some(me) => reaction::leaving(room, me, &pending).await,
        None => Vec::new(),
    };
    let mut blocked = false;
    let stopped = session.stopped.borrow().contains(room.room_id());
    // When the first active ring expires.
    let mut expires = None;
    for (index, item) in items.iter().enumerate() {
        let key = item.unique_id().0.clone();
        if item.as_event().is_some_and(|event| session.is_ignored(event.sender())) {
            continue;
        }
        let is_pinned = item
            .as_event()
            .and_then(EventTimelineItem::event_id)
            .is_some_and(|id| pinned.iter().any(|pinned| pinned == id));
        if let Some(event) = item.as_event()
            && let Some(event_id) = event.event_id()
            && let Some(reply) = event.content().in_reply_to()
            && reply.event.is_unavailable()
        {
            missing.push(event_id.to_owned());
        }
        if matches!(item.kind(), TimelineItemKind::Virtual(VirtualTimelineItem::TimelineStart)) {
            reached_start = true;
        }
        // The clock and subsequent events determine the call outcome.
        let ringing = item
            .as_event()
            .filter(|event| matches!(event.content(), TimelineItemContent::RtcNotification { .. }));
        if let Some(event) = ringing {
            let until = call::outcome(&items, event, false, now_ms()).1;
            expires = expires.into_iter().chain(until).min();
        }
        let leaving: Vec<String> = leaving
            .iter()
            .filter(|(target, _)| {
                item.as_event().and_then(EventTimelineItem::event_id).is_some_and(|id| id == target)
            })
            .map(|(_, key)| key.clone())
            .collect();
        let delivered = item
            .as_event()
            .filter(|e| e.is_own())
            .and_then(EventTimelineItem::event_id)
            .is_some_and(|id| session.delivered.contains(room.room_id(), id));
        let readers = u32::from(receipt.as_ref().is_some_and(|(last, _)| index <= *last));
        let previous = cache.remove(&key);
        // The SDK optimistically hides content while the provider can still reject the redaction.
        let before = previous.as_ref().and_then(|cached| match &cached.item {
            TimelineItem::Message(message) if message.body != Body::Deleted => Some(Arc::clone(message)),
            _ => None,
        });
        let cached = previous.filter(|cached| {
            ringing.is_none()
                && cached.blocked == blocked
                && cached.stopped == stopped
                && cached.leaving == leaving
                && Arc::ptr_eq(&cached.source, item)
                && cached.online == online
                && cached.readers == readers
                && cached.delivered == delivered
                && cached.can_redact == can_redact
                && cached.pinned == is_pinned
        });
        let mut cached = match cached {
            Some(cached) => cached,
            None => {
                let context = Context {
                    session,
                    room,
                    items: &items,
                    online,
                    can_redact,
                    blocked,
                    stopped,
                    leaving: &leaving,
                };
                let Some(mut translation) = context.item(item, &key, readers, is_pinned, before).await else {
                    continue;
                };
                if delivered
                    && let TimelineItem::Message(m) = &mut translation
                    && m.delivery == Delivery::Sent
                {
                    Arc::make_mut(m).delivery = Delivery::Delivered;
                }
                Cached {
                    delivered,
                    source: Arc::clone(item),
                    online,
                    readers,
                    can_redact,
                    pinned: is_pinned,
                    blocked,
                    stopped,
                    leaving,
                    item: translation,
                }
            }
        };
        if let TimelineItem::Message(message) = &mut cached.item {
            let anchor = receipt.as_ref().filter(|(last, _)| *last == index).map(|(_, r)| Arc::clone(r));
            if message.read_by.as_ref() != anchor.as_deref().unwrap_or_default() {
                Arc::make_mut(message).read_by = anchor.unwrap_or_default();
            }
        }
        // Pending sends come last in queue order, so this blocks only those behind the rejected one.
        if let Some(event) = item.as_event()
            && matches!(event.send_state(), Some(EventSendState::SendingFailed { is_recoverable: false, .. }))
        {
            blocked = true;
        }
        translated.push(cached.item.clone());
        next_cache.insert(key, cached);
    }
    *cache = next_cache;
    drop_own_marker(&mut translated);

    let timeline = salve_api::Timeline {
        room: RoomId::new(room.room_id().as_str()),
        items: translated.into(),
        history: if reached_start { History::Complete } else { history },
        focus: open.view.focus().map(|event| salve_api::EventId::new(event.as_str())),
        newer,
    };
    (timeline, missing, expires)
}

/// The SDK marker can appear before this account's own messages. Skip them for the unread divider.
fn drop_own_marker(items: &mut Vec<TimelineItem>) {
    let Some(marker) = items.iter().position(|item| matches!(item, TimelineItem::NewMessages)) else {
        return;
    };
    let news =
        items[marker..].iter().any(|item| matches!(item, TimelineItem::Message(message) if !message.mine));
    if !news {
        items.remove(marker);
    }
}

struct Context<'a> {
    session: &'a Session,
    room: &'a SdkRoom,
    items: &'a Vector<Arc<SdkItem>>,
    online: bool,
    can_redact: bool,
    blocked: bool,
    stopped: bool,
    leaving: &'a [String],
}

/// Whether the provider still needs to acknowledge the event.
fn unsent(state: Option<&EventSendState>) -> bool {
    !matches!(state, None | Some(EventSendState::Sent { .. }))
}

impl Context<'_> {
    async fn item(
        &self,
        item: &SdkItem,
        key: &str,
        readers: u32,
        pinned: bool,
        before: Option<Arc<Message>>,
    ) -> Option<TimelineItem> {
        let event = match item.kind() {
            TimelineItemKind::Event(event) => event,
            TimelineItemKind::Virtual(VirtualTimelineItem::DateDivider(day)) => {
                return Some(TimelineItem::Day { timestamp_ms: i64::from(day.0) });
            }
            TimelineItemKind::Virtual(VirtualTimelineItem::ReadMarker) => {
                return Some(TimelineItem::NewMessages);
            }
            TimelineItemKind::Virtual(VirtualTimelineItem::TimelineStart) => return None,
        };
        // Locally queued and newly decrypted items can bypass the remote filter.
        if verification_content(event.content()) {
            return None;
        }
        let sender = self.sender(event.sender(), event.sender_profile());
        let timestamp_ms = i64::from(event.timestamp().0);
        let notice = match event.content() {
            TimelineItemContent::MsgLike(_) | TimelineItemContent::FailedToParseMessageLike { .. } => {
                let deleting = unsent(event.redaction_send_state());
                let mut message = match before {
                    Some(before) if deleting => Arc::unwrap_or_clone(before),
                    _ => self.message(event, key, sender, readers).await,
                };
                message.pinned = pinned;
                if deleting {
                    message.change = Some(Change::Deleting);
                    message.can_edit = false;
                    message.can_delete = false;
                }
                return Some(TimelineItem::Message(Arc::new(message)));
            }
            TimelineItemContent::MembershipChange(change) => {
                let target = || rooms::person(self.session, self.room, change.user_id());
                match change.change()? {
                    MembershipChange::Joined | MembershipChange::InvitationAccepted => Notice::Joined,
                    MembershipChange::Left => Notice::Left,
                    MembershipChange::Invited => Notice::Invited(target().await),
                    MembershipChange::InvitationRejected => Notice::InviteDeclined,
                    MembershipChange::Unbanned => Notice::Unbanned(target().await),
                    MembershipChange::Kicked | MembershipChange::InvitationRevoked => {
                        Notice::Removed(target().await)
                    }
                    MembershipChange::Banned | MembershipChange::KickedAndBanned => {
                        Notice::Banned(target().await)
                    }
                    _ => return None,
                }
            }
            TimelineItemContent::ProfileChange(change) => match change.displayname_change() {
                Some(name) => Notice::NameChanged { new: name.new.as_deref().map(Into::into) },
                None => Notice::AvatarChanged,
            },
            TimelineItemContent::OtherState(state) => state_notice(state.content())?,
            TimelineItemContent::CallInvite => Notice::Call(CallOutcome::Started),
            TimelineItemContent::RtcNotification { declined_by, .. } => {
                let declined = declined_by.iter().any(|user| user != event.sender());
                Notice::Call(call::outcome(self.items, event, declined, now_ms()).0)
            }
            TimelineItemContent::FailedToParseState { .. } => return None,
        };
        Some(TimelineItem::Notice { id: MessageId::new(key), who: sender, timestamp_ms, notice })
    }

    async fn people<'b>(&self, users: impl Iterator<Item = &'b OwnedUserId>) -> Arc<[Person]> {
        let mut people = Vec::new();
        for user in users {
            people.push(rooms::person(self.session, self.room, user).await);
        }
        people.into()
    }

    fn sender(&self, user: &UserId, profile: &TimelineDetails<Profile>) -> Person {
        let profile = match profile {
            TimelineDetails::Ready(profile) => Some(profile),
            _ => None,
        };
        Person {
            id: PersonId::new(user.as_str()),
            name: rooms::visible_name(
                user,
                profile.and_then(|p| p.display_name.as_deref()),
                profile.is_some_and(|p| p.display_name_ambiguous),
            ),
            avatar: self.session.avatar_id(profile.and_then(|profile| profile.avatar_url.as_deref())),
        }
    }

    async fn message(&self, event: &EventTimelineItem, key: &str, sender: Person, readers: u32) -> Message {
        let content = event.content();
        let me = self.session.client.user_id();
        let mut cited = mentions::Cited::default();
        let mut emote = false;
        let (body, edited) = match content {
            TimelineItemContent::MsgLike(like) => match &like.kind {
                MsgLikeKind::Message(message) => {
                    emote = matches!(message.msgtype(), MessageType::Emote(_));
                    let (body, read) = self.text_body(message.msgtype(), message.mentions()).await;
                    cited = read;
                    (body, message.is_edited())
                }
                // Pending redaction with no prior snapshot after restarting the app.
                MsgLikeKind::Redacted if unsent(event.redaction_send_state()) => {
                    match self.original(event.event_id()).await {
                        Some((kind, mentions, edited)) => {
                            emote = matches!(kind, MessageType::Emote(_));
                            let (body, read) = self.text_body(&kind, mentions.as_ref()).await;
                            cited = read;
                            (body, edited)
                        }
                        None => (Body::Unsupported, false),
                    }
                }
                MsgLikeKind::Redacted => (Body::Deleted, false),
                MsgLikeKind::UnableToDecrypt(_) => (Body::Undecryptable, false),
                MsgLikeKind::Poll(state) => {
                    let poll = crate::polls::snapshot(state.results(), me);
                    (poll.map_or(Body::Unsupported, Body::Poll), state.is_edit())
                }
                MsgLikeKind::Sticker(sticker) => {
                    cited.me =
                        event.original_json().zip(me).is_some_and(|(raw, me)| mentions::notifies(raw, me));
                    let sticker = sticker.content();
                    let source = MediaSource::from(sticker.source.clone());
                    let media = Media {
                        id: self.session.media.file(&source),
                        thumbnail: None,
                        // A sticker body is a description supplied by a remote user.
                        // Never suggest it as the name of a downloaded file.
                        file_name: match sticker.info.mimetype.as_deref() {
                            Some("image/gif") => "sticker.gif",
                            Some("image/jpeg") => "sticker.jpg",
                            Some("image/webp") => "sticker.webp",
                            Some("image/avif") => "sticker.avif",
                            _ => "sticker.png",
                        }
                        .into(),
                        caption: crate::stickers::label(&sticker.body),
                        spoiler_source: None,
                        mime: sticker.info.mimetype.as_deref().unwrap_or("image/png").into(),
                        size_bytes: sticker.info.size.map(Into::into),
                        width: sticker.info.width.and_then(|value| u32::try_from(value).ok()),
                        height: sticker.info.height.and_then(|value| u32::try_from(value).ok()),
                        duration_ms: None,
                    };
                    (Body::Sticker(media), false)
                }
                _ => (Body::Unsupported, false),
            },
            _ => (Body::Unsupported, false),
        };
        let delivery = self.delivery(event, readers);
        let reply_to = match content.in_reply_to() {
            Some(reply) => Some(self.reply(reply.event_id, &reply.event).await),
            None => None,
        };
        let thread = threads::relation(content);
        let reactions = self.reactions(event).await;
        let mut mentioned = Vec::with_capacity(cited.people.len());
        for (user, name) in &cited.people {
            let person = rooms::person(self.session, self.room, user).await;
            mentioned.push(mentions::named(person, name.as_deref()));
        }
        let deleted = matches!(body, Body::Deleted);
        Message {
            id: MessageId::new(key),
            event: event.event_id().map(|id| salve_api::EventId::new(id.as_str())),
            sender,
            mine: event.is_own(),
            timestamp_ms: i64::from(event.timestamp().0),
            body,
            emote,
            reply_to,
            thread,
            reactions: reactions.into(),
            edited,
            change: unsent(event.edit_send_state()).then_some(Change::Editing),
            pinned: false,
            mentions: mentioned.into(),
            mentions_me: cited.me,
            read_by: Arc::default(),
            delivery,
            can_edit: event.is_editable() && !deleted,
            can_delete: !deleted && (event.is_own() || self.can_redact),
        }
    }

    /// Message text or media, including mentions.
    async fn text_body(&self, kind: &MessageType, mentions: Option<&Mentions>) -> (Body, mentions::Cited) {
        // Replace mentions by ID with the corresponding display name.
        let names = rooms::link_names(self.session, self.room, kind).await;
        let mut body = self.body(kind, &names);
        let mut text = match &body {
            Body::Text(text) => text.to_string(),
            _ => String::new(),
        };
        let cited = mentions::read(&mut text, kind, mentions, self.session.client.user_id());
        if matches!(body, Body::Text(_)) {
            body = Body::Text(text.into());
        }
        (body, cited)
    }

    /// Stored content after the latest edit and whether it has been edited.
    async fn original(&self, event: Option<&EventId>) -> Option<(MessageType, Option<Mentions>, bool)> {
        let (cache, _handles) = queue::event_cache(self.room).await.ok()?;
        let relations = Some(vec![RelationType::Replacement]);
        let (event, edits) = cache.find_event_with_relations(event?, relations).await.ok()??;
        let message = |raw: &matrix_sdk::deserialized_responses::TimelineEvent| match raw.raw().deserialize()
        {
            Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(message))) => {
                message.as_original().cloned()
            }
            _ => None,
        };
        let original = message(&event)?;
        let edit = edits.iter().rev().filter_map(message).find(|edit| edit.sender == original.sender);
        Some(match edit.and_then(|edit| edit.content.relates_to) {
            Some(Relation::Replacement(edit)) => (edit.new_content.msgtype, edit.new_content.mentions, true),
            _ => (original.content.msgtype, original.content.mentions, false),
        })
    }

    fn delivery(&self, event: &EventTimelineItem, readers: u32) -> Delivery {
        let failed =
            |error: &matrix_sdk::Error| Delivery::Failed(Failure::new(error::kind(error), error.to_string()));
        match event.send_state() {
            None | Some(EventSendState::Sent { .. }) if event.is_own() && readers > 0 => {
                Delivery::Read { by: readers }
            }
            None | Some(EventSendState::Sent { .. }) => Delivery::Sent,
            Some(EventSendState::NotSentYet { .. }) if self.blocked => Delivery::Failed(Failure::new(
                FailureKind::Unexpected,
                "Blocked by an earlier rejected message",
            )),
            Some(EventSendState::NotSentYet { progress }) if self.online => Delivery::Sending {
                progress_percent: progress.as_ref().and_then(|upload| {
                    let done = upload.progress.current.checked_mul(100)?;
                    u8::try_from(done.checked_div(upload.progress.total)?.min(100)).ok()
                }),
            },
            Some(EventSendState::NotSentYet { .. }) => Delivery::Queued,
            // Only network interruptions remain silent in the queue. Keep provider errors visible through
            // automatic retries until the user manually retries.
            Some(EventSendState::SendingFailed { error, is_recoverable: true })
                if error::kind(error) != FailureKind::ServerUnavailable =>
            {
                Delivery::Queued
            }
            Some(EventSendState::SendingFailed { is_recoverable: true, .. }) if !self.stopped => {
                Delivery::Sending { progress_percent: None }
            }
            Some(EventSendState::SendingFailed { error, .. }) => failed(error),
        }
    }

    /// Merge equivalent emoji representations.
    async fn reactions(&self, event: &EventTimelineItem) -> Vec<Reaction> {
        let me = self.session.client.user_id();
        let mut merged: Vec<(String, &str, Vec<OwnedUserId>, bool)> = Vec::new();
        for (key, by) in event.reactions().iter() {
            let plain = reaction::plain(key);
            let pending = me.and_then(|me| by.get(me)).is_some_and(|own| unsent(own.send_state.as_ref()))
                || (me.is_some_and(|me| by.contains_key(me)) && self.leaving.contains(&plain));
            let index = merged.iter().position(|(other, ..)| *other == plain).unwrap_or_else(|| {
                merged.push((plain, key, Vec::new(), false));
                merged.len() - 1
            });
            let (_, shown, users, waiting) = &mut merged[index];
            if key.len() > shown.len() {
                *shown = key;
            }
            for user in by.keys() {
                if !users.contains(user) {
                    users.push(user.clone());
                }
            }
            *waiting |= pending;
        }
        let mut reactions = Vec::with_capacity(merged.len());
        for (_, key, users, pending) in merged {
            reactions.push(Reaction {
                key: reaction::styled(key).into(),
                mine: me.is_some_and(|me| users.iter().any(|user| user == me)),
                people: self.people(users.iter()).await,
                pending,
            });
        }
        reactions
    }

    async fn reply(&self, event_id: OwnedEventId, details: &TimelineDetails<Box<EmbeddedEvent>>) -> Reply {
        let original = match details {
            TimelineDetails::Ready(original) => Some(original),
            _ => None,
        };
        let preview = match original {
            Some(original) => rooms::preview_of(self.session, self.room, &original.content).await,
            None => None,
        };
        Reply {
            event: salve_api::EventId::new(event_id.as_str()),
            sender: original.map(|original| self.sender(&original.sender, &original.sender_profile)),
            preview,
        }
    }

    fn body(&self, kind: &MessageType, names: &Names) -> Body {
        if let Some(text) = formatted::text(kind, Style::Markdown, names) {
            if let Some(preview) = crate::spoilers::preview(kind) {
                return Body::Spoiler { preview: preview.into(), source: crate::spoilers::source(text) };
            }
            return Body::Text(text.into());
        }
        if let MessageType::Location(v) = kind {
            return salve_api::GeoPoint::geo_uri(&v.geo_uri).map_or(Body::Unsupported, |point| {
                Body::Location(salve_api::Place { point, label: v.body.as_str().into() })
            });
        }
        attachment_body(self.session, kind)
    }
}

/// Register the media sources once, with identical metadata for live messages
/// and for entries reached through the shared content browser.
pub(crate) fn attachment_body(session: &Session, kind: &MessageType) -> Body {
    let media = &session.media;
    let size = |value: Option<matrix_sdk::ruma::UInt>| value.map(u64::from);
    let side = |value: Option<matrix_sdk::ruma::UInt>| value.and_then(|v| u32::try_from(v).ok());
    let millis = |value: Option<Duration>| value.and_then(|value| u64::try_from(value.as_millis()).ok());
    let masked = crate::spoilers::preview(kind);
    let file = |source: &MediaSource, name: &str, caption: Option<&str>| Media {
        id: media.file(source),
        thumbnail: None,
        file_name: name.into(),
        caption: masked.as_deref().or(caption).map(Into::into),
        spoiler_source: masked.as_ref().and_then(|_| formatted::caption_source(kind)),
        mime: "application/octet-stream".into(),
        size_bytes: None,
        width: None,
        height: None,
        duration_ms: None,
    };
    match kind {
        MessageType::Image(image) => {
            let mut result = file(&image.source, image.filename(), image.caption());
            if let Some(info) = &image.info {
                result.mime = info.mimetype.as_deref().unwrap_or("image/jpeg").into();
                result.size_bytes = size(info.size);
                result.width = side(info.width);
                result.height = side(info.height);
                result.thumbnail = info.thumbnail_source.as_ref().map(|source| media.file(source));
            }
            if result.thumbnail.is_none()
                && let MediaSource::Plain(url) = &image.source
            {
                result.thumbnail = Some(media.server_thumbnail(url));
            }
            Body::Image(result)
        }
        MessageType::Video(video) => {
            let mut result = file(&video.source, video.filename(), video.caption());
            result.mime = "video/mp4".into();
            if let Some(info) = &video.info {
                if let Some(mime) = &info.mimetype {
                    result.mime = mime.as_str().into();
                }
                result.size_bytes = size(info.size);
                result.width = side(info.width);
                result.height = side(info.height);
                result.duration_ms = millis(info.duration);
                result.thumbnail = info.thumbnail_source.as_ref().map(|source| media.file(source));
            }
            Body::Video(result)
        }
        MessageType::Audio(audio) => {
            let mut result = file(&audio.source, audio.filename(), audio.caption());
            if let Some(info) = &audio.info {
                if let Some(mime) = &info.mimetype {
                    result.mime = mime.as_str().into();
                }
                result.size_bytes = size(info.size);
                result.duration_ms = millis(info.duration);
            }
            match &audio.voice {
                Some(_) => {
                    let details = audio.audio.as_ref();
                    if let Some(details) = details {
                        result.duration_ms = millis(Some(details.duration));
                    }
                    let waveform = details
                        .map(|details| {
                            details
                                .waveform
                                .iter()
                                .map(|value| waveform_byte(u64::from(value.get())))
                                .collect()
                        })
                        .unwrap_or_default();
                    Body::Voice { media: result, waveform }
                }
                None => Body::File(result),
            }
        }
        MessageType::File(document) => {
            let mut result = file(&document.source, document.filename(), document.caption());
            if let Some(info) = &document.info {
                if let Some(mime) = &info.mimetype {
                    result.mime = mime.as_str().into();
                }
                result.size_bytes = size(info.size);
            }
            Body::File(result)
        }
        _ => Body::Unsupported,
    }
}

/// A state change worth showing to the reader.
fn state_notice(change: &AnyOtherStateEventContentChange) -> Option<Notice> {
    use AnyOtherStateEventContentChange as State;
    // Initial permissions, access and history come from room creation. Announce subsequent changes only.
    fn changed<C>(change: &StateEventContentChange<C>) -> Option<Notice>
    where
        C: StaticStateEventContent + RedactContent,
        C::Redacted: RedactedStateEventContent,
    {
        matches!(change, StateEventContentChange::Original { prev_content: Some(_), .. })
            .then_some(Notice::SettingsChanged)
    }
    Some(match change {
        State::RoomCreate(_) => Notice::Created,
        State::RoomEncryption(_) => Notice::EncryptionEnabled,
        State::RoomName(StateEventContentChange::Original { content, .. }) => {
            Notice::RoomRenamed { new: content.name.as_str().into() }
        }
        State::RoomTopic(StateEventContentChange::Original { content, .. }) => {
            Notice::TopicChanged(content.topic.as_str().into())
        }
        State::RoomAvatar(_) => Notice::RoomAvatarChanged,
        State::RoomPinnedEvents(_) => Notice::PinsChanged,
        State::RoomPowerLevels(change) => changed(change)?,
        State::RoomJoinRules(change) => changed(change)?,
        State::RoomHistoryVisibility(change) => changed(change)?,
        State::RoomCanonicalAlias(_) => Notice::SettingsChanged,
        _ => return None,
    })
}

/// Scale MSC3246 amplitudes from 0–1024 to the API's 0–255.
fn waveform_byte(amplitude: u64) -> u8 {
    u8::try_from(amplitude.min(1024) * 255 / 1024).unwrap_or(u8::MAX)
}

pub(crate) fn is_media(kind: &MessageType) -> bool {
    matches!(
        kind,
        MessageType::Image(_) | MessageType::Video(_) | MessageType::Audio(_) | MessageType::File(_)
    )
}

pub(crate) fn message_preview(kind: &MessageType, names: &Names) -> PreviewContent {
    if let Some(text) = formatted::text(kind, Style::Plain, names) {
        return PreviewContent::Text(text.into());
    }
    match kind {
        MessageType::Location(_) => PreviewContent::Location,
        MessageType::Image(_) => PreviewContent::Image,
        MessageType::Video(_) => PreviewContent::Video,
        MessageType::Audio(audio) if audio.voice.is_some() => PreviewContent::Voice {
            duration_ms: audio
                .audio
                .as_ref()
                .map(|details| details.duration)
                .or_else(|| audio.info.as_ref().and_then(|info| info.duration))
                .map_or(0, |duration| u64::try_from(duration.as_millis()).unwrap_or(0)),
        },
        MessageType::Audio(audio) => PreviewContent::File(audio.filename().into()),
        MessageType::File(file) => PreviewContent::File(file.filename().into()),
        _ => PreviewContent::Other,
    }
}

pub(crate) fn verification_request(event: &AnySyncMessageLikeEvent) -> bool {
    matches!(event, AnySyncMessageLikeEvent::RoomMessage(
        matrix_sdk::ruma::events::SyncMessageLikeEvent::Original(message)
    ) if matches!(message.content.msgtype, MessageType::VerificationRequest(_)))
}

fn verification_content(content: &TimelineItemContent) -> bool {
    content
        .as_message()
        .is_some_and(|message| matches!(message.msgtype(), MessageType::VerificationRequest(_)))
}

pub(crate) fn preview_content(content: &TimelineItemContent, names: &Names) -> Option<PreviewContent> {
    if verification_content(content) {
        return None;
    }
    // Membership and other state changes leave the conversation preview empty.
    let like = match content {
        TimelineItemContent::MsgLike(like) => like,
        TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
            return Some(PreviewContent::Call(CallOutcome::Started));
        }
        _ => return None,
    };
    Some(match &like.kind {
        MsgLikeKind::Message(message) => message_preview(message.msgtype(), names),
        MsgLikeKind::Redacted => PreviewContent::Deleted,
        MsgLikeKind::UnableToDecrypt(_) => PreviewContent::Undecryptable,
        MsgLikeKind::Poll(state) => crate::polls::preview(&state.results().question),
        MsgLikeKind::Sticker(_) => PreviewContent::Sticker,
        _ => PreviewContent::Other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(mine: bool) -> TimelineItem {
        TimelineItem::Message(Arc::new(Message {
            id: MessageId::new("m"),
            event: None,
            sender: Person { id: PersonId::new("@ana:x"), name: "Ana".into(), avatar: None },
            mine,
            timestamp_ms: 0,
            body: Body::Text("hi".into()),
            reply_to: None,
            thread: None,
            reactions: Arc::default(),
            emote: false,
            edited: false,
            change: None,
            pinned: false,
            mentions: Arc::default(),
            mentions_me: false,
            read_by: Arc::default(),
            delivery: Delivery::Sent,
            can_edit: false,
            can_delete: false,
        }))
    }

    #[test]
    fn marker_needs_a_message_from_someone_else() {
        let mut own = vec![message(false), TimelineItem::NewMessages, message(true)];
        drop_own_marker(&mut own);
        assert_eq!(own, [message(false), message(true)]);

        let news = vec![message(true), TimelineItem::NewMessages, message(true), message(false)];
        let mut kept = news.clone();
        drop_own_marker(&mut kept);
        assert_eq!(kept, news);
    }
}
