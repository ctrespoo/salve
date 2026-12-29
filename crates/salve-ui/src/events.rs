use super::*;

pub(super) struct PartialSpace {
    pub name: Arc<str>,
    pub missing: String,
}

pub(super) fn active(w: &Window) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = w;
        web_sys::window()
            .and_then(|w| w.document())
            .is_some_and(|d| !d.hidden() && d.has_focus().unwrap_or(false))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        w.is_window_active()
    }
}
// MessageId is scoped to a timeline. EventId survives switching timelines. The first list item is a header.
pub(super) fn restore_anchor(
    old: &Timeline,
    new: &Timeline,
    top: gpui_kit::ListOffset,
) -> Option<gpui_kit::ListOffset> {
    let first = top.item_ix.saturating_sub(1).min(old.items.len().saturating_sub(1));
    let positions: HashMap<_, _> = new
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match item {
            TimelineItem::Message(m) => Some((m.event.as_ref()?, i + 1)),
            _ => None,
        })
        .collect();
    old.items.iter().enumerate().skip(first).find_map(|(i, item)| {
        let TimelineItem::Message(m) = item else { return None };
        Some(gpui_kit::ListOffset {
            item_ix: *positions.get(m.event.as_ref()?)?,
            offset_in_item: if i + 1 == top.item_ix { top.offset_in_item } else { px(0.) },
        })
    })
}

pub(super) fn prepended(old: &Timeline, new: &Timeline) -> bool {
    let Some(delta) = new.items.len().checked_sub(old.items.len()).filter(|n| *n > 0) else { return false };
    if let Some((index, first)) = old.items.iter().enumerate().find_map(|(i, v)| match v {
        TimelineItem::Message(m) => Some((i, m)),
        _ => None,
    }) {
        return matches!(new.items.get(index+delta),Some(TimelineItem::Message(m)) if messages::same_message(first,m));
    }
    matches!(old.history, History::Loading)
}
impl MediaCache {
    fn fail(&mut self, id: MediaId) {
        self.requested.get_mut().remove(&id);
        self.failed.insert(id);
    }
    fn insert(&mut self, id: MediaId, bytes: &[u8], cx: &mut App) {
        let fmt = match image::guess_format(bytes) {
            Ok(image::ImageFormat::Png) => ImageFormat::Png,
            Ok(image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
            Ok(image::ImageFormat::Gif) => ImageFormat::Gif,
            Ok(image::ImageFormat::WebP) => ImageFormat::Webp,
            _ => return self.fail(id),
        };
        let Ok((width, height)) = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .and_then(|r| r.into_dimensions().map_err(std::io::Error::other))
        else {
            return self.fail(id);
        };
        let size =
            bytes.len().saturating_add((width as usize).saturating_mul(height as usize).saturating_mul(4));
        const LIMIT: usize = 128 * 1024 * 1024;
        if size > LIMIT {
            return self.fail(id);
        }
        self.requested.get_mut().remove(&id);
        while self.bytes + size > LIMIT {
            let Some(key) = self
                .pictures
                .iter()
                .filter(|(_, v)| v.used.get().saturating_add(1) < self.generation)
                .min_by_key(|(_, v)| v.used.get())
                .map(|(k, _)| k.clone())
            else {
                return self.fail(id);
            };
            if let Some(old) = self.pictures.remove(&key) {
                self.bytes -= old.size;
                gpui_kit::ImageSource::Image(old.image).remove_asset(cx)
            }
        }
        self.bytes += size;
        self.pictures.insert(
            id,
            Picture {
                image: Arc::new(Image::from_bytes(fmt, bytes.to_vec())),
                size,
                used: Cell::new(self.generation),
            },
        );
    }
    pub(super) fn clear(&mut self, cx: &mut App) {
        for (_, v) in self.pictures.drain() {
            gpui_kit::ImageSource::Image(v.image).remove_asset(cx)
        }
        *self = Self::default()
    }
}
impl Salve {
    pub(super) fn retry_picture(&self, id: &MediaId) -> Div {
        let key = id.clone();
        col().gap_2().items_center().child(self.hint(self.t.media_failed)).child(self.btn(
            "refresh-cw",
            self.t.retry,
            move |s, _, _| {
                s.media.failed.remove(&key);
            },
        ))
    }
}
#[derive(PartialEq)]
pub(super) enum ReadTarget {
    Message(EventId),
    Activity(i64),
}

// An open or muted chat may have a zero unread count. IDs distinguish messages that arrive in the same
// millisecond.
pub(super) fn read_target(last: &TimelineItem, pending: bool) -> Option<ReadTarget> {
    match last {
        TimelineItem::Message(m) if m.body == Body::Undecryptable => None,
        TimelineItem::Message(m) if !m.mine => m.event.clone().map(ReadTarget::Message),
        TimelineItem::Message(m) if pending && m.event.is_some() => {
            Some(ReadTarget::Activity(m.timestamp_ms))
        }
        TimelineItem::Notice { timestamp_ms, .. } if pending => Some(ReadTarget::Activity(*timestamp_ms)),
        _ => None,
    }
}

impl Salve {
    // Run after layout, including when returning from a dialog or scrolling to the bottom.
    pub(super) fn read_visible(&mut self, w: &Window) {
        self.read_discussion(w);
        let Some(r) = self.current() else { return };
        if self.connection != Connection::Online
            || self.read_retry_at > self.platform.now_ms()
            || !self.chat_visible()
            || self.open_error.is_some()
            || !active(w)
            || r.membership != Membership::Joined
        {
            return;
        }
        let Some(t) = &self.timeline else { return };
        if t.focus.is_some() || t.room != r.id {
            return;
        }
        let Some(last) = t.items.last() else { return };
        let Some(target) = read_target(last, r.unread > 0 || r.mentions > 0) else { return };
        if let ReadTarget::Activity(stamp) = target
            && r.latest.as_ref().is_some_and(|v| v.timestamp_ms > stamp)
        {
            return;
        }
        let bounds = self.history.viewport_bounds();
        // Without an explicit anchor, ListAlignment::Bottom places the cursor after the last item.
        let bottom = self.history.logical_scroll_top().item_ix == self.history.item_count();
        let visible = self
            .history
            .bounds_for_item(t.items.len())
            .is_some_and(|end| end.bottom() <= bounds.bottom() + px(1.) && end.bottom() > bounds.top());
        if bounds.size.height <= px(0.) || !(bottom || visible) {
            return;
        }
        if self.read_marker.as_ref().is_some_and(|(id, old)| *id == r.id && *old == target)
            || self
                .requests
                .pending
                .borrow()
                .values()
                .any(|op| matches!(op, Pending::Reading(id) if *id == r.id))
        {
            return;
        }
        let cmd = match &target {
            ReadTarget::Message(event) => Command::ReadThrough { room: r.id.clone(), event: event.clone() },
            ReadTarget::Activity(_) => Command::MarkRead(r.id.clone()),
        };
        self.request(cmd, Pending::Reading(r.id.clone()));
        self.read_marker = Some((r.id.clone(), target))
    }
}
impl Salve {
    pub(super) fn event(&mut self, e: Event, w: &mut Window, cx: &mut Cx) {
        match e {
            Event::Session(state) => {
                let was_signed_in = self.account().is_some();
                self.unreadable_session = matches!(self.session, SessionState::Restoring)
                    && matches!(&state, SessionState::SignedOut {reason: Some(f)} if f.kind == FailureKind::Storage);
                self.session = state;
                match self.session.clone() {
                    SessionState::SignedOut { reason } => {
                        if was_signed_in {
                            self.reset(w, cx)
                        } else {
                            if matches!(self.dialog, Some(Dialog::Waiting)) {
                                self.close(w, cx)
                            }
                            for key in [Field::Password, Field::Token, Field::Key] {
                                self.set(key, "", w, cx)
                            }
                        }
                        if self.provider.is_none() {
                            self.send(Command::DiscoverProvider { server: self.server.clone() })
                        }
                        if self.provider.as_ref().is_some_and(|p| p.password) && self.dialog.is_none() {
                            self.focus_login(w, cx)
                        }
                        self.error = reason.map(|v| v.kind).filter(|_| !self.unreadable_session)
                    }
                    SessionState::WaitingBrowser { ref url } => {
                        self.browser_opened = self.platform.kind() == PlatformKind::Windows;
                        if self.browser_opened {
                            self.platform.open_url(url)
                        }
                        self.show(Dialog::Waiting, w, cx)
                    }
                    SessionState::SignedIn(_) => {
                        if !was_signed_in {
                            self.close(w, cx);
                            self.load_local_drafts();
                        }
                        self.set(Field::Password, "", w, cx);
                        self.set(Field::Token, "", w, cx);
                    }
                    SessionState::Restoring | SessionState::SigningIn => {}
                }
            }
            Event::OwnPresence(own) => self.desk.presence = Some(own),
            Event::SocialSharing(settings) => {
                self.desk.sharing = settings;
                self.desk.interest = profile::Interest::default();
            }
            Event::ContactSignals(signals) => self.desk.signals = signals,
            Event::Recognition { member, value } => self.received_recognition(&member, value),
            Event::Connection(v) => {
                if matches!(v, Connection::Online | Connection::Offline) {
                    self.desk.network_until = 0;
                }
                if v == Connection::Online && self.connection != v {
                    self.media.failed.clear();
                }
                if v == Connection::Online
                    && matches!(self.error, Some(FailureKind::Offline | FailureKind::ConnectionLost))
                {
                    self.error = None
                }
                if v == Connection::Offline {
                    self.writing = Default::default();
                }
                self.connection = v
            }
            Event::Security(v) => self.security = Some(v),
            Event::Verification(v) => {
                self.verification = v;
                if self.verification.is_some() {
                    self.show(Dialog::Verify, w, cx)
                } else if matches!(self.dialog, Some(Dialog::Verify)) {
                    self.close(w, cx)
                }
            }
            Event::Rooms(mut rooms) => {
                self.desk.interest.refresh();
                // The m.direct link may arrive in a later sync after accepting the invitation.
                for old in self.rooms.iter().filter(|r| {
                    matches!(r.kind, RoomKind::Direct { .. })
                        && (matches!(r.membership, Membership::Invited { .. })
                            || self.pending(|cmd| matches!(cmd, Command::Join(id) if id == &r.id)))
                }) {
                    if let Some(i) = rooms.iter().position(|r| {
                        r.id == old.id && r.kind == RoomKind::Group && r.membership == Membership::Joined
                    }) {
                        let room = Arc::make_mut(&mut Arc::make_mut(&mut rooms)[i]);
                        room.kind = old.kind.clone();
                        room.avatar = room.avatar.clone().or_else(|| old.avatar.clone());
                        room.name = old.name.clone();
                    }
                }
                if let Some((id, ReadTarget::Activity(_))) = &self.read_marker
                    && !rooms.iter().any(|r| r.id == *id && (r.unread > 0 || r.mentions > 0))
                {
                    self.read_marker = None;
                }
                if self.desk.pane == Some(Pane::Pins)
                    && let Some(current) = self.current()
                    && rooms.iter().any(|r| r.id == current.id && r.pinned != current.pinned)
                {
                    self.load_pins(current.id.clone())
                }
                if self.desk.pane == Some(Pane::Bookmarks)
                    && let Some(current) = self.current()
                    && rooms.iter().any(|r| r.id == current.id && r.bookmarks != current.bookmarks)
                {
                    self.load_bookmarks(current.id.clone(), false);
                }
                let old = self.current().map(|r| (r.id.clone(), r.membership.clone()));
                if self.rooms.is_empty()
                    && !rooms.is_empty()
                    && self.narrow()
                    && self.chat.is_none()
                    && self.page == Page::Chat
                {
                    self.drawer = true;
                }
                // Keep an open card in sync with native DM observations after
                // a supplemental signal expires. Unrelated room activity must
                // not replace a more recent, direct profile lookup.
                if let Some(profile) = &mut self.desk.profile
                    && !profile.ignored
                {
                    let direct = |rooms: &[Arc<Room>]| {
                        rooms.iter().find_map(|r| {
                            if r.membership == Membership::Joined
                                && let RoomKind::Direct { with, presence, status } = &r.kind
                                && with.id == profile.person.id
                            {
                                Some((*presence, status.clone()))
                            } else {
                                None
                            }
                        })
                    };
                    let next = direct(&rooms);
                    if next != direct(&self.rooms)
                        && let Some((presence, status)) = next
                    {
                        profile.presence = presence;
                        profile.status = status;
                    }
                }
                self.alerts.update_unread(&rooms);
                self.rooms = rooms;
                self.refresh_badge(w);
                self.form.finder.retain_visible(&self.rooms, &self.desk.ignored);
                self.validate_playback(None);
                self.refresh_contacts();
                if let Some((id, member)) = old {
                    if self.room(&id).is_none() {
                        self.select_chat(None, w, cx)
                    } else if matches!(member, Membership::Invited { .. })
                        && self.room(&id).is_some_and(|r| r.membership == Membership::Joined)
                    {
                        self.send(Command::OpenTimeline(id))
                    }
                }
                // Inbox updates never select a chat. Opening a room while the
                // window is focused can publish a read receipt.
            }
            Event::Communities(v) => {
                let pending = self
                    .community
                    .as_ref()
                    .filter(|id| {
                        self.space(id).is_some_and(|s| matches!(s.membership, Membership::Invited { .. }))
                    })
                    .cloned();
                let was_invitation = matches!(&self.dialog, Some(Dialog::Room(id))
                    if self.space(id).is_some_and(|s| matches!(s.membership, Membership::Invited { .. })));
                self.communities = v;
                if self.desk.syncing_channels.as_ref().is_some_and(|id| {
                    self.space(id).is_some_and(|s| s.categories.iter().any(|cat| !cat.channels.is_empty()))
                }) && let Some(id) = self.desk.syncing_channels.take()
                    && self.community.as_ref() == Some(&id)
                    && self.chat.is_none()
                    && self.page == Page::Chat
                    && self.dialog.is_none()
                {
                    self.choose_space(id, w, cx)
                }
                if was_invitation
                    && matches!(&self.dialog, Some(Dialog::Room(id))
                    if self.space(id).is_none_or(|s| s.membership == Membership::Joined))
                {
                    self.close(w, cx);
                }
                if let Some(id) = pending
                    && self.space(&id).is_some_and(|c| c.membership == Membership::Joined)
                {
                    self.choose_space(id, w, cx)
                }
                if self.community.as_ref().is_some_and(|id| self.space(id).is_none()) {
                    self.home(w, cx);
                    return;
                }
                if let Some(id) = &self.chat
                    && self.space(id).is_some()
                {
                    self.choose_space(id.clone(), w, cx)
                }
            }
            Event::Members { room, members } => {
                if self.desk.member_room.as_ref() == Some(&room) {
                    self.desk.member_error = None;
                    self.members = Some(members)
                }
            }
            Event::Thread { root, timeline } => self.update_thread(&root, &timeline, w, cx),
            Event::Typing { room, people } => {
                self.writing.update(room, people, self.platform.now_ms());
            }
            Event::Timeline(t) => {
                self.validate_playback(Some(&t));
                if self.chat.as_ref() == Some(&t.room) {
                    let t = match (self.current().map(|r| &r.kind), self.account()) {
                        (Some(RoomKind::Direct { with, .. }), Some(account)) => {
                            messages::direct_history(t, &account.user_id, &with.id)
                        }
                        (Some(RoomKind::Notes { .. }), Some(account)) => {
                            messages::direct_history(t, &account.user_id, &account.user_id)
                        }
                        _ => t,
                    };
                    self.requests.reconcile(self.raw_history.as_deref(), &t);
                    self.raw_history = Some(t.clone());
                    let t = messages::project(t);
                    self.resolve_reply(&t);
                    self.open_error = None;
                    if self.timeline.as_ref().is_some_and(|old| old.focus != t.focus) {
                        let anchor = if t.focus.is_none() && !self.desk.to_live {
                            // A bottom-aligned list stores an index just past the last item.
                            if self.history.logical_scroll_top().item_ix == self.history.item_count() {
                                self.history.scroll_by(-self.history.viewport_bounds().size.height);
                            }
                            self.timeline
                                .as_ref()
                                .and_then(|old| restore_anchor(old, &t, self.history.logical_scroll_top()))
                        } else {
                            None
                        };
                        self.history.reset(t.items.len() + 1);
                        if t.focus.is_none() {
                            self.desk.to_live = false;
                            if let Some(top) = anchor {
                                self.history.scroll_to(top)
                            } else {
                                self.history.scroll_to_end()
                            }
                        }
                    } else if let Some(old) = self.timeline.as_ref() {
                        let before = old.items.len();
                        let after = t.items.len();
                        let older = prepended(old, &t);
                        if self.desk.scrolled && t.focus.is_none() && after > before && !older {
                            self.desk.below += t.items[before..]
                                .iter()
                                .filter(|m| matches!(m, TimelineItem::Message(_)))
                                .count()
                        }
                        if before != after {
                            if older {
                                let top = self.history.logical_scroll_top();
                                self.history.splice(1..1, after - before);
                                if top.item_ix == 0 && before > 0 {
                                    self.history.scroll_to(gpui_kit::ListOffset {
                                        item_ix: after - before
                                            + 1
                                            + old
                                                .items
                                                .iter()
                                                .position(|v| matches!(v, TimelineItem::Message(_)))
                                                .unwrap_or(0),
                                        offset_in_item: px(0.),
                                    });
                                }
                            } else {
                                if after > before
                                    && t.focus.is_some()
                                    && self.history.logical_scroll_top().item_ix == self.history.item_count()
                                {
                                    self.history.scroll_by(-self.history.viewport_bounds().size.height);
                                }
                                self.history
                                    .splice(before.min(after) + 1..before + 1, after.saturating_sub(before));
                            }
                        }
                    } else {
                        self.history.reset(t.items.len() + 1)
                    }

                    if t.focus.is_none() {
                        if let Some(m) = t.items.iter().rev().find_map(|i| match i {
                            TimelineItem::Message(m) => Some(m),
                            _ => None,
                        }) && m.mine
                        {
                            let voice_ms = match &m.body {
                                Body::Voice { media, .. } => media.duration_ms,
                                _ => None,
                            };
                            self.receipts.insert(
                                t.room.clone(),
                                LastDelivery {
                                    event: m.event.clone(),
                                    at: m.timestamp_ms,
                                    delivery: m.delivery.clone(),
                                    voice_ms,
                                },
                            );
                        } else {
                            self.receipts.remove(&t.room);
                        }
                    }
                    let deleted = |target: &Message| {
                        t.items.iter().any(|item| matches!(item,TimelineItem::Message(m) if m.body == Body::Deleted && messages::same_message(target,m)))
                    };
                    if matches!(&self.compose, Compose::Edit(m, _) if deleted(m)) {
                        self.cancel_compose(w, cx);
                        if matches!(self.desk.rejected, Some((Mutation::Edit, ..))) {
                            self.desk.rejected = None;
                        }
                    }
                    if let Some(queue) = self.failed_posts.get_mut(&t.room) {
                        queue.retain(|draft| !matches!(&draft.mode,Compose::Edit(m,_) if deleted(m)));
                    }
                    if let Some(Dialog::Message(m) | Dialog::Info(m, InfoKind::Message | InfoKind::Reactions)) =
                        &mut self.dialog
                        && let Some(updated) = t.items.iter().find_map(|item| match item {
                            TimelineItem::Message(next) if messages::same_message(m, next) => Some(next),
                            _ => None,
                        })
                    {
                        if updated.body == Body::Deleted {
                            self.close(w, cx)
                        } else {
                            *m = updated.clone();
                        }
                    }
                    if self.desk.pane.is_some() {
                        messages::sync_results(&mut self.desk.results, &t.items);
                        if self.desk.pane == Some(Pane::Threads) {
                            self.desk.thread_list.sync(&t.items);
                        }
                    }
                    if matches!(self.dialog, Some(Dialog::Finder)) {
                        self.form.finder.sync(&t);
                    }
                    self.last_locked = t.items.iter().rposition(messages::locked);
                    self.reconcile_selection(&t, w, cx);
                    self.timeline = Some(t);
                    self.after_timeline();
                }
            }
            Event::Notify(n) => {
                if matches!(self.dialog, Some(Dialog::Activity)) {
                    self.form.activity.newer = true;
                }
                if self.alerts_paused() {
                    return;
                }
                if self.room(&n.room).is_some_and(|r| {
                    r.notify == NotifyMode::Muted || (r.notify == NotifyMode::MentionsOnly && !n.mention)
                }) {
                    return;
                }
                if active(w) && self.chat.as_ref() == Some(&n.room) && self.chat_visible() {
                    return;
                }
                let now = self.platform.now_ms();
                if now - self.last_message >= 800 {
                    self.play(Sound::Message);
                    self.last_message = now;
                }
                if self.notify && !active(w) {
                    let token = self.alerts.remember(alerts::Target {
                        room: n.room,
                        event: Some(n.event),
                        thread: n.thread,
                    });
                    if self.notify_preview {
                        self.platform.notify(
                            token,
                            &n.room_name,
                            &format!("{} · {}", n.sender.name, self.preview_text(&n.content)),
                        )
                    } else {
                        self.platform.notify(token, "Salve", self.t.notify_generic)
                    }
                }
            }
            Event::CallNotAnswered { room, reason } => {
                self.unanswered = Some((room, reason, self.platform.now_ms() + 5000))
            }
            Event::Contacts(users) => {
                self.desk.contacts = users;
                self.refresh_contacts()
            }
            Event::Ignored(list) => {
                if !list.is_empty() {
                    self.desk.appearances.forget(&list);
                    self.desk.art.clear(cx);
                }
                if let Some(profile) = &mut self.desk.profile
                    && list.iter().any(|p| p.id == profile.person.id)
                {
                    profile.ignored = true;
                    profile.presence = Presence::Unknown;
                    profile.status = None;
                    self.desk.interest.refresh();
                }
                self.desk.ignored = list;
                self.form.finder.retain_visible(&self.rooms, &self.desk.ignored);
                self.validate_playback(None);
                self.refresh_contacts()
            }
            Event::CallFailed { room, failure } => {
                self.requests
                    .pending
                    .borrow_mut()
                    .retain(|_, op| !matches!(op,Pending::JoinCall(id) if id==&room));
                if self.call.as_ref().is_some_and(|c| c.room == room) {
                    self.call_changed(None, w, cx)
                }
                if failure.kind != FailureKind::OpenedElsewhere {
                    self.desk.left_room = Some(room.clone());
                }
                self.desk.failure = Some((room, failure));
                self.desk.leave_at = None;
                self.disconnected_sound()
            }
            Event::Call(call) => {
                if self.desk.leaving.is_some() {
                    if call.is_none() {
                        self.desk.previous_voice = None;
                    }
                    self.desk.leaving = call;
                } else if self.desk.previous_voice.is_some()
                    && self.requests.pending.borrow().values().any(|op| matches!(op, Pending::JoinCall(_)))
                    && call.as_ref().is_none_or(|v| {
                        self.desk.previous_voice.as_ref().is_some_and(|old| old.room == v.room)
                    })
                {
                    if call.is_some() {
                        self.desk.previous_voice = call;
                    }
                } else {
                    self.desk.previous_voice = None;
                    self.call_changed(call, w, cx)
                }
            }
            Event::IncomingCall(v) => {
                if let Some(call) = &v
                    && self.incoming.as_ref() != Some(call)
                    && !self.alerts_paused()
                    && self.notify
                    && !active(w)
                {
                    let token = self.alerts.remember(alerts::Target {
                        room: call.room.clone(),
                        event: None,
                        thread: None,
                    });
                    if self.notify_preview {
                        self.platform.notify(
                            token,
                            if self.room(&call.room).is_some_and(|r| r.kind == RoomKind::Group) {
                                self.name(&call.room)
                            } else {
                                self.t.incoming
                            },
                            &call.from.name,
                        )
                    } else {
                        self.platform.notify(token, "Salve", self.t.incoming)
                    }
                }
                self.incoming = v;
                // Avoid losing in-progress forms. The tick opens the dialog
                // once the current interaction is finished, if still ringing.
                if self.incoming.is_some() && self.dialog.is_none() && !self.alerts_paused() {
                    self.show(Dialog::Incoming, w, cx)
                } else if self.incoming.is_none() && matches!(self.dialog, Some(Dialog::Incoming)) {
                    self.close(w, cx)
                }
                self.ringing()
            }
            Event::SharePicker(picker) => self.refresh_picker(picker, cx),
            Event::MediaDevices(v) => {
                if v.speaker != self.devices.speaker || !self.desk.output_applied {
                    self.platform.set_output_device(v.speaker.as_ref());
                    self.desk.output_applied = true;
                }
                self.devices = v
            }
            Event::Finished { request, result } => {
                if let Some(image) = self.requests.previews.get_mut().remove(&request) {
                    image.remove_asset(cx)
                }
                self.requests.echoed.remove(&request);
                if result.is_ok()
                    && let Some((kind, _, _)) = self.desk.rejected
                    && self.requests.jobs.get_mut().iter().any(|j| {
                        j.id == request
                            && matches!(
                                (kind, &j.cmd),
                                (Mutation::Edit, Command::EditMessage { .. })
                                    | (Mutation::Delete, Command::DeleteMessage { .. })
                                    | (Mutation::Reaction, Command::ToggleReaction { .. })
                                    | (Mutation::Forward, Command::Forward { .. })
                            )
                    })
                {
                    self.desk.rejected = None
                }
                self.complete_job(request, result.is_ok());
                let Some(pending) = self.requests.finish(request) else { return };
                if let Pending::Thread(id, task) = pending {
                    self.thread_finished(id, task, result.err().map(|error| error.kind), w, cx);
                    return;
                }
                let form = self.form.pending.contains(&request);
                if form && result.is_err() {
                    self.form.failed = true;
                    self.form.previous_rooms = None;
                    self.desk.saved_until = 0
                }
                self.form.pending.retain(|r| *r != request);
                if form && !self.saving() && self.form.failed {
                    self.focus_dialog(w, cx)
                }
                if form && !self.saving() && !self.form.failed && matches!(result, Ok(Outcome::Done)) {
                    if let Pending::EnablePack(pack, enabled) = &pending {
                        self.form.stickers.updated(pack, *enabled);
                    } else if matches!(self.dialog, Some(Dialog::EditList { .. })) {
                        self.chat_list_saved(w, cx);
                    } else if matches!(self.dialog, Some(Dialog::Organize(_))) {
                        self.form.moving = None;
                        self.focus_dialog(w, cx);
                    } else {
                        self.close(w, cx)
                    }
                }
                if form
                    && let Pending::Navigate(Some(parent)) = &pending
                    && matches!(self.dialog, Some(Dialog::Category(_)))
                    && result.is_ok()
                {
                    let id = parent.clone();
                    self.close(w, cx);
                    self.choose_space(id, w, cx);
                    return;
                }
                match result {
                    Ok(v) => self.outcome(pending, v, w, cx),
                    Err(f) => match pending {
                        Pending::Reading(room) => {
                            if self.chat.as_ref() == Some(&room) {
                                self.read_marker = None;
                                self.read_retry_at = self.platform.now_ms() + 5_000;
                            }
                        }
                        Pending::Change(change) => {
                            self.desk.rejected = Some((change, f.kind, self.platform.now_ms() + 6500))
                        }
                        Pending::Page(room, forward) => {
                            if let Some(t) = self.timeline.as_mut().filter(|t| t.room == room)
                                && self
                                    .desk
                                    .paging
                                    .as_ref()
                                    .is_some_and(|(r, newer)| r == &room && *newer == forward)
                            {
                                self.desk.paging = None;
                                let tl = Arc::make_mut(t);
                                let status = if forward { &mut tl.newer } else { &mut tl.history };
                                *status = History::Failed(f);
                            }
                        }
                        Pending::ReadDrafts => {
                            self.receive_drafts(Vec::new(), w, cx);
                            self.error = Some(f.kind);
                        }
                        Pending::WriteDraft if f.kind == FailureKind::NotFound => {}
                        Pending::Date => self.calendar_result(Err(f.kind), w, cx),
                        Pending::RoomDirectory => {
                            self.directory_failed(f.kind, w, cx);
                        }
                        Pending::ProfileImage(slot, id) => self.desk.art.finish(slot, &id, None),
                        Pending::Media(id) => self.media.fail(id),
                        Pending::Listen => {
                            self.stop_playback();
                            self.error = Some(f.kind);
                        }
                        Pending::Results(room, n) | Pending::Threads(room, n, _) => {
                            if self.desk.query_id == n && self.chat.as_ref() == Some(&room) {
                                self.desk.busy = false;
                                self.desk.result_error = Some(f.kind)
                            }
                        }
                        Pending::LeaveCall => {
                            if let Some(previous) = self.desk.leaving.take() {
                                self.desk.left_room = None;
                                self.call_changed(Some(previous), w, cx)
                            }
                            self.error = Some(f.kind)
                        }
                        Pending::JoinCall(room) => {
                            if self.watch_user.as_ref().is_some_and(|(wanted, _)| *wanted == room) {
                                self.watch_user = None;
                            }
                            if self.desk.leaving.is_some() {
                                return;
                            }

                            if self.desk.failure.is_none()
                                && self.desk.last_call.borrow().as_ref().is_some_and(|v| v.0 == room)
                            {
                                if self.call.as_ref().is_some_and(|c| c.room == room) {
                                    let previous = self.desk.previous_voice.take();
                                    self.call_changed(previous, w, cx)
                                }
                                self.desk.failure = Some((room, f))
                            }
                        }
                        Pending::SeekEvent(room, event) => {
                            if self.chat.as_ref() == Some(&room)
                                && matches!(&self.desk.jump,Some(Jump::Requested(id)) if *id==event)
                            {
                                self.desk.jump = None;
                                // Sending or navigating cancels a pending jump.
                                if f.kind != FailureKind::Cancelled {
                                    self.error = Some(f.kind)
                                }
                            }
                        }
                        Pending::Voice(room, rec, reply) => {
                            if self.chat.as_ref() == Some(&room) {
                                self.desk.to_live = false;
                            }
                            self.desk.failed_voice.push((room, rec, reply));
                            self.error = Some(f.kind)
                        }
                        Pending::Live(room) => {
                            if self.chat.as_ref() == Some(&room) {
                                self.desk.to_live = false;
                                self.error = Some(f.kind)
                            }
                        }
                        Pending::Members(room) => {
                            if self.desk.member_room.as_ref() == Some(&room) {
                                self.desk.member_error = Some(f.kind)
                            }
                        }
                        Pending::Open(room) => {
                            if self.chat.as_ref() == Some(&room) {
                                self.open_error = Some(f.kind)
                            }
                        }
                        Pending::Post(room, draft) => {
                            if self.chat.as_ref() == Some(&room) {
                                self.desk.to_live = false
                            }
                            if let Compose::Edit(target, _) = &draft.mode {
                                if self.timeline.as_ref().is_some_and(|tl| tl.room == room && tl.items.iter().any(|item|
                                    matches!(item, TimelineItem::Message(m) if m.body == Body::Deleted && messages::same_message(target, m)))) {
                                    return;
                                }
                                self.desk.rejected =
                                    Some((Mutation::Edit, f.kind, self.platform.now_ms() + 6500))
                            } else {
                                self.error = Some(f.kind)
                            }
                            self.failed_post(room, draft, w, cx);
                        }
                        _ => self.error = Some(f.kind),
                    },
                }
                // A request can fail before sync or while the rest of the connection is healthy.
                if self.account().is_some()
                    && self.dialog.is_none()
                    && matches!(self.error, Some(FailureKind::Offline | FailureKind::ConnectionLost))
                {
                    self.error = None;
                    self.desk.network_until = self.platform.now_ms() + 7000;
                }
            }
        }
    }

    fn reset(&mut self, w: &mut Window, cx: &mut Cx) {
        self.alerts.clear();
        self.platform.clear_notifications();
        self.close(w, cx);
        self.requests.pending.borrow_mut().clear();
        self.requests.jobs.get_mut().clear();
        self.requests.echoed.clear();
        for (_, image) in self.requests.previews.get_mut().drain() {
            image.remove_asset(cx)
        }
        self.unanswered = None;
        self.stream_ended = false;
        self.filter = Filter::All;
        self.chat = None;
        self.community = None;
        self.page = Page::Chat;
        self.drafts.clear();
        self.local_drafts = Default::default();
        self.writing = Default::default();
        self.failed_posts.clear();
        self.read_marker = None;
        self.receipts.clear();
        self.rooms = Arc::default();
        self.refresh_badge(w);
        self.communities = Arc::default();
        self.members = None;
        self.security = None;
        self.verification = None;
        self.timeline = None;
        self.raw_history = None;
        self.call = None;
        self.incoming = None;
        self.ringing();
        self.stop_playback();
        self.cancel_recorder();
        self.desk.art.clear(cx);
        self.desk = Desk::new(&*self.platform);
        self.media.clear(cx);
        self.compose = Compose::New;
        self.set_attachment(None, cx);
        self.composer.update(cx, |i, cx| i.set_value(String::new(), w, cx));
        for key in self.fields.keys() {
            self.set(*key, "", w, cx)
        }
    }

    fn focus_login(&self, w: &mut Window, cx: &mut App) {
        let field = if self.text(Field::User, cx).is_empty() { Field::User } else { Field::Password };
        self.focus_field(field, w, cx)
    }

    // The community link may arrive one sync after the room.
    pub(super) fn destination_ready(&self, id: &RoomId, parent: Option<&RoomId>) -> bool {
        if let Some(parent) = parent {
            return self.room(id).is_some_and(|r| {
                matches!(r.kind, RoomKind::Text | RoomKind::Announcements | RoomKind::Voice)
            }) && self.space(parent).is_some_and(|s| s.has_channel(id));
        }
        self.room(id).is_some_and(|r| r.membership == Membership::Joined)
            || self.space(id).is_some_and(|s| s.membership == Membership::Joined)
    }
    pub(super) fn outcome(&mut self, op: Pending, v: Outcome, w: &mut Window, cx: &mut Cx) {
        match v {
            Outcome::DevicePasswordRequired(id) => {
                if matches!(&self.dialog, Some(Dialog::Revoke(current, DeviceStep::Review)) if current == &id)
                    && self.can_revoke(&id)
                {
                    self.show(Dialog::Revoke(id, DeviceStep::Password), w, cx);
                }
            }
            Outcome::Community { id, missing } => {
                if !matches!(op, Pending::Navigate(_)) {
                    return;
                }
                // The creation response may arrive before channel links sync. The default channels are
                // general, announcements and voice.
                if self.form.defaults
                    && missing.len() < 3
                    && self.space(&id).is_none_or(|s| s.categories.iter().all(|cat| cat.channels.is_empty()))
                {
                    self.desk.syncing_channels = Some(id.clone());
                }
                self.desk.partial = self
                    .form
                    .creating
                    .take()
                    .filter(|_| !missing.is_empty())
                    .map(|name| PartialSpace { name, missing: missing.join(", ") });
                self.outcome(op, Outcome::Room(id), w, cx)
            }
            Outcome::TextDrafts(drafts) => {
                if matches!(op, Pending::ReadDrafts) {
                    self.receive_drafts(drafts, w, cx);
                }
            }
            Outcome::Matches(page) => {
                if matches!(op, Pending::Find) && matches!(self.dialog, Some(Dialog::Finder)) {
                    self.form.finder.merge(page);
                    self.form.finder.retain_visible(&self.rooms, &self.desk.ignored);
                    if let Some(t) = &self.timeline {
                        self.form.finder.sync(t);
                    }
                }
            }
            Outcome::Threads(page) => {
                if let Pending::Threads(room, n, step) = op
                    && self.chat.as_ref() == Some(&room)
                    && self.desk.pane == Some(Pane::Threads)
                    && n == self.desk.query_id
                {
                    self.desk.thread_list.pages.update(step, page.items, page.next);
                    self.desk.busy = false;
                    if let Some(t) = &self.timeline {
                        self.desk.thread_list.sync(&t.items);
                    }
                }
            }
            Outcome::MessageAt(event) => {
                if matches!(op, Pending::Date) {
                    self.calendar_result(Ok(event), w, cx);
                }
            }
            Outcome::Messages(found) => {
                if let Pending::Results(room, n) = op
                    && self.chat.as_ref() == Some(&room)
                    && n == self.desk.query_id
                {
                    // Pins arrive as the whole set, replacing what a reload left on screen.
                    if self.desk.pane == Some(Pane::Pins) {
                        self.desk.results.clear();
                    }
                    let start = self.desk.results.len();
                    self.desk.results.extend(found.items.iter().cloned());
                    if let Some(t) = self.timeline.as_ref().filter(|t| t.room == room) {
                        messages::sync_results(&mut self.desk.results[start..], &t.items);
                    }
                    self.desk.next = found.next;
                    self.desk.busy = false;
                }
            }
            Outcome::ProfileUpload { slot, id } => self.uploaded_art(slot, id),
            Outcome::ProfileFrames(frames) => {
                if let Pending::ProfileImage(slot, id) = op {
                    self.desk.art.finish(slot, &id, Some(frames));
                }
            }
            Outcome::ProfileStyle(None) => self.send(Command::LoadDeviceStyle),
            Outcome::ProfileStyle(Some(style)) => {
                self.received_style(style, false, matches!(op, Pending::SaveStyle), w, cx)
            }
            Outcome::DeviceStyle(style) => {
                self.received_style(style, true, matches!(op, Pending::SaveStyle), w, cx)
            }
            Outcome::Profile(p) => {
                if matches!(&self.dialog,Some(Dialog::Person(v, _)) if v.id==p.person.id)
                    && matches!(op,Pending::Profile(id) if id==p.person.id)
                {
                    self.desk.interest.refresh();
                    self.receive_profile(p)
                }
            }
            Outcome::Link(url) if matches!(op, Pending::CopyLink) => self.copy_text(url.to_string(), cx),
            Outcome::KeywordAlerts(items) => {
                if matches!(self.dialog, Some(Dialog::Keywords)) {
                    self.form.keywords = Some(items);
                    if matches!(op, Pending::AddedKeyword) {
                        self.set(Field::Keyword, "", w, cx);
                    }
                    if !self.small() {
                        self.focus_field(Field::Keyword, w, cx);
                    }
                }
            }
            Outcome::StickerPacks(packs) => {
                if matches!(op, Pending::StickerPacks) && matches!(self.dialog, Some(Dialog::Stickers(_))) {
                    self.form.stickers.packs = packs;
                }
            }
            Outcome::Done => match op {
                Pending::InlineMessage(room) if self.chat.as_ref() == Some(&room) => {
                    if matches!(self.compose, Compose::Reply(_) | Compose::RestoredReply(_)) {
                        self.cancel_compose(w, cx);
                    }
                    self.focus_chat(w, cx)
                }
                Pending::InviteRequest(id, requested) => self.form.directory.set_requested(&id, requested),
                // A page may contain only filtered events. The list length cannot tell us whether we
                // reached the end.
                Pending::Page(room, forward)
                    if self.desk.paging.as_ref().is_some_and(|(r, f)| r == &room && *f == forward) =>
                {
                    self.desk.paging = None
                }
                Pending::Change(Mutation::Forward) => {
                    self.desk.notice = Some((ActionNotice::Forwarded, self.platform.now_ms() + 2200));
                }
                Pending::SendContact(room) => {
                    if self.chat.as_ref() == Some(&room) {
                        self.follow_send();
                    }
                    self.desk.notice = Some((ActionNotice::ContactQueued, self.platform.now_ms() + 2000));
                }
                Pending::Pin(id) if self.chat.as_ref() == Some(&id) && self.desk.pane == Some(Pane::Pins) => {
                    self.load_pins(id)
                }

                _ => {}
            },
            Outcome::Provider(mut p) => {
                if self.platform.external_login_only() {
                    p.password = false;
                    if matches!(p.registration, Registration::Form { .. }) {
                        p.registration = Registration::Unavailable;
                    }
                }
                self.server = p.server.clone();
                self.user_hint(w, cx);
                if p.password
                    && self.dialog.is_none()
                    && matches!(self.session, SessionState::SignedOut { .. })
                {
                    self.focus_login(w, cx);
                }
                self.provider = Some(p);
                if matches!(self.dialog, Some(Dialog::Register)) {
                    self.focus_dialog(w, cx)
                }
                if matches!(
                    self.error,
                    Some(
                        FailureKind::ProviderNotFound
                            | FailureKind::ProviderUnsupported
                            | FailureKind::InvalidProviderUrl
                    )
                ) {
                    self.error = None;
                }
            }
            Outcome::Room(_) | Outcome::Link(_)
                if !matches!(op, Pending::Navigate(_) | Pending::JoinLink(_))
                    || matches!(self.dialog, Some(Dialog::Key(_))) => {}
            Outcome::Room(id) => {
                self.close(w, cx);
                if let Pending::Navigate(parent) = &op
                    && !self.destination_ready(&id, parent.as_ref())
                {
                    self.page(Page::Chat, w, cx);
                    self.close_panel();
                    self.desk.arriving = Some((id, parent.clone()));
                    return;
                }
                if self.space(&id).is_some() {
                    if self.space(&id).is_some_and(|c| matches!(c.membership, Membership::Invited { .. })) {
                        self.community = Some(id);
                        self.select_chat(None, w, cx);
                        self.page(Page::Chat, w, cx)
                    } else {
                        self.choose_space(id, w, cx)
                    }
                } else {
                    let (parent, event) = match op {
                        Pending::Navigate(p) => (p, None),
                        Pending::JoinLink(e) => (None, Some(e)),
                        _ => return,
                    };
                    self.community = parent.or_else(|| {
                        self.communities.iter().find(|s| s.has_channel(&id)).map(|s| s.id.clone())
                    });
                    self.open_chat(id, w, cx);
                    if let Some(event) = event {
                        self.jump(event)
                    }
                }
            }
            Outcome::RoomDirectory(info) => {
                if matches!(op, Pending::RoomDirectory) {
                    self.form.directory_admin = directory_admin::Editor::Ready(info);
                    self.set(Field::RoomAlias, "", w, cx);
                }
            }
            Outcome::PartialForward(report) => self.desk.forward_reports.push_back(report),
            Outcome::Activity(page) => {
                if let Pending::Activity(step) = op
                    && matches!(self.dialog, Some(Dialog::Activity))
                {
                    self.form.activity.pages.update(step, page.items, page.next);
                }
            }
            Outcome::Directory(page) => {
                if let Pending::Directory(step) = op {
                    self.form.directory.update(step, page.items, page.next);
                }
            }
            Outcome::People(v) => {
                self.form.people = v;
                self.form.searched = true;
            }
            Outcome::RecoveryKey(key) => self.show(Dialog::Key(key), w, cx),
            Outcome::Link(link) => self.show(Dialog::Link(link), w, cx),
            Outcome::Media(bytes) => match op {
                Pending::Media(id) => {
                    self.media.insert(id, &bytes, cx);
                }
                Pending::Save(media) => {
                    let save = self.platform.save_file(Upload {
                        file_name: media.file_name,
                        mime: media.mime,
                        bytes,
                    });
                    cx.spawn(async move |this, cx| {
                        if let Err(e) = save.await {
                            let _ = this.update(cx, |s, cx| {
                                s.error = Some(e.kind);
                                cx.notify()
                            });
                        }
                    })
                    .detach()
                }
                Pending::Listen => self.start_playback(bytes),
                Pending::Video(media) => {
                    self.platform.player().open_video(media.id.as_str(), &media.mime, bytes)
                }
                _ => {}
            },
        }
    }
    pub(super) fn picture(&self, id: &MediaId) -> Option<Arc<Image>> {
        if let Some(img) = self.media.pictures.get(id) {
            img.used.set(self.media.generation);
            return Some(img.image.clone());
        }
        if !self.media.failed.contains(id) && self.media.requested.borrow_mut().insert(id.clone()) {
            self.request(Command::LoadMedia(id.clone()), Pending::Media(id.clone()));
        }
        None
    }
    pub(super) fn failure(&self, e: FailureKind) -> String {
        use FailureKind::*;
        let t = self.t;
        match e {
            Offline => t.offline,
            ProviderNotFound => t.provider_missing,
            InvalidProviderUrl => t.provider_address_invalid,
            ProviderUnsupported => t.provider_old,
            WrongCredentials => t.wrong_login,
            ManageAtProvider => t.provider_session_help,
            AccountDisabled => t.disabled,
            UserNameTaken => t.taken,
            AliasTaken => t.alias_taken,
            InvalidAlias => t.alias_invalid,
            InvalidUserName => t.invalid,
            WeakPassword => t.weak,
            RegistrationClosed => t.closed,
            RegistrationTokenInvalid => t.bad_token,
            SessionExpired => t.expired,
            Cancelled => t.cancelled,
            RateLimited { retry_after_secs: Some(n) } => return t.wait_seconds.replace("{}", &n.to_string()),
            RateLimited { retry_after_secs: None } => t.wait,
            PresenceUnconfirmed => t.presence_unconfirmed,
            InvalidSticker => t.sticker_unavailable,
            InvalidProfileImage => t.profile_media_invalid,
            PermissionDenied => t.denied,
            SpaceChanged => t.space_changed,
            SpaceMoveIncomplete => t.space_move_incomplete,
            NotFound => t.missing,
            ContactLimit { limit } => return t.contact_limit.replace("{}", &limit.to_string()),
            BookmarkLimit { limit } => return t.bookmark_limit.replace("{}", &limit.to_string()),
            AttachmentLimit { max_files, max_bytes } => {
                return t
                    .attachment_limit
                    .replace("{count}", &max_files.to_string())
                    .replace("{size}", &chat::file_size(max_bytes));
            }
            FileTooLarge { limit_bytes: Some(n) } => {
                return format!("{} {}", t.too_large, chat::file_size(n));
            }
            FileTooLarge { limit_bytes: None } => t.too_large,
            WrongRecoveryKey => t.wrong_key,
            VerificationMismatch => t.mismatch,
            CallsUnavailable => t.no_calls,
            PlaybackFailed => t.playback_failed,
            KeywordLimit => return t.keyword_limit.replace("{}", &AlertWord::LIMIT.to_string()),
            MicrophoneDenied => t.no_mic,
            MicrophoneProcessingUnavailable => t.processing_unavailable,
            CameraDenied => t.no_camera,
            CaptureDenied => t.no_capture,
            DeviceNotFound => t.no_device,
            ShareSourceClosed => t.source_closed,
            ShareLost => t.share_lost,
            ConnectionLost => t.lost,
            OpenedElsewhere => t.moved_detail,
            OpenInAnotherTab => t.other_tab,
            ServerUnavailable => t.server_down,
            Storage => t.storage,
            Unexpected => t.unexpected,
        }
        .to_owned()
    }
    pub(super) fn error_bar(&self, e: FailureKind) -> Div {
        row()
            .flex_none()
            .bg(rgb(self.p.risk))
            .px_4()
            .gap_2()
            .child(icon("circle-alert", 18., self.p.bad))
            .child(label(self.failure(e), 14., self.p.bad).flex_1().min_w_0())
            .child(self.tool("x", self.t.close, |s, _, _| s.error = None))
    }
    pub(super) fn play(&self, s: Sound) {
        if !self.muted.contains(&s) && self.ring.is_none() {
            self.platform.play_sound(s)
        }
    }
    pub(super) fn ringing(&mut self) {
        let next = if self.incoming.is_some() && !self.alerts_paused() {
            Some(Sound::IncomingCall)
        } else if self.call.as_ref().is_some_and(|c| c.phase == CallPhase::Ringing) {
            Some(Sound::Calling)
        } else {
            None
        };
        let next = next.filter(|s| !self.muted.contains(s));
        if self.ring != next {
            if let Some(old) = self.ring.take() {
                self.platform.stop_sound(old)
            }
            if let Some(sound) = next {
                if let Some((preview, _)) = self.preview_sound.take() {
                    self.platform.stop_sound(preview)
                }
                self.platform.play_sound(sound)
            }
            self.ring = next;
        }
    }
}
