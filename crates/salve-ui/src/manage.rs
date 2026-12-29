use super::*;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Section {
    #[default]
    Identity,
    Nickname,
    Privacy,
    Directory,
    Alerts,
    Members,
}

impl Salve {
    pub(super) fn editable_group(&self, id: &RoomId) -> bool {
        self.permissions(id).change_settings
            && !self.room(id).is_some_and(|r| matches!(r.kind, RoomKind::Direct { .. }))
    }
    pub(super) fn access(&self, id: &RoomId) -> Option<Access> {
        self.room(id).and_then(|r| r.access).or_else(|| self.space(id).and_then(|c| c.access))
    }
    pub(super) fn dirty(&self, id: &RoomId, cx: &App) -> bool {
        let f = &self.form;
        (self.editable_group(id)
            && (f.photo.is_some()
                || f.remove_photo
                || f.original.as_ref().is_some_and(|(n, t)| {
                    self.value(Field::Name, cx).trim() != n.as_ref()
                        || self.value(Field::Topic, cx).trim() != t.as_ref()
                })
                || f.access.is_some_and(|a| Some(a) != self.access(id))
                || f.history.is_some_and(|a| self.room(id).and_then(|r| r.history) != Some(a))))
            || self.new_nickname(cx).is_some()
            || f.notify.is_some_and(|n| self.room(id).is_some_and(|r| r.notify != n))
    }
    fn new_nickname(&self, cx: &App) -> Option<SharedString> {
        let previous = self.form.nickname.as_deref()?;
        let value = self.value(Field::Nickname, cx);
        (value.trim() != previous.trim()).then_some(value)
    }

    pub(super) fn save_settings(&mut self, id: &RoomId, w: &mut Window, cx: &mut Cx) {
        if self.saving() {
            return;
        }
        let nickname = match self.new_nickname(cx) {
            Some(value) => {
                let Some(name) = RoomNickname::new(&value) else {
                    self.form.settings = Section::Nickname;
                    self.focus_field(Field::Nickname, w, cx);
                    return;
                };
                Some(name)
            }
            None => None,
        };
        let before = self.requests.seq.get();
        self.error = None;
        if self.editable_group(id) {
            let name = self.text(Field::Name, cx);
            if name.is_empty() {
                self.form.required = true;
                self.form.settings = Section::Identity;
                return;
            }
            let topic = self.text(Field::Topic, cx);
            if let Some((old_name, old_topic)) = &self.form.original {
                let name = (*old_name != name).then_some(name);
                let topic = (*old_topic != topic).then_some(topic);
                let access = self.form.access.filter(|a| Some(*a) != self.access(id));
                if name.is_some() || topic.is_some() || access.is_some() {
                    self.send(Command::UpdateRoom { room: id.clone(), name, topic, access })
                }
            }
            if self.form.photo.is_some() || self.form.remove_photo {
                let image = self.form.photo.clone();
                self.send(Command::SetRoomAvatar { room: id.clone(), image })
            }
            if let Some(history) = self.form.history
                && self.room(id).is_some_and(|r| r.history != Some(history))
            {
                self.send(Command::SetHistoryAccess { room: id.clone(), history })
            }
        }
        if let Some(name) = nickname {
            self.send(Command::SetRoomNickname { room: id.clone(), name });
        }
        if let Some(mode) = self.form.notify
            && self.room(id).is_some_and(|r| r.notify != mode)
        {
            self.send(Command::SetNotifications { room: id.clone(), mode })
        }
        self.wait_form(before, w, cx);
        if !self.saving() {
            self.close(w, cx)
        }
    }
    fn option_card(&self, title: &'static str, help: &'static str, on: bool, action: impl Click) -> Button {
        let p = self.p;
        self.interactive(format!("opt-{title}"), title, action)
            .p_4()
            .gap_3()
            .flex_none()
            .border_1()
            .border_color(rgb(if on { p.accent } else { p.line }))
            .bg(rgb(if on { p.tint } else { p.panel }))
            .hover(move |d| d.border_color(rgb(p.accent)))
            .child(icon(if on { "circle-check" } else { "circle" }, 20., if on { p.accent } else { p.sub }))
            .child(fill().gap_1().child(bold(title, 16., p.fg)).child(self.hint(help)))
    }
    pub(super) fn manage(&self, id: &RoomId, cx: &App) -> Div {
        use Section::*;
        let p = self.p;
        let t = self.t;
        let f = &self.form;
        let r = self.room(id);
        let c = self.space(id);
        let notes = r.is_some_and(|room| room.kind.is_notes());
        let admin = self.editable_group(id);
        let direct = r.and_then(|room| match &room.kind {
            RoomKind::Direct { with, .. } => Some(with),
            _ => None,
        });
        let small = self.width < 805.;
        let dirty = self.dirty(id, cx);
        let name = r.map(|v| self.chat_title(v)).unwrap_or_else(|| self.name(id).to_string());
        let mut nav = if small {
            row().flex_wrap().px_3().py_2()
        } else {
            col()
                .p_4()
                .w(px(288.))
                .flex_none()
                .child(
                    row()
                        .gap_3()
                        .py_5()
                        .px_2()
                        .child(self.tool("arrow-left", t.back, Self::dismiss))
                        .child(fill().child(bold(self.settings_title(id), 16., p.fg))),
                )
                .child(line(p.line).mb_3())
        };
        let mut heading = "";
        for (tab, ic, text) in [
            if direct.is_some() || notes {
                (Identity, "user", t.chat)
            } else {
                (Identity, "image", t.identity)
            },
            (Nickname, "user", t.room_nickname),
            (Privacy, "shield-check", t.access),
            (Directory, "globe", t.directory_settings),
            (Alerts, "bell", t.notifications),
            (Members, "users", t.members),
        ] {
            if (tab == Nickname && f.nickname.is_none())
                || (tab == Alerts && r.is_none())
                || (tab == Members && (direct.is_some() || notes))
                || (tab == Directory && !admin)
            {
                continue;
            }
            let active = tab == f.settings;
            if active {
                heading = text;
            }
            let color = if active { p.accent } else { p.sub };
            let item = self
                .interactive(format!("manage-{text}"), text, move |s, w, cx| {
                    if tab == Identity && admin {
                        s.focus_field(Field::Name, w, cx)
                    } else if tab == Nickname {
                        s.focus_field(Field::Nickname, w, cx)
                    } else {
                        s.layer.focus(w, cx)
                    }
                    s.form.settings = tab;
                    s.form.discard = false;
                    if tab == Directory
                        && let Some(Dialog::Settings(room)) = &s.dialog
                        && !s.dirty(room, cx)
                        && matches!(s.form.directory_admin, directory_admin::Editor::Closed)
                    {
                        s.change_directory(room.clone(), DirectoryChange::Inspect);
                    }
                })
                .gap_3()
                .px_3()
                .py_3()
                .hover(move |d| d.bg(rgb(if active { p.tint } else { p.hover })))
                .when(active, |d| d.bg(rgb(p.tint)))
                .child(icon(ic, 18., color))
                .when(!small || (active && self.width >= 480.), |d| d.child(bold(text, 15., color)));
            nav = nav.child(if small { self.with_tip(item, text.into()) } else { item });
        }
        let mut body =
            col().w_full().max_w(px(720.)).flex_none().gap_4().py_6().child(self.title(heading, 26.));
        if !notes && direct.is_none() && !admin && matches!(f.settings, Identity | Privacy) {
            body = body.child(self.hint(t.permission_hint))
        }
        match (f.settings, direct) {
            (Identity | Members, None) if notes => {
                if let Some(room) = r {
                    body = body
                        .child(
                            row()
                                .gap_3()
                                .child(self.room_avatar(room, 52.))
                                .child(self.title(self.chat_title(room), 19.).truncate()),
                        )
                        .child(self.hint(if room.permissions.send { t.notes_intro } else { t.notes_warning }))
                        .child(self.btn("lock-keyhole", t.protected, show(Dialog::Protection(id.clone()))));
                }
            }
            (Identity | Members, Some(peer)) => {
                body = body
                    .child(
                        row()
                            .gap_4()
                            .rounded(px(16.))
                            .bg(rgb(p.panel))
                            .p_4()
                            .child(self.face(peer, if small { 48. } else { 64. }))
                            .child(
                                fill()
                                    .gap_1()
                                    .child(self.title(peer.name.to_string(), 19.).truncate())
                                    .child(self.hint(peer.id.as_str().to_owned())),
                            ),
                    )
                    .child(self.btn("user", t.person_profile, show(Dialog::Person(peer.clone(), None))))
                    .child(line(p.line))
                    .child(self.hint(t.group_from_direct_hint))
                    .child(self.btn("users", t.group_from_direct, Self::group_with(peer.clone())));
            }
            (Identity, None) => {
                let avatar = |sz| {
                    if f.remove_photo {
                        self.avatar_fallback(id.as_str(), self.name(id), None, sz, c.is_some())
                    } else if let Some(i) = &f.preview {
                        center().size(px(sz)).child(
                            img(i.clone())
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .rounded(px(if c.is_some() { 22. } else { sz / 2. })),
                        )
                    } else if let Some(room) = r {
                        self.room_avatar(room, sz)
                    } else if let Some(space) = c {
                        self.community_avatar(space, sz)
                    } else {
                        div()
                    }
                };
                let saved_photo =
                    r.is_some_and(|r| r.avatar.is_some()) || c.is_some_and(|c| c.avatar.is_some());
                let has_photo = f.photo.is_some() || (!f.remove_photo && saved_photo);
                let dest = id.clone();
                body = body
                    .child(
                        row()
                            .p_5()
                            .gap_4()
                            .rounded(px(18.))
                            .bg(rgb(p.panel))
                            .child(avatar(if small { 64. } else { 90. }))
                            .child(
                                fill()
                                    .gap_2()
                                    .child(self.title(self.value(Field::Name, cx), 19.).truncate())
                                    .child(
                                        self.hint(
                                            self.member_count(
                                                r.map(|r| r.member_count)
                                                    .or_else(|| c.map(|c| c.member_count))
                                                    .unwrap_or_default(),
                                            ),
                                        ),
                                    )
                                    .when(admin, |d| {
                                        d.child(
                                            row()
                                                .flex_wrap()
                                                .gap_2()
                                                .child(self.btn("image-plus", t.avatar, move |s, _, cx| {
                                                    s.pick(chat::Pick::Room(dest.clone()), cx)
                                                }))
                                                .when(has_photo, |d| {
                                                    d.child(self.tool(
                                                        "trash-2",
                                                        t.remove_avatar,
                                                        move |s, _, cx| {
                                                            s.drop_preview(cx);
                                                            s.form.photo = None;
                                                            s.form.remove_photo = saved_photo;
                                                        },
                                                    ))
                                                }),
                                        )
                                    }),
                            ),
                    )
                    .child(self.hint(t.identity_help));
                if admin {
                    body = body
                        .child(self.field(Field::Name, "pencil", t.name))
                        .when(f.required, |d| d.child(label(t.required, 14., p.bad)))
                        .child(self.field(Field::Topic, "type", t.topic))
                        .child(self.hint(if c.is_some() { t.space_topic } else { t.about_topic }))
                } else if let Some(topic) =
                    r.and_then(|r| r.topic.as_ref()).or_else(|| c.and_then(|c| c.topic.as_ref()))
                {
                    body = body.child(self.section(t.topic)).child(self.hint(topic.to_string()))
                }
            }
            (Nickname, _) => {
                if let Some(account) = self.account() {
                    let value = self.value(Field::Nickname, cx);
                    let display = value.trim();
                    let label_name = if display.is_empty() { account.user_id.as_str() } else { display };
                    body = body
                        .child(
                            row()
                                .gap_3()
                                .bg(rgb(p.panel))
                                .p_4()
                                .rounded(px(16.))
                                .child(self.avatar(
                                    account.user_id.as_str(),
                                    label_name,
                                    account.avatar.as_ref(),
                                    52.,
                                ))
                                .child(
                                    fill()
                                        .gap_1()
                                        .child(bold(label_name.to_owned(), 18., p.fg).truncate())
                                        .child(
                                            label(account.user_id.as_str().to_owned(), 13., p.sub).truncate(),
                                        ),
                                ),
                        )
                        .child(self.hint(t.room_nickname_help))
                        .child(self.field(Field::Nickname, "pencil", t.room_nickname))
                        .when(self.new_nickname(cx).is_some() && !RoomNickname::valid(display), |d| {
                            d.child(label(
                                t.nickname_invalid.replace("{}", &RoomNickname::MAX_CHARS.to_string()),
                                14.,
                                p.bad,
                            ))
                        })
                        .when(display != account.display_name.as_ref(), |d| {
                            d.child(
                                self.btn("rotate-ccw", t.copy_profile_name, |s, w, cx| {
                                    if let Some(account) = s.account() {
                                        s.set(Field::Nickname, &account.display_name, w, cx);
                                        s.focus_field(Field::Nickname, w, cx);
                                    }
                                })
                                .self_start(),
                            )
                        })
                        .child(self.hint(t.room_nickname_notice));
                }
            }
            (Directory, _) if admin && !dirty => {
                body = body.child(self.room_directory(id, cx));
            }
            (Directory, _) => {
                body = body.child(self.hint(if dirty { t.switch_context } else { t.permission_hint }))
            }
            (Privacy, _) => {
                let access = f.access.or_else(|| self.access(id));
                // Restricting access encrypts the room first.
                let can_encrypt = r.is_some_and(|r| r.encryption == Encryption::Encrypted)
                    || self.permissions(id).enable_encryption;
                body = body.child(self.section(t.who_can_join));
                for (value, title, help) in [
                    (Access::Community, t.community, t.local_access),
                    (Access::InviteOnly, t.invite_only, t.private_access),
                    (Access::Request, t.request_access, t.request_access_hint),
                    (Access::Public, t.public, t.open_access),
                ] {
                    let on = Some(value) == access;
                    let offered = match value {
                        Access::Community => on || self.communities.iter().any(|c| c.has_channel(id)),
                        Access::InviteOnly | Access::Request => can_encrypt,
                        Access::Public => true,
                    };
                    if admin && offered {
                        body = body.child(
                            self.option_card(title, help, on, move |s, _, _| s.form.access = Some(value)),
                        )
                    } else if on {
                        body = body.child(self.title(title, 17.)).child(self.hint(help))
                    }
                }
                if access.is_none() {
                    body = body.child(self.hint(t.access_unknown))
                }
                if let Some(r) = r {
                    body = body
                        .child(line(p.line))
                        .child(self.section(t.history))
                        .child(self.hint(t.history_help));
                    let mut options = row().gap_2().flex_wrap();
                    for (value, text) in [
                        (HistoryAccess::Everything, t.everything),
                        (HistoryAccess::SinceInvited, t.since_invite),
                        (HistoryAccess::SinceJoined, t.since_join),
                        (HistoryAccess::Anyone, t.anyone),
                    ] {
                        let on = f.history.or(r.history) == Some(value);
                        // History visibility needs the same level as changing roles.
                        if admin && r.permissions.change_roles {
                            options = options
                                .child(self.choice(text, on, move |s, _, _| s.form.history = Some(value)))
                        } else if on {
                            options = options.child(self.hint(text))
                        }
                    }
                    body = body.child(options).child(line(p.line)).child(if dirty {
                        self.hint(t.switch_context)
                    } else {
                        self.protection(id).rounded(px(14.)).bg(rgb(p.panel))
                    })
                }
            }
            (Alerts, _) => {
                body = body.child(self.hint(t.notify_scope));
                for (value, text, help) in [
                    (NotifyMode::All, t.all, t.notify_all),
                    (NotifyMode::MentionsOnly, t.mentions, t.notify_mentions),
                    (NotifyMode::Muted, t.muted_room, t.notify_none),
                ] {
                    body = body.child(self.option_card(
                        text,
                        help,
                        Some(value) == f.notify.or_else(|| r.map(|r| r.notify)),
                        move |s, _, _| s.form.notify = Some(value),
                    ))
                }
            }
            (Members, None) => {
                body = body.child(self.hint(t.manage_members));
                if dirty {
                    body = body.child(self.hint(t.switch_context))
                } else {
                    if c.is_some_and(|space| {
                        space.membership == Membership::Joined && space.permissions.change_roles
                    }) {
                        let space = id.clone();
                        body = body.child(self.menu(
                            "shield-check",
                            t.community_recognition,
                            move |s, w, cx| {
                                if let Some(account) = s.account() {
                                    let person = s.contact_person(&account.user_id);
                                    s.show(Dialog::Person(person, Some(space.clone())), w, cx);
                                }
                            },
                        ));
                    }
                    for (icon, text, role, banned) in [
                        ("users", t.members, None, false),
                        ("shield-check", t.admin, Some(Role::Admin), false),
                        ("user-round-cog", t.mod_role, Some(Role::Moderator), false),
                        ("ban", t.bans, None, true),
                    ] {
                        let dest = id.clone();
                        body = body.child(
                            self.menu(icon, text, move |s, w, cx| {
                                s.close(w, cx);
                                s.page(Page::Members(dest.clone()), w, cx);
                                s.role_filter = role;
                                s.desk.banned = banned;
                            })
                            .bg(rgb(p.panel))
                            .p_4()
                            .child(space())
                            .child(crate::style::icon(
                                "chevron-right",
                                18.,
                                p.sub,
                            )),
                        )
                    }
                }
            }
        }
        let mut root = row().absolute().inset_0().size_full().occlude().bg(rgb(p.bg)).items_stretch();
        let mut content =
            fill().child(self.bar().child(self.title(name, 19.).truncate().flex_1()).child(self.tool(
                "x",
                t.close,
                Self::dismiss,
            )));
        if small {
            content = content.child(nav.bg(rgb(p.side)))
        } else {
            root = root.child(nav.bg(rgb(p.side)))
        }
        content = content
            .child(
                fill()
                    .id(format!("settings-{:?}", f.settings))
                    .px_5()
                    .items_center()
                    .overflow_y_scroll()
                    .child(body),
            )
            .when_some(self.error, |d, e| d.child(self.error_bar(e)));
        if dirty {
            let room = id.clone();
            let reset = id.clone();
            let tab = f.settings;
            content = content.child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .justify_center()
                    .gap_3()
                    .p_4()
                    .bg(rgb(p.panel))
                    .child(bold(if f.discard { t.discard_changes } else { t.pending_changes }, 15., p.fg))
                    .when(f.discard, |d| {
                        d.child(self.btn("", t.cancel, |s, _, _| s.form.discard = false)).child(self.danger(
                            "trash-2",
                            t.discard,
                            Self::close,
                        ))
                    })
                    .when(!f.discard, |d| {
                        d.child(self.btn("rotate-ccw", t.revert, move |s, w, cx| {
                            s.show(Dialog::Settings(reset.clone()), w, cx);
                            s.form.settings = tab
                        }))
                        .child(self.primary("check", t.save, move |s, w, cx| s.save_settings(&room, w, cx)))
                    }),
            )
        }
        div().absolute().inset_0().size_full().child(
            div().id("manage").size_full().track_focus(&self.layer).tab_group().child(root.child(content)),
        )
    }
}
