use super::*;
impl Salve {
    pub(super) fn show(&mut self, dialog: Dialog, w: &mut Window, cx: &mut Cx) {
        if matches!(self.dialog, Some(Dialog::Key(_)))
            || (self.saving() && matches!(dialog, Dialog::Incoming | Dialog::Verify | Dialog::Update))
        {
            return;
        }
        self.desk.tip = None;
        self.desk.text_menu = None;
        let point = w.mouse_position();
        self.desk.anchor = (
            point.x.into(),
            f32::from(point.y) - if self.platform.kind() == PlatformKind::Windows { 34. } else { 0. },
        );
        if matches!(dialog, Dialog::Search) {
            if self.dialog.is_some() {
                self.close(w, cx)
            }
            self.toggle_pane(Pane::Search, w, cx);
            return;
        }
        if let Some(image) = self.form.preview.take() {
            image.remove_asset(cx);
        }
        if self.dialog.is_none() {
            self.previous = w.focused(cx)
        }
        if matches!(self.dialog, Some(Dialog::Recover)) {
            self.set(Field::Key, "", w, cx);
        }
        self.requests.clear_dialog();
        self.layer.focus(w, cx);
        self.error = None;
        self.form = Form { defaults: true, ..Default::default() };
        match &dialog {
            Dialog::Register => {
                self.set(Field::Password, "", w, cx);
                self.set(Field::Token, "", w, cx);
            }
            Dialog::Provider => self.set(Field::Server, &self.server, w, cx),
            Dialog::Settings(id) => {
                let name = self.name(id);
                let topic = self
                    .room(id)
                    .and_then(|r| r.topic.as_deref())
                    .or_else(|| self.space(id).and_then(|s| s.topic.as_deref()))
                    .unwrap_or_default();
                self.set(Field::Name, name, w, cx);
                self.set(Field::Topic, topic, w, cx);
                self.form.original = Some((name.trim().into(), topic.trim().into()))
            }
            Dialog::Group | Dialog::NewChat | Dialog::Invite(_) => {
                self.set(Field::Name, "", w, cx);
                self.set(Field::Query, "", w, cx);
            }
            Dialog::Community | Dialog::Channel(_) | Dialog::Category(_) | Dialog::Rename(_) => {
                self.set(Field::Name, "", w, cx);
                self.set(Field::Topic, "", w, cx);
            }
            Dialog::Confirm { .. } => self.set(Field::Reason, "", w, cx),
            Dialog::Image(_) | Dialog::AttachmentPreview => self.desk.zoom = 1.,
            Dialog::Person(person) => {
                self.desk.profile = None;
                self.request(Command::LoadProfile(person.id.clone()), Pending::Profile(person.id.clone()))
            }
            Dialog::Report(..) => self.set(Field::Reason, "", w, cx),
            Dialog::Devices(_) => self.send(Command::RefreshMediaDevices),
            Dialog::Jump | Dialog::Forward(_) | Dialog::React(_) | Dialog::Emoji => {
                self.desk.destination = 0;
                self.desk.tone_open = false;
                self.desk.emoji_hover = None;
                self.set(Field::PaletteQuery, "", w, cx);
                self.fields[&Field::PaletteQuery].update(cx, |i, cx| i.set_placeholder(self.t.search, w, cx))
            }
            Dialog::Picker => {
                self.picker = SharePicker::Loading;
                self.send(Command::RefreshShareSources)
            }
            _ => {}
        }
        self.dialog = Some(dialog);
        self.focus_dialog(w, cx)
    }

    pub(super) fn focus_dialog(&self, w: &mut Window, cx: &mut App) {
        let Some(dialog) = &self.dialog else { return };
        let initial = match dialog {
            Dialog::Jump | Dialog::Forward(_) | Dialog::React(_) | Dialog::Emoji => Some(Field::PaletteQuery),
            Dialog::NewChat | Dialog::Invite(_) => Some(Field::Query),
            Dialog::Group
            | Dialog::Community
            | Dialog::Channel(_)
            | Dialog::Category(_)
            | Dialog::Rename(_) => Some(Field::Name),
            Dialog::Provider => Some(Field::Server),
            Dialog::Report(..)
            | Dialog::Confirm {
                action: Command::Ban { .. } | Command::Kick { .. } | Command::DeleteMessage { .. },
                ..
            } => Some(Field::Reason),
            Dialog::Recover => Some(Field::Key),
            Dialog::Register
                if self
                    .provider
                    .as_ref()
                    .is_some_and(|p| matches!(p.registration, Registration::Form { .. })) =>
            {
                Some(Field::User)
            }
            Dialog::Settings(id)
                if self.form.settings == manage::Section::Identity
                    && self.permissions(id).change_settings =>
            {
                Some(Field::Name)
            }
            _ => None,
        };
        if let Some(field) = initial {
            self.focus_field(field, w, cx)
        }
    }
    pub(super) fn close(&mut self, w: &mut Window, cx: &mut Cx) {
        self.error = None;
        if matches!(self.dialog, Some(Dialog::Recover)) {
            self.set(Field::Key, "", w, cx)
        }
        if matches!(self.dialog, Some(Dialog::Register)) {
            self.set(Field::Password, "", w, cx);
            self.set(Field::Token, "", w, cx)
        }
        self.requests.clear_dialog();
        if let Some(image) = self.form.preview.take() {
            image.remove_asset(cx);
        }
        let was_key = matches!(self.dialog.take(), Some(Dialog::Key(_)));
        self.form = Form::default();
        if was_key && self.account().is_some() {
            if self.incoming.is_some() {
                self.show(Dialog::Incoming, w, cx);
                return;
            }
            if self.verification.is_some() {
                self.show(Dialog::Verify, w, cx);
                return;
            }
        }
        self.previous.take().as_ref().unwrap_or(&self.focus).focus(w, cx)
    }
    pub(super) fn dismiss(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.saving() {
            return;
        }
        match self.dialog {
            Some(Dialog::Emoji | Dialog::React(_)) if self.desk.tone_open => {
                self.desk.tone_open = false;
                self.focus_palette(w, cx);
                return;
            }
            Some(Dialog::Settings(ref id)) if self.dirty(id, cx) => {
                self.form.discard = !self.form.discard;
                return;
            }
            Some(Dialog::Key(_)) => return,
            Some(Dialog::Register) if matches!(self.session, SessionState::SigningIn) => {
                self.send(Command::CancelSignIn)
            }
            Some(Dialog::Waiting) => self.send(Command::CancelSignIn),
            Some(Dialog::Verify) => {
                if let Some(v) = &self.verification
                    && !matches!(v.step, VerificationStep::Done | VerificationStep::Cancelled(_))
                {
                    self.send(Command::CancelVerification(v.id.clone()))
                }
            }
            Some(Dialog::Incoming) => self.decline(),
            _ => {}
        }
        self.close(w, cx);
    }
    pub(super) fn modal(&self, dialog: &Dialog, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let (name, body) = match dialog {
            Dialog::RoleFilter => (
                t.roles,
                col()
                    .child(self.menu("users", t.all, |s, w, cx| {
                        s.role_filter = None;
                        s.desk.banned = false;
                        s.close(w, cx)
                    }))
                    .children([Role::Admin, Role::Moderator, Role::Member].into_iter().map(|role| {
                        self.menu("user", self.role(role), move |s, w, cx| {
                            s.desk.banned = false;
                            s.role_filter = Some(role);
                            s.close(w, cx)
                        })
                    }))
                    .child(self.menu("ban", t.banned, |s, w, cx| {
                        s.desk.banned = true;
                        s.role_filter = None;
                        s.close(w, cx)
                    })),
            ),
            Dialog::Language => (t.language, self.languages()),
            Dialog::Person(person) => (t.person_profile, self.profile_card(person)),
            Dialog::Info(m, read) => (if *read { t.readers } else { t.reactions }, self.info_rows(m, *read)),
            Dialog::Forward(id) => (t.forward, self.switcher(Some(id), cx)),
            Dialog::Jump => (t.switcher, self.switcher(None, cx)),
            Dialog::Report(id, event) => (t.report, self.report_form(id, event)),
            Dialog::Devices(camera) => (t.devices, self.device_menu(*camera)),
            Dialog::CategoryMenu(id, cat, title) => (title.as_str(), self.category_menu(id, cat, title)),
            Dialog::Protection(id) => (self.name(id), self.protection(id)),
            Dialog::PasswordHelp => (
                t.forgot,
                col()
                    .gap_4()
                    .child(self.hint(self.server.to_string()))
                    .child(self.hint(t.password_help))
                    .when(self.provider.as_ref().is_some_and(|p| p.browser), |d| {
                        d.child(self.btn(
                            "external-link",
                            t.log_instead,
                            submit(Command::SignInWithBrowser {
                                server: self.server.clone(),
                                register: false,
                            }),
                        ))
                    }),
            ),
            Dialog::Provider => (
                t.choose_provider,
                col()
                    .gap_5()
                    .child(self.hint(t.server_hint))
                    .child(
                        self.btn("server", "matrix.org", |s, w, cx| {
                            s.set(Field::Server, "matrix.org", w, cx);
                            s.discover(w, cx)
                        })
                        .h(px(48.))
                        .justify_start(),
                    )
                    .child(self.divider(t.or, p.sub))
                    .child(self.field(Field::Server, "globe", t.domain))
                    .child(self.hint(t.domain_hint))
                    .child(self.footer(t.next, Self::discover)),
            ),
            Dialog::Register => (t.register, self.register_form()),
            Dialog::Waiting => (
                t.waiting,
                col()
                    .gap_5()
                    .child(icon("external-link", 28., p.accent))
                    .child(self.server.to_string())
                    .child(
                        self.hint(if self.browser_opened { t.authorize } else { t.browser_hint })
                            .p_4()
                            .rounded(px(12.))
                            .bg(rgb(p.panel)),
                    )
                    .child(row().justify_end().gap_3().child(self.btn("", t.cancel, Self::dismiss)).child(
                        self.primary(
                            "external-link",
                            if self.browser_opened { t.reopen } else { t.open_browser },
                            |s, _, _| {
                                if let SessionState::WaitingBrowser { url } = &s.session {
                                    s.platform.open_url(url);
                                    s.browser_opened = true
                                }
                            },
                        ),
                    )),
            ),
            Dialog::NewChat => (t.new_chat, self.people_form(None, true)),
            Dialog::Group => (t.group, self.people_form(None, false)),
            Dialog::Invite(id) => (t.invite_people, self.people_form(Some(id), false)),
            Dialog::Community => (t.community, self.community_form()),
            Dialog::Channel(id) => (t.new_channel, self.room_form(id, false)),
            Dialog::Category(id) => (t.new_category, self.room_form(id, true)),
            Dialog::Room(id) => (
                if self.space(id).is_some_and(|c| matches!(c.membership, Membership::Invited { .. })) {
                    t.space_invite
                } else {
                    self.name(id)
                },
                self.room_menu(id),
            ),
            Dialog::Settings(id) => return self.manage(id, cx),
            Dialog::Moderate(id, user) => {
                let title = t.moderate.replace(
                    "{}",
                    &self.room(id).map(|r| self.chat_title(r)).unwrap_or_else(|| self.name(id).to_string()),
                );
                return self.sheet(title, self.moderate(id, user), 536.);
            }
            Dialog::Confirm { title, detail, action } => {
                let cmd = action.clone();
                (
                    title.as_str(),
                    col()
                        .gap_4()
                        .child(self.hint(detail.clone()))
                        .when(
                            matches!(
                                cmd,
                                Command::Ban { .. } | Command::Kick { .. } | Command::DeleteMessage { .. }
                            ),
                            |d| d.child(self.field(Field::Reason, "pencil", t.reason)),
                        )
                        .child(self.form_notice())
                        .child(row().justify_end().gap_3().child(self.cancel_form()).child({
                            let secure = matches!(cmd, Command::EnableEncryption(_));
                            let submit = move |s: &mut Salve, w: &mut Window, cx: &mut Cx| {
                                let mut cmd = cmd.clone();
                                if let Command::Ban { reason, .. }
                                | Command::Kick { reason, .. }
                                | Command::DeleteMessage { reason, .. } = &mut cmd
                                {
                                    let v = s.text(Field::Reason, cx);
                                    *reason = (!v.is_empty()).then_some(v);
                                }
                                if matches!(cmd, Command::DeleteMessage { .. }) {
                                    s.close(w, cx);
                                    s.send(cmd)
                                } else {
                                    s.submit_form(cmd, w, cx)
                                }
                            };
                            if let Some(status) = self.footer_progress() {
                                self.primary("clock", status, submit).opacity(0.72)
                            } else if secure {
                                self.primary("lock-keyhole", t.confirm, submit)
                            } else {
                                self.danger("check", t.confirm, submit)
                            }
                        })),
                )
            }
            Dialog::Search => unreachable!(),
            Dialog::Emoji => (t.emoji, self.emoji_picker(None, cx)),
            Dialog::React(id) => (t.react, self.emoji_picker(Some(id), cx)),
            Dialog::Message(m) => (t.message, self.actions(m)),
            Dialog::AttachmentPreview => return self.viewer(None),
            Dialog::Image(v) => return self.viewer(Some(v)),
            Dialog::Link(link) => {
                let link = link.clone();
                (
                    t.invite_link,
                    col().gap_4().child(self.hint(link.to_string())).child(self.primary(
                        "copy",
                        t.copy,
                        move |s, w, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(link.to_string()));
                            s.close(w, cx)
                        },
                    )),
                )
            }
            Dialog::Verify => (t.verify_this, self.verify()),
            Dialog::Recover => (
                t.recover,
                col()
                    .gap_5()
                    .child(icon("key-round", 32., p.accent))
                    .child(self.hint(t.recovery_hint))
                    .child(self.field(Field::Key, "key-round", t.recovery_key))
                    .child(self.btn(
                        "shield-check",
                        t.verify,
                        submit(Command::StartVerification { with: VerificationTarget::OwnDevices }),
                    ))
                    .child(self.footer(t.restore, |s, _, cx| {
                        s.send(Command::Recover { key: Secret::new(s.value(Field::Key, cx).as_str()) })
                    })),
            ),
            Dialog::Key(secret) => {
                let value = secret.clone();
                (
                    t.recovery_key,
                    col()
                        .gap_4()
                        .child(self.hint(t.keep_safe))
                        .child(bold(secret.expose().to_owned(), 17., p.accent))
                        .child(self.btn("copy", t.copy, move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(value.expose().to_string()))
                        }))
                        .child(self.primary("check", t.saved_key, Self::close)),
                )
            }
            Dialog::Rename(device) => {
                let id = device.clone();
                (
                    t.name,
                    col().gap_4().child(self.field(Field::Name, "laptop", device.as_str())).child(
                        self.footer(t.save, move |s, w, cx| {
                            s.submit_form(
                                Command::RenameDevice { device: id.clone(), name: s.text(Field::Name, cx) },
                                w,
                                cx,
                            )
                        }),
                    ),
                )
            }
            Dialog::Update => (t.update, self.update_view()),
            Dialog::Incoming => (t.incoming, self.incoming_view()),
            Dialog::Picker => return self.sheet(t.what, self.picker_view(), 690.),
            Dialog::CallOptions => (t.devices, self.call_options()),
            Dialog::Restricted => (t.access, self.hint(t.restricted)),
            Dialog::Volume(user, device) => (
                self.call
                    .as_ref()
                    .and_then(|c| c.participants.iter().find(|v| v.person.id == *user && v.device == *device))
                    .map_or(t.volume, |v| v.person.name.as_ref()),
                self.volumes(user, device),
            ),
            Dialog::Stage => (t.live, self.stage_options()),
            Dialog::Account => (
                t.profile,
                col()
                    .child(self.menu("user", t.profile, |s, w, cx| {
                        s.close(w, cx);
                        s.page(Page::Settings(Tab::Profile), w, cx)
                    }))
                    .child(self.menu("settings", t.settings, |s, w, cx| {
                        s.close(w, cx);
                        s.page(Page::Settings(Tab::Appearance), w, cx)
                    }))
                    .child(self.rule())
                    .child(
                        self.menu(
                            "log-out",
                            t.logout,
                            show(Dialog::Confirm {
                                title: t.logout.into(),
                                detail: self.account().map(|a| a.user_id.to_string()).unwrap_or_default(),
                                action: Command::SignOut,
                            }),
                        )
                        .text_color(rgb(self.p.bad)),
                    ),
            ),
        };
        self.sheet(name.to_owned(), body, 526.)
    }
    fn viewer(&self, v: Option<&Media>) -> Div {
        let t = self.t;
        let name = v
            .map(|v| v.file_name.as_ref())
            .or_else(|| self.attachment.as_ref().map(|v| v.file_name.as_ref()))
            .unwrap_or(t.preview);
        let source = match v {
            Some(media) => self.picture(&media.id),
            None => self.attachment_preview.clone(),
        };
        let zoom = self.desk.zoom;
        let wide = self.width > 700.;
        let width = (self.width - if wide { 96. } else { 24. }).max(1.);
        let height =
            (self.height - if self.platform.kind() == PlatformKind::Windows { 184. } else { 150. }).max(1.);
        let (iw, ih) = v
            .and_then(|v| Some((v.width? as f32, v.height? as f32)))
            .filter(|(x, y)| *x > 0. && *y > 0.)
            .map_or((width, height), |(x, y)| {
                let scale = (width / x).min(height / y);
                (x * scale, y * scale)
            });
        let weak = self.weak.clone();
        let close = move |_: &gpui_kit::ClickEvent, w: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |s, cx| {
                s.close(w, cx);
                cx.notify()
            });
        };
        col()
            .absolute()
            .inset_0()
            .size_full()
            .occlude()
            .bg(rgb(0x090a10))
            .child(
                row()
                    .id("viewer-heading")
                    .on_click(close.clone())
                    .h(px(64.))
                    .flex_none()
                    .gap_2()
                    .px_4()
                    .child(icon("image", 20., WHITE))
                    .child(bold(name.to_string(), 15., WHITE).flex_1().truncate())
                    .when_some(v, |d, media| {
                        let media = media.clone();
                        d.child(
                            self.tinted_tool("download", t.save_file, WHITE, move |s, _, _| {
                                s.request(Command::LoadMedia(media.id.clone()), Pending::Save(media.clone()))
                            })
                            .bg(rgb(0x292a33)),
                        )
                    })
                    .child(self.tinted_tool("x", t.close, WHITE, Self::close).bg(rgb(0x292a33))),
            )
            .child(
                center()
                    .flex_1()
                    .min_h_0()
                    .id("viewer-backdrop")
                    .track_focus(&self.layer)
                    .tab_group()
                    .on_click(close.clone())
                    .when_some(source, |d, image| {
                        d.child(
                            div()
                                .id(format!("viewer-{zoom}"))
                                .overflow_scroll()
                                .w(px((iw * zoom).min(width)))
                                .h(px((ih * zoom).min(height)))
                                .on_click({
                                    let weak = self.weak.clone();
                                    move |e, _, cx| {
                                        cx.stop_propagation();
                                        if e.click_count() == 2 {
                                            let _ = weak.update(cx, |s, cx| {
                                                s.desk.zoom = if s.desk.zoom == 1. { 2. } else { 1. };
                                                cx.notify()
                                            });
                                        }
                                    }
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(iw * zoom))
                                        .h(px(ih * zoom))
                                        .child(self.upload_image(&image)),
                                ),
                        )
                    })
                    .when_some(v, |d, v| {
                        if self.media.failed.contains(&v.id) {
                            d.child(self.retry_picture(&v.id))
                        } else if !self.media.pictures.contains_key(&v.id) {
                            d.child(label(t.loading, 14., WHITE))
                        } else {
                            d
                        }
                    }),
            )
            .child(
                center().id("viewer-footer").on_click(close).flex_none().h(px(74.)).child(
                    row()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .bg(rgb(0x292a33))
                        .rounded(px(24.))
                        .child(self.tinted_tool("minus", t.smaller, WHITE, |s, _, _| {
                            s.desk.zoom = (s.desk.zoom - 0.5).max(1.)
                        }))
                        .child(
                            self.interactive("reset-zoom", t.reset_zoom, |s, _, _| s.desk.zoom = 1.)
                                .child(bold(format!("{}%", zoom * 100.), 14., WHITE)),
                        )
                        .child(self.tinted_tool("plus", t.larger, WHITE, |s, _, _| {
                            s.desk.zoom = (s.desk.zoom + 0.5).min(5.)
                        })),
                ),
            )
    }
    fn cancel_form(&self) -> Button {
        self.btn("", self.t.cancel, Self::close).when(self.saving(), |d| d.opacity(0.38).cursor_default())
    }
    fn form_notice(&self) -> Div {
        let mut slot = col().flex_none().justify_center().min_h(px(if self.small() { 58. } else { 44. }));
        if let Some(error) = self.error {
            slot = slot.child(self.error_bar(error).rounded(px(10.)))
        } else if self.form.required {
            slot = slot.child(label(self.t.required, 14., self.p.bad))
        } else if self.footer_progress().is_some() {
            slot = slot.child(self.hint(self.t.waiting_server))
        }
        slot
    }
    pub(super) fn footer(&self, text: &'static str, action: impl Click) -> Div {
        col().gap_2().when(self.has_form_footer(), |d| d.child(self.form_notice())).child(
            row().flex_wrap().justify_end().gap_3().child(self.cancel_form()).child(
                if let Some(status) = self.footer_progress() {
                    self.primary("clock", status, action).opacity(0.7)
                } else {
                    self.primary("arrow-right", text, action)
                },
            ),
        )
    }
    fn sheet(&self, name: impl Into<SharedString>, body: Div, width: f32) -> Div {
        let p = self.p;
        let name = name.into();
        match &self.dialog {
            Some(Dialog::Account | Dialog::Stage) => return self.popup(name, body, 288., 380.),
            Some(Dialog::Message(_)) => return self.popup("".into(), body, 284., 512.),
            Some(Dialog::Forward(_)) => return self.popup(name, body, 412., 544.),
            Some(Dialog::Person(_)) => return self.popup("".into(), body, 350., 570.),
            Some(Dialog::Room(id))
                if !self.space(id).is_some_and(|c| matches!(c.membership, Membership::Invited { .. })) =>
            {
                return self.popup(name, body, 302., 496.);
            }
            Some(Dialog::RoleFilter) => return self.popup(name, body, 265., 262.),
            Some(Dialog::Provider) => return self.popup(name, body, 386., 464.),
            Some(Dialog::Language | Dialog::CategoryMenu(..)) => return self.popup(name, body, 242., 184.),
            Some(Dialog::Emoji | Dialog::React(_)) => return self.popup("".into(), body, 382., 448.),
            Some(
                Dialog::Info(..)
                | Dialog::Moderate(..)
                | Dialog::Protection(_)
                | Dialog::Volume(..)
                | Dialog::Devices(_)
                | Dialog::CallOptions,
            ) => return self.popup(name, body, 354., 462.),
            _ => {}
        }
        let panel = col()
            .id("modal")
            .track_focus(&self.layer)
            .tab_group()
            .w(px(width.min(self.width - 24.)))
            .max_h(px(self.height - 62.))
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(p.line))
            .rounded(px(24.))
            .shadow_xl()
            .px(px(if self.small() { 18. } else { 32. }))
            .py_6()
            .gap_4()
            .child(
                row()
                    .flex_none()
                    .child(self.title(name, if self.small() { 20. } else { 24. }).flex_1())
                    .when(!matches!(self.dialog, Some(Dialog::Key(_))), |d| {
                        d.child(
                            self.tool("x", self.t.close, Self::dismiss)
                                .when(self.saving(), |d| d.opacity(0.35).cursor_default()),
                        )
                    }),
            )
            .child(col().id("dialog-body").overflow_y_scroll().child(body.flex_none()))
            .when(!self.has_form_footer(), |d| d.when_some(self.error, |d, e| d.child(self.error_bar(e))));
        center()
            .on_children_prepainted(self.video.cover())
            .absolute()
            .inset_0()
            .size_full()
            .occlude()
            .bg(rgba(0x060714aa))
            .when(matches!(self.dialog, Some(Dialog::Group)), |d| {
                d.flex_col().justify_start().pt(px((self.height - 680.).clamp(8., 200.) * 0.5))
            })
            .child(panel)
    }
}
