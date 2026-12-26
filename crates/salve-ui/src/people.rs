use super::*;
impl Salve {
    pub(super) fn find_people(&mut self, cx: &App) {
        let query = self.text(Field::Query, cx);
        if !query.is_empty() {
            self.send(Command::FindPeople { query })
        }
    }
    pub(super) fn people_form(&self, room: Option<&RoomId>, direct: bool) -> Div {
        let t = self.t;
        let p = self.p;
        let mut d = col().gap_4();
        if direct {
            d = d.child(self.btn("users", t.group, show(Dialog::Group))).child(self.hint(t.search_help))
        } else if let Some(id) = room {
            d = d.child(self.name(id).to_owned()).child(self.btn(
                "link",
                t.invite_link,
                send(Command::MakeInviteLink(id.clone())),
            ))
        } else {
            d = d.child(self.hint(t.gather)).child(self.field(Field::Name, "users", t.group_name))
        }
        d = d.child(self.field(Field::Query, "search", t.find_people)).child(self.btn(
            "search",
            t.search,
            |s, _, cx| s.find_people(cx),
        ));
        if self.form.searched && self.form.people.is_empty() {
            d = d.child(self.hint(t.none));
        }
        for person in self.form.people.iter() {
            let target = person.clone();
            if self.form.selected.contains(person) {
                continue;
            }
            d = d.child(
                self.hit(format!("user{}", person.id), person.name.to_string(), move |s, _, _| {
                    if direct {
                        s.send(Command::StartDirect(target.id.clone()))
                    } else {
                        s.form.selected.push(target.clone())
                    }
                })
                .gap_3()
                .p_2()
                .child(self.face(person, 42.))
                .child(
                    fill()
                        .child(bold(person.name.to_string(), 15., p.fg))
                        .child(self.hint(person.id.to_string())),
                )
                .child(icon(if direct { "arrow-right" } else { "plus" }, 20., p.accent)),
            )
        }
        if !direct {
            let room = room.cloned();
            if !self.form.selected.is_empty() {
                d = d.child(self.section(t.invites)).child(row().flex_wrap().gap_2().children(
                    self.form.selected.iter().enumerate().map(|(i, v)| {
                        self.choice(format!("{} ×", v.name), true, move |s, _, _| {
                            if i < s.form.selected.len() {
                                s.form.selected.remove(i);
                            }
                        })
                    }),
                ));
            } else if room.is_some() {
                return d.child(row().justify_end().child(self.btn("", t.cancel, Self::close)));
            }
            d = d.child(self.footer(if room.is_some() { t.invite } else { t.create }, move |s, w, cx| {
                if room.is_none() && s.text(Field::Name, cx).is_empty() {
                    s.form.required = true;
                    return;
                }
                let users = s.form.selected.iter().map(|v| v.id.clone()).collect();
                let cmd = if let Some(id) = &room {
                    Command::Invite { room: id.clone(), users }
                } else {
                    Command::CreateGroup { name: s.text(Field::Name, cx), invite: users }
                };
                s.close(w, cx);
                s.send(cmd)
            }))
        }
        d
    }
    pub(super) fn community_form(&self) -> Div {
        let t = self.t;
        col()
            .gap_3()
            .child(self.field(Field::Topic, "link", t.join_by))
            .child(self.btn("arrow-right", t.join, |s, w, cx| {
                let address = s.text(Field::Topic, cx);
                if address.is_empty() {
                    s.form.required = true;
                    return;
                }
                s.close(w, cx);
                s.send(Command::JoinByAddress(address))
            }))
            .child(self.divider(t.or, self.p.sub))
            .child(self.field(Field::Name, "users", t.name))
            .child(self.btn(
                "image",
                self.form.photo.as_ref().map(|u| u.file_name.to_string()).unwrap_or_else(|| t.avatar.into()),
                |s, _, cx| s.pick(chat::Pick::Community, cx),
            ))
            .child(self.toggle(t.defaults, self.form.defaults, |s, _, _| s.form.defaults = !s.form.defaults))
            .child(self.footer(t.new_community, |s, w, cx| {
                if s.text(Field::Name, cx).is_empty() {
                    s.form.required = true;
                    return;
                }
                let cmd = Command::CreateCommunity {
                    name: s.text(Field::Name, cx),
                    avatar: s.form.photo.take(),
                    with_default_channels: s.form.defaults,
                };
                s.close(w, cx);
                s.send(cmd)
            }))
    }
    pub(super) fn room_form(&self, id: &RoomId, channel: bool, category: bool) -> Div {
        let t = self.t;
        let room = id.clone();
        let mut d = col().gap_3().child(self.hint(self.name(id).to_owned())).child(self.field(
            Field::Name,
            "pencil",
            t.name,
        ));
        if channel {
            d = d.child(
                row().gap_2().flex_wrap().children(
                    [
                        (ChannelKind::Text, t.text),
                        (ChannelKind::Voice, t.voice),
                        (ChannelKind::Announcements, t.announcements),
                    ]
                    .into_iter()
                    .map(|(k, l)| {
                        self.choice(l, self.form.kind.unwrap_or(ChannelKind::Text) == k, move |s, _, _| {
                            s.form.kind = Some(k)
                        })
                    }),
                ),
            );
            if let Some(space) = self.space(id) {
                d = d.child(self.section(t.category)).child(row().gap_2().flex_wrap().children(
                    space.categories.iter().map(|c| {
                        let id = c.id.clone();
                        self.choice(
                            display_name(&c.name, t.channels).to_string(),
                            id == self.form.category,
                            move |s, _, _| s.form.category = id.clone(),
                        )
                    }),
                ))
            }
        } else if !category {
            d = d.child(self.field(Field::Topic, "type", t.topic))
        }
        if !category {
            d = d.child(self.section(t.access)).child(
                row().flex_wrap().gap_2().children(
                    [
                        (Access::Community, t.community),
                        (Access::InviteOnly, t.invite_only),
                        (Access::Public, t.public),
                    ]
                    .into_iter()
                    .map(|(k, l)| {
                        self.choice(
                            l,
                            self.form.access.or(channel.then_some(Access::Community)) == Some(k),
                            move |s, _, _| s.form.access = Some(k),
                        )
                    }),
                ),
            )
        }
        d.child(self.footer(if channel || category { t.create } else { t.save }, move |s, w, cx| {
            let name = s.text(Field::Name, cx);
            if name.is_empty() {
                s.form.required = true;
                return;
            }
            let cmd = if category {
                Command::CreateCategory { community: room.clone(), name }
            } else if channel {
                Command::CreateChannel {
                    community: room.clone(),
                    category: s.form.category.clone(),
                    name,
                    kind: s.form.kind.unwrap_or(ChannelKind::Text),
                    access: s.form.access.unwrap_or(Access::Community),
                }
            } else {
                Command::UpdateRoom {
                    room: room.clone(),
                    name: s.form.original.as_ref().filter(|(prev, _)| prev != &name).map(|_| name),
                    topic: {
                        let topic = s.text(Field::Topic, cx);
                        s.form.original.as_ref().filter(|(_, prev)| prev != &topic).map(|_| topic)
                    },
                    access: s.form.access,
                }
            };
            s.close(w, cx);
            s.send(cmd)
        }))
    }
    pub(super) fn encryption(&self, e: Encryption) -> &'static str {
        match e {
            Encryption::Encrypted => self.t.protected,
            Encryption::NotEncrypted => self.t.unprotected,
            Encryption::Unknown => self.t.unknown,
        }
    }
    pub(super) fn settings_title(&self, id: &RoomId) -> &'static str {
        if self.space(id).is_some() { self.t.community_settings } else { self.t.room_settings }
    }
    fn scope_hint(&self, id: &RoomId) -> &'static str {
        if self.space(id).is_some() { self.t.community_scope } else { self.t.per_room }
    }
    pub(super) fn room_menu(&self, id: &RoomId) -> Div {
        let t = self.t;
        let perm = self.permissions(id);
        let room = id.clone();
        let leave = if self.space(id).is_some() { t.leave_space } else { t.leave_room };
        if let Some(space) = self.space(id)
            && let Membership::Invited { by } = &space.membership
        {
            let p = self.p;
            return col()
                .gap_4()
                .child(
                    col()
                        .items_center()
                        .p_5()
                        .rounded(px(18.))
                        .bg(rgb(p.panel))
                        .gap_3()
                        .child(self.community_avatar(space, 76.))
                        .child(self.title(self.name(id).to_string(), 24.).text_center())
                        .when_some(space.topic.as_ref(), |d, topic| {
                            d.child(self.hint(topic.to_string()).text_center())
                        })
                        .when(space.member_count > 0, |d| {
                            d.child(pill(
                                t.community_count.replace("{}", &space.member_count.to_string()),
                                p.accent,
                                p.tint,
                            ))
                        }),
                )
                .when_some(by.as_ref(), |d, who| {
                    d.child(
                        row()
                            .gap_3()
                            .child(self.face(who, 36.))
                            .child(bold(t.invited_by.replace("{}", &who.name), 15., p.fg).flex_1()),
                    )
                })
                .child(self.primary("check", t.join_space, submit(Command::Join(id.clone()))))
                .child(self.btn("", t.decline, submit(Command::Leave(id.clone()))));
        }
        let mut d = col().gap_3();
        if let Some(r) = self.room(id) {
            d = d.child(self.hint(self.encryption(r.encryption)));
            if let RoomKind::Direct { with, .. } = &r.kind {
                d = d.child(self.hint(with.id.to_string())).child(self.btn(
                    "shield-check",
                    t.verify_user,
                    submit(Command::StartVerification { with: VerificationTarget::User(with.id.clone()) }),
                ))
            }
            if !perm.join_call {
                d = d.child(self.hint(t.no_calls))
            }
            d = d.child(self.btn("search", t.search, show(Dialog::Search))).child(self.btn(
                if r.muted { "bell" } else { "bell-off" },
                if r.muted { t.unmute } else { t.mute },
                submit(Command::SetMuted { room: id.clone(), muted: !r.muted }),
            ))
        }
        if perm.manage_channels && self.space(id).is_some() {
            d = d.child(self.btn("hash", t.new_channel, show(Dialog::Channel(id.clone())))).child(self.btn(
                "plus",
                t.new_category,
                show(Dialog::Category(id.clone())),
            ))
        }
        d.child(self.btn("users", t.members, move |s, w, cx| {
            s.close(w, cx);
            s.page(Page::Members(room.clone()), w, cx)
        }))
        .when(perm.invite, |d| {
            d.child(self.btn("user-plus", t.invite_people, show(Dialog::Invite(id.clone()))))
        })
        .when(perm.change_settings, |d| {
            d.child(self.btn("settings", self.settings_title(id), show(Dialog::Settings(id.clone()))))
        })
        .child(
            self.btn(
                "log-out",
                leave,
                show(Dialog::Confirm {
                    title: leave.into(),
                    detail: self.name(id).into(),
                    action: Command::Leave(id.clone()),
                }),
            )
            .text_color(rgb(self.p.bad)),
        )
    }
    fn role(&self, r: Role) -> &'static str {
        match r {
            Role::Admin => self.t.admin,
            Role::Moderator => self.t.mod_role,
            Role::Member => self.t.member,
        }
    }
    pub(super) fn members_page(&self, id: &RoomId, cx: &App) -> Div {
        let t = self.t;
        let title = self.room(id).map(|r| self.chat_title(r)).unwrap_or_else(|| self.name(id).into());
        let query = self.value(Field::Query, cx).to_lowercase();
        let mut list = fill().rounded(px(16.)).overflow_hidden().bg(rgb(self.p.panel));
        if let Some(members) = &self.members {
            let indices: Vec<_> = members
                .iter()
                .enumerate()
                .filter(|(_, v)| {
                    self.role_filter.is_none_or(|r| v.role == r)
                        && (query.is_empty()
                            || v.person.id.as_str().to_lowercase().contains(&query)
                            || v.person.name.to_lowercase().contains(&query))
                })
                .map(|(i, _)| i)
                .collect();
            let weak = self.weak.clone();
            let room = id.clone();
            let members = members.clone();
            list = if indices.is_empty() {
                list.child(self.hint(t.none).p_5())
            } else {
                list.child(
                    gpui_kit::uniform_list("member-rows", indices.len(), move |range, _, cx| {
                        let Some(s) = weak.upgrade() else { return vec![] };
                        let s = s.read(cx);
                        range.map(|i| s.member_row(&room, &members[indices[i]])).collect()
                    })
                    .size_full(),
                )
            }
        } else {
            list = list.child(self.hint(t.loading).p_5())
        }
        let filter = self.role_filter.map(|r| self.role(r)).unwrap_or(t.roles);
        fill()
            .child(
                self.bar()
                    .child(self.tool("arrow-left", t.back, Self::back))
                    .child(self.title(t.members, 20.))
                    .child(space())
                    .when(self.permissions(id).invite, |d| {
                        d.child(self.primary("user-plus", t.invite, show(Dialog::Invite(id.clone()))))
                    }),
            )
            .child(
                fill().items_center().px_5().child(
                    fill()
                        .w_full()
                        .max_w(px(760.))
                        .py_10()
                        .gap_4()
                        .child(self.title(t.who.replace("{}", &title), 26.))
                        .child(self.hint(self.scope_hint(id)))
                        .child(
                            row()
                                .flex_wrap()
                                .gap_3()
                                .child(div().flex_1().min_w(px(180.)).child(self.field(
                                    Field::Query,
                                    "search",
                                    "",
                                )))
                                .child(self.btn("chevron-down", filter, |s, _, _| {
                                    s.role_filter = match s.role_filter {
                                        None => Some(Role::Admin),
                                        Some(Role::Admin) => Some(Role::Moderator),
                                        Some(Role::Moderator) => Some(Role::Member),
                                        Some(Role::Member) => None,
                                    }
                                })),
                        )
                        .child(list),
                ),
            )
    }
    fn member_row(&self, id: &RoomId, v: &Member) -> Div {
        let t = self.t;
        let p = self.p;
        let name = match v.state {
            MemberState::Joined => self.role(v.role),
            MemberState::Invited => t.invited,
            MemberState::Banned => t.banned,
        };
        let (fg, bg) = match v.role {
            Role::Member => (p.sub, p.soft),
            Role::Admin => (p.accent, p.tint),
            Role::Moderator => (p.ok, p.good),
        };

        row()
            .w_full()
            .h(px(77.))
            .gap_3()
            .px_4()
            .py_4()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(self.face(&v.person, 44.))
            .child(
                fill()
                    .child(bold(v.person.name.to_string(), 16., p.fg).truncate())
                    .child(self.hint(v.person.id.to_string()).truncate()),
            )
            .child(pill(name, fg, bg))
            .when(v.can_moderate, |d| {
                d.child(self.tool(
                    "ellipsis",
                    v.person.id.to_string(),
                    show(Dialog::Moderate(id.clone(), v.person.id.clone())),
                ))
            })
    }
    pub(super) fn moderate(&self, id: &RoomId, user: &UserId) -> Div {
        let t = self.t;
        let p = self.p;
        let perms = self.permissions(id);
        let Some(v) =
            self.members.as_ref().and_then(|all| all.iter().find(|v| v.person.id == *user && v.can_moderate))
        else {
            return self.hint(t.denied);
        };
        let space = self.space(id).is_some();
        let kick = if space { t.kick_space } else { t.kick };
        let ban = if space { t.ban_space } else { t.ban };
        let detail = format!("{}\n{} · {}\n{}", self.name(id), v.person.name, user, self.scope_hint(id));
        let action = |name: &str, cmd: Command| {
            show(Dialog::Confirm { title: name.into(), detail: detail.clone(), action: cmd })
        };
        let mut d = col()
            .gap_4()
            .child(row().gap_3().child(self.face(&v.person, 52.)).child(
                col().child(bold(v.person.name.to_string(), 17., p.fg)).child(self.hint(user.to_string())),
            ))
            .child(self.hint(self.scope_hint(id)));
        if v.state == MemberState::Banned {
            if perms.ban {
                d = d.child(self.btn(
                    "ban",
                    t.unban,
                    action(t.unban, Command::Unban { room: id.clone(), user: user.clone() }),
                ))
            }
            return d;
        }
        if perms.change_roles {
            d = d.child(self.section(t.role));
            for r in [Role::Member, Role::Moderator, Role::Admin] {
                if r != v.role {
                    d = d.child(self.btn(
                        "user-round-cog",
                        self.role(r),
                        action(
                            &format!("{} · {}", t.role, self.role(r)),
                            Command::SetRole { room: id.clone(), user: user.clone(), role: r },
                        ),
                    ))
                }
            }
        }
        if perms.kick {
            d = d.child(self.btn(
                "user-minus",
                kick,
                action(kick, Command::Kick { room: id.clone(), user: user.clone(), reason: None }),
            ))
        }
        if perms.ban {
            d = d.child(
                self.btn(
                    "ban",
                    ban,
                    action(ban, Command::Ban { room: id.clone(), user: user.clone(), reason: None }),
                )
                .text_color(rgb(p.bad)),
            )
        }
        d
    }
}
