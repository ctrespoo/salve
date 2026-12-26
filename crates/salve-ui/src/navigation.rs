use super::*;
use gpui_kit::component::tooltip::Tooltip;

impl Salve {
    pub(super) fn page(&mut self, page: Page, w: &mut Window, cx: &mut Cx) {
        self.cancel_recorder();
        self.requests.clear_dialog();
        if let Page::Members(id) = &self.page {
            self.send(Command::UnwatchMembers(id.clone()));
            self.members = None
        }
        if let Page::Members(id) = &page {
            self.send(Command::WatchMembers(id.clone()));
            self.role_filter = None;
            self.set(Field::Query, "", w, cx)
        }
        if page == Page::Settings(Tab::Profile)
            && let Some(a) = self.account()
        {
            self.set(Field::Name, &a.display_name, w, cx)
        }
        if page == Page::Settings(Tab::Devices) {
            self.send(Command::RefreshMediaDevices)
        }
        self.drawer = false;
        self.expanded = false;
        self.page = page;
        self.focus.focus(w, cx)
    }
    pub(super) fn choose_space(&mut self, id: RoomId, w: &mut Window, cx: &mut Cx) {
        let Some(group) = self.space(&id) else { return };
        if matches!(group.membership, Membership::Invited { .. }) {
            self.show(Dialog::Room(id), w, cx);
            return;
        }
        let first = group
            .categories
            .iter()
            .flat_map(|c| c.channels.iter())
            .filter(|c| c.access == ChannelAccess::Joined && c.kind != ChannelKind::Voice)
            .min_by_key(|c| c.kind != ChannelKind::Text)
            .map(|c| c.id.clone());
        self.community = Some(id);
        self.page(Page::Chat, w, cx);
        self.select_chat(first, w, cx);
        self.drawer = self.narrow()
    }
    pub(super) fn open_chat(&mut self, id: RoomId, w: &mut Window, cx: &mut Cx) {
        self.select_chat(Some(id), w, cx);
        if self.page == Page::Call && self.side_chat {
            self.drawer = false;
            self.expanded = false
        } else {
            self.page(Page::Chat, w, cx)
        }
    }
    pub(super) fn select_chat(&mut self, id: Option<RoomId>, w: &mut Window, cx: &mut Cx) {
        if self.chat == id {
            return;
        }
        self.stop_typing();
        self.cancel_recorder();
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
        self.expanded_activity = false;
        self.read_marker = None;
        self.history.reset(0);
        self.compose = Compose::New;
        self.set_attachment(None, cx);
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
        if self.current().is_none_or(|r| !matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Group)) {
            let id = self
                .rooms
                .iter()
                .filter(|r| matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Group))
                .min_by_key(|r| {
                    (!matches!(r.kind, RoomKind::Direct { .. }), r.membership != Membership::Joined)
                })
                .map(|r| r.id.clone());
            self.select_chat(id, w, cx);
        }
        self.drawer = self.narrow();
    }
    pub(super) fn back(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.dialog.is_some() {
            self.dismiss(w, cx)
        } else if self.expanded {
            self.expanded = false
        } else if self.drawer {
            self.drawer = false
        } else if self.page != Page::Chat {
            self.page(Page::Chat, w, cx)
        } else if !matches!(self.compose, Compose::New) {
            self.cancel_compose(w, cx)
        } else {
            self.drawer = self.narrow()
        }
    }
    pub(super) fn keyboard(&mut self, e: &gpui_kit::KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" => self.back(w, cx),
            "k" if k.modifiers.control && self.dialog.is_none() && self.account().is_some() => {
                let field = if matches!(self.page, Page::Members(_)) {
                    Field::Query
                } else {
                    self.home(w, cx);
                    Field::Search
                };
                self.fields[&field].update(cx, |i, cx| i.focus(w, cx))
            }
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
                    .when(!only_side, |d| d.w(px(if self.width < 1200. { 280. } else { 326. })).flex_none())
                    .child(side)
                    .when_some(self.call.as_ref(), |d, c| d.child(self.call_summary(c))),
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
                    .text_color(rgb(if home { INK } else { p.sub })),
                ),
            )
            .child(line(p.line).w(px(32.)));
        for c in self.communities.iter() {
            let id = c.id.clone();
            let name = self.name(&c.id).to_string();
            let active = self.community.as_ref() == Some(&id) && !matches!(self.page, Page::Settings(_));
            let badge = self.community_avatar(c, 46.);
            items = items.child(
                marker(active).child(
                    self.hit(format!("space-{id}"), name.clone(), move |s, w, cx| {
                        s.choose_space(id.clone(), w, cx)
                    })
                    .rounded(px(19.))
                    .when(active, |d| d.border_2().border_color(rgb(SUN)).p(px(3.)))
                    .child(badge)
                    .when(self.dialog.is_none(), |d| {
                        d.tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx))
                    }),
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
                img(if self.dense { "marca/simbolo@2x.png" } else { "marca/simbolo.png" })
                    .size(px(44.))
                    .flex_none(),
            )
            .child(items)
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
                                    Connection::Online => p.ok,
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
            center().size(px(size)).child(img(i).size_full().rounded(px(15.)))
        } else {
            self.avatar_fallback(c.id.as_str(), self.name(&c.id), id, size, true)
        }
    }
    fn chat_row(&self, room: &Room) -> Button {
        let t = self.t;
        let p = self.p;
        let id = room.id.clone();
        let selected = self.chat.as_ref() == Some(&id);
        let preview = room.latest.as_ref();
        let mut txt = preview.map(|v| self.preview_text(&v.content)).unwrap_or_default();
        if matches!(room.membership, Membership::Invited { .. }) {
            txt = t.invited.into()
        } else if !matches!(room.kind, RoomKind::Direct { .. })
            && let Some(person) = preview.and_then(|v| v.sender.as_ref())
        {
            txt = format!("{}: {txt}", person.name.split_whitespace().next().unwrap_or_default())
        }
        let invited = matches!(room.membership, Membership::Invited { .. });
        let mut preview_row = row().gap_1();
        if !invited && let Some(v) = preview {
            let tone = if room.unread > 0 { p.fg } else { p.sub };
            if v.mine {
                // Preview não carrega recibos. Só confirme leitura quando a linha do tempo corresponde.
                let delivery = self
                    .receipts
                    .get(&room.id)
                    .filter(|(stamp, _)| *stamp == v.timestamp_ms)
                    .map(|(_, delivery)| delivery);
                let (ic, color) = match delivery {
                    Some(Delivery::Read { .. }) => ("check-check", p.accent),
                    Some(Delivery::Queued | Delivery::Sending { .. }) => ("clock", tone),
                    Some(Delivery::Failed(_)) => ("circle-alert", p.bad),
                    _ => ("check", tone),
                };
                preview_row = preview_row.child(icon(ic, 15., color));
            }
            let ic = match v.content {
                PreviewContent::Voice { duration_ms } => {
                    if matches!(room.kind, RoomKind::Direct { .. }) {
                        txt = chat::duration(duration_ms);
                    }
                    Some("mic")
                }
                PreviewContent::Image => Some("image"),
                PreviewContent::Video => Some("video"),
                PreviewContent::File(_) => Some("file-text"),
                PreviewContent::Call => Some("phone"),
                _ => None,
            };
            if let Some(ic) = ic {
                preview_row = preview_row.child(icon(ic, 15., tone));
            }
        }
        let online = matches!(room.kind, RoomKind::Direct { presence: Presence::Online, .. });

        self.hit(format!("room-{id}"), self.name(&room.id).to_string(), move |s, w, cx| {
            s.open_chat(id.clone(), w, cx)
        })
        .w_full()
        .h(px(75.))
        .flex_none()
        .px_3()
        .gap_3()
        .rounded(px(16.))
        .when(selected, |d| d.bg(rgb(p.tint)))
        .child(div().relative().flex_none().child(self.room_avatar(room, 46.)).when(online, |d| {
            d.child(
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(13.))
                    .border_2()
                    .border_color(rgb(p.side))
                    .bg(rgb(p.ok))
                    .rounded_full(),
            )
        }))
        .child(
            fill()
                .gap_1()
                .child(
                    row()
                        .gap_2()
                        .child(self.title(self.name(&room.id).to_string(), 16.).flex_1().truncate())
                        .when_some(preview, |d, v| {
                            d.child(label(
                                self.when(v.timestamp_ms),
                                12.,
                                if room.unread > 0 { p.accent } else { p.sub },
                            ))
                        }),
                )
                .child(
                    preview_row
                        .child(
                            label(txt, 14., if room.unread > 0 { p.fg } else { p.sub })
                                .flex_1()
                                .truncate()
                                .when(room.unread > 0, |d| d.font_family("Salve Display")),
                        )
                        .when(room.unread > 0, |d| d.child(pill(room.unread.to_string(), INK, SUN))),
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
    fn chats(&self, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let query = self.value(Field::Search, cx).to_lowercase();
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
        let indices: Vec<_> = self
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                self.community.is_none()
                    && (!self.communities.iter().any(|space| {
                        space.categories.iter().any(|cat| cat.channels.iter().any(|c| c.id == r.id))
                    }) || matches!(r.membership, Membership::Invited { .. }))
                    && (self.filter != Filter::Unread || r.unread > 0)
                    && (self.filter != Filter::Groups || r.kind == RoomKind::Group)
                    && (query.is_empty() || r.name.to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        let invitations: Vec<_> = self
            .communities
            .iter()
            .filter_map(|space| {
                let Membership::Invited { by } = &space.membership else {
                    return None;
                };
                if !query.is_empty() && !space.name.to_lowercase().contains(&query) {
                    return None;
                }
                Some((space.clone(), by.clone()))
            })
            .collect();
        let count = invitations.len() + indices.len();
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
                .size_full(),
            )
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
                            .child(self.title(t.chats, if self.small() { 22. } else { 28. }))
                            .child(space())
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
                            .when(self.width >= 1200., |d| d.child(pill("Ctrl K", p.sub, p.soft))),
                    )
                    .child(
                        row().flex_wrap().gap_1().children(
                            [(Filter::All, t.all), (Filter::Unread, t.unread), (Filter::Groups, t.groups)]
                                .into_iter()
                                .map(|(f, l)| self.choice(l, self.filter == f, move |s, _, _| s.filter = f)),
                        ),
                    ),
            )
            .child(rooms)
    }

    fn channels(&self, c: &Community) -> Div {
        let p = self.p;
        let t = self.t;
        let id = c.id.clone();
        let mut list = fill().id("channels").overflow_y_scroll().gap_1().px_3();
        for cat in c.categories.iter() {
            for voice in [false, true] {
                let mut channels =
                    cat.channels.iter().filter(|v| (v.kind == ChannelKind::Voice) == voice).peekable();
                if channels.peek().is_none() {
                    continue;
                }
                let title = if voice {
                    t.voices
                } else if cat.name.is_empty() {
                    t.channels
                } else {
                    display_name(&cat.name, t.channels)
                };
                list = list.child(self.section(title).ml_3());
                for channel in channels {
                    let room = self.room(&channel.id);
                    let cid = channel.id.clone();
                    let active = if voice {
                        self.page == Page::Call && self.call.as_ref().is_some_and(|v| v.room == cid)
                    } else {
                        self.page == Page::Chat && self.chat.as_ref() == Some(&cid)
                    };
                    let color = if active {
                        p.accent
                    } else if room.is_some_and(|r| r.unread > 0) {
                        p.fg
                    } else {
                        p.sub
                    };
                    let access = channel.access;
                    list = list.child(
                        self.hit(
                            format!("channel-{cid}"),
                            display_name(&channel.name, t.channel).to_string(),
                            move |s, w, cx| match access {
                                ChannelAccess::CanJoin => s.send(Command::Join(cid.clone())),
                                ChannelAccess::NeedsInvite => s.show(Dialog::Restricted, w, cx),
                                ChannelAccess::Joined if voice => s.join_voice(cid.clone(), w, cx),
                                ChannelAccess::Joined => s.open_chat(cid.clone(), w, cx),
                            },
                        )
                        .flex_none()
                        .h(px(44.))
                        .px_3()
                        .gap_3()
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
                        .when(channel.restricted, |d| d.child(icon("lock-keyhole", 14., color)))
                        .when_some(room.filter(|r| r.unread > 0), |d, r| {
                            d.child(pill(r.unread.to_string(), INK, SUN))
                        }),
                    );
                    if voice && let Some(call) = room.and_then(|v| v.call.as_ref()) {
                        for m in call.participants.iter() {
                            let participant =
                                self.call.as_ref().filter(|ca| ca.room == channel.id).and_then(|ca| {
                                    ca.participants.iter().find(|v| v.person.id == m.person.id)
                                });
                            list = list.child(
                                row()
                                    .ml_10()
                                    .mr_3()
                                    .h(px(38.))
                                    .gap_2()
                                    .child(self.face(&m.person, 28.))
                                    .child(label(m.person.name.to_string(), 14., p.fg).flex_1().truncate())
                                    .when(m.sharing == Some(true), |d| d.child(live(t.live)))
                                    .when_some(participant, |d, v| {
                                        if v.speaking {
                                            d.child(icon("audio-lines", 16., p.ok))
                                        } else if !v.microphone {
                                            d.child(icon("mic-off", 16., p.sub))
                                        } else {
                                            d
                                        }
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
                self.hit("space-options", self.name(&c.id).to_string(), show(Dialog::Room(id.clone())))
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
            .child(
                self.btn("users", t.members, move |s, w, cx| s.page(Page::Members(id.clone()), w, cx))
                    .mx_3()
                    .justify_start()
                    .bg(rgb(p.side))
                    .child(space())
                    .child(c.member_count.to_string()),
            )
            .child(
                self.btn("settings", t.community_settings, show(Dialog::Room(c.id.clone())))
                    .mx_3()
                    .justify_start()
                    .bg(rgb(p.side)),
            )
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
