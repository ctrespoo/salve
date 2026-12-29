use super::*;

impl Salve {
    pub(super) fn light(&self) -> bool {
        self.theme == "light" || self.theme == "system" && self.platform.system_prefers_dark() == Some(false)
    }
    pub(super) fn apply_theme(&mut self, cx: &mut Cx) {
        self.p = Palette::new(self.light());
        self.p.mine = self.art.bubble(self.p);
        Theme::change(if self.light() { ThemeMode::Light } else { ThemeMode::Dark }, None, cx);
        let p = self.p;
        Theme::update(cx, |theme| {
            theme.font_family = "Salve Text".into();
            theme.table_head = rgb(p.soft).into();
            theme.table_head_foreground = rgb(p.fg).into();
            theme.table_hover = rgb(p.hover).into();
            theme.background = rgb(p.bg).into();
            theme.border = rgb(p.line).into();
        })
    }
    pub(super) fn set_theme(&mut self, key: &str, cx: &mut Cx) {
        self.save_preference("theme", key);
        self.theme = key.to_owned();
        self.apply_theme(cx)
    }
    pub(super) fn user_hint(&self, w: &mut Window, cx: &mut Cx) {
        let hint = if entry::is_default(&self.server) {
            self.t.username_example.to_owned()
        } else {
            self.t.user_hint.replace("{}", entry::domain(&self.server))
        };
        self.fields[&Field::User].update(cx, |i, cx| i.set_placeholder(hint, w, cx));
    }
    pub(super) fn localize(&self, w: &mut Window, cx: &mut Cx) {
        gpui_kit::component::set_locale(self.lang.tag());
        self.user_hint(w, cx);
        for (key, text) in [
            (Field::Search, self.t.find_chat),
            (Field::Find, self.t.find_prompt),
            (Field::Query, self.t.find_people),
            (Field::DirectoryQuery, self.t.directory_search),
            (Field::MemberQuery, self.t.search),
            (Field::PaletteQuery, self.t.search),
        ] {
            self.fields[&key].update(cx, |i, cx| i.set_placeholder(text, w, cx));
        }
    }
    pub(super) fn switch_lang(&mut self, language: Language, w: &mut Window, cx: &mut Cx) {
        self.lang = language;
        self.t = self.lang.texts();
        self.save_preference("language", self.lang.tag());
        self.localize(w, cx)
    }
    pub(super) fn toggle(&self, name: &'static str, on: bool, action: impl Click) -> Button {
        let p = self.p;
        self.hit(format!("toggle-{name}"), name, action)
            .bg(rgb(p.panel))
            .gap_2()
            .p_4()
            .flex_none()
            .child(bold(name, 15., p.fg).flex_1())
            .child(self.switch(on))
    }
    pub(super) fn switch(&self, on: bool) -> Div {
        row()
            .w(px(42.))
            .h(px(23.))
            .flex_none()
            .rounded_full()
            .bg(rgb(if on { SUN } else { self.p.edge }))
            .p(px(4.))
            .when(on, |d| d.justify_end())
            .child(div().size(px(15.)).rounded_full().bg(rgb(if on { INK } else { WHITE })))
    }
    fn tab(&self, tab: Tab) -> (&'static str, &'static str) {
        let t = self.t;
        match tab {
            Tab::Profile => ("user", t.profile),
            Tab::Security => ("shield-check", t.security),
            Tab::Privacy => ("lock-keyhole", t.privacy),
            Tab::Notifications => ("bell", t.notifications),
            Tab::Appearance => ("palette", t.appearance),
            Tab::Devices => ("headphones", t.devices),
            Tab::Sounds => ("volume-2", t.sounds),
            Tab::Shortcuts => ("keyboard", t.shortcuts),
            Tab::About => ("info", t.about),
        }
    }
    pub(super) fn settings_side(&self, active: Tab) -> Div {
        let p = self.p;
        let t = self.t;
        let mut d = fill()
            .id("settings-nav")
            .overflow_y_scroll()
            .p_4()
            .gap_1()
            .child(
                row()
                    .gap_2()
                    .py_3()
                    .child(self.tool("arrow-left", t.back, |s, w, cx| s.page(Page::Chat, w, cx)))
                    .child(self.title(t.settings, if self.small() { 22. } else { 25. })),
            )
            .when_some(self.account(), |d, a| {
                d.child(
                    row()
                        .p_4()
                        .gap_3()
                        .rounded(px(14.))
                        .bg(rgb(p.panel))
                        .mb_3()
                        .child(self.avatar(a.user_id.as_str(), &a.display_name, a.avatar.as_ref(), 44.))
                        .child(
                            fill()
                                .child(bold(a.display_name.to_string(), 16., p.fg).truncate())
                                .child(self.hint(a.user_id.to_string()).truncate()),
                        ),
                )
            });
        for tab in [
            Tab::Profile,
            Tab::Security,
            Tab::Privacy,
            Tab::Notifications,
            Tab::Appearance,
            Tab::Devices,
            Tab::Sounds,
            Tab::Shortcuts,
            Tab::About,
        ] {
            let (ic, name) = self.tab(tab);
            if tab == Tab::Profile || tab == Tab::Appearance {
                d = d.child(self.section(if tab == Tab::Profile { t.account } else { t.application }).ml_3())
            }
            d = d.child(
                self.interactive(format!("tab-{ic}"), name, move |s, w, cx| {
                    s.page(Page::Settings(tab), w, cx)
                })
                .gap_3()
                .px_3()
                .py_3()
                .flex_none()
                .hover(move |d| d.bg(rgb(if tab == active { p.tint } else { p.hover })))
                .when(tab == active, |d| d.bg(rgb(p.tint)))
                .child(icon(ic, 18., if tab == active { p.accent } else { p.sub }))
                .child(bold(name, 15., if tab == active { p.accent } else { p.sub })),
            )
        }
        fill().child(
            d.child(space()).child(
                self.btn(
                    "log-out",
                    t.logout,
                    show(Dialog::Confirm {
                        title: t.logout.into(),
                        detail: self.account().map(|a| a.user_id.to_string()).unwrap_or_default(),
                        action: Command::SignOut,
                    }),
                )
                .justify_start()
                .bg(rgb(p.side)),
            ),
        )
    }
    pub(super) fn settings(&self, tab: Tab, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let (ic, name) = self.tab(tab);
        let body = match tab {
            Tab::Appearance => self.appearance(),
            Tab::Sounds => self.sound_view(),
            Tab::Notifications => col()
                .gap_4()
                .child(self.title(t.application, 26.))
                .child(self.btn("bell-off", self.quiet_label(), show(Dialog::Quiet)).self_start())
                .child(self.hint(t.alerts_help))
                .child(self.toggle(t.notifications, self.notify, |s, _, _| {
                    s.notify = !s.notify;
                    s.save_preference("notify", if s.notify { "1" } else { "0" })
                }))
                .when(self.notify, |d| {
                    let d = d.child(self.toggle(t.notify_preview, self.notify_preview, |s, _, _| {
                        s.notify_preview = !s.notify_preview;
                        s.save_preference("notify_preview", if s.notify_preview { "1" } else { "0" })
                    }));
                    match self.platform.notification_permission() {
                        NotificationPermission::Granted => d,
                        NotificationPermission::Prompt => d.child(self.primary(
                            "bell",
                            t.notify_ask,
                            |s, _, _| s.platform.request_notifications(),
                        )),
                        NotificationPermission::Denied => d.child(self.hint(t.notify_blocked)),
                        NotificationPermission::Unavailable => d.child(self.hint(t.notify_missing)),
                    }
                })
                .child(self.hint(t.alert_rooms))
                .child(self.btn("bell", t.keywords, show(Dialog::Keywords)).self_start())
                .child(self.toggle(t.badge_enabled, self.show_badge, |s, w, _| {
                    s.show_badge = !s.show_badge;
                    s.save_preference("show_badge", if s.show_badge { "1" } else { "0" });
                    s.refresh_badge(w);
                }))
                .when_some(self.platform.tray_enabled(), |d, enabled| {
                    d.child(self.toggle(t.tray_enabled, enabled, move |s, _, _| {
                        if !s.platform.set_tray_enabled(!enabled) {
                            s.error = Some(FailureKind::Unexpected);
                        }
                    }))
                    .child(self.hint(t.tray_hint))
                })
                .when_some(self.platform.startup_enabled(), |d, enabled| {
                    d.child(self.toggle(t.startup_enabled, enabled, move |s, _, _| {
                        if !s.platform.set_startup_enabled(!enabled) {
                            s.error = Some(FailureKind::Storage);
                        }
                    }))
                    .child(self.hint(t.startup_hint))
                }),
            Tab::Security => self.security_view(),
            Tab::Privacy => self.chat_privacy_view(),
            Tab::Devices => self.device_choices(None),
            Tab::Profile => {
                let Some(a) = self.account() else { return div() };
                let value = self.value(Field::DisplayName, cx);
                let dirty = value.trim() != a.display_name.trim();
                let uid = a.user_id.to_string();
                col()
                    .gap_4()
                    .child(self.title(t.identity, 26.))
                    .child(
                        col()
                            .rounded(px(16.))
                            .bg(rgb(p.panel))
                            .overflow_hidden()
                            .child(profile::styled_banner(
                                &self.editing_style(),
                                a.user_id.as_str(),
                                if self.small() { 88. } else { 148. },
                                None,
                            ))
                            .child(
                                row()
                                    .gap_4()
                                    .p_5()
                                    .bg(rgb(p.panel))
                                    .rounded(px(18.))
                                    .child(self.avatar(
                                        a.user_id.as_str(),
                                        &a.display_name,
                                        a.avatar.as_ref(),
                                        if self.small() { 62. } else { 90. },
                                    ))
                                    .child(
                                        fill()
                                            .gap_2()
                                            .child(self.title(value.clone(), 19.).truncate())
                                            .child(
                                                self.hit("copy-user", t.copy, move |s, _, cx| {
                                                    s.copy_text(uid.clone(), cx)
                                                })
                                                .gap_2()
                                                .child(self.hint(a.user_id.to_string()).truncate())
                                                .child(icon("copy", 14., p.sub)),
                                            )
                                            .child(self.hint(t.profile_photo_public))
                                            .child(
                                                row()
                                                    .gap_2()
                                                    .flex_wrap()
                                                    .child(self.btn("image-plus", t.avatar, |s, _, cx| {
                                                        s.pick(chat::Pick::Avatar, cx)
                                                    }))
                                                    .when(a.avatar.is_some(), |d| {
                                                        d.child(self.tool(
                                                            "trash-2",
                                                            t.remove_avatar,
                                                            send(Command::SetAvatar(None)),
                                                        ))
                                                    }),
                                            ),
                                    ),
                            ),
                    )
                    .child(self.btn("qr-code", t.share_profile, Self::show_my_code).self_start())
                    .child(self.availability_row())
                    .child(self.field(Field::DisplayName, "user", t.name))
                    .child(self.hint(t.profile_help))
                    .when(dirty, |d| {
                        d.child(
                            row()
                                .gap_3()
                                .flex_wrap()
                                .child(self.hint(if value.trim().is_empty() {
                                    t.required
                                } else {
                                    t.pending_changes
                                }))
                                .child(space())
                                .child(self.btn("rotate-ccw", t.revert, |s, w, cx| {
                                    if let Some(a) = s.account() {
                                        s.set(Field::DisplayName, &a.display_name, w, cx)
                                    }
                                }))
                                .when(!value.trim().is_empty(), |d| {
                                    d.child(self.primary("check", t.save, |s, _, cx| {
                                        s.send(Command::SetDisplayName(s.text(Field::DisplayName, cx)))
                                    }))
                                }),
                        )
                    })
                    .child(self.profile_editor(a, cx))
                    .children(self.manage_button())
            }
            Tab::Shortcuts => col().gap_3().children(
                [
                    ("F1", t.quick_guide),
                    ("Ctrl ,", t.settings),
                    ("Ctrl Shift M", t.mic),
                    ("F8", t.push_to_talk),
                    ("Ctrl Shift D", t.deafen),
                    ("Ctrl Shift Space", t.activity_inbox),
                    ("Ctrl K", t.switcher),
                    ("Alt ↑ / ↓", t.switch_adjacent),
                    ("Alt Shift ↑ / ↓", t.switch_unread),
                    ("Ctrl F", t.search),
                    ("Ctrl G", t.jump_date),
                    ("Ctrl Shift F", t.find_shortcut),
                    ("Ctrl E", t.emoji),
                    ("Ctrl B", t.format_bold),
                    ("Ctrl I", t.format_italic),
                    ("Ctrl Shift X", t.format_strike),
                    ("Ctrl Shift E", t.format_code),
                    ("Ctrl Shift Y", t.format_spoiler),
                    ("↑", t.edit),
                    ("Ctrl End", t.latest),
                    ("Esc", t.back),
                    ("Enter", t.send),
                    ("Shift + Enter", t.new_line),
                ]
                .map(|(key, action)| {
                    row()
                        .p_4()
                        .bg(rgb(p.panel))
                        .rounded(px(12.))
                        .gap_3()
                        .child(label(action, 15., p.fg).flex_1().min_w_0().whitespace_normal())
                        .child(pill(key, p.fg, p.soft))
                }),
            ),
            Tab::About => col()
                .gap_4()
                .child(self.logo())
                .child(self.hint(format!("{} {}", t.version, self.platform.version())))
                .when_some(self.desk.web_app, |d, status| d.child(self.web_installation(status)))
                .child(self.update_view())
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(self.btn("info", t.quick_guide, Self::open_guide))
                        .child(self.btn("external-link", t.report_problem, |s, _, _| {
                            s.platform
                                .open_url("https://github.com/ctrespoo/salve/issues/new?template=bug.yml")
                        }))
                        .child(self.btn("external-link", t.source_code, |s, _, _| {
                            s.platform.open_url("https://github.com/ctrespoo/salve")
                        }))
                        .child(self.btn("external-link", t.third_party, |s, _, _| {
                            s.platform.open_url("https://github.com/ctrespoo/salve/blob/HEAD/THIRD_PARTY.md")
                        })),
                )
                .child(self.section(t.licenses))
                .children(
                    [
                        ("Salve", include_str!("../../../LICENSE")),
                        ("Emojibase", include_str!("../EMOJIBASE-LICENSE")),
                        ("Lucide", include_str!("../../../design/icons/LICENSE")),
                        ("Manrope", include_str!("../../../design/fonts/OFL.txt")),
                    ]
                    .into_iter()
                    .map(|(title, license)| {
                        col().gap_2().child(self.title(title, 16.)).child(label(license, 12., p.sub))
                    }),
                ),
        };
        fill()
            .child(
                self.bar()
                    .when(self.narrow(), |d| {
                        d.child(self.tool("arrow-left", t.back, |s, _, _| s.drawer = true))
                    })
                    .child(icon(ic, 22., p.sub))
                    .child(self.title(name, 19.))
                    .child(space())
                    .child(self.tool("x", t.close, Self::back)),
            )
            .when(!self.desk.unsaved_preferences.is_empty(), |d| {
                d.child(
                    row()
                        .flex_none()
                        .gap_3()
                        .px_4()
                        .py_3()
                        .bg(rgb(p.tint))
                        .child(label(t.settings_unsaved, 14., p.fg).flex_1().min_w_0())
                        .child(self.btn("refresh-cw", t.retry, |s, _, _| {
                            s.desk
                                .unsaved_preferences
                                .retain(|key, value| !s.platform.write_setting(key, value));
                        })),
                )
            })
            .child(
                fill()
                    .id(format!("settings-page-{ic}"))
                    .overflow_y_scroll()
                    .items_center()
                    .px_5()
                    .child(col().flex_none().py_10().w_full().max_w(px(760.)).child(body)),
            )
    }
    pub(super) fn save_preference(&mut self, key: &str, value: &str) {
        if self.platform.write_setting(key, value) {
            self.desk.unsaved_preferences.remove(key);
        } else {
            self.desk.unsaved_preferences.insert(key.to_owned(), value.to_owned());
        }
    }

    fn save_privacy(&mut self, key: &str, enabled: bool) {
        self.save_preference(key, if enabled { "1" } else { "0" });
        self.send(Command::SetChatPrivacy(self.privacy));
    }

    fn chat_privacy_view(&self) -> Div {
        let t = self.t;
        let row = |button: Button, hint: &'static str| {
            col()
                .rounded(px(14.))
                .overflow_hidden()
                .bg(rgb(self.p.panel))
                .child(button)
                .child(self.hint(hint).px_4().pb_4())
        };
        col()
            .gap_4()
            .child(self.title(t.privacy_title, 26.))
            .child(self.hint(t.privacy_hint))
            .child(row(
                self.toggle(t.public_read, self.privacy.public_read, |s, _, _| {
                    s.privacy.public_read = !s.privacy.public_read;
                    s.save_privacy("public_read", s.privacy.public_read);
                }),
                t.public_read_hint,
            ))
            .child(row(
                self.toggle(t.acknowledge_delivery, self.privacy.acknowledge_delivery, |s, _, _| {
                    s.privacy.acknowledge_delivery = !s.privacy.acknowledge_delivery;
                    s.save_privacy("acknowledge_delivery", s.privacy.acknowledge_delivery);
                }),
                t.delivery_hint,
            ))
            .child(row(
                self.toggle(t.show_typing, self.privacy.show_typing, |s, _, _| {
                    s.privacy.show_typing = !s.privacy.show_typing;
                    if !s.privacy.show_typing {
                        s.stop_typing();
                    }
                    s.save_privacy("show_typing", s.privacy.show_typing);
                }),
                t.show_typing_hint,
            ))
            .child(row(
                self.toggle(t.social_presence, self.desk.sharing.presence, |s, _, _| {
                    let mut next = s.desk.sharing;
                    next.presence = !next.presence;
                    s.send(Command::SetSocialSharing(next));
                }),
                t.social_presence_hint,
            ))
            .child(row(
                self.toggle(t.share_style, self.desk.sharing.profile, |s, _, _| {
                    let mut next = s.desk.sharing;
                    next.profile = !next.profile;
                    s.send(Command::SetSocialSharing(next));
                }),
                t.share_style_hint,
            ))
            .child(self.hint(t.privacy_history))
            .child(row(
                self.toggle(t.hide_inbox_previews, self.hide_inbox_previews, |s, _, _| {
                    s.hide_inbox_previews = !s.hide_inbox_previews;
                    s.save_preference("hide_inbox_previews", if s.hide_inbox_previews { "1" } else { "0" });
                }),
                t.hide_inbox_hint,
            ))
            .child(row(
                self.toggle(t.stream_privacy, self.stream_privacy, |s, w, _| {
                    s.stream_privacy = !s.stream_privacy;
                    s.save_preference("stream_privacy", if s.stream_privacy { "1" } else { "0" });
                    s.ringing();
                    s.refresh_badge(w);
                }),
                t.stream_privacy_hint,
            ))
    }

    fn appearance(&self) -> Div {
        let p = self.p;
        let t = self.t;
        let tight = self.width < 570.;
        let info = |title: &'static str, hint: &'static str| {
            fill().gap_1().child(bold(title, 15., p.fg)).child(self.hint(hint))
        };
        let mut themes = row().gap_3().flex_wrap();
        for (key, l) in [("dark", t.dark), ("light", t.light), ("system", t.system)] {
            let active = self.theme == key;
            let color = Palette::new(key == "light");
            themes = themes.child(
                self.hit(format!("theme-{key}"), l, move |s, _, cx| s.set_theme(key, cx))
                    .flex_col()
                    .items_stretch()
                    .min_w(px(if tight { 74. } else { 120. }))
                    .flex_1()
                    .gap_3()
                    .rounded(px(16.))
                    .p(px(if tight { 6. } else { 12. }))
                    .bg(rgb(p.panel))
                    .border_2()
                    .border_color(rgb(if active { SUN } else { p.line }))
                    .child(
                        row()
                            .h(px(if tight { 62. } else { 105. }))
                            .bg(rgb(color.bg))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .child(div().h_full().w(px(if tight { 12. } else { 48. })).bg(rgb(color.rail)))
                            .child(
                                fill()
                                    .h_full()
                                    .justify_center()
                                    .gap_4()
                                    .px_3()
                                    .when(key == "system", |d| {
                                        d.bg(gpui_kit::linear_gradient(
                                            109.,
                                            gpui_kit::linear_color_stop(rgb(color.bg), 0.35),
                                            gpui_kit::linear_color_stop(rgb(0xf9f9fb), 0.355),
                                        ))
                                    })
                                    .child(div().h(px(20.)).w_2_3().rounded(px(5.)).bg(rgb(
                                        if key == "system" {
                                            0x808190
                                        } else if key == "light" {
                                            0xdcdce7
                                        } else {
                                            0x494b5c
                                        },
                                    )))
                                    .child(
                                        row()
                                            .justify_end()
                                            .child(div().h(px(20.)).w_1_2().rounded(px(5.)).bg(rgb(SUN))),
                                    ),
                            ),
                    )
                    .child(
                        row()
                            .when(tight, |d| d.flex_col().gap_1())
                            .child(bold(l, if tight { 12. } else { 14. }, p.fg))
                            .child(space())
                            .child(icon(
                                if active { "circle-check" } else { "circle" },
                                18.,
                                if active { p.accent } else { p.sub },
                            )),
                    ),
            )
        }
        col()
            .gap_3()
            .child(self.title(t.preference, 27.))
            .child(self.hint(t.local))
            .child(self.section(t.theme))
            .child(themes)
            .child(self.section(t.chat_colors))
            .child(self.chat_colors())
            .child(self.toggle(t.chat_wallpaper, self.wallpaper, |s, _, _| {
                s.wallpaper = !s.wallpaper;
                s.save_preference("wallpaper", if s.wallpaper { "1" } else { "0" });
            }))
            .child(self.section(t.language))
            .child(
                row()
                    .p_4()
                    .flex_wrap()
                    .gap_3()
                    .rounded(px(16.))
                    .bg(rgb(p.panel))
                    .child(icon("globe", 22., p.sub))
                    .child(
                        info(
                            t.language_app,
                            if self.lang.coverage() < 100 { t.partial_language } else { t.language_hint },
                        )
                        .when(tight, |d| d.flex_none().w(gpui_kit::relative(0.8))),
                    )
                    .child(self.btn("chevron-down", self.lang.name(), show(Dialog::Language))),
            )
            .child(self.section(t.reading))
            .child(
                row()
                    .flex_wrap()
                    .p_4()
                    .gap_3()
                    .rounded(px(16.))
                    .bg(rgb(p.panel))
                    .child(icon("type", 22., p.sub))
                    .child(
                        info(t.scale, t.scale_hint).when(tight, |d| d.flex_none().w(gpui_kit::relative(0.8))),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(self.tool("minus", t.smaller, |s, _, _| s.scale_by(-10)))
                            .child(format!("{}%", self.scale))
                            .child(self.tool("plus", t.larger, |s, _, _| s.scale_by(10))),
                    ),
            )
            .child(
                self.hit("reduce-motion", t.motion, |s, _, _| {
                    s.reduced = !s.reduced;
                    s.save_preference("reduced", if s.reduced { "1" } else { "0" })
                })
                .gap_3()
                .bg(rgb(p.panel))
                .p_4()
                .child(icon("accessibility", 22., p.sub))
                .child(info(t.motion, t.motion_hint))
                .child(self.switch(self.reduced)),
            )
    }
    fn scale_by(&mut self, amount: i16) {
        self.scale = self.scale.saturating_add_signed(amount).clamp(80, 200);
        self.save_preference("scale", &self.scale.to_string())
    }
    fn sound_view(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let mut d = col().gap_2().child(self.title(t.sound_title, 28.)).child(self.hint(t.local));
        for (i, &sound) in SOUNDS.iter().enumerate() {
            let (name, ic) = match sound {
                Sound::Message => (t.message, "message-circle"),
                Sound::IncomingCall => (t.incoming, "phone-incoming"),
                Sound::Calling => (t.calling, "phone-outgoing"),
                Sound::JoinRoom => (t.join, "users"),
                Sound::LeaveRoom => (t.leave, "log-out"),
                Sound::Deafened => (t.deafen, "volume-x"),
                Sound::Undeafened => (t.listen, "headphones"),
                Sound::Disconnected => (t.disconnected, "wifi-off"),
                Sound::MicrophoneOn => (t.mic_on, "mic"),
                Sound::MicrophoneOff => (t.mic_off, "mic-off"),
                Sound::ShareStarted => (t.share, "monitor-play"),
                Sound::ShareEnded => (t.stop_share, "monitor-off"),
            };
            if sound == Sound::Message || sound == Sound::JoinRoom {
                d = d.child(self.section(if sound == Sound::Message {
                    t.notifications
                } else {
                    t.during_call
                }))
            }
            let on = !self.muted.contains(&sound);
            d = d.child(
                row()
                    .p_4()
                    .gap_3()
                    .rounded(px(14.))
                    .bg(rgb(p.panel))
                    .child(icon(ic, 22., p.sub))
                    .child(bold(name, 15., p.fg).flex_1())
                    .child(
                        self.tool("play", format!("{} · {name}", t.play), move |s, _, _| {
                            if s.ring.is_some() {
                                return;
                            }
                            if let Some((last, _)) = s.preview_sound.take() {
                                s.platform.stop_sound(last)
                            }
                            s.platform.play_sound(sound);
                            let ms = match sound {
                                Sound::IncomingCall => 4000,
                                Sound::Calling => 3200,
                                _ => 900,
                            };
                            s.preview_sound = Some((sound, s.platform.now_ms() + ms))
                        })
                        .bg(rgb(p.soft)),
                    )
                    .child(
                        self.hit(format!("toggle{i}"), name, move |s, _, _| {
                            if on {
                                s.muted.insert(sound);
                            } else {
                                s.muted.remove(&sound);
                            }
                            s.save_preference(&format!("sound.{sound:?}"), if on { "0" } else { "1" });
                            s.ringing()
                        })
                        .p_2()
                        .child(self.switch(on)),
                    ),
            )
        }
        d
    }
    fn update_processing(&mut self, setting: &str, enabled: bool) {
        self.save_preference(setting, if enabled { "1" } else { "0" });
        if self.call.is_some() || self.pending(|cmd| matches!(cmd, Command::JoinCall { .. })) {
            self.send(Command::SetMicrophoneProcessing(self.talk.processing));
        }
    }
    pub(super) fn device_choices(&self, camera: Option<bool>) -> Div {
        let t = self.t;
        let d = &self.devices;
        let mut body = col().gap_3().child(self.btn(
            "refresh-cw",
            t.refresh_devices,
            send(Command::RefreshMediaDevices),
        ));
        if camera != Some(true) {
            body = body
                .child(self.toggle(t.push_to_talk, self.talk.enabled, Self::toggle_talk))
                .when(self.talk.enabled, |d| d.child(self.hint(t.push_to_talk_hint).whitespace_normal()))
                .when(!self.talk.enabled, |d| {
                    d.child(self.toggle(t.join_muted, self.talk.muted, |s, _, _| {
                        s.talk.muted = !s.talk.muted;
                        s.save_preference("join_muted", if s.talk.muted { "1" } else { "0" });
                    }))
                })
                .child(self.section(t.mic_processing))
                .child(self.toggle(t.echo_cancellation, self.talk.processing.echo_cancellation, |s, _, _| {
                    s.talk.processing.echo_cancellation = !s.talk.processing.echo_cancellation;
                    s.update_processing("echo_cancellation", s.talk.processing.echo_cancellation);
                }))
                .child(self.toggle(t.noise_suppression, self.talk.processing.noise_suppression, |s, _, _| {
                    s.talk.processing.noise_suppression = !s.talk.processing.noise_suppression;
                    s.update_processing("noise_suppression", s.talk.processing.noise_suppression);
                }))
                .child(
                    self.hint(if self.platform.kind() == PlatformKind::Web {
                        t.mic_processing_web
                    } else {
                        t.mic_processing_hint
                    })
                    .whitespace_normal(),
                );
        }
        for (index, (label, devices, selected)) in [
            (t.mic, &d.microphones, &d.microphone),
            (t.speaker, &d.speakers, &d.speaker),
            (t.camera, &d.cameras, &d.camera),
        ]
        .into_iter()
        .enumerate()
        {
            if camera.is_some_and(|v| v != (index == 2)) {
                continue;
            }
            body = body.child(self.section(label));
            for device in std::iter::once(None).chain(devices.iter().map(Some)) {
                let id = device.map(|d| d.id.clone());
                let name = device.map_or(t.default_device, |d| d.name.as_ref()).to_owned();
                let active = &id == selected;
                let cmd = match index {
                    0 => Command::SelectMicrophone(id),
                    1 => Command::SelectSpeaker(id),
                    _ => Command::SelectCamera(id),
                };
                body = body.child(
                    self.choice(name, active, send(cmd))
                        .id(format!("device-{index}-{}", device.map_or("", |v| v.id.as_str()))),
                )
            }
        }
        body
    }
    fn manage_button(&self) -> Option<Button> {
        let AccountManagement::Provider { url: Some(url) } = &self.account()?.management else { return None };
        let url = url.clone();
        Some(self.btn("external-link", self.t.manage, move |s, _, _| s.platform.open_url(&url)).self_start())
    }

    pub(super) fn device(&self, id: &DeviceId) -> Option<&Device> {
        self.security.as_ref()?.devices.iter().find(|d| d.id == *id)
    }

    pub(super) fn can_revoke(&self, id: &DeviceId) -> bool {
        !self.platform.external_login_only()
            && self.account().is_some_and(|a| a.management == AccountManagement::InApp && a.device_id != *id)
            && self.device(id).is_some_and(|dev| !dev.current)
    }

    fn session_card(&self, dev: &Device, actions: bool) -> Div {
        let p = self.p;
        let t = self.t;
        let name = if dev.name.trim().is_empty() { t.unnamed_device } else { dev.name.trim() };
        let state = if dev.verified { t.verified } else { t.unverified };
        let status = if dev.verified { p.ok } else { p.accent };
        let small = self.small();
        let info = fill()
            .gap_1()
            .child(bold(name.to_owned(), 16., p.fg).truncate())
            .child(self.hint(dev.id.to_string()).truncate())
            .when_some(dev.last_seen_ms.filter(|_| !dev.current), |d, when| {
                let at = format!("{} · {}", self.day(when), self.time(when));
                d.child(self.hint(t.last_activity.replace("{}", &at)))
            });
        let mut header = row()
            .gap_2()
            .flex_wrap()
            .child(icon(if dev.verified { "shield-check" } else { "shield-alert" }, 17., status))
            .child(bold(state, 13., status))
            .when(dev.current, |d| d.child(pill(t.this_device, p.accent, p.tint)));
        let mut details = row().gap_2().child(info);
        if actions {
            let tools = row()
                .gap_1()
                .child(
                    self.tool("pencil", t.rename_device, show(Dialog::Rename(dev.id.clone())))
                        .id(format!("rename-{}", dev.id)),
                )
                .when(self.can_revoke(&dev.id), |d| {
                    d.child(
                        self.tinted_tool(
                            "log-out",
                            t.end_session,
                            p.bad,
                            show(Dialog::Revoke(dev.id.clone(), DeviceStep::Review)),
                        )
                        .id(format!("revoke-{}", dev.id)),
                    )
                });
            if small {
                header = header.child(tools.ml_auto());
            } else {
                details = details.child(tools);
            }
        }
        col().gap_2().p_4().rounded(px(14.)).bg(rgb(p.panel)).child(header).child(details)
    }

    pub(super) fn review_device(&self, id: &DeviceId) -> Div {
        self.device(id).map_or_else(|| self.hint(self.t.no_device), |dev| self.session_card(dev, false))
    }

    fn security_view(&self) -> Div {
        let t = self.t;
        let mut body = col().gap_4().child(self.primary(
            "shield-check",
            t.verify,
            send(Command::StartVerification { with: VerificationTarget::OwnDevices }),
        ));
        if let Some(sec) = &self.security {
            body =
                body.child(row().gap_2().child(self.section(t.device_sessions).flex_1()).child(self.tool(
                    "refresh-cw",
                    t.recheck_devices,
                    send(Command::RefreshSecurity),
                )));
            if self.account().is_some_and(|a| matches!(a.management, AccountManagement::Provider { .. })) {
                body = body.child(self.hint(t.provider_session_help)).children(self.manage_button());
            }
            body = body.children(sec.devices.iter().map(|dev| self.session_card(dev, true)));
            body = match sec.recovery {
                RecoveryState::Disabled => {
                    body.child(self.btn("key-round", t.enable, send(Command::EnableRecovery)))
                }
                RecoveryState::Enabled => body.child(self.hint(t.enabled)),
                RecoveryState::Unknown | RecoveryState::Incomplete => body,
            }
        }
        if !self.desk.ignored.is_empty() {
            body = body.child(self.section(t.ignored)).children(self.desk.ignored.iter().map(|person| {
                self.menu(
                    "user",
                    format!("{} · {}", person.name, t.unignore),
                    send(Command::SetIgnored { user: person.id.clone(), ignored: false }),
                )
                .id(format!("ignored-{}", person.id))
            }))
        }
        body.child(self.btn("key-round", t.recover, show(Dialog::Recover)))
    }
    pub(super) fn verify(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let Some(v) = &self.verification else { return self.hint(t.loading) };
        let d = col()
            .gap_4()
            .child(icon("shield-check", 32., p.accent))
            .child(bold(v.user.to_string(), 16., p.fg))
            .when_some(v.device_name.as_ref().filter(|n| !n.trim().is_empty()), |d, n| {
                d.child(self.hint(n.to_string()))
            })
            .when_some(self.account(), |d, a| d.child(self.hint(format!("{} · {}", t.you, a.device_id))));
        match &v.step {
            VerificationStep::Requested => {
                d.child(self.primary("check", t.accept, send(Command::AcceptVerification(v.id.clone()))))
            }
            VerificationStep::WaitingOther | VerificationStep::Confirming => {
                d.child(self.hint(t.waiting_other))
            }
            VerificationStep::Done => {
                d.child(self.title(t.verified, 18.)).child(self.btn("", t.close, Self::close))
            }
            VerificationStep::Cancelled(f) => d.child(self.hint(self.failure(f.kind))),
            VerificationStep::Compare(code) => {
                let values = match code {
                    VerificationCode::Numbers(n) => row().gap_2().children(n.iter().map(|n| {
                        center()
                            .flex_1()
                            .h(px(74.))
                            .bg(rgb(p.panel))
                            .rounded(px(12.))
                            .child(self.title(format!("{n:04}"), if self.small() { 18. } else { 28. }))
                    })),
                    VerificationCode::Emoji(items) => {
                        center().flex_wrap().gap_3().children(items.iter().map(|(icon, name)| {
                            col()
                                .items_center()
                                .gap_2()
                                .w(px(98.))
                                .child(label(icon.to_string(), 30., p.fg).line_height(px(40.)))
                                .child(
                                    label(self.lang.emoji_name(icon, name).to_owned(), 13., p.sub)
                                        .text_center(),
                                )
                        }))
                    }
                };
                d.child(self.hint(t.compare)).child(values).child(
                    row()
                        .justify_between()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            self.btn(
                                "",
                                t.different,
                                send(Command::ConfirmVerification { id: v.id.clone(), matches: false }),
                            )
                            .bg(rgb(p.risk))
                            .text_color(rgb(p.bad)),
                        )
                        .child(self.primary(
                            "check",
                            t.equal,
                            send(Command::ConfirmVerification { id: v.id.clone(), matches: true }),
                        )),
                )
            }
        }
    }
    fn web_installation(&self, status: WebApp) -> Div {
        let t = self.t;
        let p = self.p;
        let panel = col().gap_3().p_4().rounded(px(16.)).bg(rgb(p.panel));
        let mut panel = match status.install {
            Install::Prompt => panel.child(
                self.primary("download", t.install_salve, |s, _, _| s.platform.install_app()).self_start(),
            ),
            Install::BrowserMenu => {
                panel.child(self.title(t.install_salve, 17.)).child(self.hint(t.install_menu))
            }
            Install::Installed => panel.child(
                row().gap_2().child(icon("circle-check", 18., p.ok)).child(self.title(t.installed_web, 17.)),
            ),
        };
        if status.offline == OfflineCopy::Unavailable {
            return panel;
        }
        panel = panel.child(self.rule()).child(self.title(t.offline_app, 17.));
        let save = |s: &mut Self, _: &mut Window, _: &mut Cx| s.platform.set_offline_copy(true);
        let remove = |s: &mut Self, _: &mut Window, _: &mut Cx| s.platform.set_offline_copy(false);
        match status.offline {
            OfflineCopy::Off => panel
                .child(self.hint(t.offline_app_hint))
                .child(self.btn("download", t.store_client, save).self_start()),
            OfflineCopy::Preparing => panel.child(self.hint(t.preparing_client)),
            OfflineCopy::Ready | OfflineCopy::UpdateReady => {
                let update = status.offline == OfflineCopy::UpdateReady;
                panel
                    .child(self.hint(if update { t.new_web_version } else { t.offline_ready }))
                    .child(self.btn("trash-2", t.remove_client, remove).self_start())
            }
            OfflineCopy::Failed => panel.child(label(t.cache_failed, 14., p.bad)).child(
                row().flex_wrap().gap_2().child(self.btn("refresh-cw", t.retry, save)).child(self.btn(
                    "trash-2",
                    t.remove_client,
                    remove,
                )),
            ),
            OfflineCopy::Unavailable => panel,
        }
    }

    pub(super) fn update_view(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let mut d = col().gap_4();
        match &self.update {
            UpdateState::Disabled => return d,
            UpdateState::Checking => return d.child(self.hint(t.loading)),
            UpdateState::Downloading { version, percent } => {
                return d.child(self.hint(format!("{} {version} · {percent}%", t.downloading)));
            }
            UpdateState::Ready { version, notes } => {
                d = d
                    .child(self.logo())
                    .child(self.hint(format!("{} {version}", t.version)))
                    .when_some(notes.as_ref(), |d, n| {
                        d.child(
                            col()
                                .bg(rgb(p.panel))
                                .rounded(px(16.))
                                .p_5()
                                .gap_2()
                                .child(bold(t.notes, 15., p.fg))
                                .child(n.to_string()),
                        )
                    })
                    .child(self.hint(t.restart_hint));
                if self.call.is_some() {
                    return d.child(self.hint(t.leave_update));
                }
                return d.child(
                    row()
                        .flex_wrap()
                        .gap_3()
                        .justify_end()
                        .when(self.dialog.is_some(), |d| d.child(self.btn("", t.later, Self::close)))
                        .child(self.primary("download", t.restart, |s, _, _| {
                            if s.call.is_none()
                                && let Some(up) = &s.updater
                            {
                                up.restart_and_apply()
                            }
                        })),
                );
            }
            UpdateState::Failed(e) => d = d.child(self.hint(self.failure(e.kind))),
            UpdateState::UpToDate => d = d.child(self.hint(t.updated)),
        }
        d.child(self.btn("refresh-cw", t.check, |s, _, _| {
            if let Some(up) = &s.updater {
                up.check()
            }
        }))
    }
}
