use super::*;
// Highlight against original byte boundaries even when lowercasing expands a character.
fn excerpt(text: &str, query: &str) -> (String, Option<std::ops::Range<usize>>) {
    let q = picker::fold(query);
    let found = if q.is_empty() { None } else { picker::fold(text).find(&q) };
    let Some(at) = found else {
        let mut short = text.chars().take(180).collect::<String>();
        if short.len() < text.len() {
            short.push('…')
        }
        return (short, None);
    };
    let mut offset = 0;
    let mut start = 0;
    let mut end = text.len();
    for (i, ch) in text.char_indices() {
        if offset <= at {
            start = i;
        }
        offset += picker::folded(ch).map(char::len_utf8).sum::<usize>();
        if offset >= at + q.len() {
            end = i + ch.len_utf8();
            break;
        }
    }
    let from = text[..start].char_indices().rev().nth(47).map_or(0, |(i, _)| i);
    let to = text[end..].char_indices().nth(96).map_or(text.len(), |(i, _)| end + i);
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
    pub(super) fn toggle_pane(&mut self, pane: Pane, w: &mut Window, cx: &mut Cx) {
        if self.dialog.is_some() {
            self.close(w, cx)
        }
        let Some(room) = self.chat.clone() else { return };
        if self.page != Page::Chat {
            self.page(Page::Chat, w, cx)
        }
        self.drawer = false;
        if self.desk.pane == Some(pane) {
            self.desk.pane = None;
            self.composer.update(cx, |i, cx| i.focus(w, cx));
            return;
        }
        self.desk.pane = Some(pane);
        self.desk.result_error = None;
        self.desk.results.clear();
        self.desk.next = None;
        self.desk.query_id += 1;
        self.desk.query.clear();
        self.desk.busy = false;
        match pane {
            Pane::Pins => self.load_pins(room),
            Pane::Members => {
                self.set(Field::MemberQuery, "", w, cx);
                self.fields[&Field::MemberQuery].update(cx, |i, cx| i.set_placeholder(self.t.search, w, cx));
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
            self.desk.pane = None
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
            // Com alinhamento inferior a âncora fica depois da última linha.
            // Materialize o topo da área visível antes de consultar a posição do resultado.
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
    // O núcleo resolve a referência da resposta antes de abrir a linha ao vivo.
    // Um FocusLatest concorrente aqui invalidaria o MessageId enviado.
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
        let mut panel = col()
            .min_h_0()
            .bg(rgb(p.side))
            .border_l_1()
            .border_color(rgb(p.line))
            .when(self.small(), |d| d.flex_1())
            .when(!self.small(), |d| d.w(px(if self.width < 1150. { 270. } else { 326. })).flex_none())
            .child(
                self.bar()
                    .child(
                        self.title(
                            match pane {
                                Pane::Members => t.members,
                                Pane::Pins => t.pins,
                                Pane::Search => t.search,
                            },
                            17.,
                        )
                        .flex_1(),
                    )
                    .child(
                        self.tool("x", t.close, |s, w, cx| {
                            s.desk.pane = None;
                            s.composer.update(cx, |i, cx| i.focus(w, cx))
                        })
                        .id("panel-close"),
                    ),
            );
        if pane == Pane::Members {
            panel = panel.child(div().px_3().py_2().child(self.field(Field::MemberQuery, "search", "")));
            let Some(all) = self.members.clone() else { return panel.child(self.members_wait()) };
            let q = self.value(Field::MemberQuery, cx).to_lowercase();
            let mut rows = Vec::new();
            for (i, name) in
                [t.admin, t.mod_role, t.online, t.absent, t.pending_members].into_iter().enumerate()
            {
                let start = rows.len();
                for (j, m) in all.iter().enumerate() {
                    let group = if m.state == MemberState::Invited {
                        4
                    } else {
                        match m.role {
                            Role::Admin => 0,
                            Role::Moderator => 1,
                            _ if matches!(m.presence, Presence::Online | Presence::Away) => 2,
                            _ => 3,
                        }
                    };
                    if i == group
                        && matches!(m.state, MemberState::Joined | MemberState::Invited)
                        && (m.person.name.to_lowercase().contains(&q) || m.person.id.as_str().contains(&q))
                    {
                        rows.push((Some(j), String::new()))
                    }
                }
                if rows.len() > start {
                    rows.insert(start, (None, format!("{name}  ·  {}", rows.len() - start)))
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
                                    d.child(
                                        s.person_button(&m.person, format!("side-{j}"))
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
                                            .when(
                                                m.state == MemberState::Joined
                                                    && m.presence == Presence::Online,
                                                |d| d.child(div().size(px(8.)).rounded_full().bg(rgb(p.ok))),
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
                    .child(self.tool("arrow-right", t.search, Self::find_message).id("find-go")),
            )
        }
        let mut body = col().gap_2().p_3();
        for (i, m) in self.desk.results.iter().enumerate() {
            let event = m.event.clone();
            let (text, hit) = excerpt(&self.preview_text(&m.content), &self.desk.query);
            let mut snippet = div().text_size(px(14.));
            if let Some(range) = hit {
                let mut styled = gpui_kit::StyledText::new(text);
                styled = styled.with_highlights([(
                    range,
                    gpui_kit::HighlightStyle {
                        background_color: Some(rgb(p.tint).into()),
                        color: Some(rgb(p.accent).into()),
                        ..Default::default()
                    },
                )]);
                snippet = snippet.child(styled)
            } else {
                snippet = snippet.child(text)
            }
            body = body.child(
                self.hit(format!("found-{i}"), t.go_to, move |s, _, _| s.jump(event.clone()))
                    .bg(rgb(p.panel))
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
                    ),
            )
        }
        if self.desk.busy {
            if self.slow(|cmd| matches!(cmd, Command::SearchMessages { .. } | Command::LoadPinned(_))) {
                body =
                    body.child(self.hint(if pane == Pane::Search { t.searching_history } else { t.loading }))
            }
        } else if let Some(kind) = self.desk.result_error {
            body = body.child(self.hint(self.failure(kind))).child(self.btn(
                "refresh-cw",
                t.retry,
                move |s, _, cx| {
                    if pane == Pane::Pins {
                        if let Some(id) = &s.chat {
                            s.load_pins(id.clone())
                        }
                    } else {
                        s.search_page(true, cx)
                    }
                },
            ))
        } else if self.desk.next.is_some() {
            body = body.child(self.btn("", t.load_more, |s, _, cx| s.search_page(true, cx)))
        } else if self.desk.results.is_empty() {
            body = body.child(self.hint(if pane == Pane::Search && self.desk.query.is_empty() {
                t.find_in_room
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
    fn destination_name(&self, r: &Room) -> String {
        let name = self.chat_title(r);
        if let Some(c) = self
            .communities
            .iter()
            .find(|c| c.categories.iter().any(|cat| cat.channels.iter().any(|ch| ch.id == r.id)))
        {
            format!("{name} · {}", self.name(&c.id))
        } else {
            name
        }
    }
    pub(super) fn jump_rooms(&self, cx: &App, forward: bool) -> Vec<&Room> {
        let q = picker::fold(&self.value(Field::PaletteQuery, cx));
        self.rooms
            .iter()
            .map(AsRef::as_ref)
            .filter(|r| {
                r.membership == Membership::Joined
                    && (!forward || (r.permissions.send && r.kind != RoomKind::Voice))
                    && (q.is_empty() || picker::fold(&self.destination_name(r)).contains(&q))
            })
            .collect()
    }
    pub(super) fn choose_destination(&mut self, id: RoomId, w: &mut Window, cx: &mut Cx) {
        if matches!(self.dialog, Some(Dialog::Forward(_))) {
            self.form.toggle_destination(id);
            self.focus_palette(w, cx);
            return;
        }
        self.close(w, cx);
        self.community = self
            .communities
            .iter()
            .find(|c| c.categories.iter().any(|k| k.channels.iter().any(|ch| ch.id == id)))
            .map(|c| c.id.clone());
        self.open_chat(id, w, cx)
    }
    pub(super) fn switcher(&self, forward: Option<&EventId>, cx: &App) -> Div {
        let p = self.p;
        let mut d = col().gap_2();
        if let Some(message) = forward
            && let Some(m) = self.timeline.as_ref().and_then(|tl| {
                tl.items.iter().find_map(|i| match i {
                    TimelineItem::Message(m) if m.event.as_ref() == Some(message) => Some(m),
                    _ => None,
                })
            })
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
                            .child(self.hint(self.summary(m)).truncate()),
                    )
                    .when_some(
                        match &m.body {
                            Body::Image(v) => self.picture(&v.id),
                            _ => None,
                        },
                        |d, i| d.child(img(i).size(px(48.)).object_fit(ObjectFit::Cover).rounded(px(8.))),
                    ),
            );
        }
        d = d.child(self.field(Field::PaletteQuery, "search", ""));
        if forward.is_none()
            && let Some((room, event)) = links::message_link(&self.value(Field::PaletteQuery, cx))
            && let Some(r) = self.room(&room).filter(|r| r.membership == Membership::Joined)
        {
            let name = self.chat_title(r);
            return d.child(self.menu(
                "arrow-right",
                format!("{} · {name}", self.t.go_to),
                move |s, w, cx| {
                    s.choose_destination(room.clone(), w, cx);
                    s.jump(event.clone())
                },
            ));
        }
        let rooms = self.jump_rooms(cx, forward.is_some());
        if rooms.is_empty() {
            d = d.child(self.hint(self.t.none).p_3())
        }
        let capacity =
            if forward.is_some() { 4 } else { ((self.height - 248.) / 54.).clamp(3., 12.) as usize };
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
        if let Some(message) = forward {
            let n = self.form.destinations.len();
            let message = message.clone();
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
                            if let Some(from) = s.chat.clone()
                                && !s.form.destinations.is_empty()
                            {
                                let Some(id) = s.timeline.as_ref().and_then(|tl| {
                                    tl.items.iter().find_map(|v| match v {
                                        TimelineItem::Message(m)
                                            if m.event.as_ref() == Some(&message) && messages::sent(m) =>
                                        {
                                            Some(m.id.clone())
                                        }
                                        _ => None,
                                    })
                                }) else {
                                    s.error = Some(FailureKind::NotFound);
                                    return;
                                };
                                let to = s.form.destinations.clone();
                                s.close(w, cx);
                                s.send(Command::Forward { from, message: id, to })
                            }
                        }))
                    }),
            )
        }
        d
    }
    pub(super) fn readers<'a>(&'a self, m: &'a Message) -> impl Iterator<Item = &'a Person> {
        messages::readers(self.raw_history.as_ref().map_or(&[][..], |t| t.items.as_ref()), m)
    }
    pub(super) fn info_rows(&self, m: &Message, read: bool) -> Div {
        let mut d = col().gap_1();
        let add = |who: &Person, key: &str| {
            self.person_button(who, format!("who-{key}-{}", who.id))
                .gap_2()
                .p_2()
                .child(self.face(who, 32.))
                .child(label(who.name.to_string(), 15., self.p.fg).truncate().flex_1())
                .child(key.to_owned())
        };
        if read {
            d = d.children(self.readers(m).map(|v| add(v, "")))
        } else {
            for reaction in m.reactions.iter() {
                d = d.children(
                    reaction.people.iter().map(|v| add(v, &picker::display_faces(&reaction.key, self.lang))),
                )
            }
        }
        d.when(if read { self.readers(m).next().is_none() } else { m.reactions.is_empty() }, |d| {
            d.child(self.hint(if read { self.t.no_readers } else { self.t.none }))
        })
    }
    pub(super) fn copy_text(&mut self, value: String, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.desk.forwarded = false;
        self.desk.copied_until = self.platform.now_ms() + 1600;
    }
    pub(super) fn profile_card(&self, person: &Person) -> Div {
        let t = self.t;
        let p = self.p;
        let profile = self.desk.profile.as_ref();
        let v = profile.map_or(person, |pr| &pr.person);
        let color = author_color(p, v.id.as_str());
        let user = v.id.clone();
        let mut d = col()
            .gap_1()
            .child(div().rounded(px(11.)).h(px(70.)).bg(gpui_kit::linear_gradient(
                125.,
                gpui_kit::linear_color_stop(rgb(color), 0.),
                gpui_kit::linear_color_stop(rgb(p.tint), 1.),
            )))
            .child(
                row()
                    .px_3()
                    .mt(px(-40.))
                    .gap_2()
                    .child(center().size(px(86.)).rounded_full().bg(rgb(p.panel)).child(self.face(v, 76.)))
                    .when_some(profile, |d, pr| {
                        let (status, c) = match pr.presence {
                            Presence::Online => (t.online, p.ok),
                            Presence::Away => (t.away, p.accent),
                            Presence::Offline => (t.absent, p.sub),
                            Presence::Unknown => return d,
                        };
                        d.child(presence_label(status, c).mt_10())
                    }),
            )
            .child(self.title(v.name.to_string(), 21.).truncate().mx_3())
            .child(
                self.hit("copy-profile", t.copy, move |s, w, cx| {
                    s.copy_text(user.to_string(), cx);
                    s.close(w, cx)
                })
                .px_3()
                .py_1()
                .gap_2()
                .child(self.hint(v.id.to_string()).truncate())
                .child(icon("copy", 14., p.sub)),
            );
        let other = self.account().is_some_and(|a| a.user_id != v.id);
        if other {
            d = d.child(
                self.primary("message-circle", t.message, {
                    let id = v.id.clone();
                    move |s, w, cx| s.submit_form(Command::StartDirect(id.clone()), w, cx)
                })
                .m_2(),
            )
        }
        if let Some(pr) = profile {
            let mut shared = pr
                .shared_rooms
                .iter()
                .filter_map(|id| self.room(id))
                .filter(|r| !matches!(r.kind, RoomKind::Direct { .. }))
                .peekable();
            if shared.peek().is_some() {
                d = d.child(self.section(t.shared).mx_3().mt_2()).children(shared.map(|r| {
                    let dest = r.id.clone();
                    self.menu(
                        match r.kind {
                            RoomKind::Group => "users",
                            RoomKind::Voice => "volume-2",
                            RoomKind::Announcements => "megaphone",
                            _ => "hash",
                        },
                        self.name(&r.id).to_string(),
                        move |s, w, cx| s.choose_destination(dest.clone(), w, cx),
                    )
                    .id(format!("shared-{}", r.id))
                }))
            }
        }
        if other {
            let ignored =
                profile.is_some_and(|pr| pr.ignored) || self.desk.ignored.iter().any(|x| x.id == v.id);
            d = d.child(self.rule());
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
            d = d.child(
                self.menu(
                    "ban",
                    if ignored { t.unignore } else { t.ignore },
                    submit(Command::SetIgnored { user: v.id.clone(), ignored: !ignored }),
                )
                .text_color(rgb(if ignored { p.fg } else { p.bad })),
            )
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
    fn forward_toggles_independent_of_filter_order() {
        let mut form = Form::default();
        for id in ["a", "b", "a", "c"] {
            form.toggle_destination(RoomId::new(id));
        }
        assert_eq!(form.destinations, [RoomId::new("b"), RoomId::new("c")]);
    }
}
