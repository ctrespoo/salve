use super::*;

const PAGE: usize = 6;

#[derive(Default)]
pub(super) struct Contacts {
    entries: Vec<(String, Person)>,
    local: bool,
    filter: String,
    shown: usize,
}

fn fallback(id: &UserId) -> Person {
    let name = id.as_str().split_once(':').map_or(id.as_str(), |(name, _)| name).trim_start_matches('@');
    Person { id: id.clone(), name: name.into(), avatar: None }
}

impl Salve {
    pub(super) fn refresh_contacts(&mut self) {
        if matches!(self.dialog, Some(Dialog::NewChat | Dialog::Group | Dialog::Invite(_))) {
            self.index_contacts(false)
        } else if matches!(self.dialog, Some(Dialog::ChooseContact(_))) {
            self.index_contacts(true)
        }
    }

    pub(super) fn prepare_contacts(&mut self) {
        self.index_contacts(false);
        self.form.contacts.local = !self.form.contacts.entries.is_empty();
        self.form.contacts.shown = PAGE;
    }

    pub(super) fn prepare_share_contacts(&mut self) {
        self.index_contacts(true);
        self.form.contacts.local = true;
        self.form.contacts.shown = PAGE;
    }

    fn index_contacts(&mut self, sharing: bool) {
        let entries = &mut self.form.contacts.entries;
        entries.clear();
        if !sharing && self.desk.contacts.is_empty() {
            return;
        }
        // Use only local display names. Do not fetch hundreds of public profiles
        // or announce who is in this person's address book to external providers.
        let known: HashMap<_, _> = self
            .members
            .iter()
            .flat_map(|m| m.iter().map(|m| &m.person))
            .chain(self.rooms.iter().filter_map(|r| match &r.kind {
                RoomKind::Direct { with, .. } if r.membership == Membership::Joined => Some(with),
                _ => None,
            }))
            .filter(|person| self.desk.contacts.binary_search(&person.id).is_ok())
            .map(|p| (&p.id, p))
            .collect();
        for id in self.desk.contacts.iter() {
            if self.desk.ignored.iter().any(|p| p.id == *id) {
                continue;
            }
            let person = known.get(id).copied().cloned().unwrap_or_else(|| fallback(id));
            entries.push((picker::fold(&format!("{} {}", person.name, person.id)), person));
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if sharing {
            // Include existing one-to-one chats, even if the address book is empty.
            let mut seen = HashSet::new();
            for room in &*self.rooms {
                if let RoomKind::Direct { with, .. } = &room.kind
                    && room.membership == Membership::Joined
                    && self.desk.contacts.binary_search(&with.id).is_err()
                    && !self.desk.ignored.iter().any(|p| p.id == with.id)
                    && seen.insert(&with.id)
                {
                    entries.push((picker::fold(&format!("{} {}", with.name, with.id)), with.clone()));
                }
            }
        }
    }

    fn share_options(&self) -> impl Iterator<Item = &Person> {
        let contacts = &self.form.contacts;
        contacts
            .entries
            .iter()
            .filter(|(key, person)| {
                key.contains(&contacts.filter) && !self.account().is_some_and(|me| me.user_id == person.id)
            })
            .map(|(_, person)| person)
    }

    pub(super) fn choose_first_contact(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(Dialog::ChooseContact(room)) = &self.dialog else { return };
        let first = self.share_options().next().cloned();
        if let Some(person) = first {
            self.show(Dialog::ConfirmContact { person, room: room.clone() }, w, cx);
        }
    }

    pub(super) fn choose_contact_form(&self, room: &RoomId) -> Div {
        let t = self.t;
        let mut options = self.share_options().peekable();
        let mut d = col()
            .gap_2()
            .when_some(self.account(), |d, me| {
                let person = self.contact_person(&me.user_id);
                d.child(self.menu(
                    "qr-code",
                    t.share_profile,
                    show(Dialog::ConfirmContact { person, room: room.clone() }),
                ))
            })
            .child(self.field(Field::Query, "search", t.contact_picker))
            .child(self.hint(t.contact_privacy));
        if options.peek().is_none() {
            return d.child(self.hint(if self.form.contacts.entries.is_empty() {
                t.contacts_empty
            } else {
                t.contacts_no_match
            }));
        }
        for person in options.by_ref().take(self.form.contacts.shown) {
            let action = show(Dialog::ConfirmContact { person: person.clone(), room: room.clone() });
            d = d.child(
                self.hit(format!("pick-contact-{}", person.id), person.id.to_string(), action)
                    .gap_2()
                    .p_2()
                    .child(self.contact_identity(person))
                    .child(icon("chevron-right", 16., self.p.sub)),
            );
        }
        if options.next().is_some() {
            d = d.child(self.btn("chevron-down", t.load_more, |s, _, _| s.form.contacts.shown += PAGE));
        }
        d
    }

    /// A submitted filter can outlive its dialog while focus changes.
    /// Only the directory tab may send text to the provider.
    fn directory_active(&self) -> bool {
        matches!(self.dialog, Some(Dialog::NewChat | Dialog::Group | Dialog::Invite(_)))
            && !self.form.contacts.local
    }

    pub(super) fn people_changed(&mut self, cx: &App) {
        self.requests.pending.get_mut().retain(|_, op| !matches!(op, Pending::People));
        self.form.searched = false;
        self.form.people = Arc::default();
        self.form.contacts.shown = PAGE;
        let input = self.value(Field::Query, cx);
        self.form.contacts.filter = picker::fold(input.trim());
        self.form.search_after =
            (self.directory_active() && !input.trim().is_empty()).then(|| self.platform.now_ms() + 250);
    }

    fn contact_scope(&mut self, local: bool, w: &mut Window, cx: &mut Cx) {
        if self.form.contacts.local != local {
            self.form.contacts.local = local;
            // Don't carry a private filter over to a network search.
            self.set(Field::Query, "", w, cx);
            self.people_changed(cx);
            self.error = None;
        }
        self.focus_field(Field::Query, w, cx)
    }

    pub(super) fn contact_person(&self, id: &UserId) -> Person {
        if let Some(me) = self.account().filter(|account| account.user_id == *id) {
            return Person { id: id.clone(), name: Arc::clone(&me.display_name), avatar: me.avatar.clone() };
        }
        if let Some(with) = self.rooms.iter().find_map(|room| match &room.kind {
            RoomKind::Direct { with, .. } if with.id == *id && room.membership == Membership::Joined => {
                Some(with)
            }
            _ => None,
        }) {
            return with.clone();
        }
        if let Some(member) =
            self.members.as_ref().and_then(|people| people.iter().find(|p| p.person.id == *id))
        {
            return member.person.clone();
        }
        fallback(id)
    }

    pub(super) fn group_with(person: Person) -> impl Click {
        move |s, w, cx| {
            s.show(Dialog::Group, w, cx);
            s.form.selected.push(person.clone());
        }
    }

    pub(super) fn find_people(&mut self, cx: &App) {
        self.form.search_after = None;
        if !self.directory_active() {
            return;
        }
        let input = self.text(Field::Query, cx);
        if let Some(query) = links::person_query(input.clone()) {
            self.send(Command::FindPeople { query })
        } else {
            self.form.searched = !input.is_empty();
        }
    }
    fn chat_action(&self, symbol: &str, color: u32, name: &'static str, action: impl Click) -> Button {
        self.hit(format!("quick-{symbol}"), name, action)
            .flex_1()
            .min_w_0()
            .min_h(px(54.))
            .p_2()
            .gap_2()
            .rounded(px(14.))
            .bg(rgb(self.p.panel))
            .child(
                center()
                    .size(px(32.))
                    .flex_none()
                    .bg(rgb(self.p.soft))
                    .rounded_full()
                    .child(icon(symbol, 18., color)),
            )
            .child(bold(name, 13., self.p.fg).min_w_0().flex_1().whitespace_normal())
    }

    pub(super) fn people_form(&self, room: Option<&RoomId>, direct: bool, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let mut d = col().gap_3();
        if direct {
            d = d.child(
                col()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .when_some(self.account(), |d, account| {
                                let user = account.user_id.clone();
                                d.child(self.chat_action(
                                    "notebook",
                                    p.accent,
                                    t.to_myself,
                                    move |s, w, cx| s.submit_form(Command::StartDirect(user.clone()), w, cx),
                                ))
                            })
                            .child(self.chat_action("users", p.ok, t.group, show(Dialog::Group))),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(self.chat_action("globe", p.blue, t.rooms_public, show(Dialog::Directory)))
                            .child(self.chat_action("qr-code", p.violet, t.my_qr, Self::show_my_code)),
                    ),
            );
        } else if let Some(id) = room {
            d = d.child(self.name(id).to_owned()).child(self.btn(
                "link",
                t.invite_link,
                send(Command::MakeInviteLink(id.clone())),
            ))
        } else {
            d = d.child(self.creation_photo()).child(self.field(Field::Name, "users", t.group_name))
        }
        let contacts = &self.form.contacts;
        let local = contacts.local;
        let count = contacts.entries.len();
        let label: SharedString =
            if count == 0 { t.contacts.into() } else { format!("{} ({count})", t.contacts).into() };
        d = d.child(
            row()
                .gap_1()
                .flex_wrap()
                .child(self.choice(label, local, |s, w, cx| s.contact_scope(true, w, cx)).flex_1())
                .child(
                    self.choice(t.contacts_directory, !local, |s, w, cx| s.contact_scope(false, w, cx))
                        .flex_1(),
                ),
        );
        let title = if local {
            t.contacts_search
        } else if !direct && room.is_none() {
            t.invite_people
        } else {
            t.people_label
        };
        d = d.child(self.field(Field::Query, "search", title));
        let eligible = |person: &Person| {
            !self.account().is_some_and(|me| me.user_id == person.id)
                && !self.form.selected.iter().any(|p| p.id == person.id)
                && !self.desk.ignored.iter().any(|p| p.id == person.id)
        };
        if local {
            let mut filtered = contacts
                .entries
                .iter()
                .filter(|(key, p)| key.contains(&contacts.filter) && eligible(p))
                .map(|(_, p)| p)
                .peekable();
            if filtered.peek().is_none() {
                d = d.child(self.hint(if contacts.entries.is_empty() {
                    t.contacts_empty
                } else {
                    t.contacts_no_match
                }));
            }
            d = d.children(filtered.by_ref().take(contacts.shown).map(|p| self.person_option(p, direct)));
            if filtered.next().is_some() {
                d = d.child(self.btn("chevron-down", t.load_more, |s, _, _| s.form.contacts.shown += PAGE));
            }
            d = d.child(self.hint(t.contacts_info));
        } else {
            let busy = self.form.search_after.is_none()
                && self.slow(|cmd| matches!(cmd, Command::FindPeople { .. }));
            if busy {
                d = d.child(row().gap_2().child(icon("clock", 16., p.sub)).child(self.hint(t.searching_now)))
            }
            if self.value(Field::Query, cx).trim().is_empty() {
                d = d.child(self.hint(t.search_help));
            }
            let mut found = self.form.people.iter().filter(|p| eligible(p)).peekable();
            if !busy && self.form.searched && found.peek().is_none() {
                d = d.child(self.hint(t.none));
            }
            d = d.children(found.map(|p| self.person_option(p, direct)));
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
                    Command::CreateGroup {
                        avatar: s.form.photo.clone(),
                        name: s.text(Field::Name, cx),
                        invite: users,
                    }
                };
                s.submit_form(cmd, w, cx)
            }))
        }
        d
    }
    fn person_option(&self, person: &Person, direct: bool) -> Div {
        let p = self.p;
        let target = person.clone();
        row()
            .gap_1()
            .child(
                self.hit(format!("user{}", person.id), person.name.to_string(), move |s, w, cx| {
                    if direct {
                        s.submit_form(Command::StartDirect(target.id.clone()), w, cx)
                    } else {
                        s.form.selected.push(target.clone());
                        s.set(Field::Query, "", w, cx);
                        s.focus_field(Field::Query, w, cx)
                    }
                })
                .gap_3()
                .p_2()
                .min_w_0()
                .flex_1()
                .child(self.face(person, 42.))
                .child(
                    fill()
                        .child(bold(person.name.to_string(), 15., p.fg).truncate())
                        .child(self.hint(person.id.to_string()).truncate()),
                )
                .child(icon(if direct { "arrow-right" } else { "plus" }, 20., p.accent)),
            )
            .when(direct, |d| {
                d.child(
                    self.tool("info", self.t.person_profile, show(Dialog::Person(person.clone())))
                        .id(format!("contact-{}", person.id)),
                )
            })
    }

    pub(super) fn join_address(&mut self, w: &mut Window, cx: &mut Cx) {
        let address = self.text(Field::Topic, cx);
        if address.is_empty() {
            self.form.required = true;
            return;
        }
        if !self.visit_link(&address, w, cx) {
            self.submit_form(Command::JoinByAddress(address), w, cx)
        }
    }
    pub(super) fn member_count(&self, n: u32) -> String {
        if n == 1 { self.t.one_member.into() } else { self.t.community_count.replace("{}", &n.to_string()) }
    }
    fn creation_photo(&self) -> Div {
        let t = self.t;
        row()
            .gap_3()
            .child(
                center()
                    .size(px(66.))
                    .rounded(px(19.))
                    .bg(rgb(self.p.tint))
                    .when_some(self.form.preview.clone(), |d, i| {
                        d.child(img(i).size_full().object_fit(ObjectFit::Cover).rounded(px(19.)))
                    })
                    .when(self.form.preview.is_none(), |d| d.child(icon("image", 25., self.p.accent))),
            )
            .child(self.btn(
                "image",
                if self.form.preview.is_some() { t.avatar } else { t.add_photo },
                |s, _, cx| s.pick(chat::Pick::Community, cx),
            ))
    }
    pub(super) fn community_form(&self) -> Div {
        let t = self.t;
        col()
            .gap_3()
            .child(self.btn("globe", t.explore_public, show(Dialog::Directory)))
            .child(self.field(Field::Topic, "link", t.join_by))
            .child(self.btn("arrow-right", t.join, Self::join_address))
            .child(self.divider(t.or, self.p.sub))
            .child(self.field(Field::Name, "users", t.name))
            .child(self.creation_photo())
            .child(self.toggle(t.defaults, self.form.defaults, |s, _, _| s.form.defaults = !s.form.defaults))
            .child(self.footer(t.new_community, |s, w, cx| {
                if s.text(Field::Name, cx).is_empty() {
                    s.form.required = true;
                    return;
                }
                let cmd = Command::CreateCommunity {
                    name: s.text(Field::Name, cx),
                    avatar: s.form.photo.clone(),
                    default_channels: s.form.defaults.then(|| DefaultChannels {
                        general: s.t.general_channel.into(),
                        announcements: s.t.announcement_channel.into(),
                        voice: s.t.voice_room.into(),
                    }),
                };
                s.submit_form(cmd, w, cx)
            }))
    }
    pub(super) fn room_form(&self, id: &RoomId, category: bool) -> Div {
        let t = self.t;
        let room = id.clone();
        let mut d = col().gap_3().child(self.hint(self.name(id).to_owned())).child(self.field(
            Field::Name,
            "pencil",
            t.name,
        ));
        if !category {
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
            if let Some(space) =
                self.space(id).filter(|space| space.categories.iter().any(|c| c.id.is_some()))
            {
                d = d.child(self.section(t.category)).child(
                    row()
                        .gap_2()
                        .flex_wrap()
                        .child(self.choice(t.no_category, self.form.category.is_none(), |s, _, _| {
                            s.form.category = None
                        }))
                        .children(space.categories.iter().filter(|c| c.id.is_some()).map(|c| {
                            let id = c.id.clone();
                            self.choice(
                                display_name(&c.name, t.channels).to_string(),
                                id == self.form.category,
                                move |s, _, _| s.form.category = id.clone(),
                            )
                        })),
                )
            }
            d = d.child(self.section(t.access)).child(
                row().flex_wrap().gap_2().children(
                    [
                        (Access::Community, t.community),
                        (Access::InviteOnly, t.invite_only),
                        (Access::Request, t.request_access),
                        (Access::Public, t.public),
                    ]
                    .into_iter()
                    .map(|(k, l)| {
                        self.choice(l, self.form.access.unwrap_or(Access::Community) == k, move |s, _, _| {
                            s.form.access = Some(k)
                        })
                    }),
                ),
            )
        }
        d.child(self.footer(t.create, move |s, w, cx| {
            let name = s.text(Field::Name, cx);
            if name.is_empty() {
                s.form.required = true;
                return;
            }
            let cmd = if category {
                Command::CreateCategory { community: room.clone(), name }
            } else {
                Command::CreateChannel {
                    community: room.clone(),
                    category: s.form.category.clone(),
                    name,
                    kind: s.form.kind.unwrap_or(ChannelKind::Text),
                    access: s.form.access.unwrap_or(Access::Community),
                }
            };
            s.submit_form(cmd, w, cx)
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
        if self.space(id).is_some() {
            self.t.community_settings
        } else if self
            .room(id)
            .is_some_and(|r| matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Notes { .. }))
        {
            self.t.chat_settings
        } else {
            self.t.room_settings
        }
    }
    fn scope_hint(&self, id: &RoomId) -> &'static str {
        if self.space(id).is_some() { self.t.community_scope } else { self.t.per_room }
    }
    fn bulk_channels(&mut self, id: &RoomId, mode: Option<NotifyMode>, w: &mut Window, cx: &mut Cx) {
        self.close(w, cx);
        if let Some(c) = self.communities.iter().find(|c| c.id == *id).cloned() {
            for ch in c.categories.iter().flat_map(|k| k.channels.iter()) {
                let Some(r) = self.room(&ch.id).filter(|r| r.membership == Membership::Joined) else {
                    continue;
                };
                if let Some(mode) = mode {
                    let current = r.notify;
                    let target = bulk_mode(&mut self.desk.quiet_modes, &ch.id, current, mode);
                    if current != target {
                        self.send(Command::SetNotifications { room: ch.id.clone(), mode: target })
                    }
                } else {
                    if r.marked_unread {
                        self.send(Command::SetUnread { room: r.id.clone(), unread: false })
                    }
                    if r.unread > 0 || r.mentions > 0 {
                        self.send(Command::MarkRead(r.id.clone()))
                    }
                }
            }
        }
    }
    pub(super) fn room_menu(&self, id: &RoomId) -> Div {
        let t = self.t;
        let perm = self.permissions(id);
        let room = id.clone();

        let voice = self.room(id).is_some_and(|r| r.kind == RoomKind::Voice);
        let leave = if self.space(id).is_some() {
            t.leave_space
        } else if self
            .room(id)
            .is_some_and(|r| matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Notes { .. }))
        {
            t.leave_chat
        } else if voice {
            t.leave_channel
        } else {
            t.leave_room
        };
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
                            d.child(pill(self.member_count(space.member_count), p.accent, p.tint))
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
                .child(self.primary("check", t.join_space, {
                    let target = id.clone();
                    move |s, w, cx| {
                        s.close(w, cx);
                        s.page(Page::Chat, w, cx);
                        s.drawer = false;
                        s.close_panel();
                        s.send(Command::Join(target.clone()))
                    }
                }))
                .child(self.btn("", t.decline, {
                    let target = id.clone();
                    move |s, w, cx| s.submit_form(Command::Leave(target.clone()), w, cx)
                }));
        }
        let mut d = col();
        if let Some(r) = self.room(id) {
            if matches!(r.membership, Membership::Invited { .. }) {
                return d
                    .child(self.menu("check", t.accept, {
                        let target = id.clone();
                        move |s, w, cx| s.submit_form(Command::Join(target.clone()), w, cx)
                    }))
                    .child(self.menu("x", t.decline, {
                        let target = id.clone();
                        move |s, w, cx| s.submit_form(Command::Leave(target.clone()), w, cx)
                    }));
            }
            if voice {
                let channel = id.clone();
                if self.call.as_ref().is_some_and(|c| c.room == *id) {
                    d = d.child(self.menu("phone-off", t.leave_voice, Self::leave_voice))
                } else if self.call.is_none() && r.permissions.join_call {
                    d = d.child(self.menu("headphones", t.join_voice, move |s, w, cx| {
                        s.close(w, cx);
                        s.join_voice(channel.clone(), w, cx)
                    }))
                }
            }
            let muted = r.notify == NotifyMode::Muted;
            let unread = r.unread > 0 || r.marked_unread;
            if self.chat.as_ref() == Some(id) {
                if matches!(r.kind, RoomKind::Group | RoomKind::Text | RoomKind::Announcements) {
                    d =
                        d.child(self.menu("messages-square", t.threads, |s, w, cx| {
                            s.toggle_pane(Pane::Threads, w, cx)
                        }));
                }
                d = d
                    .child(
                        self.menu("bookmark", t.bookmarks, |s, w, cx| s.toggle_pane(Pane::Bookmarks, w, cx)),
                    )
                    .child(self.menu("image", t.shared_content, |s, w, cx| {
                        s.toggle_pane(Pane::Shared(SharedFilter::PhotosAndVideos), w, cx)
                    }));
            }
            if self.chat.as_ref() == Some(id) && self.small() {
                d = d.child(self.menu("search", t.search, show(Dialog::Search))).child(self.menu(
                    "pin",
                    t.pins,
                    |s, w, cx| s.toggle_pane(Pane::Pins, w, cx),
                ))
            }
            if let RoomKind::Direct { with, .. } = &r.kind {
                d = d
                    .child(self.menu("user", t.person_profile, show(Dialog::Person(with.clone()))))
                    .child(self.menu("users", t.group_from_direct, Self::group_with(with.clone())))
            }
            d = d
                .child(self.menu(
                    if unread { "check-check" } else { "message-circle-more" },
                    if unread { t.mark_read } else { t.mark_unread },
                    {
                        let target = id.clone();
                        move |s, w, cx| {
                            s.close(w, cx);
                            if unread {
                                s.send(Command::MarkRead(target.clone()))
                            }
                            s.send(Command::SetUnread { room: target.clone(), unread: !unread })
                        }
                    },
                ))
                .child(self.menu(
                    "heart",
                    if r.favourite { t.unfavourite } else { t.favourite },
                    submit(Command::SetFavourite { room: id.clone(), favourite: !r.favourite }),
                ))
                .when(self.list_chat(r), |d| {
                    d.child(self.menu(
                        "pin",
                        if r.chat_pinned { t.unpin_chat } else { t.pin_chat },
                        submit(Command::SetChatPinned { room: id.clone(), pinned: !r.chat_pinned }),
                    ))
                    .child(self.menu("chat-lists", t.chat_lists, show(Dialog::ChatLists(Some(id.clone())))))
                    .child(self.menu(
                        if r.archived { "folder-open" } else { "archive" },
                        if r.archived { t.unarchive_chat } else { t.archive_chat },
                        submit(Command::SetArchived { room: id.clone(), archived: !r.archived }),
                    ))
                })
                .child(self.menu(
                    if muted { "bell" } else { "bell-off" },
                    if muted { t.unmute } else { t.mute },
                    submit(Command::SetNotifications {
                        room: id.clone(),
                        mode: if muted { NotifyMode::All } else { NotifyMode::Muted },
                    }),
                ))
                .child(self.rule());
        }
        if let Some(c) = self.space(id) {
            let mut channels = c
                .categories
                .iter()
                .flat_map(|k| k.channels.iter())
                .filter_map(|ch| self.room(&ch.id))
                .filter(|r| r.membership == Membership::Joined)
                .peekable();
            if channels.peek().is_some() {
                let muted = channels.all(|r| r.notify == NotifyMode::Muted);
                let read = id.clone();
                let mute = id.clone();
                d = d
                    .child(self.menu("check-check", t.mark_read, move |s, w, cx| {
                        s.bulk_channels(&read, None, w, cx)
                    }))
                    .child(self.menu(
                        if muted { "bell" } else { "bell-off" },
                        if muted { t.unmute_channels } else { t.mute_channels },
                        move |s, w, cx| {
                            s.bulk_channels(
                                &mute,
                                Some(if muted { NotifyMode::All } else { NotifyMode::Muted }),
                                w,
                                cx,
                            )
                        },
                    ))
                    .child(self.rule());
            }
        }
        if perm.manage_channels && self.space(id).is_some() {
            d = d
                .child(self.menu("hash", t.new_channel, show(Dialog::Channel(id.clone()))))
                .child(self.menu("plus", t.new_category, show(Dialog::Category(id.clone()))))
                .child(self.menu("folder-open", t.organize_channels, show(Dialog::Organize(id.clone()))))
        }
        let notes = self.room(id).is_some_and(|r| r.kind.is_notes());
        let direct = self
            .room(id)
            .is_some_and(|r| matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Notes { isolated: true }));
        d.when(!direct, |d| {
            d.child(self.menu("users", t.members, move |s, w, cx| {
                s.close(w, cx);
                if s.chat.as_ref() == Some(&room) {
                    s.toggle_pane(Pane::Members, w, cx)
                } else {
                    s.page(Page::Members(room.clone()), w, cx)
                }
            }))
        })
        .when(perm.invite && !direct, |d| {
            d.child(self.menu("user-plus", t.invite_people, show(Dialog::Invite(id.clone()))))
        })
        .child(self.menu("settings", self.settings_title(id), show(Dialog::Settings(id.clone()))))
        .child(self.rule())
        .when(!notes && self.room(id).is_some(), |d| {
            d.child(self.menu("shield-alert", t.report, show(Dialog::Report(id.clone(), None))))
        })
        .child(
            self.menu(
                "log-out",
                leave,
                show(Dialog::Confirm {
                    title: leave.into(),
                    detail: if notes { t.notes_leave.into() } else { self.name(id).into() },
                    action: Command::Leave(id.clone()),
                }),
            )
            .text_color(rgb(self.p.bad)),
        )
    }
    pub(super) fn role(&self, r: Role) -> &'static str {
        match r {
            Role::Admin => self.t.admin,
            Role::Moderator => self.t.mod_role,
            Role::Member => self.t.member,
        }
    }
    pub(super) fn members_wait(&self) -> Div {
        let mut d = col().gap_3().p_4();
        if let Some(kind) = self.desk.member_error {
            d = d.child(self.hint(self.failure(kind))).child(self.btn(
                "refresh-cw",
                self.t.retry,
                |s, _, _| {
                    s.desk.member_error = None;
                    if let Some(id) = s.desk.member_room.clone() {
                        s.send(Command::WatchMembers(id))
                    }
                },
            ))
        } else if self
            .slow(|cmd| matches!(cmd,Command::WatchMembers(id) if Some(id)==self.desk.member_room.as_ref()))
        {
            d = d.child(self.hint(self.t.loading))
        }
        d
    }
    pub(super) fn members_page(&self, id: &RoomId, cx: &App) -> Div {
        let t = self.t;
        let title = self.room(id).map(|r| self.chat_title(r)).unwrap_or_else(|| self.name(id).into());
        let query = picker::fold(&self.value(Field::Query, cx));
        let mut list = fill().rounded(px(16.)).overflow_hidden().bg(rgb(self.p.panel));
        if let Some(members) = &self.members {
            let indices: Vec<_> = members
                .iter()
                .enumerate()
                .filter(|(_, v)| {
                    (v.state != MemberState::Requesting || v.can_moderate)
                        && (!self.desk.banned || v.state == MemberState::Banned)
                        && self.role_filter.is_none_or(|r| v.role == r)
                        && (query.is_empty() || person_matches(&v.person, &query))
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
            list = list.child(self.members_wait())
        }
        let filter = if self.desk.banned {
            t.banned
        } else {
            self.role_filter.map(|r| self.role(r)).unwrap_or(t.roles)
        };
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
                                .child(self.btn("chevron-down", filter, show(Dialog::RoleFilter))),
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
            MemberState::Requesting => t.requesting,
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
            .context_actions(self, Dialog::Person(v.person.clone()))
            .child(
                self.person_button(&v.person, format!("member-{}", v.person.id))
                    .child(self.face(&v.person, 44.)),
            )
            .child(
                self.person_button(&v.person, format!("member-name-{}", v.person.id)).flex_1().child(
                    fill()
                        .child(bold(v.person.name.to_string(), 16., p.fg).truncate())
                        .child(self.hint(v.person.id.to_string()).truncate()),
                ),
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
        if v.state == MemberState::Requesting {
            d = d.child(self.hint(t.request_explain));
            if perms.invite {
                d = d.child(self.primary(
                    "check",
                    t.approve_request,
                    submit(Command::RespondToRequest { room: id.clone(), user: user.clone(), accept: true }),
                ));
            }
            if perms.kick {
                d = d.child(self.btn(
                    "x",
                    t.deny_request,
                    submit(Command::RespondToRequest { room: id.clone(), user: user.clone(), accept: false }),
                ));
            }
            return d;
        }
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

/// Member search, with a `query` already folded by [`picker::fold`].
pub(super) fn person_matches(person: &Person, query: &str) -> bool {
    picker::fold(&person.name).contains(query) || picker::fold(person.id.as_str()).contains(query)
}

/// The mode a bulk mute or unmute sets on a channel. `saved` holds what the mute replaced.
fn bulk_mode(
    saved: &mut HashMap<RoomId, NotifyMode>,
    room: &RoomId,
    current: NotifyMode,
    mode: NotifyMode,
) -> NotifyMode {
    if mode != NotifyMode::Muted {
        return saved.remove(room).unwrap_or(mode);
    }
    let previous = saved.entry(room.clone()).or_insert(current);
    // An already muted channel keeps what an earlier bulk mute saved.
    if current != NotifyMode::Muted {
        *previous = current;
    }
    mode
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_search_ignores_accents_and_the_case_of_ids() {
        let person = Person { id: UserId::new("@Old:example.org"), name: "João".into(), avatar: None };
        assert!(person_matches(&person, &picker::fold("joao")));
        assert!(person_matches(&person, &picker::fold("@old")));
        assert!(!person_matches(&person, "maria"));
    }

    #[test]
    fn bulk_unmute_restores_the_mode_each_channel_had_last() {
        use NotifyMode::{All, MentionsOnly, Muted};
        let room = RoomId::new("channel");
        let mut saved = HashMap::new();
        assert_eq!(bulk_mode(&mut saved, &room, All, Muted), Muted);
        // The user changes this channel alone, then mutes the community again.
        assert_eq!(bulk_mode(&mut saved, &room, MentionsOnly, Muted), Muted);
        assert_eq!(bulk_mode(&mut saved, &room, Muted, Muted), Muted);
        assert_eq!(bulk_mode(&mut saved, &room, Muted, All), MentionsOnly);
    }
}
