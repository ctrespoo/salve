use super::*;

struct Inbox {
    indices: Vec<usize>,
    stored: usize,
    unread: usize,
}

impl Filter {
    fn includes(&self, room: &Room, searching: bool) -> bool {
        match self {
            Self::Archived => room.archived,
            Self::All => !room.archived || searching,
            Self::Unread => !room.archived && (room.mentions > 0 || room.unread > 0 || room.marked_unread),
            Self::Groups => !room.archived && room.kind == RoomKind::Group,
            Self::Favourites => !room.archived && room.favourite,
            Self::List(list) => !room.archived && room.lists.contains(list),
        }
    }
}

impl Salve {
    fn watch_members(&mut self, id: Option<RoomId>) {
        if self.desk.member_room == id {
            return;
        }
        if let Some(old) = self.desk.member_room.take() {
            self.send(Command::UnwatchMembers(old))
        }
        self.members = None;
        self.desk.member_error = None;
        self.desk.member_room = id.clone();
        if let Some(id) = id {
            self.send(Command::WatchMembers(id))
        }
    }
    pub(super) fn page(&mut self, page: Page, w: &mut Window, cx: &mut Cx) {
        self.desk.arriving = None;

        if !self.saving() {
            self.requests.clear_dialog();
        }
        if page == Page::Call
            && self.side_chat
            && let Some(call) = &self.call
        {
            self.select_chat(Some(call.room.clone()), w, cx);
        }
        if let Page::Members(id) = &page {
            self.watch_members(Some(id.clone()));
            self.role_filter = None;
            self.desk.banned = false;
            self.set(Field::Query, "", w, cx)
        } else {
            self.watch_members(self.chat.clone())
        }
        if matches!(page, Page::Settings(_))
            && !matches!(self.page, Page::Settings(_))
            && let Some(a) = self.account()
        {
            self.set(Field::DisplayName, &a.display_name, w, cx)
        }
        if page == Page::Settings(Tab::Profile)
            && matches!(self.desk.profile_editor, profile::Editor::Initial)
            && !self.pending(|cmd| matches!(cmd, Command::LoadProfileStyle))
        {
            self.send(Command::LoadProfileStyle)
        }
        if page == Page::Settings(Tab::About) {
            self.desk.web_app = self.platform.web_app();
        }
        if page == Page::Settings(Tab::Security) {
            self.send(Command::RefreshSecurity)
        }
        if page == Page::Settings(Tab::Devices) {
            self.send(Command::RefreshMediaDevices)
        }
        self.drawer = false;
        self.expanded = false;
        self.page = page;
        match self.page {
            Page::Members(_) => self.focus_field(Field::Query, w, cx),
            Page::Settings(Tab::Profile) => self.focus_field(Field::DisplayName, w, cx),
            _ => self.focus.focus(w, cx),
        }
    }
    pub(super) fn choose_space(&mut self, id: RoomId, w: &mut Window, cx: &mut Cx) {
        let Some(group) = self.space(&id) else { return };
        if matches!(group.membership, Membership::Invited { .. }) {
            if !self.pending(|cmd| matches!(cmd,Command::Join(r) if r==&id)) {
                self.show(Dialog::Room(id), w, cx);
            }
            return;
        }
        let first = group
            .categories
            .iter()
            .flat_map(|c| c.channels.iter())
            .filter(|c| c.access == ChannelAccess::Joined && c.kind != ChannelKind::Voice)
            .min_by_key(|c| (self.desk.last_channel.get(&id) != Some(&c.id), c.kind != ChannelKind::Text))
            .map(|c| c.id.clone());
        self.community = Some(id);
        self.page(Page::Chat, w, cx);
        self.select_chat(first, w, cx);
        self.drawer = self.narrow()
    }
    pub(super) fn open_chat(&mut self, id: RoomId, w: &mut Window, cx: &mut Cx) {
        if let Some(space) = &self.community
            && self.space(space).is_some_and(|c| {
                c.categories
                    .iter()
                    .any(|k| k.channels.iter().any(|ch| ch.id == id && ch.kind != ChannelKind::Voice))
            })
        {
            self.desk.last_channel.insert(space.clone(), id.clone());
        }
        self.select_chat(Some(id), w, cx);
        if self.page == Page::Call && self.side_chat {
            self.drawer = false;
            self.expanded = false
        } else {
            self.page(Page::Chat, w, cx)
        }
        if self.current().is_some_and(|r| r.membership == Membership::Joined && r.permissions.send)
            && self.dialog.is_none()
        {
            self.focus_chat(w, cx);
        }
    }
    /// A tap to open a chat should show its history without the keyboard.
    /// Keep keyboard navigation ready to type on non-touch devices.
    pub(super) fn focus_chat(&self, w: &mut Window, cx: &mut Cx) {
        if w.last_input_was_touch() {
            self.focus.focus(w, cx);
        } else {
            self.composer.update(cx, |i, cx| i.focus(w, cx));
        }
    }
    pub(super) fn select_chat(&mut self, id: Option<RoomId>, w: &mut Window, cx: &mut Cx) {
        self.desk.arriving = None;
        self.hide_spoiler();
        self.clear_selection();
        if self.chat == id {
            return;
        }
        self.desk.reveal_chat.set(false);
        self.cancel_mic_request();
        self.pause_recording();
        self.stop_typing();
        self.flush_draft(cx);
        self.close_panel();
        self.desk.reply_swipe = gestures::ReplySwipe::default();
        self.desk.jump = None;
        self.desk.paging = None;
        self.desk.center_event = None;
        self.desk.to_live = false;
        self.desk.query_id += 1;
        self.desk.expanded.clear();
        self.desk.below = 0;
        self.watch_members(id.clone());
        if let Some(old) = self.chat.take() {
            let value = self.draft(cx);
            if !value.empty() {
                self.drafts.insert(old.clone(), value);
            }
            self.send(Command::CloseTimeline(old));
        }
        self.error = None;
        self.open_error = None;
        self.timeline = None;
        self.raw_history = None;
        self.desk.scrolled = false;
        self.read_marker = None;
        self.read_retry_at = 0;
        self.history.reset(0);
        self.compose = Compose::New;
        self.set_attachment(None, cx);
        self.desk.formatting = false;
        self.chat = id;
        let draft = self.chat.as_ref().and_then(|id| self.drafts.remove(id)).unwrap_or_default();
        self.restore(draft, w, cx);
        if let Some(id) = &self.chat
            && self.room(id).is_none_or(|r| r.membership == Membership::Joined)
        {
            self.send(Command::OpenTimeline(id.clone()));
        }
    }
    pub(super) fn home(&mut self, w: &mut Window, cx: &mut Cx) {
        self.page(Page::Chat, w, cx);
        self.community = None;
        if self.current().is_some_and(|r| !self.list_chat(r)) {
            self.select_chat(None, w, cx);
        }
        self.drawer = self.narrow();
    }
    pub(super) fn return_to_list(&mut self, w: &mut Window, cx: &mut Cx) {
        self.stop_typing();
        self.flush_draft(cx);
        self.hide_spoiler();
        self.drawer = true;
        self.focus.focus(w, cx);
    }

    /// Only expose the depth. The browser must never store room IDs or chat contents.
    pub(super) fn back_steps(&self) -> u8 {
        if !self.narrow() {
            return 0;
        }
        let list = self.page == Page::Chat && self.drawer;
        u8::from(self.community.is_some())
            + u8::from(self.chat.is_some() && !list)
            + u8::from(self.page != Page::Chat || self.desk.pane.is_some() && !list)
            + u8::from(!self.desk.selected_messages.is_empty() && !list)
            + u8::from(self.expanded)
            + u8::from(self.dialog.is_some())
    }

    pub(super) fn browser_back(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.narrow() || self.saving() {
            return;
        }
        if self.dialog.is_some() {
            self.dismiss(w, cx);
        } else if self.expanded {
            self.expanded = false;
        } else if self.page != Page::Chat {
            self.page(Page::Chat, w, cx);
        } else if self.drawer {
            if self.community.is_some() {
                self.home(w, cx);
            }
        } else if !self.desk.selected_messages.is_empty() {
            self.clear_selection();
        } else if self.desk.pane.is_some() {
            self.close_panel();
            self.focus.focus(w, cx);
        } else if self.chat.is_some() {
            self.return_to_list(w, cx);
        } else if self.community.is_some() {
            self.home(w, cx);
        }
    }

    pub(super) fn back(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.desk.text_menu.take().is_some() {
            return;
        }
        if matches!(self.dialog, Some(Dialog::Organize(_))) && self.form.moving.take().is_some() {
            self.error = None;
        } else if self.dialog.is_some() {
            self.dismiss(w, cx)
        } else if !self.desk.selected_messages.is_empty() && self.chat_visible() {
            self.clear_selection();
        } else if self.desk.formatting && self.chat_visible() && self.composer.focus_handle(cx).is_focused(w)
        {
            self.desk.formatting = false
        } else if self.expanded {
            self.expanded = false
        } else if self.drawer {
            self.drawer = false
        } else if self.page == Page::Chat && self.desk.pane.is_some() {
            self.close_panel();
            self.focus_chat(w, cx)
        } else if self.page != Page::Chat {
            self.page(Page::Chat, w, cx)
        } else if !matches!(self.compose, Compose::New) {
            self.cancel_compose(w, cx)
        } else if !self.narrow() && self.community.is_none() {
            self.select_chat(None, w, cx);
            self.focus.focus(w, cx);
        } else if self.narrow() {
            self.return_to_list(w, cx);
        }
    }
    pub(super) fn edit_last(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        if !self.chat_visible()
            || !self.composer.read(cx).value().is_empty()
            || self.focused_field.is_some()
            || self.recorder.is_some()
        {
            return false;
        }
        if let Some(m) = self.timeline.as_ref().and_then(|t| {
            t.items.iter().rev().find_map(|i| match i {
                TimelineItem::Message(m) if messages::editable_text(m).is_some() => Some(m),
                _ => None,
            })
        }) {
            Self::edit_message(m)(self, w, cx);
            true
        } else {
            false
        }
    }
    fn can_cycle_chats(&self) -> bool {
        self.page == Page::Chat
            && self.account().is_some()
            && self.dialog.is_none()
            && self.desk.text_menu.is_none()
            && self.recording_pending.is_none()
            && self.recorder.is_none()
            && self.desk.selected_messages.is_empty()
            && self.desk.pane.is_none()
            && !matches!(self.compose, Compose::Edit(..))
    }

    fn cycle_chat(&mut self, backwards: bool, unread: bool, w: &mut Window, cx: &mut Cx) {
        let destination = if let Some(space) = self.community.as_ref().and_then(|id| self.space(id)) {
            // Named categories can mix text and voice. The unnamed category
            // splits them into two sections. Never join a call on a keypress.
            let channels = space
                .categories
                .iter()
                .filter(|cat| {
                    let section =
                        if cat.id.is_some() { organize::Section::Named } else { organize::Section::Text };
                    self.desk.collapsed.is_empty()
                        || !self.desk.collapsed.contains(&(
                            space.id.clone(),
                            cat.id.clone(),
                            section.title(cat, self.t).to_owned(),
                        ))
                })
                .flat_map(|cat| cat.channels.iter())
                .filter(|ch| ch.kind != ChannelKind::Voice && ch.access == ChannelAccess::Joined)
                .filter_map(|ch| self.room(&ch.id));
            self.adjacent(channels, backwards, unread)
        } else {
            let query = picker::fold(self.value(Field::Search, cx).trim());
            let inbox = self.filtered_chats(&query);
            let rooms = inbox.indices.into_iter().map(|i| self.rooms[i].as_ref());
            self.adjacent(rooms, backwards, unread)
        };
        if let Some(id) = destination {
            self.open_chat(id, w, cx);
            self.desk.reveal_chat.set(true);
        }
    }

    fn adjacent<'a>(
        &self,
        rooms: impl DoubleEndedIterator<Item = &'a Room>,
        backwards: bool,
        unread: bool,
    ) -> Option<RoomId> {
        let candidates = rooms.filter(|r| r.membership == Membership::Joined).map(|r| {
            let eligible =
                !unread || r.marked_unread || alerts::count_for_badge(r.notify, r.unread, r.mentions) > 0;
            (&r.id, eligible)
        });
        let current = self.chat.as_ref();
        let next = if backwards {
            cycle_target(candidates.rev(), current)
        } else {
            cycle_target(candidates, current)
        };
        next.cloned()
    }

    pub(super) fn keyboard(&mut self, e: &gpui_kit::KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        if self.saving() {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        let k = &e.keystroke;
        if self.format_key(e, w, cx)
            || !k.modifiers.shift && k.key == "tab" && self.suggestion_key("tab", w, cx)
        {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        match k.key.as_str() {
            "escape" => self.back(w, cx),
            "up" | "down"
                if k.modifiers.alt
                    && !k.modifiers.control
                    && !k.modifiers.platform
                    && self.can_cycle_chats() =>
            {
                if !e.is_held {
                    self.cycle_chat(k.key == "up", k.modifiers.shift, w, cx);
                }
                w.prevent_default();
            }
            "f1" if k.modifiers == Default::default() && self.dialog.is_none() => {
                w.prevent_default();
                self.open_guide(w, cx)
            }
            "g" if k.modifiers.control && self.dialog.is_none() && self.chat_visible() => {
                self.show_calendar(w, cx);
                w.prevent_default();
            }
            key if k.modifiers == Default::default() && self.calendar_key(key, w) => w.prevent_default(),
            "f" if k.modifiers.control
                && (k.modifiers.shift || self.chat.is_none())
                && self.dialog.is_none()
                && self.account().is_some() =>
            {
                self.show(Dialog::Finder, w, cx)
            }
            "f" if k.modifiers.control
                && self.dialog.is_none()
                && self.desk.pane == Some(Pane::Search)
                && self.page == Page::Chat =>
            {
                self.fields[&Field::History].update(cx, |i, cx| i.focus(w, cx));
            }
            "," if k.modifiers.control && self.dialog.is_none() && self.account().is_some() => {
                self.page(Page::Settings(Tab::Appearance), w, cx)
            }
            "f8" if self.talk.enabled && self.call.is_some() && k.modifiers == Default::default() => {
                if !e.is_held {
                    self.press_talk(talk::Input::Key, w);
                }
                w.prevent_default();
            }
            "m" if k.modifiers.control && k.modifiers.shift && self.talk.enabled && self.call.is_some() => {
                // The normal toggle must never leave a push-to-talk microphone on.
                self.release_talk(None);
                self.desk.ready_until = self.platform.now_ms() + 2400;
            }
            "m" | "d" if k.modifiers.control && k.modifiers.shift && self.call.is_some() => {
                if let Some(c) = &self.call {
                    self.send(if k.key == "m" {
                        call::toggle_microphone(c)
                    } else {
                        Command::SetDeafened(!c.deafened)
                    })
                }
            }
            "+" | "=" | "-" | "0"
                if matches!(self.dialog, Some(Dialog::Image(_) | Dialog::AttachmentPreview)) =>
            {
                self.desk.zoom = match k.key.as_str() {
                    "0" => 1.,
                    "-" => (self.desk.zoom - 0.5).max(1.),
                    _ => (self.desk.zoom + 0.5).min(5.),
                };
            }
            "space" | " "
                if k.modifiers.control
                    && k.modifiers.shift
                    && !k.modifiers.alt
                    && self.dialog.is_none()
                    && self.account().is_some() =>
            {
                self.show(Dialog::Activity, w, cx)
            }
            "k" if k.modifiers.control && self.dialog.is_none() && self.account().is_some() => {
                self.show(Dialog::Jump, w, cx)
            }
            "f" if k.modifiers.control && self.dialog.is_none() && self.chat.is_some() => {
                self.toggle_pane(Pane::Search, w, cx)
            }
            "e" if k.modifiers.control && self.chat_visible() => self.show(Dialog::Emoji, w, cx),
            "up" if self.edit_last(w, cx) => {}
            "end" if k.modifiers.control && self.chat_visible() => self.latest(),
            "tab" if self.dialog.is_some() => {
                if k.modifiers.shift {
                    w.focus_prev(cx)
                } else {
                    w.focus_next(cx)
                }
                if !self.layer.contains_focused(w, cx) {
                    self.layer.focus(w, cx)
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify()
    }

    pub(super) fn workspace(&self, cx: &App) -> Div {
        let show_side = !self.expanded
            && (self.drawer || (!self.narrow() && !(self.page == Page::Call && self.side_chat)));
        let only_side = self.narrow() && show_side;
        let mut area = row().flex_1().min_h_0().items_stretch();
        if !self.expanded && (!self.small() || only_side) {
            area = area.child(self.rail())
        }
        if show_side {
            let side = match self.page {
                Page::Settings(tab) => self.settings_side(tab),
                _ => match self.community.as_ref().and_then(|id| self.space(id)) {
                    Some(c) => self.channels(c),
                    None => self.chats(cx),
                },
            };
            area = area.child(
                col()
                    .bg(rgb(self.p.side))
                    .border_r_1()
                    .border_color(rgb(self.p.line))
                    .when(only_side, |d| d.flex_1())
                    .when(!only_side, |d| {
                        d.w(px(self.desk.width.min(
                            (self.width - if self.desk.pane.is_some() { 786. } else { 580. }).max(240.),
                        )))
                        .flex_none()
                    })
                    .child(side)
                    .when_some(self.call.as_ref(), |d, c| d.child(self.call_summary(c))),
            );
        }
        if show_side && !only_side {
            let weak = self.weak.clone();
            area = area.child(
                div()
                    .w(px(5.))
                    .flex_none()
                    .cursor_col_resize()
                    .hover({
                        let p = self.p;
                        move |d| d.bg(rgb(p.edge))
                    })
                    .on_mouse_down(gpui_kit::MouseButton::Left, move |e, _, cx| {
                        let _ = weak.update(cx, |s, cx| {
                            if e.click_count == 2 {
                                s.desk.width = 318.;
                                s.save_preference("sidebar", "318");
                                cx.notify()
                            } else {
                                s.desk.resizing = true
                            }
                        });
                    }),
            );
        }
        if only_side {
            return area;
        }
        let mut main = fill().overflow_hidden();
        if let Some(call) = &self.call
            && !show_side
            && self.page != Page::Call
        {
            main = main.child(self.call_summary(call))
        }
        main = main.child(match &self.page {
            Page::Chat => self.conversation(false, cx),
            Page::Call => self.call_page(cx),
            Page::Settings(t) => self.settings(*t, cx),
            Page::Members(id) => self.members_page(id, cx),
        });
        if self.page == Page::Chat
            && let Some(pane) = self.desk.pane
        {
            return area.when(!self.small(), |d| d.child(main)).child(self.panel(pane, cx));
        }
        area.child(main)
    }
    fn rail(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let home = self.community.is_none() && !matches!(self.page, Page::Settings(_));
        let rail_width = if self.small() { 64. } else { 80. };
        let marker = |active| {
            center().relative().w_full().flex_none().when(active, |d| {
                d.child(div().absolute().left_0().h(px(26.)).w(px(4.)).rounded_full().bg(rgb(SUN)))
            })
        };
        let unread = self
            .rooms
            .iter()
            .filter(|r| self.list_chat(r) && r.notify != NotifyMode::Muted)
            .map(|r| r.unread.max(r.mentions).max(u32::from(r.marked_unread)))
            .fold(0u32, u32::saturating_add);
        let mut items = fill()
            .w_full()
            .id("spaces")
            .pt_2()
            .items_center()
            .gap(px(14.))
            .overflow_y_scroll()
            .child(
                marker(home).child(
                    self.tinted_tool(
                        "message-circle-more",
                        t.chats,
                        if home { INK } else { p.sub },
                        |s, w, cx| s.home(w, cx),
                    )
                    .size(px(46.))
                    .rounded(px(16.))
                    .bg(rgb(if home { SUN } else { p.panel }))
                    .text_color(rgb(if home { INK } else { p.sub }))
                    .relative()
                    .when(!home && unread > 0, |d| {
                        d.child(
                            pill(unread.to_string(), WHITE, RED).absolute().bottom(px(-4.)).right(px(-5.)),
                        )
                    }),
                ),
            )
            .child(line(p.line).w(px(32.)));
        for c in self.communities.iter() {
            let id = c.id.clone();
            let name = self.name(&c.id).to_string();
            let active = self.community.as_ref() == Some(&id) && !matches!(self.page, Page::Settings(_));
            let unread = !active
                && c.categories.iter().flat_map(|cat| cat.channels.iter()).any(|ch| {
                    self.room(&ch.id)
                        .is_some_and(|r| r.notify != NotifyMode::Muted && (r.unread > 0 || r.marked_unread))
                });
            let mentions: u32 = c
                .categories
                .iter()
                .flat_map(|cat| cat.channels.iter())
                .filter_map(|ch| self.room(&ch.id))
                .map(|r| r.mentions)
                .sum();
            let badge = self.community_avatar(c, 46.).relative().when(mentions > 0, |d| {
                d.child(pill(mentions.to_string(), WHITE, RED).absolute().bottom(px(-4.)).right(px(-4.)))
            });
            items = items.child(
                marker(active)
                    .when(unread, |d| {
                        d.child(div().absolute().left_0().rounded_full().h(px(9.)).w(px(4.)).bg(rgb(p.fg)))
                    })
                    .child(
                        self.hit(format!("space-{id}"), name.clone(), move |s, w, cx| {
                            s.choose_space(id.clone(), w, cx)
                        })
                        .context_actions(self, Dialog::Room(c.id.clone()))
                        .rounded(px(19.))
                        .when(active, |d| d.border_2().border_color(rgb(SUN)).p(px(3.)))
                        .child(badge)
                        .when(self.dialog.is_none(), |d| self.with_tip(d, name.into())),
                    ),
            );
        }
        items = items.child(
            self.tool("plus", t.community, show(Dialog::Community))
                .size(px(46.))
                .bg(rgb(p.panel))
                .rounded(px(16.)),
        );
        col()
            .w(px(rail_width))
            .flex_none()
            .items_center()
            .py_5()
            .gap_4()
            .bg(rgb(p.rail))
            .border_r_1()
            .border_color(rgb(p.line))
            .child(
                img(if self.dense { "brand/symbol@2x.png" } else { "brand/symbol.png" })
                    .size(px(44.))
                    .flex_none(),
            )
            .child(items)
            .when(self.incoming.is_some() && self.alerts_paused(), |d| {
                d.child(self.tinted_tool("phone-incoming", t.incoming, p.ok, show(Dialog::Incoming)))
            })
            .when(
                self.height >= 550. && (self.platform.kind() != PlatformKind::Windows || self.small()),
                |d| d.child(self.tinted_tool("search", t.find_messages, p.sub, show(Dialog::Finder))),
            )
            .child(self.activity_button())
            .when(self.quiet_now(), |d| {
                d.child(self.tinted_tool("bell-off", t.do_not_disturb, p.accent, show(Dialog::Quiet)))
            })
            .child(
                self.tinted_tool(
                    "settings",
                    t.settings,
                    if matches!(self.page, Page::Settings(_)) { INK } else { p.sub },
                    |s, w, cx| s.page(Page::Settings(Tab::Appearance), w, cx),
                )
                .when(matches!(self.page, Page::Settings(_)), |d| d.bg(rgb(SUN)).text_color(rgb(INK))),
            )
            .when_some(self.account(), |d, a| {
                d.child(
                    self.hit("profile", t.profile, |s, w, cx| s.page(Page::Settings(Tab::Profile), w, cx))
                        .context_actions(self, Dialog::Account)
                        .relative()
                        .child(self.avatar(a.user_id.as_str(), &a.display_name, a.avatar.as_ref(), 44.))
                        .child(
                            div()
                                .absolute()
                                .right_0()
                                .bottom_0()
                                .size(px(14.))
                                .rounded_full()
                                .border_2()
                                .border_color(rgb(p.rail))
                                .bg(rgb(match self.connection {
                                    Connection::Online => self.availability_color(),
                                    Connection::Offline => p.edge,
                                    _ => p.accent,
                                })),
                        ),
                )
            })
    }
    pub(super) fn community_avatar(&self, c: &Community, size: f32) -> Div {
        let id = c.avatar.as_ref();
        if let Some(i) = id.and_then(|m| self.picture(m)) {
            center()
                .size(px(size))
                .flex_none()
                .child(img(i).size(px(size)).object_fit(ObjectFit::Cover).rounded(px(15.)))
        } else {
            self.avatar_fallback(c.id.as_str(), self.name(&c.id), id, size, true)
        }
    }
    fn voice_icons(&self, d: Button, v: &Participant, connected: bool) -> Button {
        let p = self.p;
        match call::peer_state(v, connected) {
            call::PeerState::Loading => return d.child(icon("clock", 15., p.sub)),
            call::PeerState::Joining => return d.opacity(0.64).child(icon("clock", 16., p.accent)),
            call::PeerState::Disconnected => return d.opacity(0.6).child(icon("wifi-off", 16., p.bad)),
            call::PeerState::Present => {}
        }
        d.when(v.speaking && v.microphone == Some(true), |d| d.child(icon("audio-lines", 16., p.ok)))
            .when(v.microphone == Some(false), |d| d.child(icon("mic-off", 16., p.sub)))
            .when(v.deafened, |d| d.child(icon("volume-x", 16., p.sub)))
    }
    pub(super) fn list_chat(&self, r: &Room) -> bool {
        r.kind.is_chat()
            && !matches!(&self.desk.arriving, Some((id,Some(_))) if id == &r.id)
            && self.form.previous_rooms.as_ref().is_none_or(|old| old.iter().any(|prev| prev.id == r.id))
            && (!self
                .communities
                .iter()
                .any(|space| space.categories.iter().any(|cat| cat.channels.iter().any(|c| c.id == r.id)))
                || matches!(r.membership, Membership::Invited { .. }))
    }
    fn chat_preview(&self, room: &Room) -> (Div, String, bool, bool) {
        let t = self.t;
        let p = self.p;
        if (self.hide_inbox_previews || self.sharing_privately()) && room.membership == Membership::Joined {
            return (row().gap_1().child(icon("eye-off", 15., p.sub)), t.preview_hidden.into(), false, false);
        }
        let preview = room.latest.as_ref();
        let mut txt = preview
            .map(|v| {
                if v.mine && matches!(v.content, PreviewContent::Call(CallOutcome::Missed)) {
                    t.unanswered_call.into()
                } else {
                    self.preview_text(&v.content)
                }
            })
            .unwrap_or_else(|| t.no_messages.into());
        if matches!(room.membership, Membership::Invited { .. }) {
            txt = t.invited.into()
        } else if room.kind == RoomKind::Group
            && let Some(person) = preview.and_then(|v| v.sender.as_ref())
        {
            txt = format!("{}: {txt}", person.name.split_whitespace().next().unwrap_or_default())
        }
        let invited = matches!(room.membership, Membership::Invited { .. });
        let mut preview_row = row().gap_1();
        if !invited && let Some(v) = preview {
            let tone = if room.unread > 0 || room.marked_unread { p.fg } else { p.sub };
            if v.mine && !matches!(v.content, PreviewContent::Call(_)) {
                let active =
                    self.receipts.get(&room.id).filter(|last| last.matches(v)).map(|last| &last.delivery);
                let delivery = match active {
                    Some(Delivery::Read { .. }) => active,
                    _ => v.receipt.as_ref().or(active),
                };
                let (ic, color) = match delivery {
                    _ if v.pending && !matches!(delivery, Some(Delivery::Failed(_))) => ("clock", tone),
                    Some(Delivery::Delivered) => ("check-check", tone),
                    Some(Delivery::Read { .. }) => ("check-check", p.accent),
                    Some(Delivery::Queued | Delivery::Sending { .. }) => ("clock", tone),
                    Some(Delivery::Failed(f)) if f.kind == FailureKind::ServerUnavailable => ("clock", tone),
                    Some(Delivery::Failed(_))
                        if self.pending(|cmd| matches!(cmd,Command::RetrySend{room:r,..} if *r==room.id)) =>
                    {
                        ("clock", tone)
                    }
                    Some(Delivery::Failed(_)) => ("circle-alert", p.bad),
                    _ => ("check", tone),
                };
                preview_row = preview_row.child(icon(ic, 15., color));
            }
            let ic = match v.content {
                PreviewContent::Voice { duration_ms } => {
                    if matches!(room.kind, RoomKind::Direct { .. } | RoomKind::Notes { .. }) {
                        txt = chat::duration(duration_ms);
                    }
                    Some("mic")
                }
                PreviewContent::Image => Some("image"),
                PreviewContent::Location => Some("place"),
                PreviewContent::Sticker => Some("smile"),
                PreviewContent::Video => Some("video"),
                PreviewContent::File(_) => Some("file-text"),
                PreviewContent::Call(CallOutcome::Started) => Some("phone"),
                PreviewContent::Call(_) => Some("phone-off"),
                _ => None,
            };
            if let Some(ic) = ic {
                preview_row = preview_row.child(icon(
                    ic,
                    15.,
                    if matches!(v.content, PreviewContent::Call(CallOutcome::Missed)) { p.bad } else { tone },
                ));
            }
        }
        let typing = self.typing_label(room, true);
        let writing = typing.is_some();
        if let Some(activity) = typing {
            txt = activity;
            preview_row = row().gap_1()
        } else if let Some(draft) = self.drafts.get(&room.id) {
            txt = format!("{} · {}", t.draft, spoiler::display(&draft.text, false));
            preview_row = row().gap_1().child(icon("pencil", 14., p.accent))
        }
        let pending = self.requests.pending.borrow();
        let posting = pending
            .iter()
            .filter(|(id, _)| !self.requests.echoed.contains(id))
            .filter(|(_, op)| op.outgoing(&room.id))
            .max_by_key(|(id, _)| id.0);
        let posting_now = posting.is_some();
        if let Some((_, op)) = posting {
            txt = match op {
                Pending::Post(_, draft) => draft.file.as_ref().map_or_else(
                    || spoiler::display(&draft.text, false).into_owned(),
                    |file| file.file_name.to_string(),
                ),
                _ => t.voice.into(),
            };
            preview_row = row().gap_1().child(icon("clock", 14., p.accent))
        } else if self.pending(|cmd| match cmd {
            Command::SetNotifications { room: r, .. }
            | Command::SetArchived { room: r, .. }
            | Command::SetChatPinned { room: r, .. }
            | Command::SetFavourite { room: r, .. }
            | Command::SetUnread { room: r, .. }
            | Command::Join(r)
            | Command::Leave(r) => r == &room.id,
            _ => false,
        }) {
            preview_row = preview_row.opacity(0.64).child(icon("clock", 14., p.accent))
        }
        drop(pending);
        if txt.contains(['\n', '\r']) {
            let mut one_line = String::with_capacity(txt.len());
            for part in txt.lines().map(|line| line.trim().trim_start_matches(['#', '>']).trim_start()) {
                if part.is_empty() || part.starts_with("```") || part.starts_with("~~~") {
                    continue;
                }
                if !one_line.is_empty() {
                    one_line.push_str(" · ")
                }
                one_line.push_str(part);
            }
            txt = one_line;
        }
        (preview_row, txt, writing, posting_now)
    }

    fn chat_row(&self, room: &Room) -> Button {
        let p = self.p;
        let id = room.id.clone();
        let selected = self.chat.as_ref() == Some(&id);
        let preview = room.latest.as_ref();
        let (mut preview_row, txt, writing, posting_now) = self.chat_preview(room);
        if room.archived && self.filter != Filter::Archived {
            preview_row = preview_row.child(icon("archive", 14., p.sub))
        }
        if room.favourite {
            preview_row = preview_row.child(icon("heart", 14., p.accent))
        }
        if room.notify == NotifyMode::Muted {
            preview_row = preview_row.child(icon("bell-off", 14., p.sub))
        }
        let indicator = match room.kind {
            RoomKind::Direct { presence: Presence::Online, .. } => Some(p.ok),
            RoomKind::Direct { presence: Presence::Away, .. } => Some(p.accent),
            _ => None,
        };

        self.interactive(format!("room-{id}"), self.name(&room.id).to_string(), move |s, w, cx| {
            s.open_chat(id.clone(), w, cx)
        })
        .w_full()
        .context_actions(self, Dialog::Room(room.id.clone()))
        .h(px(75.))
        .flex_none()
        .px_3()
        .gap_3()
        .rounded(px(16.))
        .hover(move |d| d.bg(rgb(if selected { p.tint } else { p.hover })))
        .when(selected, |d| d.bg(rgb(p.tint)))
        .child(div().relative().flex_none().child(self.room_avatar(room, 46.)).when_some(
            indicator,
            |d, color| {
                d.child(
                    div()
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .size(px(13.))
                        .border_2()
                        .border_color(rgb(p.side))
                        .bg(rgb(color))
                        .rounded_full(),
                )
            },
        ))
        .child(
            fill()
                .gap_1()
                .child(
                    row()
                        .gap_2()
                        .child(self.title(self.name(&room.id).to_string(), 16.).flex_1().truncate())
                        .when_some(
                            posting_now
                                .then(|| self.platform.now_ms())
                                .or_else(|| preview.map(|v| v.timestamp_ms))
                                .or_else(|| (room.active_ms > 0).then_some(room.active_ms)),
                            |d, at| {
                                d.child(label(
                                    self.when(at),
                                    12.,
                                    if room.unread > 0 || room.marked_unread { p.accent } else { p.sub },
                                ))
                            },
                        ),
                )
                .child(
                    preview_row
                        .child(
                            label(
                                txt,
                                14.,
                                if writing && !posting_now {
                                    p.accent
                                } else if room.unread > 0 || room.marked_unread {
                                    p.fg
                                } else {
                                    p.sub
                                },
                            )
                            .flex_1()
                            .truncate()
                            .when(room.unread > 0 || room.marked_unread, |d| d.font_family("Salve Display")),
                        )
                        .when(room.chat_pinned, |d| d.child(icon("pin", 14., p.sub)))
                        .when(room.mentions > 0, |d| d.child(pill(format!("@{}", room.mentions), WHITE, RED)))
                        .when(room.mentions == 0 && (room.unread > 0 || room.marked_unread), |d| {
                            d.child(pill(
                                if room.unread == 0 { "•".to_string() } else { room.unread.to_string() },
                                INK,
                                SUN,
                            ))
                        }),
                ),
        )
    }
    fn pending_invitation(&self, c: &Community, by: Option<&Person>) -> Div {
        let t = self.t;
        let p = self.p;
        div().w_full().h(px(75.)).child(
            self.hit(format!("invitation-{}", c.id), t.space_invite, show(Dialog::Room(c.id.clone())))
                .w_full()
                .h(px(69.))
                .border_1()
                .border_color(rgb(p.accent))
                .px_3()
                .py_2()
                .gap_2()
                .flex_none()
                .bg(rgb(p.tint))
                .child(self.community_avatar(c, 40.))
                .child(
                    fill()
                        .child(bold(t.invited, 12., p.accent))
                        .child(bold(self.name(&c.id).to_owned(), 15., p.fg).truncate())
                        .when_some(by, |d, who| {
                            d.child(label(t.invited_by.replace("{}", &who.name), 13., p.sub).truncate())
                        }),
                )
                .child(icon("chevron-right", 16., p.accent)),
        )
    }
    fn filtered_chats(&self, query: &str) -> Inbox {
        let mut stored = 0;
        let mut unread = 0;
        let mut indices: Vec<_> = self
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if self.community.is_some() || !self.list_chat(r) {
                    return false;
                }
                if r.archived {
                    stored += 1;
                    unread += usize::from(r.unread > 0 || r.mentions > 0 || r.marked_unread);
                }
                self.filter.includes(r, !query.is_empty())
                    && (query.is_empty() || picker::fold(self.name(&r.id)).contains(query) || matches!(&r.kind,RoomKind::Direct{with,..} if with.id.as_str().to_lowercase().contains(query)))
            })
            .map(|(i, _)| i)
            .collect();
        indices.sort_by_key(|&i| (!self.rooms[i].chat_pinned, std::cmp::Reverse(self.rooms[i].active_ms)));
        Inbox { indices, stored, unread }
    }

    fn chats(&self, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let query = picker::fold(self.value(Field::Search, cx).trim());
        let archived = self.filter == Filter::Archived;
        let mut rooms = fill().id("chats").overflow_hidden().px_3().on_key_down(|e, w, cx| {
            match e.keystroke.key.as_str() {
                "down" => w.focus_next(cx),
                "up" => w.focus_prev(cx),
                _ => return,
            }
            cx.stop_propagation()
        });
        if self.loading() {
            for _ in 0..5 {
                rooms = rooms.child(
                    row()
                        .h(px(75.))
                        .gap_3()
                        .child(div().size(px(46.)).rounded_full().bg(rgb(p.soft)))
                        .child(self.skeleton()),
                )
            }
        }
        let Inbox { indices, stored, unread } = self.filtered_chats(&query);
        let invitations: Vec<_> = self
            .communities
            .iter()
            .filter_map(|space| {
                if !matches!(self.filter, Filter::All | Filter::Unread) {
                    return None;
                }
                let Membership::Invited { by } = &space.membership else {
                    return None;
                };
                if !query.is_empty() && !picker::fold(&space.name).contains(&query) {
                    return None;
                }
                Some((space.clone(), by.clone()))
            })
            .collect();
        let count = invitations.len() + indices.len();
        if self.desk.reveal_chat.replace(false)
            && let Some(position) =
                indices.iter().position(|&i| self.chat.as_ref() == Some(&self.rooms[i].id))
        {
            self.desk
                .inbox_scroll
                .scroll_to_item(invitations.len() + position, gpui_kit::ScrollStrategy::Nearest);
        }
        if count > 0 {
            let weak = self.weak.clone();
            let snapshot = self.rooms.clone();
            rooms = rooms.child(
                gpui_kit::uniform_list("chat-rows", count, move |range, _, cx| {
                    let Some(view) = weak.upgrade() else { return vec![] };
                    let s = view.read(cx);
                    range
                        .map(|i| {
                            if let Some((space, by)) = invitations.get(i) {
                                s.pending_invitation(space, by.as_ref())
                            } else {
                                div().child(s.chat_row(&snapshot[indices[i - invitations.len()]]))
                            }
                        })
                        .collect()
                })
                .track_scroll(&self.desk.inbox_scroll)
                .size_full(),
            )
        } else if !self.loading() {
            let message = if query.is_empty() {
                match self.filter {
                    Filter::Archived => t.empty_archive,
                    Filter::List(_) => t.chat_list_empty,
                    Filter::Favourites => t.empty_favourites,
                    Filter::Unread => t.empty_unread,
                    Filter::Groups => t.empty_groups,
                    Filter::All => t.empty_inbox,
                }
            } else {
                t.none
            };
            rooms = rooms.child(
                col()
                    .px_4()
                    .py_3()
                    .gap_3()
                    .items_center()
                    .child(self.hint(message).text_center())
                    .when(self.filter != Filter::All || !query.is_empty(), |d| {
                        d.child(self.btn("arrow-left", t.chats, Self::reset_chat_filters))
                    }),
            );
        }
        fill()
            .child(
                col()
                    .px_5()
                    .py_6()
                    .gap_5()
                    .flex_none()
                    .child(
                        row()
                            .when(archived, |d| {
                                d.child(self.tool("arrow-left", t.back, Self::reset_chat_filters))
                            })
                            .child(
                                self.title(
                                    if archived { t.archived_chats } else { t.chats },
                                    if self.small() || archived { 22. } else { 28. },
                                )
                                .min_w_0()
                                .truncate(),
                            )
                            .child(space())
                            .when(!archived, |d| {
                                let active = matches!(self.filter, Filter::List(_));
                                d.child(
                                    self.tinted_tool(
                                        "chat-lists",
                                        t.chat_lists,
                                        if active { p.accent } else { p.sub },
                                        show(Dialog::ChatLists(None)),
                                    )
                                    .mr_2(),
                                )
                            })
                            .child(
                                self.tinted_tool("square-pen", t.new_chat, INK, show(Dialog::NewChat))
                                    .bg(rgb(SUN))
                                    .text_color(rgb(INK)),
                            ),
                    )
                    .child(
                        row()
                            .bg(rgb(p.panel))
                            .h(px(44.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgb(if self.focused_field == Some(Field::Search) {
                                p.focus
                            } else {
                                p.panel
                            }))
                            .px_3()
                            .gap_1()
                            .child(icon("search", 17., p.sub))
                            .child(div().flex_1().min_w_0().child(
                                Input::new(&self.fields[&Field::Search]).appearance(false).bordered(false),
                            ))
                            .when(!query.is_empty(), |d| {
                                d.child(
                                    self.tool("x", t.clear_chat_search, |s, w, cx| {
                                        s.set(Field::Search, "", w, cx);
                                        s.focus_field(Field::Search, w, cx)
                                    })
                                    .size(px(30.)),
                                )
                            })
                            .when(query.is_empty() && self.width >= 1200., |d| {
                                d.child(
                                    self.hit("jump", t.switcher, show(Dialog::Jump))
                                        .child(pill("Ctrl K", p.sub, p.soft)),
                                )
                            }),
                    )
                    .when(!archived, |d| {
                        if let Filter::List(list) = &self.filter {
                            return d.child(self.active_chat_list(list));
                        }
                        let favourites = self.filter == Filter::Favourites;
                        d.child(
                            row()
                                .flex_wrap()
                                .gap_1()
                                .children(
                                    [
                                        (Filter::All, t.all),
                                        (Filter::Unread, t.unread),
                                        (Filter::Groups, t.groups),
                                    ]
                                    .into_iter()
                                    .map(|(f, l)| {
                                        self.choice(l, self.filter == f, move |s, _, _| s.filter = f.clone())
                                            .px_2()
                                    }),
                                )
                                .child(
                                    self.tinted_tool(
                                        "heart",
                                        t.favourites,
                                        if favourites { p.accent } else { p.sub },
                                        move |s, _, _| {
                                            s.filter =
                                                if favourites { Filter::All } else { Filter::Favourites }
                                        },
                                    )
                                    .size(px(32.))
                                    .rounded_full()
                                    .bg(rgb(if favourites {
                                        p.tint
                                    } else {
                                        p.panel
                                    })),
                                ),
                        )
                    })
                    .when(!query.is_empty(), |d| {
                        d.child(
                            self.hit("find-messages", t.find_messages, Self::find_from_search)
                                .gap_2()
                                .w_full()
                                .px_2()
                                .py_1()
                                .child(icon("search", 17., p.accent))
                                .child(bold(t.find_messages, 14., p.accent).min_w_0().flex_1().truncate())
                                .child(icon("arrow-right", 16., p.accent)),
                        )
                    })
                    .when(archived && stored > 0 && query.is_empty(), |d| d.child(self.hint(t.archive_hint)))
                    .when(self.filter == Filter::All && stored > 0 && query.is_empty(), |d| {
                        d.child(
                            self.hit("archive-inbox", t.archived_chats, |s, _, _| {
                                s.filter = Filter::Archived
                            })
                            .gap_3()
                            .w_full()
                            .px_2()
                            .py_1()
                            .child(icon("archive", 19., p.sub))
                            .child(bold(t.archived_chats, 14., p.sub))
                            .child(space())
                            .when(unread > 0, |d| d.child(pill(unread.to_string(), INK, SUN)))
                            .child(icon("chevron-right", 16., p.sub)),
                        )
                    }),
            )
            .child(rooms)
    }

    pub(super) fn reset_chat_filters(&mut self, w: &mut Window, cx: &mut Cx) {
        self.filter = Filter::All;
        self.set(Field::Search, "", w, cx);
    }

    fn channels(&self, c: &Community) -> Div {
        let p = self.p;
        let t = self.t;
        let id = c.id.clone();
        let mut list =
            fill().id("channels").overflow_y_scroll().track_scroll(&self.desk.channel_scroll).gap_1().px_3();
        // ScrollHandle indexes every child, including category titles and voice participants.
        let reveal = self.desk.reveal_chat.replace(false);
        let mut rows = 0;
        for cat in c.categories.iter() {
            for section in organize::Section::for_category(cat) {
                let mut channels = cat.channels.iter().filter(|v| section.includes(v)).peekable();
                if channels.peek().is_none() && (cat.id.is_none() || !c.permissions.manage_channels) {
                    continue;
                }
                let title = section.title(cat, t);
                let voice = matches!(section, organize::Section::Voice);
                let key = (c.id.clone(), cat.id.clone(), title.to_string());
                let closed = self.desk.collapsed.contains(&key);
                rows += 1;
                list = list.child(
                    self.hit(
                        format!("cat-{:?}-{voice}-{title}", cat.id),
                        title.to_string(),
                        move |s, _, _| s.fold(&key),
                    )
                    .context_actions(self, Dialog::CategoryMenu(c.id.clone(), cat.id.clone(), title.into()))
                    .mt_2()
                    .h(px(36.))
                    .px_2()
                    .gap_2()
                    .child(icon(if closed { "chevron-right" } else { "chevron-down" }, 14., p.sub))
                    .child(bold(title.to_uppercase(), 12., p.sub).min_w_0().truncate())
                    .when(c.permissions.manage_channels && cat.id.is_some(), |d| {
                        d.child(space()).child(self.new_in(&c.id, &cat.id))
                    }),
                );
                if closed {
                    continue;
                }
                for channel in channels {
                    let voice = channel.kind == ChannelKind::Voice;
                    let room = self.room(&channel.id);
                    let cid = channel.id.clone();
                    let active = if voice {
                        self.page == Page::Call && self.call.as_ref().is_some_and(|v| v.room == cid)
                    } else {
                        self.page == Page::Chat && self.chat.as_ref() == Some(&cid)
                    };
                    let color = if active {
                        p.accent
                    } else if room.is_some_and(|r| r.unread > 0 || r.marked_unread) {
                        p.fg
                    } else {
                        p.sub
                    };
                    let access = channel.access;
                    let invitation = match access {
                        ChannelAccess::CanRequest | ChannelAccess::Requested => Some(Dialog::Confirm {
                            title: if access == ChannelAccess::Requested {
                                t.cancel_request
                            } else {
                                t.request_join
                            }
                            .into(),
                            detail: format!(
                                "{}\n{}",
                                display_name(&channel.name, t.channel),
                                if access == ChannelAccess::Requested {
                                    t.withdraw_hint
                                } else {
                                    t.request_hint
                                }
                            ),
                            action: Command::SetInviteRequest {
                                room: cid.clone(),
                                requested: access == ChannelAccess::CanRequest,
                            },
                        }),
                        _ => None,
                    };
                    let menu = if access == ChannelAccess::Joined {
                        Dialog::Room(channel.id.clone())
                    } else {
                        invitation.clone().unwrap_or(Dialog::Restricted)
                    };
                    if reveal && active {
                        self.desk.channel_scroll.scroll_to_item(rows);
                    }
                    rows += 1;
                    list = list.child(
                        self.interactive(
                            format!("channel-{cid}"),
                            display_name(&channel.name, t.channel).to_string(),
                            move |s, w, cx| match access {
                                ChannelAccess::CanJoin => s.send(Command::Join(cid.clone())),
                                ChannelAccess::CanRequest
                                | ChannelAccess::Requested
                                | ChannelAccess::NeedsInvite => {
                                    s.show(invitation.clone().unwrap_or(Dialog::Restricted), w, cx)
                                }
                                ChannelAccess::Joined if voice => s.join_voice(cid.clone(), w, cx),
                                ChannelAccess::Joined => s.open_chat(cid.clone(), w, cx),
                            },
                        )
                        .context_actions(self, menu)
                        .flex_none()
                        .h(px(44.))
                        .px_3()
                        .gap_3()
                        .hover(move |d| d.bg(rgb(if active { p.tint } else { p.hover })))
                        .when(active, |d| d.bg(rgb(p.tint)))
                        .child(icon(
                            match channel.kind {
                                ChannelKind::Text => "hash",
                                ChannelKind::Announcements => "megaphone",
                                ChannelKind::Voice => "volume-2",
                            },
                            20.,
                            color,
                        ))
                        .child(
                            bold(display_name(&channel.name, t.channel).to_string(), 15., color)
                                .truncate()
                                .flex_1(),
                        )
                        .when_some(room, |d, r| {
                            d.when(r.favourite, |d| d.child(icon("heart", 13., p.accent)))
                                .when(self.drafts.contains_key(&r.id), |d| {
                                    d.child(icon("pencil", 13., p.accent))
                                })
                                .when(r.notify == NotifyMode::Muted, |d| {
                                    d.child(icon("bell-off", 14., p.sub))
                                })
                                .when(r.mentions > 0, |d| {
                                    d.child(pill(format!("@{}", r.mentions), WHITE, RED))
                                })
                                .when(r.marked_unread && r.mentions == 0 && r.unread == 0, |d| {
                                    d.child(pill("•", INK, SUN))
                                })
                        })
                        .when(access == ChannelAccess::Requested, |d| d.child(icon("clock", 15., p.accent)))
                        .when(channel.restricted && access != ChannelAccess::Requested, |d| {
                            d.child(icon("lock-keyhole", 14., color))
                        })
                        .when_some(room.filter(|r| r.mentions == 0 && r.unread > 0), |d, r| {
                            d.child(pill(r.unread.to_string(), INK, SUN))
                        }),
                    );
                    let local = self.call.as_deref().filter(|ca| ca.room == channel.id);
                    if voice
                        && let Some(c) = local
                        && let Some(me) = c.participants.first().filter(|v| v.me)
                    {
                        let ready = call::ready(c);
                        rows += 1;
                        list = list.child(
                            self.person_button(&me.person, format!("broadcast-{}", c.room))
                                .ml_10()
                                .mr_3()
                                .h(px(if ready { 38. } else { 53. }))
                                .gap_2()
                                .child(
                                    div()
                                        .opacity(if ready { 1. } else { 0.48 })
                                        .child(self.face(&me.person, 28.)),
                                )
                                .child(fill().child(bold(t.you, 14., p.fg)).when(!ready, |d| {
                                    d.child(label(self.voice_phase(c, true), 12., p.accent).truncate())
                                }))
                                .when(ready && matches!(c.share, ShareState::On { .. }), |d| {
                                    d.child(live(t.live))
                                })
                                .when(me.deafened, |d| d.child(icon("volume-x", 16., p.sub)))
                                .when(ready && me.microphone == Some(false), |d| {
                                    d.child(icon("mic-off", 16., p.bad))
                                })
                                .when(ready && me.speaking, |d| d.child(icon("audio-lines", 16., p.ok))),
                        );
                    }
                    if voice && let Some(c) = local {
                        for v in c.participants.iter().filter(|v| {
                            !v.me
                                && !room.and_then(|r| r.call.as_ref()).is_some_and(|rc| {
                                    rc.participants.iter().any(|m| m.person.id == v.person.id)
                                })
                        }) {
                            let name = self.participant_name(v, &v.person.name);
                            let dialog = Dialog::Volume(v.person.id.clone(), v.device.clone());
                            rows += 1;
                            list = list.child(
                                self.interactive(
                                    format!("live-{}-{}", v.person.id, v.device),
                                    name.clone(),
                                    show(dialog.clone()),
                                )
                                .context_actions(self, dialog)
                                .ml_10()
                                .mr_3()
                                .h(px(38.))
                                .gap_2()
                                .child(self.face(&v.person, 28.))
                                .child(label(name, 14., p.fg).flex_1().truncate())
                                .when(call::transport_ready(c) && v.connected && v.share.is_some(), |d| {
                                    d.child(self.live_badge(&channel.id, &v.person))
                                })
                                .map(|d| self.voice_icons(d, v, call::transport_ready(c))),
                            );
                        }
                    }
                    if voice && let Some(call) = room.and_then(|v| v.call.as_ref()) {
                        for m in call.participants.iter() {
                            if (local.is_some() || self.desk.left_room.as_ref() == Some(&channel.id))
                                && self.account().is_some_and(|a| a.user_id == m.person.id)
                            {
                                continue;
                            }
                            let participant = local.and_then(|ca| {
                                ca.participants
                                    .iter()
                                    .find(|v| v.me && v.person.id == m.person.id)
                                    .or_else(|| ca.participants.iter().find(|v| v.person.id == m.person.id))
                            });
                            rows += 1;
                            list = list.child(
                                self.interactive(
                                    format!("voice-{}-{}", channel.id, m.person.id),
                                    m.person.name.to_string(),
                                    show(Dialog::Person(m.person.clone())),
                                )
                                .context_actions(
                                    self,
                                    participant.filter(|v| !v.me).map_or_else(
                                        || Dialog::Person(m.person.clone()),
                                        |v| Dialog::Volume(v.person.id.clone(), v.device.clone()),
                                    ),
                                )
                                .ml_10()
                                .mr_3()
                                .h(px(38.))
                                .gap_2()
                                .child(self.face(&m.person, 28.))
                                .child(label(m.person.name.to_string(), 14., p.fg).flex_1().truncate())
                                .when(
                                    local.is_none_or(call::transport_ready)
                                        && participant.map_or(m.sharing == Some(true), |v| {
                                            if v.me {
                                                self.call
                                                    .as_ref()
                                                    .is_some_and(|c| matches!(c.share, ShareState::On { .. }))
                                            } else {
                                                v.share.is_some()
                                            }
                                        }),
                                    |d| {
                                        if self.account().is_some_and(|a| a.user_id == m.person.id) {
                                            d.child(live(t.live))
                                        } else {
                                            d.child(self.live_badge(&channel.id, &m.person))
                                        }
                                    },
                                )
                                .when_some(participant, |d, v| {
                                    self.voice_icons(d, v, local.is_some_and(call::transport_ready))
                                }),
                            );
                        }
                    }
                }
            }
        }
        fill()
            .pb_3()
            .gap_2()
            .child(
                self.hit("space-options", self.name(&c.id).to_string(), {
                    let room = id.clone();
                    move |s, w, cx| {
                        s.show(Dialog::Room(room.clone()), w, cx);
                        s.desk.anchor = (if s.small() { 68. } else { 87. }, 77.)
                    }
                })
                .context_actions(self, Dialog::Room(id.clone()))
                .h(px(80.))
                .flex_none()
                .px_5()
                .gap_3()
                .child(self.community_avatar(c, 38.))
                .child(self.title(self.name(&c.id).to_string(), 19.).truncate().flex_1())
                .child(icon("chevron-down", 18., p.sub)),
            )
            .when(c.permissions.invite, |d| {
                d.child(self.btn("user-plus", t.invite_people, show(Dialog::Invite(id.clone()))).mx_5())
            })
            .child(list)
    }
    pub(super) fn loading(&self) -> bool {
        self.rooms.is_empty() && matches!(self.connection, Connection::Connecting | Connection::Syncing)
    }
    pub(super) fn skeleton(&self) -> Div {
        col()
            .gap_2()
            .child(div().w(px(112.)).h(px(14.)).rounded_full().bg(rgb(self.p.soft)))
            .child(div().w(px(164.)).h(px(12.)).rounded_full().bg(rgb(self.p.soft)))
    }
}

/// An already-read current item is still an anchor. The unread filter may also
/// have removed that row entirely since the last keystroke.
fn cycle_target<'a>(
    rows: impl Iterator<Item = (&'a RoomId, bool)>,
    current: Option<&RoomId>,
) -> Option<&'a RoomId> {
    let mut first = None;
    let mut passed_current = false;
    for (id, eligible) in rows {
        if Some(id) == current {
            passed_current = true;
        } else if eligible {
            if passed_current {
                return Some(id);
            }
            first.get_or_insert(id);
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_navigation_wraps_around_the_current_chat() {
        let a = RoomId::new("!a:test");
        let b = RoomId::new("!b:test");
        let c = RoomId::new("!c:test");
        let rows = [(&a, true), (&b, false), (&c, true)];
        assert_eq!(cycle_target(rows.into_iter(), None), Some(&a));
        assert_eq!(cycle_target(rows.into_iter(), Some(&b)), Some(&c));
        assert_eq!(cycle_target(rows.into_iter().rev(), Some(&b)), Some(&a));
        assert_eq!(cycle_target(rows.into_iter(), Some(&c)), Some(&a));
        assert_eq!(cycle_target(rows.into_iter().rev(), Some(&a)), Some(&c));
        assert_eq!(cycle_target(rows.into_iter().take(2), Some(&a)), None);
        assert_eq!(cycle_target(rows.into_iter().take(2), Some(&c)), Some(&a));
        assert_eq!(cycle_target(std::iter::empty(), None), None);
    }
}
