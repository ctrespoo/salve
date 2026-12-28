use super::*;

pub(super) const DEFAULT_PROVIDER: &str = "matrix.org";

#[derive(Clone, Copy)]
pub(super) enum ProviderFlow {
    SignIn,
    Register,
    ReviewId,
}

pub(super) fn is_default(server: &str) -> bool {
    let server = server.trim_end_matches('/');
    server.eq_ignore_ascii_case(DEFAULT_PROVIDER) || server.eq_ignore_ascii_case("https://matrix.org")
}

fn matrix_id(user: &str) -> Option<&ruma_common::UserId> {
    if user.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return None;
    }
    <&ruma_common::UserId>::try_from(user).ok().filter(|id| !id.localpart().is_empty())
}

pub(super) fn domain(server: &str) -> &str {
    let address = server.split_once("://").map_or(server, |(_, address)| address);
    address.split('/').next().unwrap_or_default()
}

impl Salve {
    pub(super) fn discover(&mut self, w: &mut Window, cx: &mut Cx) {
        let registering = matches!(self.dialog, Some(Dialog::Provider(ProviderFlow::Register)));
        let input = self.text(Field::Server, cx);
        if input.is_empty() {
            self.error = Some(FailureKind::ProviderNotFound);
            return;
        }
        let id = matrix_id(&input);
        if input.contains('@') && id.is_none() {
            self.error = Some(FailureKind::InvalidProviderUrl);
            return;
        }
        let server: Arc<str> = id.map_or_else(|| input.clone(), |id| id.server_name().as_str().into());
        self.close(w, cx);
        if server != self.server || id.is_some() {
            self.set(Field::Password, "", w, cx);
            self.set(Field::Token, "", w, cx);
            self.set(Field::User, id.map_or("", |id| id.localpart()), w, cx);
        }
        self.server = server.clone();
        self.user_hint(w, cx);
        self.provider = None;
        if registering {
            self.show(Dialog::Register, w, cx);
        }
        self.send(Command::DiscoverProvider { server })
    }
    /// A pasted ID must never send a password to a different provider.
    /// Open the chooser and require an explicit choice and a new password.
    pub(super) fn login_user(&mut self, w: &mut Window, cx: &mut Cx) -> Option<Arc<str>> {
        let user = self.text(Field::User, cx);
        if !user.starts_with('@') {
            return Some(user);
        }
        let Some(id) = matrix_id(&user) else {
            self.error = Some(FailureKind::InvalidUserName);
            return None;
        };
        if id.server_name().as_str().eq_ignore_ascii_case(domain(&self.server)) {
            return Some(id.localpart().into());
        }
        self.set(Field::Password, "", w, cx);
        self.show(Dialog::Provider(ProviderFlow::ReviewId), w, cx);
        self.set(Field::Server, &user, w, cx);
        self.focus_field(Field::Server, w, cx);
        None
    }
    pub(super) fn login(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.provider.as_ref().is_some_and(|p| p.password) {
            return;
        }
        let Some(user) = self.login_user(w, cx) else { return };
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
    fn language_bounds(&self) -> Div {
        let target = Rc::clone(&self.desk.language_anchor);
        div()
            .absolute()
            .inset_0()
            .child(canvas(move |b, _, _| target.set(Some(b)), |_, _, _, _| {}).size_full())
    }
    /// Keep custom destinations visible before entering a password or starting OAuth.
    fn custom_server(&self) -> Div {
        row()
            .gap_2()
            .child(icon("server", 15., self.p.sub))
            .child(label(self.server.to_string(), 14., self.p.fg).flex_1().min_w_0())
    }
    fn advanced_login(&self, flow: ProviderFlow) -> Div {
        let p = self.p;
        center().child(
            self.hit("advanced-login", self.t.advanced, show(Dialog::Provider(flow)))
                .min_h(px(40.))
                .gap_2()
                .px_3()
                .child(icon("settings", 15., p.sub))
                .child(bold(self.t.advanced, 14., p.sub))
                .child(icon("chevron-right", 14., p.sub)),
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
        // Browser sign-in leaves room for a piece of the rooftop scene on phones.
        // Keep the form compact when a password or an on-screen keyboard needs the space.
        let mobile_art = !wide && self.platform.external_login_only() && self.height >= 600.;
        let footer_signup = short && !mobile_art;
        let artwork_width = if wide { (self.width * 0.46).min(self.height * 0.79) } else { 0. };
        let header_width = self.width - artwork_width - pad * 2.;
        let header = row()
            .justify_between()
            .flex_none()
            .px(px(pad))
            .h(px(if short { 64. } else { 96. }))
            .child(self.logo());
        let mut actions = row().gap_3().child(if self.small() || header_width < 534. {
            self.tool("info", t.quick_guide, Self::open_guide)
        } else {
            self.btn("info", t.quick_guide, Self::open_guide).bg(rgb(p.bg))
        });
        if !self.small()
            && let Some(url) = self.platform.windows_download_url()
        {
            actions = actions.child(
                self.btn("download", t.download, move |s, _, _| s.platform.open_url(&url))
                    .bg(rgb(p.bg))
                    .border_1()
                    .border_color(rgb(p.edge)),
            )
        }
        let header = header.child(actions);
        let theme_icon = if self.light() { "sun" } else { "moon" };
        let theme_name = if self.light() { t.light_theme } else { t.dark_theme };
        let switch_theme = |s: &mut Salve, _: &mut Window, cx: &mut Cx| {
            s.set_theme(if s.light() { "dark" } else { "light" }, cx);
        };
        let footer = row()
            .flex_none()
            .justify_between()
            .px(px((pad - 12.).max(0.)))
            .h(px(if short { 48. } else { 76. }))
            .child(
                self.btn("globe", self.lang.name(), show(Dialog::Language))
                    .relative()
                    .child(self.language_bounds())
                    .bg(rgb(p.bg))
                    .text_color(rgb(p.sub))
                    .child(icon("chevron-down", 14., p.sub)),
            )
            .child(if self.width < 380. {
                self.tool(theme_icon, theme_name, switch_theme).mr_2()
            } else {
                self.btn(theme_icon, theme_name, switch_theme).bg(rgb(p.bg)).text_color(rgb(p.sub))
            });
        let signup = || {
            center().flex_none().flex_wrap().gap_1().child(self.hint(t.new_here)).child(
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
            .when(mobile_art, |d| {
                d.child(
                    img("art/lajes.png")
                        .w_full()
                        .h(px((self.height * 0.29).min(240.)))
                        .mb_3()
                        .object_fit(ObjectFit::Cover)
                        .rounded(px(22.)),
                )
            })
            .child(
                col()
                    .gap_2()
                    .when(!short, |d| d.mb_3())
                    .child(self.title(t.welcome, if self.small() { 27. } else { 36. }))
                    .child(label(
                        if self
                            .provider
                            .as_ref()
                            .is_some_and(|provider| provider.browser && !provider.password)
                        {
                            t.oauth_intro
                        } else {
                            t.intro
                        },
                        if self.small() { 14. } else { 16. },
                        p.sub,
                    ))
                    .when(!is_default(&self.server), |d| d.child(self.custom_server())),
            );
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
                        let action =
                            send(Command::SignInWithBrowser { server: self.server.clone(), register: false });
                        let login = if provider.password {
                            self.btn("external-link", t.browser, action)
                        } else {
                            self.primary("external-link", t.sign_in, action)
                        };
                        form = form.child(login.h(px(if short { 44. } else { 50. })).text_size(px(16.)));
                    }
                    if !provider.password && !provider.browser {
                        form = form.child(self.hint(if self.platform.external_login_only() {
                            t.provider_oauth_required
                        } else {
                            t.provider_old
                        }))
                    }
                    if !footer_signup {
                        form = form.child(signup())
                    }
                } else if self.requests.discovering() {
                    form = form.child(self.hint(t.loading))
                } else {
                    // Dismissing an error or canceling the provider selector
                    // must leave the retry action available.
                    form = form.child(self.btn("refresh-cw", t.retry, |s, _, _| {
                        s.error = None;
                        s.send(Command::DiscoverProvider { server: s.server.clone() });
                    }))
                }
            }
        }
        if self.dialog.is_none()
            && let Some(e) = self.error
        {
            form = form.child(self.error_bar(e))
        }
        if matches!(self.session, SessionState::SignedOut { .. }) {
            form = form.child(self.advanced_login(ProviderFlow::SignIn));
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
                footer_signup
                    && self.provider.is_some()
                    && matches!(self.session, SessionState::SignedOut { .. }),
                |d| d.child(signup().mt_1()),
            )
            .child(footer);
        row().size_full().items_stretch().child(pane).when(wide, |d| {
            d.child(
                div()
                    .py(px(18.))
                    .pr(px(18.))
                    .w(px(artwork_width))
                    .child(img("art/lajes.png").size_full().object_fit(ObjectFit::Cover).rounded(px(24.))),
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
        let d = col().gap_5().child(self.hint(t.register_hint.replace("{}", &self.server)));
        let Some(provider) = &self.provider else {
            return d
                .when(self.requests.discovering(), |d| d.child(self.hint(t.loading)))
                .child(self.advanced_login(ProviderFlow::Register));
        };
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
            Registration::Browser => d.child(self.hint(t.oauth_registration)).child(self.primary(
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
        .child(self.advanced_login(ProviderFlow::Register))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_default_account_destination_can_be_hidden() {
        assert!(is_default(DEFAULT_PROVIDER));
        assert!(is_default("https://MATRIX.org/"));
        for server in [
            "http://matrix.org",
            "matrix.org.example",
            "matrix.org:8448",
            "https://matrix.org/other",
            "matrix.org@other.example",
            "example.org",
        ] {
            assert!(!is_default(server), "{server}");
        }
    }

    #[test]
    fn pasted_account_ids_keep_ports_and_do_not_accept_url_credentials() {
        let user = matrix_id("@bia:example.org:8448").unwrap();
        assert_eq!(user.localpart(), "bia");
        assert_eq!(user.server_name().as_str(), domain("https://example.org:8448/matrix/"));
        assert_eq!(domain("example.org"), "example.org");
        for invalid in [
            "@bia",
            "@bia:bad url",
            "@:example.org",
            "https://me@site.org",
            "@bia:example.org/chat",
            "@bia:host.org?x=1",
        ] {
            assert!(matrix_id(invalid).is_none(), "{invalid}");
        }
    }
}
