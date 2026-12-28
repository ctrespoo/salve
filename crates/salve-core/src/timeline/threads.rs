//! Matrix threads have an independent view and their own receipts. Always
//! bind side-panel commands to the room and root that the user selected.

use super::*;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::{RoomState, ruma::events::room::message::RoomMessageEventContent};
use salve_api::{FoundMessage, ThreadEntry, ThreadFilter, ThreadId, ThreadPage, ThreadRelation};

type Ranks = HashMap<OwnedEventId, usize>;

#[derive(Default)]
pub(super) enum Order {
    #[default]
    Unchecked,
    Verified(Ranks),
    Offline,
    Failed,
}

impl Order {
    /// When a gap in a live thread overlaps a /relations page, SDK 0.21 can
    /// prepend the entire page *before* the root. Only repair this provably
    /// invalid layout. Sorting a normal thread by clocks would break ordering
    /// across federated servers. Read markers use the repaired positions too.
    pub(super) async fn restore(
        &mut self,
        room: &SdkRoom,
        root: &EventId,
        items: Vector<Arc<SdkItem>>,
        online: bool,
    ) -> Vector<Arc<SdkItem>> {
        let mut ids = items.iter().filter_map(|item| item.as_event()?.event_id());
        if ids.next() == Some(root) || !ids.any(|id| id == root) {
            return items;
        }

        if matches!(self, Self::Unchecked | Self::Offline) {
            *self = if online {
                let fetch = server_order(room, root, &items);
                match matrix_sdk::timeout::timeout(fetch, Duration::from_secs(4)).await {
                    Ok(Some(ranks)) => Self::Verified(ranks),
                    _ => Self::Failed,
                }
            } else {
                Self::Offline
            };
        }

        // A thread renders its parent and messages, without room date
        // dividers. The dividers refer to the corrupted page boundaries.
        let mut messages: Vec<_> = items.iter().filter(|item| item.as_event().is_some()).cloned().collect();
        messages.sort_by_cached_key(|item| {
            let event = item.as_event()?;
            Some(self.key(root, event.event_id(), event.is_local_echo(), u64::from(event.timestamp().0)))
        });
        messages.into_iter().collect()
    }

    fn key(&self, root: &EventId, id: Option<&EventId>, local: bool, timestamp: u64) -> (bool, bool, u64) {
        let position = match self {
            Self::Verified(ranks) => id.and_then(|id| ranks.get(id)).map_or(u64::MAX, |i| *i as u64),
            Self::Unchecked | Self::Offline | Self::Failed => timestamp,
        };
        // Stable sorting leaves new sync updates and pending sends in SDK order.
        (id != Some(root), local, position)
    }
}

/// A bounded, one-off repair for an open discussion. A missing event, an
/// unsupported endpoint or a slow server falls back to a stable local order.
async fn server_order(room: &SdkRoom, root: &EventId, items: &Vector<Arc<SdkItem>>) -> Option<Ranks> {
    use matrix_sdk::room::{IncludeRelations, RelationsOptions};
    let mut missing: HashSet<_> = items.iter().filter_map(|item| item.as_event()?.event_id()).collect();
    missing.remove(root);
    let mut from = None;
    let mut order = Vec::with_capacity(missing.len());
    for _ in 0..ROUNDS {
        let options = RelationsOptions {
            from,
            dir: matrix_sdk::ruma::api::Direction::Backward,
            limit: Some(100u16.into()),
            include_relations: IncludeRelations::RelationsOfType(RelationType::Thread),
            recurse: false,
        };
        let page = room.relations(root.to_owned(), options).await.ok()?;
        for event in page.chunk {
            if let Some(id) = event.event_id()
                && missing.remove(id)
            {
                order.push(id.to_owned());
            }
        }
        if missing.is_empty() {
            return Some(order.into_iter().rev().enumerate().map(|(i, id)| (id, i)).collect());
        }
        from = Some(page.next_batch_token?);
    }
    None
}

pub(super) fn relation(content: &TimelineItemContent) -> Option<ThreadRelation> {
    if let Some(root) = content.thread_root() {
        return Some(ThreadRelation::Reply { root: salve_api::EventId::new(root.as_str()) });
    }
    let replies = content.thread_summary()?.num_replies;
    (replies > 0).then_some(ThreadRelation::Root { replies })
}

fn matches_root(open: &Open, root: &EventId) -> bool {
    matches!(&open.view, View::Thread(id) if id == root)
}

/// Accept a root in the main timeline or a thread explicitly referenced by an
/// event there. The thread list can also open an older discussion without
/// scrolling or replacing the live timeline. In that case check the room's
/// own event endpoint for the aggregated thread before opening it.
async fn reachable(room: &SdkRoom, main: &Timeline, root: &EventId) -> Result<bool> {
    if let Some(item) = main.item_by_event_id(root).await {
        let content = item.content();
        return Ok(content.thread_root().is_none()
            && (content.in_reply_to().is_none() || content.thread_summary().is_some())
            && matches!(content, TimelineItemContent::MsgLike(_)));
    }
    if main
        .items()
        .await
        .iter()
        .any(|item| item.as_event().is_some_and(|e| e.content().thread_root().as_deref() == Some(root)))
    {
        return Ok(true);
    }
    let event = room.event(root, None).await.map_err(error::sdk)?;
    Ok(event.event_id() == Some(root) && event.is_thread_root())
}

impl Open {
    pub(super) async fn has_thread_root(&self) -> bool {
        let View::Thread(root) = &self.view else { return false };
        self.timeline.item_by_event_id(root).await.is_some()
    }
}

impl Session {
    async fn thread_preview(&self, room: &SdkRoom, event: TimelineEvent) -> Option<FoundMessage> {
        let sender = event.sender()?;
        if self.is_ignored(&sender) {
            return None;
        }
        let id = salve_api::EventId::new(event.event_id()?.as_str());
        let timestamp_ms = i64::from(event.timestamp()?.0);
        let content = TimelineItemContent::from_event(room, event).await?;
        Some(FoundMessage {
            event: id,
            sender: rooms::person(self, room, &sender).await,
            timestamp_ms,
            content: rooms::preview_of(self, room, &content).await?,
            attachment: None,
        })
    }

    pub(crate) async fn list_threads(
        &self,
        id: &RoomId,
        filter: ThreadFilter,
        from: Option<&str>,
    ) -> Result<Outcome> {
        use matrix_sdk::{
            room::ListThreadsOptions, ruma::api::client::threads::get_threads::v1::IncludeThreads,
        };
        let room = self.room(id)?;
        self.opened(room.room_id()).await?;
        if room.state() != RoomState::Joined {
            return Err(Failure::new(FailureKind::PermissionDenied, "Join before listing threads"));
        }
        let include_threads = match filter {
            ThreadFilter::All => IncludeThreads::All,
            ThreadFilter::Participated => IncludeThreads::Participated,
        };
        let options =
            ListThreadsOptions { include_threads, from: from.map(str::to_owned), limit: Some(20u16.into()) };
        let page = room.list_threads(options).await.map_err(error::sdk)?;
        let mut items = Vec::with_capacity(page.chunk.len());
        let mut seen = HashSet::new();
        for event in page.chunk {
            let summary = event.thread_summary_with_latest_event();
            let replies = summary
                .as_ref()
                .map(|(info, _)| info.num_replies)
                .or_else(|| event.thread_summary().map(|info| info.num_replies));
            let Some(replies) = replies.filter(|n| *n > 0) else { continue };
            let Some(root) = self.thread_preview(&room, event).await else { continue };
            if !seen.insert(root.event.clone()) {
                continue;
            }
            let latest = match summary {
                Some((_, reply)) => self.thread_preview(&room, reply).await,
                None => None,
            };
            items.push(ThreadEntry { root, replies, latest });
        }
        let next = page
            .prev_batch_token
            .filter(|token| !token.is_empty() && Some(token.as_str()) != from)
            .map(Arc::from);
        Ok(Outcome::Threads(ThreadPage { items: items.into(), next }))
    }

    /// The thread shown beside a room, which can hold replies the main timeline lacks.
    pub(crate) fn thread_timeline(&self, room: &matrix_sdk::ruma::RoomId) -> Option<Rc<Timeline>> {
        self.timelines.threads.borrow().get(room).map(|open| Rc::clone(&open.timeline))
    }

    fn active_thread(&self, id: &ThreadId) -> Result<Rc<Open>> {
        let room = parse_room(&id.room)?;
        let root = parse_event(&id.root)?;
        self.timelines
            .threads
            .borrow()
            .get(&room)
            .filter(|open| matches_root(open, &root))
            .cloned()
            .ok_or_else(|| error::not_found("Thread is no longer open"))
    }

    pub(crate) async fn open_thread(self: &Rc<Self>, ctx: &Ctx, id: &ThreadId) -> Result<Outcome> {
        let room = self.room(&id.room)?;
        if room.state() != RoomState::Joined {
            return Err(Failure::new(FailureKind::PermissionDenied, "Join before opening a thread"));
        }
        let root = parse_event(&id.root)?;
        // Fetching relations can involve several round trips. A slow provider
        // must not block other rooms, and closing the panel must cancel the
        // request before it can replace a more recent selection.
        let (build, cancel) = future::abortable(async {
            let main = self.opened(room.room_id()).await?;
            if !reachable(&room, &main.timeline, &root).await? {
                return Err(error::not_found("Expected a thread root in this room"));
            }
            let view = View::Thread(root);
            Ok((self.build_timeline(&room, &view).await?, view))
        });
        let loading = &self.timelines.loading_threads;
        if let Some((_, older)) =
            loading.borrow_mut().insert(room.room_id().to_owned(), (id.root.clone(), cancel))
        {
            older.abort();
        }
        let result = build.await.map_err(|_| Failure::new(FailureKind::Cancelled, "Thread closed"))?;
        loading.borrow_mut().remove(room.room_id());
        let (timeline, view) = result?;
        if !timeline.is_threaded() {
            return Err(error::unexpected("Thread view unavailable"));
        }
        let open = self.install(ctx, room, timeline, view)?;
        self.first_page(ctx, open).await;
        Ok(Outcome::Done)
    }

    pub(crate) fn close_thread(&self, id: &ThreadId) -> Result<Outcome> {
        let room = parse_room(&id.room)?;
        let root = parse_event(&id.root)?;
        let mut loading = self.timelines.loading_threads.borrow_mut();
        if loading.get(&room).is_some_and(|(event, _)| *event == id.root)
            && let Some((_, pending)) = loading.remove(&room)
        {
            pending.abort();
        }
        let mut threads = self.timelines.threads.borrow_mut();
        if threads.get(&room).is_some_and(|open| matches_root(open, &root))
            && let Some(open) = threads.remove(&room)
        {
            abort(&open);
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn thread_history(&self, id: &ThreadId) -> Result<Outcome> {
        let open = self.active_thread(id)?;
        self.paginate(&open).await;
        match &*open.history.borrow() {
            History::Failed(failure) => Err(failure.clone()),
            History::Idle | History::Loading | History::Complete => Ok(Outcome::Done),
        }
    }

    pub(crate) async fn reply_in_thread(&self, id: &ThreadId, text: &str) -> Result<Outcome> {
        if text.trim().is_empty() {
            return Err(error::unexpected("Empty thread reply"));
        }
        let _order = self.send_order.lock().await;
        let open = self.active_thread(id)?;
        let room = self.writable_room(&id.room)?;
        if room.state() != RoomState::Joined {
            return Err(Failure::new(FailureKind::PermissionDenied, "Thread room is no longer joined"));
        }
        queue::check_open(&room).await?;
        let content = mentions::content(&room, text, &salve_api::Mentions::default()).await;
        // The SDK supplies both m.thread and the fallback relation for clients
        // that display the conversation as ordinary replies.
        open.timeline.send(RoomMessageEventContent::from(content).into()).await.map_err(error::unexpected)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn read_thread(&self, id: &ThreadId, event: &salve_api::EventId) -> Result<Outcome> {
        let open = self.active_thread(id)?;
        let event = parse_event(event)?;
        let item = open
            .timeline
            .item_by_event_id(&event)
            .await
            .ok_or_else(|| error::not_found("Thread reply is no longer visible"))?;
        if item.content().thread_root().as_deref() != Some(parse_event(&id.root)?.as_ref()) {
            return Err(error::not_found("Expected a reply in this thread"));
        }
        let receipt =
            if self.privacy.get().public_read { ReceiptType::Read } else { ReceiptType::ReadPrivate };
        open.timeline.send_single_receipt(receipt, event).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::event_id;

    #[test]
    fn a_split_thread_uses_relations_even_with_clock_skew() {
        let root = event_id!("$book");
        let a = event_id!("$first");
        let b = event_id!("$second");
        let next = event_id!("$next");
        let last = event_id!("$last");
        let order = Order::Verified(HashMap::from([(a.to_owned(), 0), (b.to_owned(), 1)]));
        // The provider's page starts at b. New sync events can arrive while
        // the page is being checked. A pending send has no event ID yet.
        let mut events =
            [(Some(b), 10), (Some(root), 999), (Some(a), 20), (Some(next), 5), (Some(last), 5), (None, 1)];
        events.sort_by_key(|(id, ts)| order.key(root, *id, id.is_none(), *ts));
        assert_eq!(events.map(|(id, _)| id), [Some(root), Some(a), Some(b), Some(next), Some(last), None]);
        events.sort_by_key(|(id, ts)| Order::Offline.key(root, *id, id.is_none(), *ts));
        assert_eq!(events.map(|(id, _)| id), [Some(root), Some(next), Some(last), Some(b), Some(a), None]);
    }
}
