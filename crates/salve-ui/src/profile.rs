use super::*;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum Section {
    #[default]
    About,
    Common,
    Code,
}

#[derive(Default)]
pub(super) enum Editor {
    #[default]
    Initial,
    Unavailable,
    Editing {
        original: ProfileStyle,
        cover: ProfileCover,
    },
}

fn artwork(cover: ProfileCover, id: &str) -> &'static str {
    const ART: [&str; 4] = ["art/terraco.png", "art/mar.png", "art/mata.png", "art/festa.png"];
    match cover {
        ProfileCover::Auto => ART[(identity_hash(id) & 3) as usize],
        ProfileCover::Rooftops => ART[0],
        ProfileCover::Ocean => ART[1],
        ProfileCover::Forest => ART[2],
        ProfileCover::Festival => ART[3],
    }
}

pub(super) fn banner(cover: ProfileCover, id: &str, height: f32) -> Div {
    div()
        .w_full()
        .flex_none()
        .h(px(height))
        .rounded(px(11.))
        .overflow_hidden()
        .child(img(artwork(cover, id)).size_full().object_fit(ObjectFit::Cover).rounded(px(11.)))
}

impl Salve {
    pub(super) fn show_my_code(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(account) = self.account() else { return };
        let person = self.contact_person(&account.user_id);
        self.show(Dialog::Person(person), w, cx);
        self.show_profile_code()
    }

    pub(super) fn show_profile_code(&mut self) {
        let Some(Dialog::Person(v)) = &self.dialog else { return };
        if self.form.preview.is_none() {
            self.form.preview = links::share_profile(&v.id).as_deref().and_then(qr::image);
        }
        self.form.profile_tab = Section::Code;
    }

    pub(super) fn profile_code(&self, v: &Person) -> Div {
        let t = self.t;
        let user = v.id.clone();
        col()
            .items_center()
            .gap_2()
            .my_1()
            .when_some(self.form.preview.as_ref(), |d, image| {
                d.child(qr::view(image, (self.width - 60.).clamp(120., 180.)))
                    .child(self.hint(t.profile_qr_help).text_center())
            })
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .justify_center()
                    .child(self.btn("send-horizontal", t.send, show(Dialog::ShareContact(v.clone()))))
                    .when(self.platform.can_share_link(), |d| {
                        d.when_some(links::share_profile(&user), |d, link| {
                            d.child(self.share_link_button(link.into()))
                        })
                    })
                    .child(self.primary("link", t.copy_link, move |s, w, cx| {
                        if let Some(link) = links::share_profile(&user) {
                            s.copy_text(link, cx);
                            s.close(w, cx);
                        }
                    })),
            )
            .children(self.share_link_hint())
    }

    pub(super) fn editing_cover(&self) -> ProfileCover {
        match &self.desk.profile_editor {
            Editor::Editing { cover, .. } => *cover,
            Editor::Initial | Editor::Unavailable => ProfileCover::Auto,
        }
    }

    fn set_cover(&mut self, next: ProfileCover) {
        if let Editor::Editing { cover, .. } = &mut self.desk.profile_editor {
            *cover = next;
        }
    }

    pub(super) fn profile_editor(&self, account: &Account, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        let (original, selected) = match &self.desk.profile_editor {
            Editor::Initial if self.pending(|cmd| matches!(cmd, Command::LoadProfileStyle)) => {
                return self.hint(t.loading);
            }
            Editor::Initial => {
                return col()
                    .child(self.btn("rotate-ccw", t.retry, send(Command::LoadProfileStyle)).self_start());
            }
            Editor::Unavailable => return self.hint(t.profile_basic),
            Editor::Editing { original, cover } => (original, *cover),
        };
        let current = self.value(Field::Bio, cx);
        let bio = current.trim();
        let valid = ProfileStyle::valid_bio(bio);
        let dirty = bio != original.bio.as_ref() || selected != original.cover;
        let pending = self.pending(|cmd| matches!(cmd, Command::SetProfileStyle(_)));
        let covers = ProfileCover::ALL.into_iter().map(|cover| {
            let name = match cover {
                ProfileCover::Auto => t.profile_auto,
                ProfileCover::Rooftops => t.profile_rooftops,
                ProfileCover::Ocean => t.profile_ocean,
                ProfileCover::Forest => t.profile_forest,
                ProfileCover::Festival => t.profile_festival,
            };
            let active = cover == selected;
            self.hit(format!("cover-{cover:?}"), name, move |s, _, _| s.set_cover(cover))
                .flex_col()
                .items_stretch()
                .min_w(px(105.))
                .flex_1()
                .gap_1()
                .p_1()
                .bg(rgb(p.panel))
                .rounded(px(14.))
                .border_2()
                .border_color(rgb(if active { SUN } else { p.line }))
                .child(banner(cover, account.user_id.as_str(), 42.))
                .child(
                    center()
                        .gap_1()
                        .h(px(25.))
                        .when(active, |d| d.child(icon("check", 14., p.accent)))
                        .child(label(name, 13., p.fg).truncate()),
                )
        });
        col()
            .gap_3()
            .child(self.section(t.profile_art))
            .child(row().gap_2().flex_wrap().children(covers))
            .child(self.field(Field::Bio, "pencil", t.profile_bio))
            .child(row().items_start().gap_3().child(self.hint(t.profile_public).flex_1()).child(label(
                format!("{} / {}", bio.chars().count(), ProfileStyle::BIO_LIMIT),
                13.,
                if valid { p.sub } else { p.bad },
            )))
            .when(!valid, |d| d.child(label(t.profile_invalid, 14., p.bad)))
            .when(dirty, |d| {
                d.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(self.hint(if pending { t.saving_changes } else { t.pending_changes }))
                        .child(space())
                        .when(!pending, |d| {
                            d.child(self.btn("rotate-ccw", t.revert, |s, w, cx| {
                                if let Editor::Editing { original, .. } = &s.desk.profile_editor {
                                    s.set(Field::Bio, &original.bio, w, cx);
                                    s.set_cover(original.cover);
                                }
                            }))
                            .when(valid, |d| {
                                d.child(self.primary("check", t.save, |s, _, cx| {
                                    let style = ProfileStyle {
                                        bio: s.text(Field::Bio, cx),
                                        cover: s.editing_cover(),
                                    };
                                    s.send(Command::SetProfileStyle(style));
                                }))
                            })
                        }),
                )
            })
    }

    pub(super) fn profile_actions(&self, person: &Person) -> Div {
        let t = self.t;
        if self.account().is_some_and(|a| a.user_id == person.id) {
            let mut actions = col().m_2().gap_2().child(self.btn("pencil", t.profile_edit, |s, w, cx| {
                s.close(w, cx);
                s.page(Page::Settings(Tab::Profile), w, cx);
            }));
            if let Some(room) = self.current().filter(|room| room.can_set_nickname()) {
                let id = room.id.clone();
                actions = actions.child(self.btn("user", t.room_nickname, move |s, w, cx| {
                    s.show(Dialog::Settings(id.clone()), w, cx);
                    if s.form.nickname.is_some() {
                        s.form.settings = manage::Section::Nickname;
                        s.focus_field(Field::Nickname, w, cx);
                    }
                }));
            }
            return actions;
        }
        let direct = self.rooms.iter().find(|r| {
            matches!(r.membership, Membership::Joined)
                && matches!(&r.kind, RoomKind::Direct { with, .. } if with.id == person.id)
        });
        let destination = direct.map(|r| r.id.clone());
        let user = person.id.clone();
        let mut actions = row().m_2().gap_2().child(
            self.primary("message-circle", t.message, move |s, w, cx| {
                if let Some(id) = &destination {
                    s.choose_destination(id.clone(), w, cx);
                } else {
                    s.submit_form(Command::StartDirect(user.clone()), w, cx);
                }
            })
            .flex_1()
            .justify_center(),
        );
        if let Some(room) = direct.filter(|r| self.call.is_none() && r.permissions.join_call) {
            for (camera, ic, name) in [(false, "phone", t.call), (true, "video", t.video_call)] {
                let id = room.id.clone();
                actions = actions.child(
                    self.tool(ic, name, move |s, w, cx| {
                        s.close(w, cx);
                        s.start_voice(id.clone(), true, true, camera, w, cx)
                    })
                    .size(px(40.))
                    .bg(rgb(self.p.hover)),
                );
            }
        }
        actions
    }
}

impl Salve {
    pub(super) fn presence_style(&self, state: Presence) -> Option<(&'static str, u32)> {
        Some(match state {
            Presence::Online => (self.t.online, self.p.ok),
            Presence::Away => (self.t.away, self.p.accent),
            Presence::Offline => (self.t.absent, self.p.sub),
            Presence::Unknown => return None,
        })
    }

    fn availability_label(&self, mode: Availability) -> &'static str {
        match mode {
            Availability::Online => self.t.online,
            Availability::Away => self.t.away,
            Availability::Invisible => self.t.presence_invisible,
        }
    }

    pub(super) fn availability_color(&self) -> u32 {
        match self.desk.presence.as_ref().map(|own| own.mode) {
            Some(Availability::Invisible) => self.p.edge,
            Some(Availability::Away) => self.p.accent,
            Some(Availability::Online) | None => self.p.ok,
        }
    }

    pub(super) fn availability_row(&self) -> Button {
        let t = self.t;
        let p = self.p;
        let presence = self.desk.presence.as_ref();
        let selected = presence.map_or(Availability::Online, |own| own.mode);
        let message = presence.and_then(|own| own.status.as_deref());
        self.hit("availability", t.set_availability, show(Dialog::Availability))
            .w_full()
            .gap_3()
            .p_3()
            .rounded(px(14.))
            .bg(rgb(p.panel))
            .child(div().size(px(12.)).flex_none().rounded_full().bg(rgb(self.availability_color())))
            .child(
                fill()
                    .gap_1()
                    .child(bold(self.availability_label(selected), 15., p.fg))
                    .child(self.hint(message.unwrap_or(t.set_availability).to_owned()).truncate()),
            )
            .child(icon("chevron-right", 18., p.sub))
    }

    pub(super) fn save_presence(&mut self, w: &mut Window, cx: &mut Cx) {
        if !matches!(self.dialog, Some(Dialog::Availability)) {
            return;
        }
        let mode = self.form.availability;
        let text = self.value(Field::Status, cx);
        let value = if mode == Availability::Invisible { "" } else { text.trim() };
        if mode.valid_status(value) {
            let status = (!value.is_empty()).then(|| Arc::from(value));
            self.submit_form(Command::SetPresence { mode, status }, w, cx);
        }
    }

    pub(super) fn availability_form(&self, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let chosen = self.form.availability;
        let text = self.value(Field::Status, cx);
        let current = self
            .desk
            .presence
            .as_ref()
            .filter(|_| self.connection == Connection::Online)
            .and_then(|own| self.presence_style(own.observed));
        let controls =
            [Availability::Online, Availability::Away, Availability::Invisible].into_iter().map(|mode| {
                self.choice(self.availability_label(mode), chosen == mode, move |s, w, cx| {
                    s.form.availability = mode;
                    s.layer.focus(w, cx);
                })
            });
        let mut view = col().gap_4().child(row().flex_wrap().gap_2().children(controls)).child(
            if let Some((name, color)) = current {
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(self.hint(t.presence_current))
                    .child(presence_label(name, color))
            } else {
                row().child(self.hint(t.presence_pending))
            },
        );
        if chosen == Availability::Invisible {
            view = view.child(self.hint(t.presence_private));
        } else {
            view = view.child(self.field(Field::Status, "message-circle", t.status_message));
            let valid = chosen.valid_status(text.trim());
            view = view.child(
                row()
                    .gap_2()
                    .items_start()
                    .child(
                        label(
                            if valid { t.presence_public } else { t.status_length },
                            13.,
                            if valid { p.sub } else { p.bad },
                        )
                        .min_w_0()
                        .flex_1(),
                    )
                    .child(
                        self.hint(format!(
                            "{} / {}",
                            text.trim().chars().count(),
                            Availability::STATUS_LIMIT
                        ))
                        .flex_none(),
                    ),
            );
            if !valid {
                return view.child(row().justify_end().child(self.cancel_form()));
            }
        }
        view.child(self.hint(t.presence_device)).child(self.footer(t.save, Self::save_presence))
    }
}
