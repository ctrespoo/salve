use super::*;
mod images;
pub(super) use images::Art;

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
    Editing(Box<Edit>),
}

pub(super) struct Edit {
    original: ProfileStyle,
    draft: ProfileStyle,
    local: bool,
}

// Only validated public styles live here, never identity verification,
// device-only copies, contact signals, membership, badges or presence.
const RECENT_CARDS: usize = 12;
const FRESH_MS: i64 = 45_000;
const PREVIEW_MS: i64 = 5 * 60_000;

#[derive(Default)]
pub(super) struct Appearances(std::collections::VecDeque<(UserId, ProfileStyle, i64)>);

impl Appearances {
    fn put(&mut self, id: &UserId, style: &ProfileStyle, now: i64) {
        self.prune(now);
        self.0.retain(|(user, _, _)| user != id);
        if self.0.len() == RECENT_CARDS {
            self.0.pop_front();
        }
        self.0.push_back((id.clone(), style.clone(), now));
    }

    fn get(&self, id: &UserId) -> Option<(&ProfileStyle, i64)> {
        self.0.iter().rev().find(|(user, _, _)| user == id).map(|(_, style, at)| (style, *at))
    }

    pub(super) fn prune(&mut self, now: i64) {
        // Inserts append in time order. The common idle tick only checks
        // the two ends, including a clock reset while the app was asleep.
        if self.0.back().is_some_and(|(_, _, at)| now < *at) {
            self.0.clear();
        }
        while self.0.front().is_some_and(|(_, _, at)| now.saturating_sub(*at) >= PREVIEW_MS) {
            self.0.pop_front();
        }
    }

    pub(super) fn forget(&mut self, blocked: &[Person]) {
        self.0.retain(|(id, _, _)| !blocked.iter().any(|p| p.id == *id));
    }
}

impl Salve {
    pub(super) fn open_profile(&mut self, id: &UserId) {
        let now = self.platform.now_ms();
        self.desk.appearances.prune(now);
        if let Some(me) = self.account().filter(|a| a.user_id == *id)
            && let Some((style, at)) = self.desk.appearances.get(id)
            && now.saturating_sub(at) < FRESH_MS
        {
            // The editor already has the acknowledged public result. Use
            // current account data, never the membership nickname or a draft.
            let own = self.desk.presence.as_ref();
            self.desk.profile = Some(Profile {
                person: Person {
                    id: id.clone(),
                    name: Arc::clone(&me.display_name),
                    avatar: me.avatar.clone(),
                },
                style: style.clone(),
                presence: own.map_or(Presence::Unknown, |v| v.observed),
                status: own.and_then(|v| v.status.clone()),
                ignored: false,
                verified: false,
                shared_rooms: Arc::default(),
            });
            return;
        }
        self.request(Command::LoadProfile(id.clone()), Pending::Profile(id.clone()));
    }

    pub(super) fn receive_profile(&mut self, mut profile: Profile) {
        let user = &profile.person.id;
        if self.desk.ignored.iter().any(|v| v.id == *user) || profile.ignored {
            profile.ignored = true;
            profile.style = ProfileStyle::default();
            profile.presence = Presence::Unknown;
            profile.status = None;
        } else {
            self.desk.appearances.put(user, &profile.style, self.platform.now_ms());
        }
        self.desk.profile = Some(profile);
    }
}

fn colors(palette: ProfilePalette) -> (u32, u32) {
    match palette {
        ProfilePalette::Sun => (0xffca38, 0xffaa8f),
        ProfilePalette::Lagoon => (0x64dfb0, 0x9ec8ff),
        ProfilePalette::Plum => (0xd8b4fe, 0xffacc6),
    }
}

pub(super) fn styled_banner(style: &ProfileStyle, id: &str, height: f32, custom: Option<Div>) -> Div {
    let (a, b) = colors(style.palette);
    let mark = match style.decoration {
        ProfileDecoration::None => None,
        ProfileDecoration::Flower => Some("✿"),
        ProfileDecoration::Wave => Some("≈"),
        ProfileDecoration::Spark => Some("✦"),
    };
    let trim =
        div().absolute().bottom_0().left_0().right_0().h(px(6.)).bg(rgb(a)).when(style.gradient, |d| {
            d.bg(gpui_kit::linear_gradient(
                90.,
                gpui_kit::linear_color_stop(rgb(a), 0.),
                gpui_kit::linear_color_stop(rgb(b), 1.),
            ))
        });
    let base = match custom {
        Some(art) => div().w_full().flex_none().h(px(height)).rounded(px(11.)).overflow_hidden().child(art),
        None => banner(style.cover, id, height),
    };
    base.relative().child(trim).when_some(mark, |d, mark| {
        d.child(
            center()
                .absolute()
                .right_3()
                .top_3()
                .size(px(34.))
                .rounded_full()
                .bg(rgb(a))
                .child(bold(mark, 21., 0x17181e)),
        )
    })
}

// A background tab may not render another frame until it is visible again.
#[cfg(target_arch = "wasm32")]
pub(super) fn listen(cx: &mut Cx) {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(browser) = web_sys::window() else { return };
    let view = cx.weak_entity();
    let app = cx.to_async();
    let callback = Closure::<dyn FnMut()>::new(move || {
        let app = app.clone();
        let view = view.clone();
        wasm_bindgen_futures::spawn_local(async move {
            app.update(|cx| {
                let _ = view.update(cx, |s, cx| {
                    let active = web_sys::window()
                        .and_then(|w| w.document())
                        .is_some_and(|d| !d.hidden() && d.has_focus().unwrap_or(false));
                    s.social_focus(active);
                    s.sync_recognition(active);
                    cx.notify();
                });
            });
        });
    });
    let names = ["blur", "focus", "pagehide", "visibilitychange"];
    for name in names {
        let _ = browser.add_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
    }
    cx.on_release(move |_, _| {
        for name in names {
            let _ = browser.remove_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
        }
    })
    .detach();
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
        self.show(Dialog::Person(person, None), w, cx);
        self.show_profile_code()
    }

    pub(super) fn show_profile_code(&mut self) {
        let Some(Dialog::Person(v, _)) = &self.dialog else { return };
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

    pub(super) fn editing_style(&self) -> ProfileStyle {
        match &self.desk.profile_editor {
            Editor::Editing(edit) => edit.draft.clone(),
            Editor::Initial => ProfileStyle::default(),
        }
    }

    fn change_style(&mut self, change: impl FnOnce(&mut ProfileStyle)) {
        if let Editor::Editing(edit) = &mut self.desk.profile_editor {
            change(&mut edit.draft);
        }
    }

    fn populate(&mut self, style: &ProfileStyle, w: &mut Window, cx: &mut Cx) {
        self.set(Field::Bio, &style.bio, w, cx);
        for (index, key) in [Field::ProfileLine1, Field::ProfileLine2].into_iter().enumerate() {
            self.set(key, style.fields.get(index).map_or("", AsRef::as_ref), w, cx);
        }
    }

    pub(super) fn received_style(
        &mut self,
        style: ProfileStyle,
        local: bool,
        saved: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if !local && let Some(id) = self.account().map(|a| a.user_id.clone()) {
            self.desk.appearances.put(&id, &style, self.platform.now_ms());
        }
        if saved && let Editor::Editing(edit) = &mut self.desk.profile_editor {
            edit.original = style;
            return;
        }
        self.populate(&style, w, cx);
        self.desk.profile_editor =
            Editor::Editing(Box::new(Edit { draft: style.clone(), original: style, local }));
    }

    fn draft_style(&self, cx: &App) -> ProfileStyle {
        let mut style = self.editing_style();
        style.bio = self.text(Field::Bio, cx);
        style.fields = [Field::ProfileLine1, Field::ProfileLine2]
            .into_iter()
            .map(|key| self.text(key, cx))
            .filter(|value| !value.is_empty())
            .collect();
        style
    }

    pub(super) fn profile_busy(&self) -> bool {
        self.pending(|cmd| {
            matches!(
                cmd,
                Command::LoadDeviceStyle
                    | Command::LoadProfileStyle
                    | Command::SetProfileStyle(_)
                    | Command::SetDeviceStyle(_)
                    | Command::UploadProfileImage { .. }
            )
        })
    }

    pub(super) fn profile_editor(&self, account: &Account, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        if self.pending(|cmd| matches!(cmd, Command::LoadProfileStyle | Command::LoadDeviceStyle)) {
            return self.hint(t.loading);
        }
        let Editor::Editing(edit) = &self.desk.profile_editor else {
            return col()
                .gap_2()
                .child(self.btn("rotate-ccw", t.retry, send(Command::LoadProfileStyle)).self_start())
                .child(
                    self.btn("pencil", t.profile_edit_local, send(Command::LoadDeviceStyle)).self_start(),
                );
        };
        let selected = edit.draft.cover;
        let style = self.draft_style(cx);
        let bio = &style.bio;
        let valid = style.valid();
        let local = edit.local;
        let dirty = style != edit.original;
        let pending = self.profile_busy();
        let audience = if !local {
            t.profile_public
        } else if self.desk.sharing.profile {
            t.profile_contacts
        } else {
            t.profile_local
        };
        let covers = ProfileCover::ALL.into_iter().map(|cover| {
            let name = match cover {
                ProfileCover::Auto => t.profile_auto,
                ProfileCover::Rooftops => t.profile_rooftops,
                ProfileCover::Ocean => t.profile_ocean,
                ProfileCover::Forest => t.profile_forest,
                ProfileCover::Festival => t.profile_festival,
            };
            let active = cover == selected;
            self.hit(format!("cover-{cover:?}"), name, move |s, _, _| {
                s.change_style(|style| {
                    style.cover = cover;
                    style.banner = None;
                })
            })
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
        let palette = [
            (ProfilePalette::Sun, t.profile_sun),
            (ProfilePalette::Lagoon, t.profile_lagoon),
            (ProfilePalette::Plum, t.profile_plum),
        ];
        let decor = [
            (ProfileDecoration::None, t.profile_plain),
            (ProfileDecoration::Flower, t.profile_flower),
            (ProfileDecoration::Wave, t.profile_wave),
            (ProfileDecoration::Spark, t.profile_spark),
        ];
        col()
            .gap_3()
            .child(self.section(t.profile_art))
            .child(self.hint(audience))
            .child({
                let d = row().min_h(px(40.));
                if dirty || pending {
                    d.child(self.hint(t.profile_change_copy))
                } else if local {
                    d.child(
                        self.btn("refresh-cw", t.profile_check_public, send(Command::LoadProfileStyle))
                            .self_start(),
                    )
                } else {
                    d.child(
                        self.btn("pencil", t.profile_edit_local, send(Command::LoadDeviceStyle)).self_start(),
                    )
                }
            })
            .when(local, |d| {
                d.child(self.toggle(t.share_style, self.desk.sharing.profile, |s, _, _| {
                    let mut settings = s.desk.sharing;
                    settings.profile = !settings.profile;
                    s.send(Command::SetSocialSharing(settings));
                }))
                .child(self.hint(t.share_style_hint))
            })
            .child(row().gap_2().flex_wrap().children(covers))
            .child(self.art_controls(&style, account.avatar.is_some(), pending))
            .child(self.section(t.profile_palette))
            .child(row().flex_wrap().gap_2().children(palette.into_iter().map(|(value, name)| {
                self.choice(name, style.palette == value, move |s, _, _| {
                    s.change_style(|v| v.palette = value)
                })
            })))
            .child(self.toggle(t.profile_gradient, style.gradient, |s, _, _| {
                s.change_style(|v| v.gradient = !v.gradient)
            }))
            .child(self.section(t.profile_decoration))
            .child(row().flex_wrap().gap_2().children(decor.into_iter().map(|(value, name)| {
                self.choice(name, style.decoration == value, move |s, _, _| {
                    s.change_style(|v| v.decoration = value)
                })
            })))
            .child(self.field(Field::Bio, "pencil", t.profile_bio))
            .child(label(
                format!("{} / {}", bio.chars().count(), ProfileStyle::BIO_LIMIT),
                13.,
                if valid { p.sub } else { p.bad },
            ))
            .child(self.field(Field::ProfileLine1, "pencil", t.profile_line1))
            .child(self.field(Field::ProfileLine2, "pencil", t.profile_line2))
            .when(!valid, |d| d.child(label(t.profile_invalid, 14., p.bad).whitespace_normal()))
            .child(self.section(t.profile_preview))
            .child(
                col()
                    .w_full()
                    .max_w(px(440.))
                    .rounded(px(14.))
                    .bg(rgb(p.panel))
                    .pb_3()
                    .gap_1()
                    .child(styled_banner(
                        &style,
                        account.user_id.as_str(),
                        94.,
                        self.banner_art(&style, false),
                    ))
                    .child(
                        center()
                            .mx_3()
                            .mt(px(-40.))
                            .size(px(86.))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(p.panel))
                            .child(self.photo_art(&style, 76., false).unwrap_or_else(|| {
                                self.avatar(
                                    account.user_id.as_str(),
                                    &account.display_name,
                                    account.avatar.as_ref(),
                                    76.,
                                )
                            })),
                    )
                    .child(self.title(account.display_name.to_string(), 21.).truncate().mx_3())
                    .child(self.hint(account.user_id.to_string()).mx_3().whitespace_normal())
                    .when(valid, |d| {
                        d.when(!bio.is_empty(), |d| {
                            d.child(label(bio.to_string(), 15., p.fg).mx_3().my_1().whitespace_normal())
                        })
                        .children(
                            style.fields.iter().map(|s| self.hint(s.to_string()).mx_3().whitespace_normal()),
                        )
                    }),
            )
            .child(self.hint(audience))
            .when(!pending && style != ProfileStyle::default(), |d| {
                d.child(
                    self.btn("trash-2", t.profile_reset, |s, w, cx| {
                        s.populate(&ProfileStyle::default(), w, cx);
                        s.change_style(|v| *v = ProfileStyle::default());
                    })
                    .self_start(),
                )
            })
            .when(dirty, |d| {
                d.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(self.hint(if pending { t.saving_changes } else { t.pending_changes }))
                        .child(space())
                        .when(!pending, |d| {
                            d.child(self.btn("rotate-ccw", t.revert, |s, w, cx| {
                                if let Editor::Editing(edit) = &mut s.desk.profile_editor {
                                    edit.draft = edit.original.clone();
                                    let original = edit.original.clone();
                                    s.populate(&original, w, cx);
                                }
                            }))
                            .when(valid, |d| {
                                d.child(self.primary("check", t.save, move |s, _, cx| {
                                    let style = s.draft_style(cx);
                                    s.send(if local {
                                        Command::SetDeviceStyle(style)
                                    } else {
                                        Command::SetProfileStyle(style)
                                    });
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
            .flex_1(),
        );
        if let Some(room) = direct.filter(|r| self.call.is_none() && r.permissions.join_call) {
            for (camera, ic, name) in [(false, "phone", t.call), (true, "video", t.video_call)] {
                let id = room.id.clone();
                actions = actions.child(
                    self.tool(ic, name, move |s, w, cx| {
                        s.close(w, cx);
                        s.start_voice(id.clone(), true, true, camera, w, cx)
                    })
                    .bg(rgb(self.p.hover)),
                );
            }
        }
        actions
    }
}

#[derive(PartialEq)]
enum Focus {
    Background,
    Other,
    Direct(RoomId),
    Card(UserId),
}

#[derive(Default)]
pub(super) struct Interest {
    view: Option<Focus>,
    sent: Option<(bool, Option<SocialTarget>)>,
}

impl Interest {
    pub(super) fn refresh(&mut self) {
        self.view = None;
    }

    fn update(&mut self, view: Focus, target: Option<SocialTarget>) -> Option<Command> {
        let foreground = view != Focus::Background;
        self.view = Some(view);
        if self.sent.as_ref().is_some_and(|(active, last)| *active == foreground && *last == target) {
            return None;
        }
        let targets = match &target {
            Some(peer) => [peer.clone()].into(),
            None => Arc::default(),
        };
        self.sent = Some((foreground, target));
        Some(Command::SocialFocus { foreground, targets })
    }
}

impl Salve {
    /// Room updates can change a DM association, but an unchanged target
    /// must not allocate or send another focus command for every message.
    pub(super) fn social_focus(&mut self, foreground: bool) {
        let sharing = self.desk.sharing;
        if sharing == SocialSharing::default() || self.account().is_none() {
            return;
        }
        let view = if !foreground {
            Focus::Background
        } else if let Some(Dialog::Person(person, _)) = &self.dialog {
            Focus::Card(person.id.clone())
        } else if sharing.presence
            && self.chat_visible()
            && let Some(chat) = &self.chat
        {
            Focus::Direct(chat.clone())
        } else {
            Focus::Other
        };
        if self.desk.interest.view.as_ref() == Some(&view) {
            return;
        }
        let target = match &view {
            Focus::Card(user) => {
                let missing = sharing.profile
                    && self.desk.profile.as_ref().is_some_and(|p| {
                        p.person.id == *user && p.style == ProfileStyle::default() && !p.ignored
                    });
                if missing || sharing.presence {
                    self.rooms
                        .iter()
                        .find(|r| {
                            r.membership == Membership::Joined
                                && matches!(&r.kind, RoomKind::Direct {with,..} if with.id == *user)
                        })
                        .map(|room| SocialTarget { user: user.clone(), room: room.id.clone(), card: missing })
                } else {
                    None
                }
            }
            Focus::Direct(id) => self.room(id).and_then(|room| match &room.kind {
                RoomKind::Direct { with, .. } if room.membership == Membership::Joined => {
                    Some(SocialTarget { user: with.id.clone(), room: id.clone(), card: false })
                }
                _ => None,
            }),
            Focus::Other | Focus::Background => None,
        };
        if let Some(command) = self.desk.interest.update(view, target) {
            self.send(command);
        }
    }

    pub(super) fn contact_presence(&self, user: &UserId, native: Presence) -> Presence {
        self.desk.signals.iter().filter(|s| s.user == *user).find_map(|s| s.presence).unwrap_or(native)
    }

    pub(super) fn presence_style(&self, state: Presence) -> Option<(&'static str, u32)> {
        Some(match state {
            Presence::Online => (self.t.online, self.p.ok),
            Presence::Away => (self.t.away, self.p.accent),
            Presence::Busy => (self.t.presence_busy, self.p.bad),
            Presence::Offline => (self.t.absent, self.p.sub),
            Presence::Unknown => return None,
        })
    }

    fn availability_label(&self, mode: Availability) -> &'static str {
        match mode {
            Availability::Online => self.t.presence_available,
            Availability::Away => self.t.away,
            Availability::Busy => self.t.presence_busy,
            Availability::Invisible => self.t.presence_invisible,
        }
    }

    pub(super) fn availability_color(&self) -> u32 {
        match self.desk.presence.as_ref().map(|own| own.mode) {
            Some(Availability::Invisible) => self.p.edge,
            Some(Availability::Away) => self.p.accent,
            Some(Availability::Busy) => self.p.bad,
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
            [Availability::Online, Availability::Away, Availability::Busy, Availability::Invisible]
                .into_iter()
                .map(|mode| {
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
        if chosen == Availability::Busy {
            view = view.child(self.hint(t.presence_busy_hint));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_covers_are_replaced_bounded_and_forgotten_on_block_or_expiry() {
        let mut cards = Appearances::default();
        let user = |i| UserId::new(format!("@member{i}:example.org"));
        let ocean = ProfileStyle { cover: ProfileCover::Ocean, ..Default::default() };
        cards.put(&user(0), &ocean, 1);
        assert_eq!(cards.get(&user(0)), Some((&ocean, 1)));
        cards.put(&user(0), &ProfileStyle::default(), 2);
        assert_eq!(cards.get(&user(0)).unwrap().0, &ProfileStyle::default());
        for i in 1..=RECENT_CARDS {
            cards.put(&user(i), &ocean, 3);
        }
        assert!(cards.get(&user(0)).is_none());
        cards.forget(&[Person { id: user(1), name: "Ignored".into(), avatar: None }]);
        assert!(cards.get(&user(1)).is_none());
        assert!(cards.get(&user(2)).is_some());
        cards.prune(3 + PREVIEW_MS);
        assert!(cards.get(&user(2)).is_none());
    }

    #[test]
    fn room_refreshes_do_not_resend_interest_and_background_always_clears_it() {
        let mut interest = Interest::default();
        let mut target = SocialTarget {
            room: RoomId::new("!room:localhost"),
            user: UserId::new("@person:localhost"),
            card: false,
        };
        let chat = || Focus::Direct(target.room.clone());
        assert!(interest.update(chat(), Some(target.clone())).is_some());
        for _ in 0..1000 {
            interest.refresh();
            assert!(interest.update(chat(), Some(target.clone())).is_none());
        }
        let card = || Focus::Card(target.user.clone());
        assert!(interest.update(card(), Some(target.clone())).is_none());
        target.card = true;
        assert!(interest.update(card(), Some(target.clone())).is_some());
        assert!(matches!(
            interest.update(Focus::Background, None),
            Some(Command::SocialFocus { foreground: false, targets }) if targets.is_empty()
        ));
        assert!(interest.update(Focus::Other, None).is_some());
        assert!(interest.update(Focus::Other, None).is_none());
    }

    fn luminance(rgb: u32) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from((rgb >> shift) & 255) / 255.;
            if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    #[test]
    fn catalog_marks_have_readable_contrast() {
        for palette in [ProfilePalette::Sun, ProfilePalette::Lagoon, ProfilePalette::Plum] {
            let (a, b) = colors(palette);
            for background in [a, b] {
                assert!((luminance(background) + 0.05) / (luminance(0x17181e) + 0.05) >= 4.5);
            }
        }
    }
}
