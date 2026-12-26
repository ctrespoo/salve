use super::*;
impl Salve {
    pub(super) fn discover(&mut self, w: &mut Window, cx: &mut Cx) {
        let server = self.text(Field::Server, cx);
        if server.is_empty() {
            self.error = Some(FailureKind::ProviderNotFound);
            return;
        }
        self.close(w, cx);
        if server != self.server {
            self.set(Field::Password, "", w, cx);
            self.set(Field::Token, "", w, cx);
        }
        self.server = server.clone();
        self.user_hint(w, cx);
        self.provider = None;
        self.send(Command::DiscoverProvider { server })
    }
    pub(super) fn login(&mut self, _: &mut Window, cx: &mut Cx) {
        if !self.provider.as_ref().is_some_and(|p| p.password) {
            return;
        }
        let user = self.text(Field::User, cx);
        let password = self.value(Field::Password, cx);
        if user.is_empty() || password.is_empty() {
            self.error = Some(FailureKind::WrongCredentials);
            return;
        }
        self.error = None;
        self.send(Command::SignInWithPassword {
            server: self.server.clone(),
            user,
            password: Secret::new(password.as_str()),
        })
    }
    fn selector_bounds(&self, provider: bool) -> Div {
        let target = self.desk.selector[usize::from(provider)].clone();
        div()
            .absolute()
            .inset_0()
            .child(canvas(move |b, _, _| target.set(Some(b)), |_, _, _, _| {}).size_full())
    }
    fn provider_button(&self) -> Div {
        let p = self.p;
        col().gap_2().child(bold(self.t.provider, 14., p.fg)).child(
            self.hit("server", self.t.choose_provider, show(Dialog::Provider))
                .relative()
                .child(self.selector_bounds(true))
                .h(px(if self.height < 812. { 44. } else { 50. }))
                .border_1()
                .border_color(rgb(p.edge))
                .gap_3()
                .px_4()
                .child(icon("server", 18., p.sub))
                .child(self.server.to_string())
                .child(space())
                .child(icon("chevron-down", 17., p.sub)),
        )
    }
    pub(super) fn entry(&self, _cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        if matches!(self.session, SessionState::Restoring) {
            return center().size_full().gap_4().bg(rgb(p.bg)).child(self.logo()).child(self.hint(t.loading));
        }
        let wide = self.width >= 940.;
        let pad = if self.small() { 16. } else { 48. };
        let short = self.height < 812.;
        let mut header = row()
            .justify_between()
            .flex_none()
            .px(px(pad))
            .h(px(if short { 64. } else { 96. }))
            .child(self.logo());
        if let Some(url) = self.platform.windows_download_url() {
            header = header.child(
                self.btn("download", t.download, move |s, _, _| s.platform.open_url(&url))
                    .bg(rgb(p.bg))
                    .border_1()
                    .border_color(rgb(p.edge))
                    .when(self.width < 410., |d| d.text_size(px(12.)).px_2()),
            )
        }
        let footer = row()
            .flex_none()
            .justify_between()
            .px(px((pad - 12.).max(0.)))
            .h(px(if short { 48. } else { 76. }))
            .child(
                self.btn("globe", self.lang.name(), show(Dialog::Language))
                    .relative()
                    .child(self.selector_bounds(false))
                    .bg(rgb(p.bg))
                    .text_color(rgb(p.sub))
                    .child(icon("chevron-down", 14., p.sub)),
            )
            .child(
                self.btn(
                    if self.light() { "sun" } else { "moon" },
                    if self.light() { t.light_theme } else { t.dark_theme },
                    |s, _, cx| s.set_theme(if s.light() { "dark" } else { "light" }, cx),
                )
                .bg(rgb(p.bg))
                .text_color(rgb(p.sub)),
            );
        let signup = || {
            center().flex_none().gap_1().child(self.hint(t.new_here)).child(
                self.btn("", t.register, show(Dialog::Register))
                    .px_1()
                    .min_h(px(34.))
                    .py_1()
                    .bg(rgb(p.bg))
                    .text_color(rgb(p.accent)),
            )
        };
        let mut form = col()
            .w_full()
            .max_w(px(410.))
            .gap(px(if short { if self.small() { 11. } else { 14. } } else { 20. }))
            .when(!short, |d| d.py_4())
            .flex_none()
            .child(
                col()
                    .gap_2()
                    .when(!short, |d| d.mb_3())
                    .child(self.title(t.welcome, if self.small() { 27. } else { 36. }))
                    .child(label(t.intro, if self.small() { 14. } else { 16. }, p.sub)),
            )
            .child(self.provider_button());
        if self.unreadable_session {
            form = form.child(
                row()
                    .gap_2()
                    .p_3()
                    .rounded(px(12.))
                    .bg(rgb(p.tint))
                    .child(icon("lock-keyhole", 18., p.accent))
                    .child(label(t.unreadable_session, 14., p.fg).flex_1().min_w_0())
                    .child(
                        self.tool("x", t.close, |s, _, _| s.unreadable_session = false).id("close-session"),
                    ),
            );
        }
        match &self.session {
            SessionState::SigningIn | SessionState::Restoring => {
                form = form
                    .child(self.hint(t.connecting))
                    .when(matches!(self.session, SessionState::SigningIn), |d| {
                        d.child(self.btn("", t.cancel, send(Command::CancelSignIn)))
                    })
            }
            _ => {
                if let Some(provider) = &self.provider {
                    if provider.password {
                        form = form
                            .child(self.field(Field::User, "user", t.username))
                            .child(
                                col()
                                    .relative()
                                    .child(self.field(Field::Password, "lock-keyhole", t.password))
                                    .child(
                                        self.btn("", t.forgot, show(Dialog::PasswordHelp))
                                            .absolute()
                                            .right_0()
                                            .top_0()
                                            .bg(rgb(p.bg))
                                            .text_color(rgb(p.accent))
                                            .min_h(px(22.))
                                            .py_0()
                                            .px_0(),
                                    ),
                            )
                            .child(
                                self.primary("", t.sign_in, Self::login)
                                    .when(!short, |d| d.mt_2())
                                    .h(px(if short { 44. } else { 50. }))
                                    .text_size(px(16.)),
                            )
                    }
                    if provider.browser {
                        if provider.password {
                            form = form.child(self.divider(t.or, p.sub))
                        }
                        form = form.child(
                            self.btn(
                                "external-link",
                                t.browser,
                                send(Command::SignInWithBrowser {
                                    server: self.server.clone(),
                                    register: false,
                                }),
                            )
                            .h(px(if short { 44. } else { 50. }))
                            .text_size(px(16.)),
                        )
                    }
                    if !provider.password && !provider.browser {
                        form = form.child(self.hint(t.provider_old))
                    }
                    if !short {
                        form = form.child(signup())
                    }
                } else if self.error.is_some() {
                    form = form.child(self.btn(
                        "refresh-cw",
                        t.retry,
                        send(Command::DiscoverProvider { server: self.server.clone() }),
                    ))
                } else {
                    form = form.child(self.hint(t.loading))
                }
            }
        }
        if self.dialog.is_none()
            && let Some(e) = self.error
        {
            form = form.child(self.error_bar(e))
        }
        let pane = fill()
            .child(header)
            .child(
                fill()
                    .id("entry-scroll")
                    .overflow_y_scroll()
                    .px_5()
                    .child(col().flex_none().items_center().min_h_full().justify_center().child(form)),
            )
            .when(
                short && self.provider.is_some() && matches!(self.session, SessionState::SignedOut { .. }),
                |d| d.child(signup().mt_1()),
            )
            .child(footer);
        row().size_full().items_stretch().child(pane).when(wide, |d| {
            d.child(
                div()
                    .py(px(18.))
                    .pr(px(18.))
                    .w(px((self.width * 0.46).min(self.height * 0.79)))
                    .child(img("arte/lajes.png").size_full().object_fit(ObjectFit::Cover).rounded(px(24.))),
            )
        })
    }
    pub(super) fn register(&mut self, w: &mut Window, cx: &mut Cx) {
        if matches!(self.session, SessionState::SigningIn) {
            return;
        }
        let Some(Registration::Form { needs_token }) = self.provider.as_ref().map(|v| &v.registration) else {
            return;
        };
        let user = self.text(Field::User, cx);
        let password = self.value(Field::Password, cx);
        let token = needs_token.then(|| self.text(Field::Token, cx));
        if user.is_empty() {
            self.error = Some(FailureKind::InvalidUserName);
            return;
        }
        if password.is_empty() {
            self.error = Some(FailureKind::WeakPassword);
            return;
        }
        if token.as_ref().is_some_and(|v| v.is_empty()) {
            self.fields[&Field::Token].update(cx, |i, cx| i.focus(w, cx));
            self.error = Some(FailureKind::RegistrationTokenInvalid);
            return;
        }
        self.error = None;
        self.send(Command::Register {
            server: self.server.clone(),
            user,
            password: Secret::new(password.as_str()),
            token,
        });
    }
    pub(super) fn register_form(&self) -> Div {
        let t = self.t;
        if matches!(self.session, SessionState::SigningIn) {
            return col().gap_4().child(self.hint(t.loading)).child(self.btn("", t.cancel, Self::dismiss));
        }
        let server = self.server.clone();
        let d = col().gap_5().child(self.hint(t.register_hint)).child(self.provider_button());
        let Some(provider) = &self.provider else { return d.child(self.hint(t.loading)) };
        match &provider.registration {
            Registration::Unavailable => d.child(self.hint(t.closed)),
            Registration::ExternalPage { url } => {
                let url = url.clone();
                d.child(self.hint(t.external)).child(self.primary(
                    "external-link",
                    t.open_registration,
                    move |s, w, cx| {
                        s.platform.open_url(&url);
                        s.close(w, cx)
                    },
                ))
            }
            Registration::Browser => d.child(self.hint(t.external)).child(self.primary(
                "external-link",
                t.open_registration,
                submit(Command::SignInWithBrowser { server, register: true }),
            )),
            Registration::Form { needs_token } => {
                let token = *needs_token;
                d.child(self.field(Field::User, "user", t.username))
                    .child(self.field(Field::Password, "lock-keyhole", t.password))
                    .when(token, |d| d.child(self.field(Field::Token, "key-round", t.token)))
                    .child(self.primary("user-plus", t.register, Self::register))
            }
        }
    }
}
