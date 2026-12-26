use super::*;
impl Salve {
    pub(super) fn show(&mut self, dialog: Dialog, w: &mut Window, cx: &mut Cx) {
        if matches!(self.dialog, Some(Dialog::Key(_))) {
            return;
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
                self.set(Field::Topic, "", w, cx)
            }
            Dialog::Confirm { .. } => self.set(Field::Reason, "", w, cx),
            Dialog::Search => self.set(Field::History, "", w, cx),
            Dialog::Picker => {
                self.picker = SharePicker::Loading;
                self.send(Command::RefreshShareSources)
            }
            _ => {}
        }
        self.dialog = Some(dialog);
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
        match self.dialog {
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
    pub(super) fn modal(&self, dialog: &Dialog) -> Div {
        let t = self.t;
        let p = self.p;
        let (name, body) = match dialog {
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
            Dialog::Channel(id) => (t.new_channel, self.room_form(id, true, false)),
            Dialog::Category(id) => (t.new_category, self.room_form(id, false, true)),
            Dialog::Room(id) => (
                if self.space(id).is_some_and(|c| matches!(c.membership, Membership::Invited { .. })) {
                    t.space_invite
                } else {
                    self.name(id)
                },
                self.room_menu(id),
            ),
            Dialog::Settings(id) => (self.settings_title(id), self.room_form(id, false, false)),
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
                        .child(row().justify_end().gap_3().child(self.btn("", t.cancel, Self::close)).child(
                            self.danger("check", t.confirm, move |s, w, cx| {
                                let mut cmd = cmd.clone();
                                if let Command::Ban { reason, .. }
                                | Command::Kick { reason, .. }
                                | Command::DeleteMessage { reason, .. } = &mut cmd
                                {
                                    let v = s.text(Field::Reason, cx);
                                    *reason = (!v.is_empty()).then_some(v);
                                }
                                s.close(w, cx);
                                s.send(cmd)
                            }),
                        )),
                )
            }
            Dialog::Search => (
                t.search,
                col()
                    .gap_4()
                    .child(self.field(Field::History, "search", t.message))
                    .child(self.footer(t.search, Self::find_message)),
            ),
            Dialog::Emoji => (t.emoji, self.emoji(None)),
            Dialog::Message(m) => (t.message, self.actions(m)),
            Dialog::AttachmentPreview => {
                let body = col()
                    .gap_3()
                    .when_some(self.attachment_preview.as_ref(), |d, image| {
                        d.child(
                            center()
                                .h(px(self.height * 0.64))
                                .w_full()
                                .flex_none()
                                .child(self.upload_image(image)),
                        )
                    })
                    .when_some(self.attachment.as_ref(), |d, file| {
                        d.child(self.hint(file.file_name.to_string()).truncate())
                    });
                return self.sheet(t.preview, body, 1000.);
            }
            Dialog::Image(v) => {
                let media = v.clone();
                let d = col()
                    .gap_3()
                    .when(self.media.failed.contains(&v.id), |d| d.child(self.retry_picture(&v.id)))
                    .when_some(self.picture(&v.id), |d, i| {
                        d.child(img(i).w_full().h(px(self.height * 0.65)).object_fit(ObjectFit::Contain))
                    })
                    .child(self.btn("download", t.save_file, move |s, _, _| {
                        s.request(Command::LoadMedia(media.id.clone()), Pending::Save(media.clone()))
                    }));
                return self.sheet(v.file_name.to_string(), d, 1100.);
            }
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
                            s.send(Command::RenameDevice {
                                device: id.clone(),
                                name: s.text(Field::Name, cx),
                            });
                            s.close(w, cx)
                        }),
                    ),
                )
            }
            Dialog::Update => (t.update, self.update_view()),
            Dialog::Incoming => (t.incoming, self.incoming_view()),
            Dialog::Picker => return self.sheet(t.what, self.picker_view(), 690.),
            Dialog::CallOptions => (t.devices, self.call_options()),
            Dialog::Restricted => (t.access, self.hint(t.restricted)),
            Dialog::Volume(user, device) => (t.volume, self.volumes(user, device)),
        };
        self.sheet(name.to_owned(), body, 526.)
    }
    pub(super) fn footer(&self, text: &'static str, action: impl Click) -> Div {
        row()
            .flex_wrap()
            .justify_end()
            .gap_3()
            .child(self.btn("", self.t.cancel, Self::close))
            .child(self.primary("arrow-right", text, action))
    }
    fn sheet(&self, name: impl Into<SharedString>, body: Div, width: f32) -> Div {
        let p = self.p;
        let panel = col()
            .id("modal")
            .track_focus(&self.layer)
            .tab_group()
            .w(px(width.min(self.width - 24.)))
            .max_h(px(self.height - 32.))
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
                        d.child(self.tool("x", self.t.close, Self::dismiss))
                    }),
            )
            .child(col().id("dialog-body").overflow_y_scroll().child(body.flex_none()))
            .when(self.form.required, |d| d.child(label(self.t.required, 14., self.p.bad)))
            .when_some(self.error, |d, e| d.child(self.error_bar(e)));
        center().absolute().inset_0().size_full().occlude().bg(rgba(0x060714aa)).child(panel)
    }
}
