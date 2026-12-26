use super::*;
use gpui_kit::TestSupportExt as _;

#[derive(Clone, Copy)]
pub(super) enum Pick {
    Attachment,
    Avatar,
    Community,
}
pub(super) fn duration(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}

impl Compose {
    fn reply_id(&self) -> Option<&MessageId> {
        if let Self::Reply(msg) = self { Some(&msg.id) } else { None }
    }
}
impl Draft {
    fn matches_prior(&self, draft: &Self) -> bool {
        let Compose::Edit(_, prior) = &draft.mode else { return false };
        !matches!(self.mode, Compose::Edit(..))
            && self.text == prior.text
            && self.mode.reply_id() == prior.mode.reply_id()
            && self.file == prior.file
    }
    pub(super) fn empty(&self) -> bool {
        self.text.is_empty() && self.file.is_none() && matches!(self.mode, Compose::New)
    }
}
impl Salve {
    pub(super) fn set_attachment(&mut self, file: Option<Upload>, cx: &mut App) {
        if let Some(image) = self.attachment_preview.take() {
            image.remove_asset(cx);
        }
        // Crie o recurso uma vez por anexo. O envio usa os bytes originais, inclusive ao retomar o rascunho.
        self.attachment_preview = file.as_ref().and_then(|upload| {
            let format = ImageFormat::from_mime_type(&upload.mime).or_else(|| {
                image::guess_format(&upload.bytes)
                    .ok()
                    .and_then(|f| ImageFormat::from_mime_type(f.to_mime_type()))
            })?;
            Some(Arc::new(Image::from_bytes(format, upload.bytes.to_vec())))
        });
        self.attachment = file;
    }
    pub(super) fn draft(&self, cx: &App) -> Draft {
        Draft {
            text: self.composer.read(cx).value(),
            mode: self.compose.clone(),
            file: self.attachment.clone(),
        }
    }
    pub(super) fn restore(&mut self, draft: Draft, w: &mut Window, cx: &mut Cx) {
        self.compose = draft.mode;
        self.set_attachment(draft.file, cx);
        self.composer.update(cx, |i, cx| i.set_value(draft.text.to_string(), w, cx));
    }
    pub(super) fn cancel_compose(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Compose::Edit(_, old) = std::mem::take(&mut self.compose) {
            self.restore(*old, w, cx)
        }
    }
    pub(super) fn failed_post(&mut self, room: RoomId, draft: Draft, w: &mut Window, cx: &mut Cx) {
        if self.chat.as_ref() == Some(&room) {
            let active = self.draft(cx);
            if active.empty() || active.matches_prior(&draft) {
                self.restore(draft, w, cx);
                return;
            }
        } else if let std::collections::hash_map::Entry::Vacant(slot) = self.drafts.entry(room.clone()) {
            slot.insert(draft);
            return;
        }
        self.failed_posts.entry(room).or_default().push(draft);
    }
}
impl Salve {
    pub(super) fn chat_visible(&self) -> bool {
        !self.drawer
            && self.dialog.is_none()
            && (self.page == Page::Chat || self.page == Page::Call && self.side_chat && !self.expanded)
    }
    fn local(&self, ms: i64) -> i64 {
        ms.saturating_add(i64::from(self.platform.utc_offset_minutes(ms)) * 60_000)
    }
    pub(super) fn time(&self, ms: i64) -> String {
        let min = self.local(ms).div_euclid(60000).rem_euclid(1440);
        let h = min / 60;
        let m = min % 60;
        if self.lang == Language::English {
            format!("{}:{m:02} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" })
        } else {
            format!("{h:02}:{m:02}")
        }
    }
    pub(super) fn when(&self, ms: i64) -> String {
        if self.day(ms) == self.t.today { self.time(ms) } else { self.day(ms) }
    }
    pub(super) fn day(&self, ms: i64) -> String {
        let days = self.local(ms).div_euclid(86400000);
        match self.local(self.platform.now_ms()).div_euclid(86400000) - days {
            0 => self.t.today.into(),
            1 => self.t.yesterday.into(),
            _ => {
                // Calendário gregoriano em ciclos de 400 anos, começando em março.
                let z = days + 719468;
                let era = z.div_euclid(146097);
                let n = z.rem_euclid(146097);
                let y = (n - n / 1460 + n / 36524 - n / 146096) / 365;
                let d = n - (365 * y + y / 4 - y / 100);
                let m = (5 * d + 2) / 153;
                let day = d - (153 * m + 2) / 5 + 1;
                let month = (m + 2) % 12 + 1;
                let year = y + era * 400 + i64::from(month < 3);
                if self.lang == Language::English {
                    format!("{month}/{day}/{year}")
                } else {
                    format!("{day:02}/{month:02}/{year}")
                }
            }
        }
    }
    pub(super) fn preview_text(&self, v: &PreviewContent) -> String {
        let t = self.t;
        match v {
            PreviewContent::Text(s) | PreviewContent::File(s) => s.to_string(),
            PreviewContent::Image => t.photo.into(),
            PreviewContent::Video => t.video.into(),
            PreviewContent::Voice { duration_ms } => format!("{} · {}", t.voice, duration(*duration_ms)),
            PreviewContent::Call => t.called.into(),
            PreviewContent::Deleted => t.deleted.into(),
            PreviewContent::Undecryptable => t.decrypt.into(),
            PreviewContent::Other => t.unsupported.into(),
        }
    }
    pub(super) fn summary(&self, m: &Message) -> String {
        match &m.body {
            Body::Text(s) => s.to_string(),
            Body::Image(v) | Body::Voice { media: v, .. } | Body::Video(v) | Body::File(v) => {
                v.caption.as_ref().unwrap_or(&v.file_name).to_string()
            }
            Body::Deleted => self.t.deleted.into(),
            Body::Undecryptable => self.t.decrypt.into(),
            Body::Unsupported => self.t.unsupported.into(),
        }
    }
    pub(super) fn update_placeholder(&mut self, w: &mut Window, cx: &mut Cx) {
        let text = match self.current() {
            Some(r) if !matches!(r.kind, RoomKind::Direct { .. }) => {
                self.t.in_room.replace("{}", &self.chat_title(r))
            }
            _ => self.t.compose.to_owned(),
        };
        if text != self.placeholder {
            self.composer.update(cx, |i, cx| i.set_placeholder(text.clone(), w, cx));
            self.placeholder = text
        }
    }
    pub(super) fn chat_title(&self, r: &Room) -> String {
        if matches!(r.kind, RoomKind::Text | RoomKind::Announcements) {
            format!("#{}", self.name(&r.id))
        } else {
            self.name(&r.id).to_string()
        }
    }
    pub(super) fn typing(&mut self, cx: &App) {
        if self.composer.read(cx).value().is_empty() {
            self.stop_typing();
            return;
        }
        let now = self.platform.now_ms();
        if let Some(r) = self.current().filter(|r| r.permissions.send) {
            if self.typing_until.is_none() {
                self.send(Command::SetTyping { room: r.id.clone(), typing: true })
            }
            self.typing_until = Some(now + 4000)
        }
    }
    pub(super) fn stop_typing(&mut self) {
        if self.typing_until.take().is_some()
            && let Some(room) = &self.chat
        {
            self.send(Command::SetTyping { room: room.clone(), typing: false })
        }
    }
    pub(super) fn post(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(r) = self.current().filter(|r| r.permissions.send) else { return };
        let room = r.id.clone();
        let draft = self.draft(cx);
        let value = &draft.text;
        let text: Arc<str> = value.trim().into();
        let reply_to = self.compose.reply_id().cloned();
        let cmd = if let Some(rec) = self.recorder.take() {
            let finish = rec.finish();
            cx.spawn(async move |this, cx| {
                let result = finish.await;
                let _ = this.update(cx, |s, cx| {
                    match result {
                        Ok(recording) => s.send(Command::SendVoice { room, recording, reply_to }),
                        Err(e) => s.error = Some(e.kind),
                    }
                    cx.notify()
                });
            })
            .detach();
            self.compose = Compose::New;
            return;
        } else if let Some(file) = draft.file.clone() {
            Command::SendFile {
                room: room.clone(),
                file,
                caption: (!text.is_empty()).then_some(text),
                reply_to,
            }
        } else if text.is_empty() {
            return;
        } else if let Compose::Edit(m, _) = &self.compose {
            Command::EditMessage { room: room.clone(), message: m.id.clone(), text }
        } else {
            Command::SendText { room: room.clone(), text, reply_to }
        };
        self.request(cmd, Pending::Post(room, draft));
        self.stop_typing();
        let prior = match std::mem::take(&mut self.compose) {
            Compose::Edit(_, old) => *old,
            _ => Draft::default(),
        };
        self.error = None;
        self.restore(prior, w, cx);
        self.composer.update(cx, |i, cx| i.focus(w, cx));
        self.history.scroll_to_end()
    }
    pub(super) fn pick(&self, kind: Pick, cx: &mut Cx) {
        let filter = match kind {
            Pick::Attachment => FileFilter::Any,
            Pick::Avatar | Pick::Community => FileFilter::Images,
        };
        let task = self.platform.pick_files(filter, false);
        let room = self.chat.clone();
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |s, cx| {
                match res {
                    Ok(mut files) => {
                        if let Some(file) = files.pop() {
                            match kind {
                                Pick::Avatar => s.send(Command::SetAvatar(Some(file))),
                                Pick::Community => s.form.photo = Some(file),
                                Pick::Attachment => {
                                    if room == s.chat && !matches!(s.compose, Compose::Edit(..)) {
                                        s.set_attachment(Some(file), cx)
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => s.error = Some(e.kind),
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn record(&mut self, cx: &mut Cx) {
        if self.recording_pending {
            return;
        }
        let task = self.platform.start_recording();
        let room = self.chat.clone();
        self.recording_pending = true;
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |s, cx| {
                match res {
                    Ok(rec) if room == s.chat && s.recording_pending => s.recorder = Some(rec),
                    Ok(rec) => rec.cancel(),
                    Err(e) => s.error = Some(e.kind),
                }
                s.recording_pending = false;
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn cancel_recorder(&mut self) {
        self.recording_pending = false;
        if let Some(rec) = self.recorder.take() {
            rec.cancel()
        }
    }
    pub(super) fn find_message(&mut self, w: &mut Window, cx: &mut Cx) {
        let q = self.value(Field::History, cx).to_lowercase();
        if let Some(index) = self.timeline.as_ref().and_then(|t| {
            t.items.iter().rposition(
                |i| matches!(i,TimelineItem::Message(m) if self.summary(m).to_lowercase().contains(&q)),
            )
        }) {
            self.close(w, cx);
            self.history.scroll_to_reveal_item(index + 1)
        } else {
            self.error = Some(FailureKind::NotFound)
        }
    }
    fn empty(&self) -> Div {
        let t = self.t;
        let p = self.p;
        if self.loading() {
            return fill()
                .child(self.bar().child(icon("loader-circle", 20., p.sub)).child(self.title(t.sync, 20.)))
                .child(fill().overflow_hidden().p_8().gap_6().children((0..5).map(|i| {
                    row()
                        .when(i % 2 == 1, |d| d.justify_end())
                        .child(self.skeleton().bg(rgb(p.panel)).p_5().w(px(280.)).rounded(px(18.)))
                })));
        }
        let error = self.open_error;
        let mut body = col().items_center().justify_center().flex_1().px_4().gap_4().text_center().child(
            img(if error.is_some() { "arte/cloud-off.svg" } else { "arte/messages-square.svg" })
                .w(px(174.))
                .h(px(127.)),
        );
        if let Some(err) = error
            && let Some(id) = self.chat.clone()
        {
            body = body
                .child(self.title(t.load_failed, 26.))
                .child(
                    self.hint(if matches!(err, FailureKind::ConnectionLost | FailureKind::Offline) {
                        t.load_lost.to_owned()
                    } else {
                        self.failure(err)
                    })
                    .max_w(px(435.)),
                )
                .child(self.primary("refresh-cw", t.retry, move |s, _, _| {
                    s.open_error = None;
                    s.send(Command::OpenTimeline(id.clone()))
                }))
        } else {
            body = body.child(self.title(t.first, 28.)).child(self.hint(t.first_hint).max_w(px(400.))).child(
                center()
                    .flex_wrap()
                    .gap_3()
                    .child(self.primary("square-pen", t.new_chat, show(Dialog::NewChat)).id("empty-new-chat"))
                    .child(self.btn("users", t.group, show(Dialog::Group))),
            )
        }
        fill()
            .when(self.narrow(), |d| {
                d.child(self.bar().child(self.tool("arrow-left", t.back, |s, _, _| s.drawer = true)))
            })
            .child(body)
    }
    pub(super) fn conversation(&self, side: bool, cx: &App) -> Div {
        let Some(r) = self.current() else { return self.empty() };
        if self.open_error.is_some() && self.timeline.is_none() {
            return self.empty();
        }
        let p = self.p;
        let t = self.t;
        let direct = matches!(r.kind, RoomKind::Direct { .. });
        let id = r.id.clone();
        let tight = self.small() || side;
        let mut head = self
            .bar()
            .when(side, |d| d.px_4())
            .when(self.narrow() && !side, |d| {
                d.child(self.tool("arrow-left", t.back, |s, _, _| s.drawer = true))
            })
            .when(matches!(r.kind, RoomKind::Group | RoomKind::Direct { .. }) && !side, |d| {
                d.child(self.room_avatar(r, if tight { 32. } else { 44. }))
            });
        let mut title = fill().child(
            row()
                .gap_1()
                .child(
                    self.title(self.chat_title(r), if tight { 17. } else { 20. })
                        .truncate()
                        .min_w_0()
                        .id("chat-title")
                        .when(self.dialog.is_none(), |d| {
                            d.tooltip({
                                let name = self.chat_title(r);
                                move |w, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(name.clone()).build(w, cx)
                                }
                            })
                        }),
                )
                .when(r.encryption == Encryption::Encrypted && !side, |d| {
                    d.child(
                        self.tool("lock-keyhole", t.protected, show(Dialog::Room(id.clone()))).size(px(24.)),
                    )
                }),
        );
        if let RoomKind::Direct { presence, .. } = r.kind {
            let status = match presence {
                Presence::Online => t.online,
                Presence::Away => t.away,
                Presence::Offline => t.absent,
                Presence::Unknown => "",
            };
            if !status.is_empty() {
                title = title.child(label(
                    format!("●  {status}"),
                    13.,
                    if presence == Presence::Online { p.ok } else { p.sub },
                ))
            }
        } else if !tight && let Some(topic) = &r.topic {
            title = title.child(self.hint(topic.to_string()).truncate())
        }
        head = head.child(title);
        if !side
            && self.call.is_none()
            && matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Group)
            && r.permissions.join_call
        {
            for cam in [false, true] {
                head = head.child(self.tool(
                    if cam { "video" } else { "phone" },
                    if cam { t.video_call } else { t.call },
                    send(Command::JoinCall { room: r.id.clone(), ring: true, microphone: true, camera: cam }),
                ))
            }
        }
        if !direct && !tight {
            let room = id.clone();
            head = head.child(
                self.tool("users", t.members, move |s, w, cx| s.page(Page::Members(room.clone()), w, cx)),
            )
        }
        if !self.small() {
            head = head.child(self.tool("search", t.search, show(Dialog::Search)))
        }
        head = head.child(self.tool("ellipsis", t.more, show(Dialog::Room(id.clone()))));
        let mut area = fill().child(head);
        if matches!(r.membership, Membership::Invited { .. }) {
            return area.child(
                center()
                    .flex_1()
                    .gap_2()
                    .child(self.btn("", t.decline, send(Command::Leave(id.clone()))))
                    .child(self.primary("", t.accept, send(Command::Join(id)))),
            );
        }
        let weak = self.weak.clone();
        if self.timeline.is_none() {
            area = area.child(center().flex_1().child(self.hint(t.loading)))
        } else if self.timeline.as_ref().is_some_and(|tl| {
            tl.items.iter().all(|v| matches!(v, TimelineItem::Day { .. }))
                && matches!(tl.history, History::Complete)
        }) {
            area = area.child(center().flex_1().child(self.hint(t.no_history)))
        } else {
            let items = list(self.history.clone(), move |i, _, cx| {
                if let Some(s) = weak.upgrade() {
                    return s.read(cx).item(i, side, direct).into_any_element();
                }
                div().into_any_element()
            })
            .size_full();
            area = area.child(fill().overflow_hidden().child(items))
        }
        if !side && let Some(card) = self.watch_card() {
            area = area.child(card)
        }
        if let Some(typing) = self.timeline.as_ref().and_then(|v| v.typing.first()) {
            area = area.child(self.hint(t.typing.replace("{}", &typing.name)).px_6())
        }
        if r.permissions.send {
            area.child(self.composer_bar(tight, cx))
        } else {
            area.child(
                self.hint(if r.kind == RoomKind::Announcements { t.only_admin } else { t.denied }).p_5(),
            )
        }
    }
    pub(super) fn upload_image(&self, image: &Arc<Image>) -> impl IntoElement + use<> {
        let t = self.t;
        let p = self.p;
        img(image.clone())
            .size_full()
            .object_fit(ObjectFit::Contain)
            .with_loading(move || {
                center().size_full().child(icon("loader-circle", 20., p.sub)).into_any_element()
            })
            .with_fallback(move || {
                center().size_full().child(label(t.media_failed, 13., p.sub).text_center()).into_any_element()
            })
    }
    fn composer_bar(&self, tight: bool, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        let mut wrap = col()
            .flex_none()
            .gap_2()
            .px(px(if tight { 14. } else { 32. }))
            .pt_3()
            .pb(px(if tight { 16. } else { 26. }));
        if let Some(room) =
            self.chat.as_ref().filter(|r| self.failed_posts.get(*r).is_some_and(|v| !v.is_empty()))
        {
            let room = room.clone();
            wrap = wrap.child(self.btn("refresh-cw", t.restore_failed, move |s, w, cx| {
                let current = s.draft(cx);
                if let Some(queue) = s.failed_posts.get_mut(&room)
                    && let Some(next) = queue.pop()
                {
                    if !current.empty() {
                        queue.push(current)
                    }
                    s.restore(next, w, cx)
                }
            }))
        }
        if let Compose::Reply(m) | Compose::Edit(m, _) = &self.compose {
            wrap = wrap.child(
                row()
                    .px_3()
                    .py_2()
                    .gap_3()
                    .rounded(px(10.))
                    .bg(rgb(p.panel))
                    .border_l_2()
                    .border_color(rgb(p.accent))
                    .child(icon(
                        if matches!(self.compose, Compose::Edit(..)) { "pencil" } else { "reply" },
                        18.,
                        p.sub,
                    ))
                    .child(
                        fill()
                            .child(bold(m.sender.name.to_string(), 14., p.fg))
                            .child(self.hint(self.summary(m)).truncate()),
                    )
                    .child(self.tool("x", t.cancel, |s, w, cx| s.cancel_compose(w, cx))),
            )
        }
        if let Some(file) = &self.attachment {
            let remove = self.tool("x", t.discard, |s, _, cx| s.set_attachment(None, cx)).id("discard-file");
            let name = file.file_name.to_string();
            let card = if let Some(image) = &self.attachment_preview {
                let h = if tight || self.height < 720. { 68. } else { 96. };
                row()
                    .gap_2()
                    .p_2()
                    .bg(rgb(p.panel))
                    .rounded(px(16.))
                    .child(
                        self.hit("upload-preview", t.preview, show(Dialog::AttachmentPreview))
                            .test_support()
                            .flex_1()
                            .gap_3()
                            .child(
                                center()
                                    .w(px(h * 1.5))
                                    .h(px(h))
                                    .overflow_hidden()
                                    .rounded(px(10.))
                                    .flex_none()
                                    .bg(rgb(p.side))
                                    .child(self.upload_image(image)),
                            )
                            .child(
                                fill().gap_1().child(bold(name, 15., p.fg).truncate()).child(
                                    row()
                                        .gap_1()
                                        .child(icon("expand", 14., p.accent))
                                        .child(label(t.preview, 13., p.accent).truncate()),
                                ),
                            ),
                    )
                    .child(remove)
            } else {
                row()
                    .gap_2()
                    .child(icon("paperclip", 16., p.sub))
                    .child(self.hint(name).flex_1().truncate())
                    .child(remove)
            };
            wrap = wrap.child(card);
        }
        let mut bar = row()
            .min_h(px(if tight { 52. } else { 64. }))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(if self.composer_focused { p.focus } else { p.line }))
            .px_2()
            .gap_1()
            .rounded(px(18.));
        if let Some(rec) = &self.recorder {
            bar = bar
                .child(self.tool("trash-2", t.cancel, |s, _, _| s.cancel_recorder()))
                .child(icon("mic", 16., p.bad))
                .child(bold(duration(rec.elapsed_ms()), 14., p.fg))
                .child(row().flex_1().gap_1().overflow_hidden().children((0..32).map(|i| {
                    div().w(px(3.)).h(px(5. + rec.level() * ((i * 13 % 24) as f32))).bg(rgb(p.accent))
                })))
        } else {
            if !matches!(self.compose, Compose::Edit(..)) {
                bar = bar.child(self.tool("plus", t.attach, |s, _, cx| s.pick(Pick::Attachment, cx)))
            }
            bar = bar
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Textarea::new(&self.composer).appearance(false).bordered(false))
                        .id("composer-input")
                        .test_support(),
                )
                .child(self.tool("smile", t.emoji, show(Dialog::Emoji)))
        }
        let ready = self.recorder.is_some()
            || self.attachment.is_some()
            || !self.composer.read(cx).value().trim().is_empty();
        wrap.child(
            bar.child(
                self.tinted_tool(
                    if ready { "send-horizontal" } else { "mic" },
                    if ready { t.send } else { t.record },
                    INK,
                    move |s, w, cx| if ready { s.post(w, cx) } else { s.record(cx) },
                )
                .size(px(if tight { 34. } else { 40. }))
                .rounded_full()
                .bg(rgb(SUN))
                .text_color(rgb(INK)),
            ),
        )
    }
}
