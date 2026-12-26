use super::*;
pub(super) fn sounds() -> [Sound; 12] {
    use Sound::*;
    [
        Message,
        IncomingCall,
        Calling,
        JoinRoom,
        LeaveRoom,
        MicrophoneOn,
        MicrophoneOff,
        ShareStarted,
        ShareEnded,
        Deafened,
        Undeafened,
        Disconnected,
    ]
}
impl Salve {
    pub(super) fn light(&self) -> bool {
        self.theme == "light" || self.theme == "system" && self.platform.system_prefers_dark() == Some(false)
    }
    pub(super) fn apply_theme(&mut self, cx: &mut Cx) {
        self.p = Palette::new(self.light());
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
        self.platform.write_setting("theme", key);
        self.theme = key.to_owned();
        self.apply_theme(cx)
    }
    pub(super) fn user_hint(&self, w: &mut Window, cx: &mut Cx) {
        let domain = self
            .server
            .split_once("://")
            .map_or(self.server.as_ref(), |(_, s)| s)
            .split('/')
            .next()
            .unwrap_or_default();
        self.fields[&Field::User]
            .update(cx, |i, cx| i.set_placeholder(self.t.user_hint.replace("{}", domain), w, cx));
    }
    pub(super) fn localize(&self, w: &mut Window, cx: &mut Cx) {
        gpui_kit::component::set_locale(if self.lang == Language::English { "en" } else { "pt-BR" });
        self.user_hint(w, cx);
        for (key, text) in [
            (Field::Search, self.t.find_chat),
            (Field::Query, self.t.find_people),
            (Field::MemberQuery, self.t.search),
        ] {
            self.fields[&key].update(cx, |i, cx| i.set_placeholder(text, w, cx));
        }
    }
    pub(super) fn switch_lang(&mut self, w: &mut Window, cx: &mut Cx) {
        self.lang = if self.lang == Language::Portuguese { Language::English } else { Language::Portuguese };
        self.t = self.lang.texts();
        self.platform.write_setting("language", if self.lang == Language::English { "en" } else { "pt-BR" });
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
                .child(self.hint(t.alerts_help))
                .child(self.toggle(t.notifications, self.notify, |s, _, _| {
                    s.notify = !s.notify;
                    s.platform.write_setting("notify", if s.notify { "1" } else { "0" })
                }))
                .child(self.hint(t.alert_rooms)),
            Tab::Security => self.security_view(),
            Tab::Devices => self.device_view(),
            Tab::Profile => {
                let Some(a) = self.account() else { return div() };
                let value = self.value(Field::DisplayName, cx);
                let dirty = value.trim() != a.display_name.trim();
                let uid = a.user_id.to_string();
                col()
                    .gap_4()
                    .child(self.title(t.identity, 26.))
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
                    )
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
                    .when_some(a.manage_url.clone(), |d, url| {
                        d.child(
                            self.btn("external-link", t.manage, move |s, _, _| s.platform.open_url(&url))
                                .self_start(),
                        )
                    })
            }
            Tab::Shortcuts => col().gap_3().children(
                [
                    ("Ctrl ,", t.settings),
                    ("Ctrl Shift M", t.mic),
                    ("Ctrl Shift D", t.deafen),
                    ("Ctrl K", t.switcher),
                    ("Ctrl F", t.search),
                    ("Ctrl E", t.emoji),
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
                        .child(action)
                        .child(space())
                        .child(pill(key, p.fg, p.soft))
                }),
            ),
            Tab::About => col()
                .gap_4()
                .child(self.logo())
                .child(self.hint(format!("{} {}", t.version, self.platform.version())))
                .child(self.update_view())
                .child(self.section(t.licenses))
                .children(
                    [
                        ("Emojibase", include_str!("../EMOJIBASE-LICENSE")),
                        ("Lucide", include_str!("../../../design/icones/LICENSE")),
                        ("Manrope", include_str!("../../../design/fontes/OFL.txt")),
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
            .child(
                fill()
                    .id(format!("settings-page-{ic}"))
                    .overflow_y_scroll()
                    .items_center()
                    .px_5()
                    .child(col().flex_none().py_10().w_full().max_w(px(760.)).child(body)),
            )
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
                        info(t.language_app, t.language_hint)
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
                    s.platform.write_setting("reduced", if s.reduced { "1" } else { "0" })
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
        self.platform.write_setting("scale", &self.scale.to_string())
    }
    fn sound_view(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let mut d = col().gap_2().child(self.title(t.sound_title, 28.)).child(self.hint(t.local));
        for (i, (name, ic, group)) in [
            (t.message, "message-circle", &[Sound::Message][..]),
            (t.incoming, "phone-incoming", &[Sound::IncomingCall]),
            (t.calling, "phone-outgoing", &[Sound::Calling]),
            (t.join, "users", &[Sound::JoinRoom]),
            (t.leave, "log-out", &[Sound::LeaveRoom]),
            (t.deafen, "volume-x", &[Sound::Deafened]),
            (t.listen, "headphones", &[Sound::Undeafened]),
            (t.disconnected, "wifi-off", &[Sound::Disconnected]),
            (t.mic_on, "mic", &[Sound::MicrophoneOn]),
            (t.mic_off, "mic-off", &[Sound::MicrophoneOff]),
            (t.share, "monitor-play", &[Sound::ShareStarted]),
            (t.stop_share, "monitor-off", &[Sound::ShareEnded]),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 0 || i == 3 {
                d = d.child(self.section(if i == 0 { t.notifications } else { t.during_call }))
            }
            let sound = group[0];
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
                            for key in group {
                                if on {
                                    s.muted.insert(*key);
                                } else {
                                    s.muted.remove(key);
                                }
                                s.platform
                                    .write_setting(&format!("sound.{key:?}"), if on { "0" } else { "1" })
                            }
                            s.ringing()
                        })
                        .p_2()
                        .child(self.switch(on)),
                    ),
            )
        }
        d
    }
    fn device_view(&self) -> Div {
        self.device_choices(None)
    }
    pub(super) fn device_menu(&self, camera: bool) -> Div {
        self.device_choices(Some(camera))
    }
    fn device_choices(&self, camera: Option<bool>) -> Div {
        let t = self.t;
        let d = &self.devices;
        let mut body = col().gap_3().child(self.btn(
            "refresh-cw",
            t.refresh_devices,
            send(Command::RefreshMediaDevices),
        ));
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
    fn security_view(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let mut body = col().gap_4().child(self.primary(
            "shield-check",
            t.verify,
            send(Command::StartVerification { with: VerificationTarget::OwnDevices }),
        ));
        if let Some(sec) = &self.security {
            body = body.child(self.hint(if sec.this_device_verified { t.verified } else { t.unverified }));
            for dev in sec.devices.iter() {
                body = body.child(
                    row()
                        .gap_3()
                        .p_4()
                        .rounded(px(12.))
                        .bg(rgb(p.panel))
                        .child(icon(
                            if dev.verified { "shield-check" } else { "shield-alert" },
                            22.,
                            if dev.verified { p.ok } else { p.accent },
                        ))
                        .child(
                            fill()
                                .when(dev.current, |d| d.child(bold(t.this_device, 13., p.accent)))
                                .child(
                                    bold(
                                        if dev.name.trim().is_empty() {
                                            t.unnamed_device
                                        } else {
                                            dev.name.trim()
                                        }
                                        .to_owned(),
                                        16.,
                                        p.fg,
                                    )
                                    .truncate(),
                                )
                                .child(self.hint(dev.id.to_string()).truncate()),
                        )
                        .child(self.tool("pencil", dev.id.to_string(), show(Dialog::Rename(dev.id.clone())))),
                )
            }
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
                                && matches!(up.state(), UpdateState::Ready { .. })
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
