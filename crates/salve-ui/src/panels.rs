use super::*;
use unicode_segmentation::UnicodeSegmentation;
// Highlight against original byte boundaries even when lowercasing expands a character.
fn excerpt(text: &str, query: &str) -> (String, Option<std::ops::Range<usize>>) {
    let q = picker::fold(query);
    let found = if q.is_empty() { None } else { picker::fold(text).find(&q) };
    let Some(at) = found else {
        let mut short = text.graphemes(true).take(180).collect::<String>();
        if short.len() < text.len() {
            short.push('…')
        }
        return (short, None);
    };
    let mut offset = 0;
    let mut start = 0;
    let mut end = text.len();
    for (i, grapheme) in text.grapheme_indices(true) {
        if offset <= at {
            start = i;
        }
        offset += salve_api::text::search_chars(grapheme).map(char::len_utf8).sum::<usize>();
        if offset >= at + q.len() {
            end = i + grapheme.len();
            break;
        }
    }
    let from = text[..start].grapheme_indices(true).rev().nth(13).map_or(0, |(i, _)| i);
    let to = text[end..].grapheme_indices(true).nth(96).map_or(text.len(), |(i, _)| end + i);
    let mut snippet = String::new();
    if from != 0 {
        snippet.push('…')
    }
    let left = snippet.len() + start - from;
    snippet.push_str(&text[from..to]);
    if to != text.len() {
        snippet.push('…')
    }
    (snippet, Some(left..left + end - start))
}

impl Form {
    fn toggle_destination(&mut self, id: RoomId) {
        if let Some(i) = self.destinations.iter().position(|r| r == &id) {
            self.destinations.remove(i);
        } else {
            self.destinations.push(id)
        }
    }
}
impl Salve {
    pub(super) fn search_snippet(&self, content: &PreviewContent, query: &str) -> Div {
        let p = self.p;
        let (text, hit) = excerpt(&self.preview_text(content), query);
        let snippet = div().text_size(px(14.));
        let Some(range) = hit else { return snippet.child(text) };
        snippet.child(gpui_kit::StyledText::new(text).with_highlights([(
            range,
            gpui_kit::HighlightStyle {
                background_color: Some(rgb(p.tint).into()),
                color: Some(rgb(p.accent).into()),
                ..Default::default()
            },
        )]))
    }

    pub(super) fn toggle_pane(&mut self, pane: Pane, w: &mut Window, cx: &mut Cx) {
        if self.dialog.is_some() {
            self.close(w, cx)
        }
        let Some(room) = self.chat.clone() else { return };
        if self.page != Page::Chat {
            self.page(Page::Chat, w, cx)
        }
        self.drawer = false;
        // Choosing another root replaces an open thread in the same panel.
        if self.desk.pane == Some(pane) && pane != Pane::Thread {
            self.close_panel();
            self.focus_chat(w, cx);
            return;
        }
        let returning = self.desk.pane == Some(Pane::Thread)
            && pane == Pane::Threads
            && self.desk.thread_list.room.as_ref() == Some(&room);
        if !returning && !(self.desk.pane == Some(Pane::Threads) && pane == Pane::Thread) {
            self.desk.thread_list = thread_list::Index::default();
        }
        self.close_panel();
        self.desk.pane = Some(pane);
        // Narrowing the header can remove the button that opened this panel.
        self.focus.focus(w, cx);
        self.desk.reset_results();
        match pane {
            Pane::Thread => {}
            Pane::Threads => {
                self.load_threads(if returning { pagination::Step::Current } else { pagination::Step::First })
            }
            Pane::Pins => self.load_pins(room),
            Pane::Shared(filter) => self.load_shared(room, filter),
            Pane::Bookmarks => self.load_bookmarks(room, false),
            Pane::Members => {
                self.set(Field::MemberQuery, "", w, cx);
                self.focus_field(Field::MemberQuery, w, cx)
            }
            Pane::Search => {
                self.set(Field::History, "", w, cx);
                self.fields[&Field::History].update(cx, |i, cx| {
                    i.set_placeholder(self.t.search, w, cx);
                    i.focus(w, cx)
                })
            }
        }
    }
    pub(super) fn load_pins(&mut self, room: RoomId) {
        self.desk.busy = true;
        self.desk.result_error = None;
        self.desk.query_id += 1;
        self.request(Command::LoadPinned(room.clone()), Pending::Results(room, self.desk.query_id))
    }
    pub(super) fn load_bookmarks(&mut self, room: RoomId, more: bool) {
        if !more {
            self.desk.results.clear();
            self.desk.next = None;
        }
        self.desk.busy = true;
        self.desk.result_error = None;
        self.desk.query_id += 1;
        self.request(
            Command::LoadBookmarks { room: room.clone(), from: self.desk.next.clone() },
            Pending::Results(room, self.desk.query_id),
        );
    }
    pub(super) fn more_results(&mut self, _: &mut Window, cx: &mut Cx) {
        let Some(room) = self.chat.clone() else { return };
        if self.desk.busy {
            return;
        }
        if self.desk.result_error == Some(FailureKind::NotFound)
            && matches!(self.desk.pane, Some(Pane::Search | Pane::Shared(_)))
        {
            self.desk.next = None;
            self.desk.results.clear();
        }
        match self.desk.pane {
            Some(Pane::Pins) => self.load_pins(room),
            Some(Pane::Shared(filter)) => self.load_shared(room, filter),
            Some(Pane::Bookmarks) => self.load_bookmarks(room, true),
            Some(Pane::Search) => self.search_page(true, cx),
            Some(Pane::Thread | Pane::Threads | Pane::Members) | None => {}
        }
    }
    fn remove_saved(&self, room: &RoomId, event: &EventId) -> impl IntoElement + use<> {
        self.tool(
            "x",
            self.t.unbookmark,
            send(Command::SetBookmarks { room: room.clone(), events: vec![event.clone()], saved: false }),
        )
        .id(format!("unsave-{}", event.as_str()))
        .size(px(34.))
    }
    pub(super) fn search_page(&mut self, more: bool, cx: &App) {
        let Some(room) = self.chat.clone() else { return };
        if !more {
            self.desk.results.clear();
            self.desk.next = None;
            self.desk.query = self.text(Field::History, cx).to_string();
        }
        self.desk.query_id += 1;
        self.desk.result_error = None;
        self.desk.busy = !self.desk.query.is_empty();
        if self.desk.busy {
            let from = self.desk.next.clone();
            self.request(
                Command::SearchMessages { room: room.clone(), query: self.desk.query.clone().into(), from },
                Pending::Results(room, self.desk.query_id),
            )
        }
    }
    pub(super) fn jump(&mut self, event: EventId) {
        if self.small() {
            self.close_panel()
        }
        self.desk.jump = Some(Jump::Waiting(event));
        self.desk.to_live = false;
        self.after_timeline();
    }
    pub(super) fn scroll_history(&mut self, cx: &mut Cx) {
        if !self.chat_visible() {
            return;
        }
        let Some(t) = self.timeline.as_ref() else { return };
        let view = self.history.viewport_bounds();
        if view.size.height <= px(0.) {
            return;
        }
        if let Some(event) = self.desk.center_event.take()
            && let Some(i) = t
                .items
                .iter()
                .position(|item| matches!(item,TimelineItem::Message(m) if m.event.as_ref()==Some(&event)))
        {
            // A bottom-aligned anchor follows the last row. Resolve the top of the visible area before
            // looking up the result position.
            let at_end = self.history.logical_scroll_top().item_ix == self.history.item_count();
            if at_end {
                self.history.scroll_by(-view.size.height);
            }
            if let Some(b) = self.history.bounds_for_item(i + 1) {
                let margin = ((view.size.height - b.size.height) * 0.5).max(px(0.));
                self.history.scroll_by(b.top() - view.top() - margin);
            } else if at_end {
                self.history.scroll_to_end();
            }
            cx.notify();
            return;
        }
        let top = self.history.logical_scroll_top().item_ix;
        let newest = top == self.history.item_count();
        let near_start = top <= 2 || newest && self.history.max_offset_for_scrollbar().y <= px(90.);
        let near_end = newest
            || self
                .history
                .bounds_for_item(t.items.len())
                .is_some_and(|b| b.bottom() <= view.bottom() + px(90.));
        let forward = if near_start && matches!(t.history, History::Idle) {
            false
        } else if near_end && t.focus.is_some() && matches!(t.newer, History::Idle) {
            true
        } else {
            return;
        };
        if self.desk.paging.is_some() {
            return;
        }
        self.desk.paging = Some((t.room.clone(), forward));
        self.request(
            if forward { Command::LoadNewer(t.room.clone()) } else { Command::LoadOlder(t.room.clone()) },
            Pending::Page(t.room.clone(), forward),
        )
    }
    pub(super) fn after_timeline(&mut self) {
        let (Some(t), Some(Jump::Waiting(event) | Jump::Requested(event))) =
            (&self.timeline, &self.desk.jump)
        else {
            return;
        };
        if let Some(i) =
            t.items.iter().position(|v| matches!(v,TimelineItem::Message(m) if m.event.as_ref()==Some(event)))
        {
            let view = self.history.viewport_bounds();
            let visible = self
                .history
                .bounds_for_item(i + 1)
                .is_some_and(|b| b.top() >= view.top() && b.bottom() <= view.bottom());
            if !visible {
                self.history.scroll_to(gpui_kit::ListOffset { item_ix: i + 1, offset_in_item: px(0.) })
            }
            self.desk.center_event = Some(event.clone());
            self.desk.jump = Some(Jump::Shown(event.clone(), self.platform.now_ms() + 2800));
        } else if matches!(self.desk.jump, Some(Jump::Waiting(_))) {
            self.request(
                Command::FocusMessage { room: t.room.clone(), event: event.clone() },
                Pending::SeekEvent(t.room.clone(), event.clone()),
            );
            self.desk.jump = Some(Jump::Requested(event.clone()));
        }
    }
    // The core returns to the live timeline on send. Avoid a concurrent FocusLatest.
    pub(super) fn follow_send(&mut self) {
        self.desk.jump = None;
        self.desk.scrolled = false;
        self.desk.below = 0;
        self.desk.to_live = self.timeline.as_ref().is_some_and(|t| t.focus.is_some());
        if !self.desk.to_live {
            self.history.scroll_to_end()
        }
    }
    pub(super) fn latest(&mut self) {
        self.follow_send();
        if self.desk.to_live
            && let Some(t) = &self.timeline
        {
            self.send(Command::FocusLatest(t.room.clone()))
        }
    }
    pub(super) fn panel(&self, pane: Pane, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        let mut panel =
            col()
                .bg(rgb(p.side))
                .border_l_1()
                .border_color(rgb(p.line))
                .when(self.small(), |d| d.flex_1())
                .when(!self.small(), |d| {
                    d.w(px(if matches!(pane, Pane::Thread | Pane::Threads) {
                        (self.width * 0.29).clamp(282., 395.)
                    } else if self.width < 1150. {
                        270.
                    } else {
                        326.
                    }))
                    .flex_none()
                })
                .child(
                    self.bar()
                        .when(pane == Pane::Thread, |d| {
                            d.child(self.tool("arrow-left", t.threads, |s, w, cx| {
                                s.toggle_pane(Pane::Threads, w, cx)
                            }))
                        })
                        .child(
                            self.title(
                                match pane {
                                    Pane::Thread => t.thread,
                                    Pane::Threads => t.threads,
                                    Pane::Members => t.members,
                                    Pane::Pins => t.pins,
                                    Pane::Bookmarks => t.bookmarks,
                                    Pane::Shared(_) => t.shared_content,
                                    Pane::Search => t.search,
                                },
                                17.,
                            )
                            .flex_1(),
                        )
                        .child(
                            self.tool("x", t.close, |s, w, cx| {
                                s.close_panel();
                                s.focus_chat(w, cx)
                            })
                            .id("panel-close"),
                        ),
                );
        if pane == Pane::Threads {
            return self.thread_list_panel(panel);
        }
        if pane == Pane::Thread {
            return self.discussion_panel(panel, cx);
        }
        if let Pane::Shared(filter) = pane {
            return self.shared_panel(panel, filter);
        }
        if pane == Pane::Members {
            panel = panel.child(div().px_3().py_2().child(self.field(Field::MemberQuery, "search", "")));
            let Some(all) = self.members.clone() else { return panel.child(self.members_wait()) };
            let q = picker::fold(&self.value(Field::MemberQuery, cx));
            let mut groups = [
                t.admin,
                t.mod_role,
                t.online,
                t.away,
                t.absent,
                t.presence_unknown,
                t.pending_members,
                t.requests_title,
            ]
            .map(|name| (name, Vec::new()));
            let [admins, mods, online, away, offline, unknown, invited, requests] = &mut groups;
            for (j, m) in all.iter().enumerate() {
                let group = match m.state {
                    MemberState::Requesting if m.can_moderate => &mut requests.1,
                    MemberState::Invited => &mut invited.1,
                    MemberState::Joined => match m.role {
                        Role::Admin => &mut admins.1,
                        Role::Moderator => &mut mods.1,
                        _ => match m.presence {
                            Presence::Online | Presence::Busy => &mut online.1,
                            Presence::Away => &mut away.1,
                            Presence::Offline => &mut offline.1,
                            Presence::Unknown => &mut unknown.1,
                        },
                    },
                    MemberState::Requesting | MemberState::Banned => continue,
                };
                if people::person_matches(&m.person, &q) {
                    group.push(j);
                }
            }
            let mut rows = Vec::new();
            for (name, members) in groups {
                if !members.is_empty() {
                    rows.push((None, format!("{name}  ·  {}", members.len())));
                    rows.extend(members.into_iter().map(|j| (Some(j), String::new())));
                }
            }
            if rows.is_empty() {
                return panel.child(self.hint(t.none).p_4());
            }
            let weak = self.weak.clone();
            return panel.child(
                fill().px_2().child(
                    gpui_kit::uniform_list("members-side", rows.len(), move |range, _, cx| {
                        let Some(s) = weak.upgrade() else { return vec![] };
                        let s = s.read(cx);
                        range
                            .map(|i| {
                                let d = col().h(px(48.)).justify_center();
                                if let Some(j) = rows[i].0 {
                                    let m = &all[j];
                                    let button = if m.state == MemberState::Requesting
                                        && let Some(id) = &s.chat
                                    {
                                        s.interactive(
                                            format!("side-{j}"),
                                            s.t.requests_title,
                                            show(Dialog::Moderate(id.clone(), m.person.id.clone())),
                                        )
                                    } else {
                                        s.member_button(&m.person, format!("side-{j}"), s.chat.as_ref())
                                    };
                                    d.child(
                                        button
                                            .w_full()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .hover(move |d| d.bg(rgb(p.hover)))
                                            .px_3()
                                            .gap_3()
                                            .h_full()
                                            .child(s.face(&m.person, 34.))
                                            .child(
                                                bold(m.person.name.to_string(), 14., p.fg)
                                                    .w(px(if s.small() {
                                                        (s.width - 124.).max(52.)
                                                    } else if s.width < 1150. {
                                                        156.
                                                    } else {
                                                        212.
                                                    }))
                                                    .truncate(),
                                            )
                                            .when_some(
                                                s.presence_style(m.presence)
                                                    .filter(|_| m.state == MemberState::Joined),
                                                |d, (name, color)| {
                                                    d.child(
                                                        div()
                                                            .id(("member-presence", j))
                                                            .aria_label(name)
                                                            .flex_none()
                                                            .size(px(8.))
                                                            .rounded_full()
                                                            .bg(rgb(color)),
                                                    )
                                                },
                                            ),
                                    )
                                } else {
                                    d.child(s.section(&rows[i].1).ml_3())
                                }
                            })
                            .collect()
                    })
                    .size_full(),
                ),
            );
        }
        if pane == Pane::Search {
            panel = panel.child(
                row()
                    .pt_4()
                    .px_3()
                    .gap_1()
                    .child(fill().child(self.field(Field::History, "search", "")))
                    .when(!self.value(Field::History, cx).is_empty(), |d| {
                        d.child(
                            self.tool("x", t.clear_query, |s, w, cx| {
                                s.set(Field::History, "", w, cx);
                                s.search_page(false, cx);
                                s.fields[&Field::History].update(cx, |i, cx| i.focus(w, cx))
                            })
                            .id("clear-search")
                            .size(px(28.)),
                        )
                    })
                    .child(self.tool("arrow-right", t.search, Self::find_message).id("find-go"))
                    .child(self.tool("calendar", t.jump_date, Self::show_calendar).id("open-calendar")),
            )
        }
        if matches!(pane, Pane::Pins | Pane::Bookmarks) {
            let mut tabs = row().gap_2().px_3().pt_3().flex_wrap().flex_none();
            for (section, name) in [(Pane::Pins, t.tab_pins), (Pane::Bookmarks, t.tab_bookmarks)] {
                tabs = tabs.child(
                    self.choice(name, section == pane, move |s, w, cx| {
                        if s.desk.pane != Some(section) {
                            s.toggle_pane(section, w, cx);
                        }
                    })
                    .flex_1(),
                );
            }
            panel = panel.child(tabs);
        }
        let saved_in = self.current().filter(|_| pane == Pane::Bookmarks);
        let mut body = col().gap_2().p_3();
        if saved_in.is_some() {
            body = body.child(self.hint(t.bookmarks_hint).mb_1());
        }
        for (i, m) in self.desk.results.iter().enumerate() {
            let event = m.event.clone();
            let snippet = self.search_snippet(&m.content, &self.desk.query);
            let card = self
                .hit(format!("found-{i}"), t.go_to, move |s, _, _| s.jump(event.clone()))
                .flex_1()
                .min_w_0()
                .p_3()
                .child(
                    fill()
                        .gap_2()
                        .child(
                            row()
                                .gap_2()
                                .child(self.face(&m.sender, 26.))
                                .child(bold(m.sender.name.to_string(), 14., p.fg).truncate().flex_1())
                                .child(label(self.when(m.timestamp_ms), 12., p.sub)),
                        )
                        .child(snippet),
                );
            body = body.child(
                row()
                    .rounded(px(12.))
                    .bg(rgb(p.panel))
                    .child(card)
                    .when_some(saved_in, |d, room| d.child(self.remove_saved(&room.id, &m.event))),
            );
        }
        // A missing event or an ignored author must not leave an unremovable
        // bookmark. Offer removal without leaking any hidden content.
        if let Some(room) = saved_in
            && !self.desk.busy
            && self.desk.next.is_none()
            && self.desk.result_error.is_none()
            && self.desk.results.len() < room.bookmarks.len()
        {
            for event in
                room.bookmarks.iter().filter(|event| !self.desk.results.iter().any(|m| m.event == **event))
            {
                body = body.child(
                    row()
                        .rounded(px(12.))
                        .bg(rgb(p.panel))
                        .child(self.hint(t.bookmark_missing).p_3().flex_1())
                        .child(self.remove_saved(&room.id, event)),
                );
            }
        }
        if self.desk.busy {
            if self.slow(|cmd| {
                matches!(
                    cmd,
                    Command::SearchMessages { .. } | Command::LoadPinned(_) | Command::LoadBookmarks { .. }
                )
            }) {
                body =
                    body.child(self.hint(if pane == Pane::Search { t.searching_history } else { t.loading }))
            }
        } else if let Some(kind) = self.desk.result_error {
            body = body.child(self.hint(self.failure(kind))).child(self.btn(
                "refresh-cw",
                t.retry,
                Self::more_results,
            ))
        } else if self.desk.next.is_some() {
            let label = if pane == Pane::Search && self.desk.results.is_empty() {
                body = body.child(self.hint(t.no_recent_matches));
                t.shared_scan
            } else {
                t.load_more
            };
            body = body.child(self.btn("", label, Self::more_results))
        } else if self.desk.results.is_empty() && saved_in.is_none_or(|r| r.bookmarks.is_empty()) {
            body = body.child(self.hint(if pane == Pane::Search && self.desk.query.is_empty() {
                t.find_in_room
            } else if pane == Pane::Bookmarks {
                t.no_bookmarks
            } else if pane == Pane::Pins {
                t.no_pins
            } else {
                t.none
            }))
        }
        panel.child(
            fill().id(format!("results-{}", self.desk.query)).overflow_y_scroll().child(body.flex_none()),
        )
    }
    pub(super) fn destination_name(&self, r: &Room) -> String {
        let name = self.chat_title(r);
        if let Some(c) = self.communities.iter().find(|c| c.has_channel(&r.id)) {
            format!("{name} · {}", self.name(&c.id))
        } else {
            name
        }
    }
    pub(super) fn jump_rooms(&self, cx: &App) -> Vec<&Room> {
        let sending = matches!(self.dialog, Some(Dialog::Forward(_) | Dialog::ShareContact(_)));
        let q = picker::fold(&self.value(Field::PaletteQuery, cx));
        self.rooms
            .iter()
            .map(AsRef::as_ref)
            .filter(|r| {
                r.membership == Membership::Joined
                    && (!sending || (r.permissions.send && r.kind != RoomKind::Voice))
                    && (q.is_empty() || picker::fold(&self.destination_name(r)).contains(&q))
            })
            .collect()
    }
    pub(super) fn choose_destination(&mut self, id: RoomId, w: &mut Window, cx: &mut Cx) {
        if let Some(Dialog::ShareContact(person)) = &self.dialog {
            self.show(Dialog::ConfirmContact { person: person.clone(), room: id }, w, cx);
            return;
        }
        if matches!(self.dialog, Some(Dialog::Forward(_))) {
            self.form.toggle_destination(id);
            self.focus_palette(w, cx);
            return;
        }
        self.close(w, cx);
        self.community = self.communities.iter().find(|c| c.has_channel(&id)).map(|c| c.id.clone());
        self.open_chat(id, w, cx)
    }
    pub(super) fn switcher(&self, forward: Option<&Arc<[EventId]>>, cx: &App) -> Div {
        let p = self.p;
        let mut d = col().gap_2();
        if let Some(events) = forward.filter(|v| v.len() > 1)
            && let Some(timeline) = self.timeline.as_ref()
        {
            let lines = selection::ordered(timeline, events).enumerate().map(|(index, m)| {
                let (text, _) = excerpt(&self.summary(m), "");
                row()
                    .gap_2()
                    .flex_none()
                    .child(bold(format!("{}", index + 1), 13., p.accent).w(px(20.)))
                    .child(self.hint(text).flex_1().min_w_0().truncate())
            });
            d = d.child(
                col()
                    .gap_1()
                    .rounded(px(12.))
                    .bg(rgb(p.soft))
                    .p_3()
                    .child(bold(self.message_count(events.len()), 15., p.fg))
                    .child(col().id("forward-preview").max_h(px(66.)).overflow_y_scroll().children(lines)),
            );
        }
        if let Some(message) = forward.filter(|v| v.len() == 1).and_then(|v| v.first())
            && let Some(m) =
                self.timeline.as_ref().and_then(|tl| messages::message_by_event(&tl.items, message))
        {
            d = d.child(
                row()
                    .p_3()
                    .gap_3()
                    .rounded(px(12.))
                    .bg(rgb(p.soft))
                    .child(self.face(&m.sender, 36.))
                    .child(
                        fill()
                            .child(bold(m.sender.name.to_string(), 14., p.accent).truncate())
                            .child(self.hint(excerpt(&self.summary(m), "").0).truncate()),
                    )
                    .when_some(
                        match &m.body {
                            Body::Sticker(v) | Body::Image(v) => self.picture(&v.id),
                            _ => None,
                        },
                        |d, i| d.child(img(i).size(px(48.)).object_fit(ObjectFit::Cover).rounded(px(8.))),
                    ),
            );
        }
        if let Some(Dialog::ShareContact(person)) = &self.dialog {
            d = d.child(self.contact_preview(person)).child(self.section(self.t.sending_to));
        }
        d = d.child(self.field(Field::PaletteQuery, "search", ""));
        let navigate = matches!(self.dialog, Some(Dialog::Jump));
        if navigate && let Some(user) = links::profile_id(&self.value(Field::PaletteQuery, cx)) {
            return d.child(self.menu(
                "user",
                format!("{} · {user}", self.t.person_profile),
                show(Dialog::Person(self.contact_person(&user), None)),
            ));
        }
        if navigate
            && let Some((link, _)) =
                links::resolve_room(self.web_client.as_deref(), &self.value(Field::PaletteQuery, cx))
        {
            let address = self.value(Field::PaletteQuery, cx);
            let name = link.name(self);
            let hint = if link.event.is_some() { self.t.go_to } else { self.t.open_link };
            return d.child(self.menu("arrow-right", format!("{hint} · {name}"), move |s, w, cx| {
                s.visit_link(&address, w, cx);
            }));
        }
        let rooms = self.jump_rooms(cx);
        if rooms.is_empty() {
            d = d.child(self.hint(self.t.none).p_3())
        }
        let capacity = if !navigate { 4 } else { ((self.height - 248.) / 54.).clamp(3., 12.) as usize };
        let start = (self.desk.destination + 1).saturating_sub(capacity);
        let mut options = col().gap_1();
        for (i, room) in rooms.into_iter().enumerate().skip(start) {
            let id = room.id.clone();
            let name = self.destination_name(room);
            options = options.child(
                self.hit(format!("to-{id}"), name.clone(), move |s, w, cx| {
                    s.choose_destination(id.clone(), w, cx)
                })
                .p_2()
                .gap_3()
                .flex_none()
                .when(
                    if forward.is_some() {
                        self.form.destinations.contains(&room.id)
                    } else {
                        i == self.desk.destination
                    },
                    |d| d.bg(rgb(self.p.tint)),
                )
                .child(self.room_avatar(room, 36.))
                .child(self.title(name, 15.).truncate().flex_1())
                .when(forward.is_some() && i == self.desk.destination, |d| {
                    d.child(icon("chevron-right", 14., p.sub))
                })
                .when(forward.is_some(), |d| {
                    let selected = self.form.destinations.contains(&room.id);
                    d.child(icon(
                        if selected { "circle-check" } else { "circle" },
                        20.,
                        if selected { p.accent } else { p.sub },
                    ))
                }),
            )
        }
        d = d.child(
            col()
                .id(format!("options-{start}"))
                .max_h(px(capacity as f32 * 56.))
                .overflow_y_scroll()
                .child(options.flex_none()),
        );
        if let Some(events) = forward {
            let n = self.form.destinations.len();
            let selected = Arc::clone(events);
            if self
                .form
                .destinations
                .iter()
                .any(|id| self.room(id).is_some_and(|r| r.encryption == Encryption::NotEncrypted))
            {
                d = d.child(
                    row()
                        .gap_2()
                        .child(icon("lock-keyhole-open", 14., p.accent))
                        .child(label(self.t.forward_warning, 13., p.accent).flex_1().min_w_0()),
                );
            }
            d = d.child(self.rule()).child(
                row()
                    .gap_2()
                    .px_2()
                    .child(
                        fill()
                            .child(self.hint(if n == 1 {
                                self.t.single_selected.to_owned()
                            } else {
                                self.t.selected_count.replace("{}", &n.to_string())
                            }))
                            .when(n > 0, |d| {
                                d.child(
                                    bold(
                                        self.form
                                            .destinations
                                            .iter()
                                            .take(3)
                                            .map(|id| {
                                                self.room(id).map_or_else(
                                                    || self.name(id).to_owned(),
                                                    |r| self.destination_name(r),
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                            .join(", "),
                                        13.,
                                        p.fg,
                                    )
                                    .truncate(),
                                )
                            }),
                    )
                    .when(n > 0, |d| {
                        d.child(self.primary("send-horizontal", self.t.forward, move |s, w, cx| {
                            s.forward_selected(&selected, w, cx)
                        }))
                    }),
            )
        }
        d
    }
    pub(super) fn readers<'a>(&'a self, m: &'a Message) -> impl Iterator<Item = &'a ReadReceipt> {
        messages::readers(self.raw_history.as_ref().map_or(&[][..], |t| t.items.as_ref()), m)
    }
    pub(super) fn info_rows(&self, m: &Message, kind: InfoKind) -> Div {
        let t = self.t;
        let p = self.p;
        let mut d = col().gap_1();
        if kind == InfoKind::Reactions {
            for reaction in m.reactions.iter() {
                d = d.children(reaction.people.iter().map(|person| {
                    self.person_button(person, format!("reaction-{}-{}", reaction.key, person.id))
                        .gap_2()
                        .p_2()
                        .child(self.face(person, 32.))
                        .child(label(person.name.to_string(), 15., p.fg).truncate().flex_1())
                        .child(picker::display_faces(&reaction.key, self.lang).into_owned())
                }));
            }
            return d.when(m.reactions.is_empty(), |d| d.child(self.hint(t.none)));
        }

        if !self.direct_chat() {
            return d.child(self.hint(t.none));
        }
        let items = match kind {
            InfoKind::ThreadReply => self.desk.discussion.as_ref().map(|view| view.items.as_ref()),
            InfoKind::Message => self.raw_history.as_ref().map(|timeline| timeline.items.as_ref()),
            InfoKind::Reactions => unreachable!(),
        };
        let stamp = |time| format!("{} · {}", self.day(time), self.time(time));
        let (mark, status, color) = match (&m.delivery, m.mine) {
            (Delivery::Delivered, true) => ("check-check", t.delivered, p.sub),
            // The timestamp in this row is when we sent the message. The
            // colored checks belong to the individual readers below.
            (Delivery::Sent | Delivery::Read { .. }, true) => ("check", t.sent_to_server, p.sub),
            _ => ("clock", t.message_time, p.sub),
        };
        d = d
            .child(row().p_3().gap_3().rounded(px(12.)).bg(rgb(p.side)).child(icon(mark, 19., color)).child(
                fill().gap_1().child(bold(status, 14., p.fg)).child(self.hint(
                    if m.delivery == Delivery::Delivered {
                        format!("{} · {}", t.message_time, stamp(m.timestamp_ms))
                    } else {
                        stamp(m.timestamp_ms)
                    },
                )),
            ))
            .child(self.section(t.readers).mx_2());

        let mut receipts = messages::readers(items.unwrap_or_default(), m).peekable();
        if receipts.peek().is_none() {
            return d.child(self.hint(t.no_readers).p_2());
        }
        let mut timed = false;
        for receipt in receipts {
            let who = &receipt.person;
            timed |= receipt.timestamp_ms.is_some();
            d = d.child(
                self.person_button(who, format!("reader-{}", who.id))
                    .gap_3()
                    .p_2()
                    .child(self.face(who, 36.))
                    .child(
                        fill()
                            .child(bold(who.name.to_string(), 15., p.fg).truncate())
                            .when_some(receipt.timestamp_ms, |d, time| {
                                d.child(self.hint(stamp(time)).truncate())
                            }),
                    )
                    .child(icon("check-check", 17., p.accent)),
            );
        }
        d.when(timed, |d| d.child(self.hint(t.receipt_latest).p_2().whitespace_normal()))
    }

    pub(super) fn copy_text(&mut self, value: String, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.desk.notice = Some((ActionNotice::Copied, self.platform.now_ms() + 1600));
    }
    pub(super) fn profile_card(&self, person: &Person, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let profile = self.desk.profile.as_ref();
        let v = profile.map_or(person, |pr| &pr.person);
        if let Some(editor) = self.recognition_editor(v, cx) {
            return editor;
        }
        let default = ProfileStyle::default();
        let appearance = self.card_style();
        let (style, shared_style) = appearance.unwrap_or((&default, false));
        let waiting = appearance.is_none()
            && profile.is_none()
            && self.pending(|cmd| matches!(cmd, Command::LoadProfile(id) if *id == v.id));
        let cover = self.banner_art(style, true);
        let banner =
            if waiting || (style.banner.is_some() && cover.is_none() && !self.desk.art.banner_failed()) {
                div()
                    .w_full()
                    .flex_none()
                    .h(px(94.))
                    .rounded(px(11.))
                    .bg(rgb(p.soft))
                    .when(self.slow(|cmd| matches!(cmd, Command::LoadProfile(id) if *id == v.id)), |d| {
                        d.child(row().justify_end().p_3().child(icon("loader", 16., p.sub)))
                    })
            } else {
                profile::styled_banner(style, v.id.as_str(), 94., cover)
            };
        let user = v.id.clone();
        let mut d = col()
            .gap_1()
            .child(banner)
            .child(
                row()
                    .px_3()
                    .mt(px(-40.))
                    .gap_2()
                    .child(
                        center()
                            .size(px(86.))
                            .rounded_full()
                            .bg(rgb(p.panel))
                            .child(self.photo_art(style, 76., true).unwrap_or_else(|| self.face(v, 76.))),
                    )
                    .when_some(profile, |d, pr| {
                        let Some((status, c)) =
                            self.presence_style(self.contact_presence(&v.id, pr.presence))
                        else {
                            return d;
                        };
                        d.child(presence_label(status, c).mt_10())
                    }),
            )
            .child(self.title(v.name.to_string(), 21.).truncate().mx_3())
            .child(
                self.hit("copy-profile", t.contact_id, move |s, w, cx| {
                    s.copy_text(user.to_string(), cx);
                    s.close(w, cx)
                })
                .px_3()
                .py_1()
                .gap_2()
                .child(self.hint(v.id.to_string()).min_w_0().whitespace_normal())
                .child(icon("copy", 14., p.sub)),
            );
        let other = self.account().is_some_and(|a| a.user_id != v.id);
        let shared = profile.into_iter().flat_map(|pr| pr.shared_rooms.iter()).filter(|id| {
            other
                && (self.space(id).is_some_and(|s| s.membership == Membership::Joined)
                    || self
                        .room(id)
                        .is_some_and(|r| r.membership == Membership::Joined && !r.kind.is_personal()))
        });
        let count = shared.clone().count();
        let tab = match self.form.profile_tab {
            profile::Section::Common if count == 0 => profile::Section::About,
            tab => tab,
        };
        d = d.child(
            row()
                .flex_wrap()
                .gap_1()
                .mx_1()
                .my_1()
                .child(
                    self.choice(t.profile_about, tab == profile::Section::About, |s, _, _| {
                        s.form.profile_tab = profile::Section::About
                    })
                    .flex_1(),
                )
                .when(count > 0, |d| {
                    d.child(self.choice(
                        format!("{} ({count})", t.shared),
                        tab == profile::Section::Common,
                        |s, _, _| s.form.profile_tab = profile::Section::Common,
                    ))
                })
                .child(
                    self.choice(t.profile_code, tab == profile::Section::Code, |s, _, _| {
                        s.show_profile_code()
                    })
                    .flex_1(),
                ),
        );
        match tab {
            profile::Section::About => {}
            profile::Section::Code => return d.child(self.profile_code(v)),
            profile::Section::Common => {
                return d
                    .children(shared.map(|id| {
                        let dest = id.clone();
                        let icon = if self.space(id).is_some() {
                            "globe"
                        } else {
                            match self.room(id).map(|r| &r.kind) {
                                Some(RoomKind::Group) => "users",
                                Some(RoomKind::Voice) => "volume-2",
                                Some(RoomKind::Announcements) => "megaphone",
                                _ => "hash",
                            }
                        };
                        self.menu(icon, self.name(id).to_string(), move |s, w, cx| {
                            if s.space(&dest).is_some() {
                                s.close(w, cx);
                                s.choose_space(dest.clone(), w, cx);
                            } else {
                                s.choose_destination(dest.clone(), w, cx);
                            }
                        })
                        .id(format!("shared-{id}"))
                    }))
                    .child(self.hint(t.profile_common_help).m_3());
            }
        }
        if let Some(status) = profile.and_then(|pr| pr.status.as_deref()) {
            d = d.child(
                row()
                    .mx_3()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .rounded(px(12.))
                    .bg(rgb(p.side))
                    .child(icon("message-circle", 16., p.accent))
                    .child(label(status.to_owned(), 14., p.fg).min_w_0().flex_1().whitespace_normal()),
            );
        }
        if shared_style {
            d = d.child(self.hint(t.profile_received).mx_3());
        }
        if !style.bio.is_empty() {
            d = d.child(label(style.bio.to_string(), 15., p.fg).mx_3().my_1().whitespace_normal());
        }
        d = d
            .children(style.fields.iter().map(|text| self.hint(text.to_string()).mx_3().whitespace_normal()));
        let ignored = profile.is_some_and(|pr| pr.ignored) || self.desk.ignored.iter().any(|x| x.id == v.id);
        if !ignored {
            d = d.children(self.recognition_panel()).child(self.profile_actions(v));
        }
        if other {
            d = d.child(self.rule());
            let saved = self.desk.contacts.contains(&v.id);
            if saved || !ignored {
                let user = v.id.clone();
                let pending =
                    self.pending(|cmd| matches!(cmd, Command::SetContact { user, .. } if *user == v.id));
                d = d.child(self.menu(
                    if pending {
                        "clock"
                    } else if saved {
                        "user-minus"
                    } else {
                        "user-plus"
                    },
                    if pending {
                        t.saving_changes
                    } else if saved {
                        t.remove_contact
                    } else {
                        t.save_contact
                    },
                    move |s, _, _| {
                        if !pending {
                            s.send(Command::SetContact { user: user.clone(), saved: !saved });
                        }
                    },
                ));
            }
            if profile.is_some_and(|p| p.verified) {
                d = d.child(
                    row()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .child(icon("shield-check", 17., p.ok))
                        .child(self.hint(t.verified)),
                )
            } else {
                d = d.child(self.menu(
                    "shield-check",
                    t.verify_user,
                    submit(Command::StartVerification { with: VerificationTarget::User(v.id.clone()) }),
                ))
            }
            if let Some(id) = &self.desk.member_room
                && self
                    .members
                    .as_ref()
                    .is_some_and(|list| list.iter().any(|m| m.person.id == v.id && m.can_moderate))
            {
                d = d.child(self.menu(
                    "user-round-cog",
                    t.moderation,
                    show(Dialog::Moderate(id.clone(), v.id.clone())),
                ))
            }
            d = d.child(self.menu(
                "ban",
                if ignored { t.unignore } else { t.ignore },
                submit(Command::SetIgnored { user: v.id.clone(), ignored: !ignored }),
            ))
        }
        d
    }
    pub(super) fn report_form(&self, id: &RoomId, event: &Option<EventId>) -> Div {
        let room = id.clone();
        let event = event.clone();
        col()
            .gap_3()
            .child(self.hint(self.t.report_hint))
            .child(self.field(Field::Reason, "pencil", self.t.report_reason))
            .child(self.footer(self.t.report, move |s, w, cx| {
                let reason = s.text(Field::Reason, cx);
                if reason.is_empty() {
                    s.form.required = true;
                    return;
                }
                s.submit_form(Command::Report { room: room.clone(), event: event.clone(), reason }, w, cx)
            }))
    }
    pub(super) fn category_menu(&self, id: &RoomId, cat: &Option<RoomId>, title: &str) -> Div {
        let key = (id.clone(), cat.clone(), title.to_string());
        let closed = self.desk.collapsed.contains(&key);
        let mut d = col().child(self.menu(
            if closed { "chevron-right" } else { "chevron-up" },
            if closed { self.t.expand } else { self.t.collapse },
            move |s, w, cx| {
                s.close(w, cx);
                s.fold(&key)
            },
        ));
        if self.permissions(id).manage_channels {
            d = d.child(self.menu(
                "folder-open",
                self.t.organize_channels,
                show(Dialog::Organize(id.clone())),
            ));
            let id = id.clone();
            let cat = cat.clone();
            d = d.child(self.menu("plus", self.t.new_channel, move |s, w, cx| {
                s.show(Dialog::Channel(id.clone()), w, cx);
                s.form.category = cat.clone()
            }))
        }
        d
    }
    pub(super) fn fold(&mut self, key: &(RoomId, Option<RoomId>, String)) {
        if !self.desk.collapsed.remove(key) {
            self.desk.collapsed.insert(key.clone());
        }
    }
    pub(super) fn protection(&self, id: &RoomId) -> Div {
        let t = self.t;
        let Some(r) = self.room(id) else { return self.hint(t.unknown) };
        let mut d = col().p_3().gap_2().child(self.title(self.encryption(r.encryption), 16.));
        if r.encryption == Encryption::NotEncrypted {
            if r.access == Some(Access::Public) {
                return d.child(self.hint(t.public_hint));
            }
            d = d.child(self.hint(t.private_hint));
            if r.permissions.enable_encryption {
                d = d.child(
                    self.primary(
                        "lock-keyhole",
                        t.encrypt,
                        show(Dialog::Confirm {
                            title: t.encrypt.into(),
                            detail: t.irreversible.into(),
                            action: Command::EnableEncryption(id.clone()),
                        }),
                    )
                    .self_start(),
                )
            } else {
                d = d.child(self.hint(t.ask_admin))
            }
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn highlight_keeps_original_boundaries() {
        let text = format!("{}İ 🎮 AÇÃO {}", "x".repeat(120), "j".repeat(300));
        let (short, range) = excerpt(&text, "acao");
        assert_eq!(&short[range.unwrap()], "AÇÃO");
        assert!(short.starts_with('…') && short.ends_with('…'));
        assert_eq!(excerpt("é", "x"), ("é".to_string(), None));
        assert_eq!(excerpt("é", ""), ("é".to_string(), None));
    }
    #[test]
    fn search_highlight_keeps_entire_graphemes() {
        for (text, query, expected) in [
            ("Café da manhã", "cafe", "Café"),
            ("Um cafe\u{301} agora", "cafe", "cafe\u{301}"),
            ("Matej Dvořák", "Dvorak", "Dvořák"),
            ("Oi 👩🏿‍💻!", "👩", "👩🏿‍💻"),
            ("Basquete ⛹️ agora", "⛹", "⛹️"),
        ] {
            let (snippet, range) = excerpt(text, query);
            assert_eq!(&snippet[range.unwrap()], expected);
        }
    }

    #[test]
    fn forward_toggles_independent_of_filter_order() {
        let mut form = Form::default();
        for id in ["a", "b", "a", "c"] {
            form.toggle_destination(RoomId::new(id));
        }
        assert_eq!(form.destinations, [RoomId::new("b"), RoomId::new("c")]);
    }
}
