use super::*;
use gpui_kit::TestSupportExt as _;

pub(super) enum Pick {
    Attachment(FileFilter),
    Sticker(RoomId),
    Room(RoomId),
    Avatar,
    Badge(Rc<()>),
    Profile(ProfileSlot),
    Community,
}
pub(super) fn file_size(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.)
    } else if bytes >= 1000 {
        format!("{:.1} kB", bytes as f64 / 1000.)
    } else {
        format!("{bytes} B")
    }
}
pub(super) fn duration(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}

impl Compose {
    pub(super) fn reply_id(&self) -> Option<&EventId> {
        match self {
            Self::Reply(msg) => msg.event.as_ref(),
            Self::RestoredReply(event) => Some(event),
            Self::New | Self::Edit(..) => None,
        }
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
        // Create one resource per attachment. Send the original bytes even after resuming a draft.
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
            extra: self.desk.extra.clone(),
            tagged: self.desk.tagged.clone(),
        }
    }
    pub(super) fn set_draft_text(&self, text: &str, w: &mut Window, cx: &mut App) {
        use gpui_kit::component::input::RopeExt as _;
        self.composer.update(cx, |i, cx| {
            // The Web IME mirrors this text in a textarea, which keeps only LF.
            i.set_value(text.replace("\r\n", "\n").replace('\r', "\n"), w, cx);
            let end = i.text().offset_to_position(i.text().len());
            i.set_cursor_position(end, w, cx)
        })
    }
    pub(super) fn restore(&mut self, draft: Draft, w: &mut Window, cx: &mut Cx) {
        self.compose = draft.mode;
        if matches!(self.compose, Compose::RestoredReply(_))
            && let Some(t) = self.timeline.clone()
        {
            self.resolve_reply(&t);
        }
        self.desk.extra = draft.extra;
        self.desk.tagged = draft.tagged;
        self.set_attachment(draft.file, cx);
        self.set_draft_text(&draft.text, w, cx);
    }
    pub(super) fn cancel_compose(&mut self, w: &mut Window, cx: &mut Cx) {
        self.draft_changed();
        if let Compose::Edit(_, old) = std::mem::take(&mut self.compose) {
            self.restore(*old, w, cx)
        }
    }
    pub(super) fn failed_post(&mut self, room: RoomId, draft: Draft, w: &mut Window, cx: &mut Cx) {
        if self.chat.as_ref() == Some(&room) {
            let active = self.draft(cx);
            if active.empty() || active.matches_prior(&draft) {
                self.restore(draft, w, cx);
                self.draft_changed();
                return;
            }
        } else if !self.drafts.contains_key(&room) {
            self.save_inactive_draft(&room, &draft);
            self.drafts.insert(room, draft);
            return;
        }
        self.failed_posts.entry(room).or_default().push(draft);
    }
}
impl Salve {
    pub(super) fn chat_visible(&self) -> bool {
        self.chat.is_some()
            && self.desk.arriving.is_none()
            && self.joining().is_none()
            && !self.drawer
            && !(self.small() && self.desk.pane.is_some() && self.page == Page::Chat)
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
        if self.lang.twelve_hour() {
            format!("{}:{m:02} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" })
        } else {
            format!("{h:02}:{m:02}")
        }
    }
    pub(super) fn when(&self, ms: i64) -> String {
        if self.day(ms) == self.t.today { self.time(ms) } else { self.day(ms) }
    }
    pub(super) fn local_day(&self, ms: i64) -> i64 {
        self.local(ms).div_euclid(86_400_000)
    }
    pub(super) fn day(&self, ms: i64) -> String {
        let days = self.local_day(ms);
        match self.local_day(self.platform.now_ms()) - days {
            0 => self.t.today.into(),
            1 => self.t.yesterday.into(),
            _ => i32::try_from(days)
                .ok()
                .and_then(chrono::NaiveDate::from_epoch_days)
                .map_or_else(|| "—".to_string(), |date| calendar::short_date(date, self.lang)),
        }
    }
    pub(super) fn preview_text(&self, v: &PreviewContent) -> String {
        let t = self.t;
        match v {
            PreviewContent::Text(s) | PreviewContent::File(s) => {
                picker::display_faces(s, self.lang).into_owned()
            }
            PreviewContent::Image => t.photo.into(),
            PreviewContent::Location => t.location.into(),
            PreviewContent::Sticker => t.sticker.into(),
            PreviewContent::Video => t.video.into(),
            PreviewContent::Voice { duration_ms } => format!("{} · {}", t.voice, duration(*duration_ms)),
            PreviewContent::Call(outcome) => match outcome {
                CallOutcome::Started => t.called,
                CallOutcome::Declined => t.declined_call,
                CallOutcome::Missed => t.missed,
            }
            .into(),
            PreviewContent::Deleted => t.deleted.into(),
            PreviewContent::Undecryptable => t.decrypt.into(),
            PreviewContent::Other => t.unsupported.into(),
        }
    }
    pub(super) fn summary(&self, m: &Message) -> String {
        match &m.body {
            Body::Text(s) | Body::Spoiler { preview: s, .. } => {
                let text = picker::display_faces(s, self.lang);
                if m.emote { format!("{} {text}", m.sender.name) } else { text.into_owned() }
            }
            Body::Image(v) | Body::Voice { media: v, .. } | Body::Video(v) | Body::File(v) => {
                picker::display_faces(v.caption.as_ref().unwrap_or(&v.file_name), self.lang).into_owned()
            }
            Body::Sticker(_) => self.t.sticker.into(),
            Body::Deleted => self.t.deleted.into(),
            Body::Undecryptable => self.t.decrypt.into(),
            Body::Poll(poll) => format!("📊 {}", poll.question),
            Body::Location(_) => self.t.location.into(),
            Body::Unsupported => self.t.unsupported.into(),
        }
    }
    pub(super) fn update_placeholder(&mut self, w: &mut Window, cx: &mut Cx) {
        let short = self.page == Page::Call && self.side_chat
            || self.desk.pane.is_some() && self.width < 1260.
            || self.width < 460.;
        let text: SharedString = match self.current() {
            _ if short => self.t.message.into(),
            Some(r)
                if !matches!(r.kind, RoomKind::Direct { .. }) && self.name(&r.id).chars().count() <= 24 =>
            {
                self.t.in_room.replace("{}", &self.chat_title(r)).into()
            }
            _ => self.t.compose.into(),
        };
        if text != self.placeholder {
            self.composer.update(cx, |i, cx| i.set_placeholder(text.clone(), w, cx));
            self.placeholder = text;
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
        let value = self.composer.read(cx).value();
        if self.current().is_some_and(|r| r.kind.is_notes())
            || !self.privacy.show_typing
            || value.is_empty()
            || value.strip_prefix('/').is_some_and(|rest| !rest.contains(char::is_whitespace))
        {
            self.stop_typing();
            return;
        }
        let now = self.platform.now_ms();
        if self.connection == Connection::Online
            && self.current().is_some_and(|r| r.permissions.send)
            && self.writing.touch(now)
            && let Some(room) = &self.chat
        {
            self.send(Command::SetTyping { room: room.clone(), typing: true })
        }
    }
    pub(super) fn stop_typing(&mut self) {
        if self.writing.stop()
            && let Some(room) = &self.chat
        {
            self.send(Command::SetTyping { room: room.clone(), typing: false })
        }
    }
    fn current_message_id(&self, target: &Message) -> MessageId {
        self.timeline
            .as_ref()
            .and_then(|t| {
                t.items.iter().find_map(|v| match v {
                    TimelineItem::Message(m) if messages::same_message(m, target) => Some(&m.id),
                    _ => None,
                })
            })
            .unwrap_or(&target.id)
            .clone()
    }
    pub(super) fn post(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(r) = self.current().filter(|r| r.permissions.send) else { return };
        let room = r.id.clone();
        let mut draft = self.draft(cx);
        let value = &draft.text;
        if let Some(shortcut) = self.exact_shortcut(value) {
            self.use_shortcut(shortcut, w, cx);
            return;
        }
        let text = value.trim();
        let reply_to = self.compose.reply_id().cloned();
        if matches!(self.compose, Compose::Reply(_)) && reply_to.is_none() {
            self.error = Some(FailureKind::NotFound);
            return;
        }
        let cmd = if self.desk.recording == self.chat
            && let Some(rec) = self.recorder.take()
        {
            self.discard_preview();
            self.desk.recording = None;
            self.desk.preparing = Some(room.clone());
            let finish = rec.finish();
            let session = self.desk.session();
            cx.spawn(async move |this, cx| {
                let result = finish.await;
                if session.strong_count() == 0 {
                    return;
                }
                let _ = this.update(cx, |s, cx| {
                    s.desk.preparing = None;
                    match result {
                        Ok(mut recording) => {
                            // Other Matrix clients may show this file name in
                            // place of a dedicated voice-note player.
                            let extension = match recording.audio.mime.as_ref() {
                                "audio/mp4" => "m4a",
                                "audio/webm" => "webm",
                                _ => "ogg",
                            };
                            recording.audio.file_name = format!("{}.{extension}", s.t.recording).into();
                            s.send_recording(room, recording, reply_to)
                        }
                        Err(e) => s.error = Some(e.kind),
                    }
                    cx.notify()
                });
            })
            .detach();
            // A failed edit can return to the composer while recording. Keep it and its prior draft.
            if !matches!(self.compose, Compose::Edit(..)) {
                self.compose = Compose::New;
            }
            return;
        } else if let Some(file) = draft.file.clone() {
            Command::SendFile {
                room: room.clone(),
                file,
                caption: (!text.is_empty()).then(|| text.into()),
                reply_to,
            }
        } else if text.is_empty() {
            return;
        } else if let Compose::Edit(m, _) = &self.compose {
            Command::EditMessage {
                room: room.clone(),
                message: self.current_message_id(m),
                mentions: self.mentions(text),
                text: text.into(),
            }
        } else {
            match shortcuts::outgoing(text) {
                shortcuts::Line::Text(line) => Command::SendText {
                    room: room.clone(),
                    mentions: self.mentions(line),
                    text: line.into(),
                    reply_to,
                },
                shortcuts::Line::Action(line) => Command::SendEmote {
                    room: room.clone(),
                    mentions: self.mentions(line),
                    text: line.into(),
                    reply_to,
                },
            }
        };
        let extra = std::mem::take(&mut draft.extra);
        self.request(cmd, Pending::Post(room.clone(), draft));
        for file in extra {
            self.request(
                Command::SendFile { room: room.clone(), file: file.clone(), caption: None, reply_to: None },
                Pending::Post(room.clone(), Draft { file: Some(file), ..Default::default() }),
            )
        }
        self.stop_typing();
        if !matches!(self.compose, Compose::Edit(..)) {
            self.follow_send()
        }
        let prior = match std::mem::take(&mut self.compose) {
            Compose::Edit(_, old) => *old,
            _ => Draft::default(),
        };
        self.error = None;
        self.restore(prior, w, cx);
        self.draft_changed();
        self.flush_draft(cx);
        self.composer.update(cx, |i, cx| i.focus(w, cx));
    }
    pub(super) fn pick(&self, kind: Pick, cx: &mut Cx) {
        let filter = match kind {
            Pick::Attachment(filter) => filter,
            Pick::Profile(slot) => FileFilter::Profile(slot),
            Pick::Badge(_) => FileFilter::Badge,
            Pick::Avatar | Pick::Room(_) | Pick::Sticker(_) | Pick::Community => FileFilter::Images,
        };
        let session = self.desk.session();
        let task = self.platform.pick_files(
            filter,
            matches!(kind, Pick::Attachment(FileFilter::Any | FileFilter::ImagesAndVideos)),
        );
        let room = self.chat.clone();
        cx.spawn(async move |this, cx| {
            let res = task.await;
            if session.strong_count() == 0 {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                match res {
                    Ok(files) if matches!(kind, Pick::Attachment(_)) => s.attach_files(room, files, cx),
                    Ok(mut files) => {
                        if let Some(file) = files.pop() {
                            match kind {
                                Pick::Room(room) => {
                                    if matches!(&s.dialog,Some(Dialog::Settings(id)) if id==&room) {
                                        s.replace_preview(&file, cx);
                                        s.form.photo = Some(file);
                                        s.form.remove_photo = false;
                                    }
                                }
                                Pick::Badge(token) => s.prepare_badge(token, file, cx),
                                Pick::Avatar => s.send(Command::SetAvatar(Some(file))),
                                Pick::Profile(slot) => {
                                    if s.page == Page::Settings(Tab::Profile)
                                        && s.dialog.is_none()
                                        && !s.profile_busy()
                                    {
                                        s.send(Command::UploadProfileImage { slot, file });
                                    }
                                }
                                Pick::Sticker(id) => {
                                    if matches!(&s.dialog,Some(Dialog::Stickers(room)) if id==*room) {
                                        s.replace_preview(&file, cx);
                                        s.error =
                                            s.form.preview.is_none().then_some(FailureKind::InvalidSticker);
                                        s.form.photo = s.form.preview.is_some().then_some(file);
                                    }
                                }
                                Pick::Community => {
                                    if matches!(s.dialog, Some(Dialog::Community | Dialog::Group)) {
                                        s.replace_preview(&file, cx);
                                        s.form.photo = Some(file)
                                    }
                                }
                                Pick::Attachment(_) => unreachable!(),
                            }
                        }
                    }
                    Err(e) => match kind {
                        Pick::Badge(token) => s.badge_pick_failed(&token),
                        _ => s.error = Some(e.kind),
                    },
                }
                cx.notify()
            });
        })
        .detach()
    }
    /// Swap the image shown by the open form for the picked file.
    pub(super) fn replace_preview(&mut self, file: &Upload, cx: &mut App) {
        self.drop_preview(cx);
        self.form.preview = ImageFormat::from_mime_type(&file.mime)
            .map(|format| Arc::new(Image::from_bytes(format, file.bytes.to_vec())));
    }
    fn record(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.recording_pending.is_some()
            || self.recorder.is_some()
            || matches!(self.compose, Compose::Edit(..))
            || !self.chat_visible()
        {
            return;
        }
        let Some(room) = self.current().filter(|r| r.permissions.send) else { return };
        let request = Rc::new(room.id.clone());
        self.recording_pending = Some(Rc::clone(&request));
        self.interrupt_playback();
        // The composer leaves the view during capture. Keep Escape and shortcuts active.
        self.focus.focus(w, cx);
        let task = self.platform.start_recording(self.devices.microphone.as_ref(), self.talk.processing);
        self.desk.levels.clear();
        cx.spawn_in(w, async move |this, cx| {
            let mut result = Some(task.await);
            let _ = this.update_in(cx, |s, w, cx| {
                if !s.recording_pending.as_ref().is_some_and(|active| Rc::ptr_eq(active, &request)) {
                    return;
                }
                s.recording_pending = None;
                cx.notify();
                if !events::active(w)
                    || !s.chat_visible()
                    || !s.current().is_some_and(|r| r.id == *request && r.permissions.send)
                {
                    return;
                }
                match result.take() {
                    Some(Ok(rec)) => {
                        s.desk.recording = s.chat.clone();
                        s.recorder = Some(rec);
                    }
                    Some(Err(e)) => s.error = Some(e.kind),
                    None => {}
                }
            });
            if let Some(Ok(rec)) = result {
                rec.cancel();
            }
        })
        .detach()
    }

    pub(super) fn cancel_recorder(&mut self) {
        self.discard_preview();
        self.desk.recording = None;
        self.cancel_mic_request();
        if let Some(rec) = self.recorder.take() {
            rec.cancel()
        }
    }
    pub(super) fn find_message(&mut self, _: &mut Window, cx: &mut Cx) {
        self.search_page(false, cx)
    }
    pub(super) fn beginning(&self, r: &Room) -> Div {
        let t = self.t;
        if let RoomKind::Notes { isolated } = r.kind {
            return col()
                .items_center()
                .px_4()
                .py_3()
                .gap_2()
                .child(self.room_avatar(r, 48.))
                .child(self.title(self.chat_title(r), 21.).text_center())
                .when(isolated, |d| d.child(self.hint(t.notes_intro).max_w(px(440.)).text_center()));
        }
        let empty = !self.has_outgoing(&r.id)
            && self
                .timeline
                .as_ref()
                .is_some_and(|tl| !tl.items.iter().any(|item| matches!(item, TimelineItem::Message(_))));
        if let RoomKind::Direct { with, .. } = &r.kind
            && !empty
            && r.encryption != Encryption::NotEncrypted
        {
            return center()
                .gap_3()
                .py_2()
                .child(self.person_button(with, "dm-start".into()).child(self.room_avatar(r, 36.)))
                .child(self.hint(t.dm_start.replace("{}", &self.chat_title(r))).text_center());
        }
        let compact = self.small()
            || (empty
                && self
                    .timeline
                    .as_ref()
                    .is_some_and(|tl| tl.items.iter().any(|v| matches!(v, TimelineItem::Notice { .. }))));
        col()
            .items_center()
            .px_3()
            .py_2()
            .gap_2()
            .when(compact, |d| {
                d.child(
                    center()
                        .gap_3()
                        .child(self.room_avatar(r, 40.))
                        .child(self.title(self.chat_title(r), 21.).truncate()),
                )
            })
            .when(!compact, |d| {
                d.child(self.room_avatar(r, 60.)).child(self.title(self.chat_title(r), 24.).text_center())
            })
            .when(matches!(r.kind, RoomKind::Direct { .. }), |d| {
                d.child(self.hint(t.dm_start.replace("{}", &self.chat_title(r))).text_center())
            })
            .when(!matches!(r.kind, RoomKind::Direct { .. }), |d| {
                d.when_some(r.topic.as_deref().filter(|s| !s.trim().is_empty()), |d, topic| {
                    d.child(self.hint(topic.to_string()).text_center())
                })
            })
            .when(empty && (!r.permissions.invite || matches!(r.kind, RoomKind::Direct { .. })), |d| {
                d.child(self.hint(t.first_message))
            })
            .when(r.permissions.invite && !matches!(r.kind, RoomKind::Direct { .. }), |d| {
                d.child(self.menu("user-plus", t.invite_people, show(Dialog::Invite(r.id.clone()))))
            })
            .when(r.encryption == Encryption::NotEncrypted, |d| {
                d.child(self.protection(&r.id).bg(rgb(self.p.panel)).rounded(px(14.)))
            })
    }
    fn welcome(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let greeting = self
            .account()
            .and_then(|a| a.display_name.split_whitespace().next())
            .filter(|name| !name.starts_with('@') && name.chars().count() <= 24)
            .map_or_else(|| t.welcome.to_owned(), |first| t.greeting.replace("{}", first));
        let has_chats = !self.rooms.is_empty() || !self.communities.is_empty();
        let compact = self.height < 500.;
        let mut start = col().w_full().max_w(px(480.)).items_center().gap_4().text_center();
        if !compact {
            start =
                start.child(
                    div().w_full().h(px(134.)).mb_2().rounded(px(28.)).overflow_hidden().child(
                        img("art/terraco.png").size_full().object_fit(ObjectFit::Cover).rounded(px(28.)),
                    ),
                );
        }
        start = start.child(
            col()
                .gap_2()
                .items_center()
                .child(self.title(
                    if has_chats { greeting } else { t.first.to_owned() },
                    if compact { 24. } else { 32. },
                ))
                .child(self.hint(if has_chats { t.welcome_hint } else { t.first_hint }).max_w(px(400.))),
        );
        if has_chats {
            start = start.child(
                self.hit("home-search", t.switcher, show(Dialog::Jump))
                    .mt_2()
                    .w_full()
                    .h(px(52.))
                    .px_4()
                    .gap_3()
                    .rounded(px(16.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(icon("search", 18., p.sub))
                    .child(label(t.find_conversation, 15., p.sub).text_left().flex_1().truncate())
                    .child(pill("Ctrl K", p.sub, p.soft)),
            );
        }
        start = start.child(
            center()
                .flex_wrap()
                .gap_3()
                .mt_1()
                .child(self.primary("square-pen", t.new_chat, show(Dialog::NewChat)).id("empty-new-chat"))
                .child(self.btn("users", t.group, show(Dialog::Group)))
                .child(self.btn("globe", t.community, show(Dialog::Community))),
        );
        if !compact {
            start = start.child(
                self.btn("info", t.quick_guide, Self::open_guide).bg(rgb(p.bg)).text_color(rgb(p.sub)),
            );
        }
        fill().items_center().justify_center().px_5().child(start)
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
        if !self.narrow() && self.open_error.is_none() && self.chat.is_none() {
            return self.welcome();
        }
        let error = self.open_error;
        let mut body = col().items_center().justify_center().flex_1().px_4().gap_4().text_center().child(
            img(if error.is_some() { "art/cloud-off.svg" } else { "art/messages-square.svg" })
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
                d.child(self.bar().child(self.tool("arrow-left", t.back, Self::return_to_list)))
            })
            .child(body)
    }
    fn pane_button(&self, pane: Pane, ic: &str, name: &'static str) -> Button {
        let selected = self.desk.pane == Some(pane);
        self.selectable(format!("panel-open-{ic}"), name, selected, move |s, w, cx| {
            s.toggle_pane(pane, w, cx)
        })
        .justify_center()
        .flex_none()
        .size(px(40.))
        .child(icon(ic, 20., if selected { self.p.accent } else { self.p.sub }))
        .when(self.dialog.is_none(), |d| self.with_tip(d, name.into()))
    }

    pub(super) fn conversation(&self, side: bool, cx: &App) -> Div {
        if !side
            && let Some(id) = self.joining().or_else(|| {
                self.desk.arriving.as_ref().and_then(|(id, _)| {
                    (self.room(id).is_some_and(|r| matches!(r.membership, Membership::Invited { .. }))
                        || self.space(id).is_some_and(|s| matches!(s.membership, Membership::Invited { .. })))
                    .then(|| id.clone())
                })
            })
        {
            let mut view = center().flex_col().gap_3().flex_1().px_4();
            if let Some(space) = self.space(&id) {
                view = view.child(self.community_avatar(space, 76.));
            } else if let Some(room) = self.room(&id) {
                view = view.child(self.room_avatar(room, 76.));
            }
            return view.child(self.title(self.name(&id).to_owned(), 22.).truncate()).child(
                row().gap_2().child(icon("clock", 17., self.p.accent)).child(bold(
                    self.t.joining_room,
                    15.,
                    self.p.accent,
                )),
            );
        }
        if !side && self.desk.arriving.is_some() {
            return center()
                .flex_col()
                .gap_3()
                .flex_1()
                .child(icon("circle-check", 32., self.p.ok))
                .child(self.hint(self.t.syncing_new))
                .child(self.btn("arrow-left", self.t.back, |s, _, _| s.desk.arriving = None));
        }
        let Some(r) = self.current() else {
            if let Some(space) = self.community.as_ref().and_then(|id| self.space(id)) {
                let syncing = self.desk.syncing_channels.as_ref() == Some(&space.id);
                let has_channels = space.categories.iter().any(|c| !c.channels.is_empty());
                return center()
                    .flex_col()
                    .size_full()
                    .gap_3()
                    .relative()
                    .when(self.narrow() && !side, |d| {
                        d.child(
                            self.tool("arrow-left", self.t.back, Self::return_to_list)
                                .absolute()
                                .top_3()
                                .left_3(),
                        )
                    })
                    .child(self.community_avatar(space, 72.))
                    .child(self.title(self.name(&space.id).to_owned(), 22.))
                    .when(!has_channels && syncing, |d| {
                        d.child(
                            row()
                                .gap_2()
                                .child(icon("clock", 17., self.p.accent))
                                .child(self.hint(self.t.syncing_channels)),
                        )
                    })
                    .when(!has_channels && !syncing, |d| {
                        let id = space.id.clone();
                        d.child(self.hint(self.t.no_channels)).when(space.permissions.manage_channels, |d| {
                            d.child(self.primary("plus", self.t.new_channel, show(Dialog::Channel(id))))
                        })
                    })
                    .when(has_channels, |d| d.child(self.hint(self.t.choose_channel)));
            }
            return self.empty();
        };
        if self.open_error.is_some() && self.timeline.is_none() {
            return self.empty();
        }
        let p = self.p;
        let t = self.t;
        let direct = matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Notes { isolated: true });
        let id = r.id.clone();
        let tight = self.small() || side || self.desk.pane.is_some() || self.width < 1100.;
        let compact_tools = self.desk.pane.is_some() && self.width < 1200.;
        if let Membership::Invited { by } = &r.membership {
            let waiting = self
                .requests
                .jobs
                .borrow()
                .iter()
                .any(|j| matches!(&j.cmd,Command::Join(room)|Command::Leave(room) if room==&id));
            return center()
                .flex_col()
                .flex_1()
                .gap_4()
                .px_5()
                .relative()
                .when(self.narrow() && !side, |d| {
                    d.child(self.tool("arrow-left", t.back, Self::return_to_list).absolute().top_3().left_3())
                })
                .child(self.room_avatar(r, if self.height < 470. { 48. } else { 82. }))
                .child(self.title(self.chat_title(r), 23.).text_center().max_w_full().truncate())
                .when_some(by.as_ref(), |d, v| {
                    d.child(
                        self.person_button(v, "invited-by".into()).max_w_full().child(
                            col()
                                .gap_1()
                                .max_w_full()
                                .items_center()
                                .child(bold(t.invited_by.replace("{}", &v.name), 15., p.accent).truncate())
                                .child(label(v.id.to_string(), 13., p.sub).truncate()),
                        ),
                    )
                })
                .child(self.hint(if direct { t.invite_dm } else { t.invite_group }).text_center())
                .child(
                    row()
                        .gap_2()
                        .flex_wrap()
                        .justify_center()
                        .when(waiting, |d| d.opacity(0.55))
                        .child(self.btn("", t.decline, {
                            let room = id.clone();
                            move |s, _, _| {
                                if !waiting {
                                    s.send(Command::Leave(room.clone()))
                                }
                            }
                        }))
                        .child(self.primary("check", t.accept, move |s, _, _| {
                            if !waiting {
                                s.send(Command::Join(id.clone()))
                            }
                        })),
                );
        }
        let in_call = side && self.call.as_ref().is_some_and(|call| call.room == r.id);
        let mut head = self
            .bar()
            .when(in_call, |d| d.h(px(46.)))
            .on_mouse_down(
                gpui_kit::MouseButton::Right,
                context_menu(self.weak.clone(), Dialog::Room(id.clone())),
            )
            .when(self.width < 410., |d| d.gap_1().px_2())
            .when(side, |d| d.px_4())
            .when(self.narrow() && !side, |d| d.child(self.tool("arrow-left", t.back, Self::return_to_list)))
            .when(r.kind.is_chat() && !side, |d| {
                let avatar = self.room_avatar(r, if tight { 32. } else { 44. });
                if let RoomKind::Direct { with, .. } = &r.kind {
                    d.child(self.person_button(with, "dm-face".into()).child(avatar))
                } else {
                    d.child(avatar)
                }
            });
        let waiting = self.platform.kind() != PlatformKind::Windows
            && self.connection == Connection::Online
            && self.desk.network_until == 0
            && self.waiting_on_mutation();
        let server_status = || {
            row().gap_1().min_w_0().child(icon("clock", 14., p.accent)).child(
                label(
                    if tight || r.encryption == Encryption::NotEncrypted {
                        t.waiting_short
                    } else {
                        t.still_waiting
                    },
                    12.,
                    p.accent,
                )
                .truncate()
                .min_w_0(),
            )
        };
        if in_call {
            // The call already displays the room name. Keep protection and
            // pending-send information visible without repeating the header.
            head = head
                .child(bold(t.chat, 15., p.fg).min_w_0().truncate())
                .when(r.encryption == Encryption::Encrypted, |d| {
                    d.child(
                        self.tool("lock-keyhole", t.protected, show(Dialog::Protection(id.clone())))
                            .size(px(30.)),
                    )
                })
                .when(r.encryption == Encryption::NotEncrypted, |d| {
                    d.child(
                        self.hit("call-chat-protection", t.unprotected, show(Dialog::Protection(id.clone())))
                            .gap_1()
                            .min_w_0()
                            .child(icon("lock-keyhole-open", 14., p.accent))
                            .when(!waiting, |d| d.child(bold(t.no_encryption, 12., p.accent).truncate())),
                    )
                })
                .when(waiting, |d| d.child(server_status()))
                .child(space());
        } else {
            let mut title = fill().child(
                row()
                    .gap_1()
                    .child(
                        self.title(self.chat_title(r), if tight { 17. } else { 20. })
                            .truncate()
                            .min_w_0()
                            .id("chat-title")
                            .when_some(
                                match &r.kind {
                                    RoomKind::Direct { with, .. } => Some(with),
                                    _ => None,
                                },
                                |d, with| {
                                    d.cursor_pointer().on_mouse_down(
                                        gpui_kit::MouseButton::Left,
                                        context_menu(self.weak.clone(), Dialog::Person(with.clone(), None)),
                                    )
                                },
                            ),
                    )
                    .when(r.encryption == Encryption::Encrypted && !side, |d| {
                        d.child(
                            self.tool("lock-keyhole", t.protected, show(Dialog::Protection(id.clone())))
                                .size(px(24.)),
                        )
                    }),
            );
            if r.encryption == Encryption::NotEncrypted {
                let status = if tight || waiting { t.no_encryption } else { t.unprotected };
                title = title.child(
                    row()
                        .gap_2()
                        .min_w_0()
                        .child(
                            self.hit("unprotected", status, show(Dialog::Protection(id.clone())))
                                .gap_1()
                                .child(icon("lock-keyhole-open", 14., p.accent))
                                .when(!waiting || !tight, |d| {
                                    d.child(bold(status, 12., p.accent).truncate())
                                }),
                        )
                        .when(waiting, |d| d.child(server_status())),
                )
            } else if waiting {
                title = title.child(server_status())
            } else if let RoomKind::Notes { isolated: true } = r.kind {
                title = title.child(self.hint(t.notes_subtitle).truncate())
            } else if let RoomKind::Direct { with, presence, status } = &r.kind {
                if let Some((state, color)) = self.presence_style(self.contact_presence(&with.id, *presence))
                {
                    title = title.child(
                        row()
                            .gap_2()
                            .min_w_0()
                            .cursor_pointer()
                            .on_mouse_down(
                                gpui_kit::MouseButton::Left,
                                context_menu(self.weak.clone(), Dialog::Person(with.clone(), None)),
                            )
                            .child(presence_label(state, color).flex_none())
                            .when_some(status.as_deref().filter(|_| !tight), |d, message| {
                                d.child(self.hint(message.to_owned()).min_w_0().truncate())
                            }),
                    );
                }
            } else if !tight && let Some(topic) = &r.topic {
                title = title.child(self.hint(topic.to_string()).truncate())
            }
            head = head.child(title);
        }
        if !side && !tight && matches!(r.kind, RoomKind::Group | RoomKind::Text | RoomKind::Announcements) {
            head = head.child(self.pane_button(Pane::Threads, "messages-square", t.threads));
        }
        if !side
            && !compact_tools
            && self.call.is_none()
            && matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Group)
            && r.permissions.join_call
        {
            for cam in [false, true] {
                head = head.child(
                    self.tool(
                        if cam { "video" } else { "phone" },
                        if cam { t.video_call } else { t.call },
                        {
                            let room = r.id.clone();
                            move |s, w, cx| s.start_voice(room.clone(), true, true, cam, w, cx)
                        },
                    )
                    .when(self.width < 410., |d| d.size(px(34.))),
                )
            }
        }
        if !side && !self.small() {
            for (pane, ic, name) in [
                (Pane::Pins, "pin", t.pins),
                (Pane::Members, "users", t.members),
                (Pane::Search, "search", t.search),
            ] {
                if pane == Pane::Members && direct {
                    continue;
                }
                head = head.child(self.pane_button(pane, ic, name).size(px(if tight { 32. } else { 40. })))
            }
        }
        head = head.child(self.tool("ellipsis", t.more, show(Dialog::Room(id.clone()))));
        let weak = self.weak.clone();
        let layout = messages::Layout::for_room(&r.kind);
        let mut area = fill()
            .when(self.wallpaper && !side && layout.bubbles(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(if self.small() { 60. } else { 80. }))
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .overflow_hidden()
                        .bg(rgb(self.art.paper(p)))
                        .child(img(self.art.image()).size_full().object_fit(ObjectFit::Cover)),
                )
            })
            .on_drag_move::<gpui_kit::ExternalPaths>({
                let weak = self.weak.clone();
                move |_, _, cx| {
                    let _ = weak.update(cx, |s, cx| {
                        s.desk.drag_until = s.platform.now_ms() + 500;
                        cx.notify()
                    });
                }
            })
            .on_drop(move |files: &gpui_kit::ExternalPaths, _, cx| {
                let _ = weak.update(cx, |s, cx| {
                    s.desk.drag_until = 0;
                    s.drop_files(files.paths().to_vec(), cx)
                });
            })
            .child(if self.desk.selected_messages.is_empty() { head } else { self.selection_bar(side) });
        let weak = self.weak.clone();
        if self.timeline.is_none() {
            area = area.child(fill().justify_center().gap_4().px_5().when(
                self.slow(|cmd| matches!(cmd,Command::OpenTimeline(room) if room==&id)),
                |d| {
                    d.child(
                        center().gap_2().child(icon("clock", 18., p.sub)).child(self.hint(t.opening_chat)),
                    )
                },
            ))
        } else if self.timeline.as_ref().is_some_and(|tl| {
            tl.items.iter().all(|v| matches!(v, TimelineItem::Day { .. }))
                && matches!(tl.history, History::Complete)
        }) {
            area = area.child(
                center()
                    .flex_1()
                    .on_mouse_down(
                        gpui_kit::MouseButton::Right,
                        context_menu(self.weak.clone(), Dialog::Room(id.clone())),
                    )
                    .child(self.beginning(r)),
            )
        } else {
            use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
            let items = list(self.history.clone(), move |i, _, cx| {
                if let Some(s) = weak.upgrade() {
                    return s.read(cx).item(i, side, layout).into_any_element();
                }
                div().into_any_element()
            })
            .size_full();
            area = area.child(
                fill()
                    .overflow_hidden()
                    .on_mouse_down(
                        gpui_kit::MouseButton::Right,
                        context_menu(self.weak.clone(), Dialog::Room(id.clone())),
                    )
                    .relative()
                    .child(items)
                    .child(
                        div().absolute().inset_0().child(
                            Scrollbar::vertical(&self.history)
                                .id("history-scroll")
                                .viewport_from_layout()
                                .mode(ScrollbarMode::Always)
                                .styles(move |style| {
                                    style
                                        .thumb(|s| s.bg(rgb(p.edge)))
                                        .thumb_hover(|s| s.bg(rgb(p.sub)))
                                        .thumb_active(|s| s.bg(rgb(p.accent)))
                                }),
                        ),
                    )
                    .when(
                        self.desk.scrolled || self.timeline.as_ref().is_some_and(|tl| tl.focus.is_some()),
                        |d| {
                            let below = self.desk.below;
                            let name = if below > 0 {
                                format!("{} · {below}", t.latest)
                            } else {
                                t.latest.to_owned()
                            };
                            d.child(
                                self.hit("latest", name, |s, _, _| s.latest())
                                    .absolute()
                                    .right(px(20.))
                                    .bottom(px(12.))
                                    .size(px(42.))
                                    .rounded_full()
                                    .justify_center()
                                    .border_1()
                                    .border_color(rgb(p.line))
                                    .bg(rgb(p.panel))
                                    .shadow_md()
                                    .child(icon("chevron-down", 23., p.fg))
                                    .when(below > 0, |b| {
                                        b.child(
                                            pill(below.to_string(), INK, SUN)
                                                .absolute()
                                                .top(px(-12.))
                                                .right_0(),
                                        )
                                    }),
                            )
                        },
                    ),
            )
        }
        if let Some(tl) = &self.timeline
            && tl.focus.is_some()
            && matches!(tl.newer, History::Loading | History::Failed(_))
        {
            area = area.child(
                row()
                    .gap_2()
                    .justify_center()
                    .flex_wrap()
                    .flex_none()
                    .bg(rgb(p.bg))
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .pt_2()
                    .map(|d| match &tl.newer {
                        History::Loading => d.child(self.hint(t.loading)),
                        History::Failed(_) => {
                            d.child(self.btn("refresh-cw", t.retry, send(Command::LoadNewer(id.clone()))))
                        }
                        _ => d,
                    }),
            )
        }
        if self.desk.drag_until > 0 && r.permissions.send {
            area = area.child(
                row()
                    .flex_none()
                    .gap_2()
                    .p_4()
                    .mx_3()
                    .rounded(px(14.))
                    .bg(rgb(p.tint))
                    .border_1()
                    .border_color(rgb(p.accent))
                    .justify_center()
                    .child(icon("paperclip", 20., p.accent))
                    .child(bold(t.drop_files, 16., p.accent)),
            )
        }
        if !self.desk.selected_messages.is_empty() {
            return area;
        }
        if let Some(typing) = self.typing_label(r, false) {
            area = area.child(label(typing, 13., p.accent).truncate().px_6().pb_1())
        }
        if r.permissions.send {
            area.children(self.outbox(&r.id, side, layout.bubbles())).child(self.composer_bar(tight, cx))
        } else if matches!(r.kind, RoomKind::Notes { isolated: false }) {
            area.child(col().gap_3().p_4().bg(rgb(p.panel)).child(self.hint(t.notes_warning)).when_some(
                self.account(),
                |d, me| {
                    let command = Command::StartDirect(me.user_id.clone());
                    d.child(self.primary("notebook", t.to_myself, send(command)))
                },
            ))
        } else {
            area.child(
                self.hint(if r.kind == RoomKind::Announcements { t.only_admin } else { t.denied }).p_5(),
            )
        }
    }
    // The command has no MessageId yet. Only the timeline can confirm delivery.
    pub(super) fn has_outgoing(&self, room: &RoomId) -> bool {
        self.requests
            .pending
            .borrow()
            .iter()
            .any(|(id, op)| !self.requests.echoed.contains(id) && op.outgoing(room))
    }
    fn outbox(&self, room: &RoomId, side: bool, bubbles: bool) -> Option<Div> {
        let pending = self.requests.pending.borrow();
        let mut rows: Vec<_> = pending
            .iter()
            .filter(|(id, _)| !self.requests.echoed.contains(id))
            .filter(|(_, op)| op.outgoing(room))
            .collect();
        if rows.is_empty() && self.desk.preparing.as_ref() != Some(room) {
            return None;
        }
        rows.sort_unstable_by_key(|(id, _)| id.0);
        let p = self.p;
        let t = self.t;
        let narrow = side || self.small();
        let previews = self.requests.previews.borrow();
        let small = self.compact_rows(side);
        let avatar = if small { 32. } else { 40. };
        let now = self.platform.now_ms();
        let mut grouped = self
            .timeline
            .as_ref()
            .and_then(|tl| tl.items.last())
            .is_some_and(|v| messages::continues_header(v, now));
        let mut stack = col()
            .flex_none()
            .when(bubbles, |d| d.items_end())
            .gap_1()
            .px(px(if narrow { 18. } else { 44. }))
            .pb(px(if side { 34. } else { 38. }));
        if rows.len() > 2 {
            stack = stack.child(self.hint(format!("{} · {}", t.sending, rows.len())))
        }
        for (id, op) in rows.iter().skip(rows.len().saturating_sub(2)) {
            let mut bubble = col()
                .gap_1()
                .min_w_0()
                .when(bubbles, |d| {
                    d.items_end()
                        .max_w(px(if narrow { 248. } else { 520. }))
                        .rounded(px(18.))
                        .rounded_br(px(5.))
                        .bg(rgb(p.mine))
                        .py(px(10.))
                        .px_4()
                })
                .when(!bubbles, |d| d.flex_1());
            let header_status =
                !bubbles && !grouped && !small && matches!(op, Pending::Post(_, d) if d.file.is_none());
            if !bubbles
                && !grouped
                && let Some(a) = self.account()
            {
                bubble = bubble.child(
                    row()
                        .gap_2()
                        .child(
                            bold(
                                a.display_name.to_string(),
                                if small { 14. } else { 16. },
                                author_color(p, a.user_id.as_str()),
                            )
                            .min_w_0()
                            .truncate(),
                        )
                        .child(label(self.time(now), 12., p.sub))
                        .when(header_status, |d| {
                            d.child(icon("clock", 14., p.sub)).child(label(t.sending, 12., p.fg))
                        }),
                )
            }
            let mut state = t.sending;
            match op {
                Pending::Post(_, draft) => {
                    if let Some(file) = &draft.file {
                        if let Some(preview) = previews.get(id) {
                            bubble = bubble.child(
                                div()
                                    .w(px(156.))
                                    .h(px(88.))
                                    .overflow_hidden()
                                    .rounded(px(10.))
                                    .child(self.upload_image(preview)),
                            )
                        } else {
                            bubble = bubble.child(
                                row()
                                    .gap_2()
                                    .child(icon("paperclip", 18., p.fg))
                                    .child(bold(file.file_name.to_string(), 14., p.fg).truncate()),
                            )
                        }
                        state = t.sending_file
                    }
                    if !draft.text.is_empty() {
                        let text = match spoiler::display(&draft.text, false) {
                            Cow::Borrowed(_) => draft.text.clone(),
                            Cow::Owned(preview) => preview.into(),
                        };
                        bubble = bubble.child(label(text, 16., p.fg).truncate())
                    }
                }
                Pending::Voice(_, rec, _) => {
                    bubble = bubble.child(row().gap_2().child(icon("mic", 18., p.fg)).child(bold(
                        format!("{} · {}", t.voice, duration(rec.duration_ms)),
                        15.,
                        p.fg,
                    )))
                }
                _ => continue,
            }
            if !header_status {
                bubble = bubble.child(
                    row()
                        .gap_1()
                        .when(bubbles, |d| d.child(label(self.time(now), 12., p.sub)))
                        .child(icon("clock", 14., p.sub))
                        .child(label(state, 12., p.fg)),
                );
            }
            stack = stack.child(if bubbles {
                bubble.opacity(0.73)
            } else {
                row()
                    .gap_3()
                    .items_start()
                    .opacity(0.73)
                    .child(if !grouped && let Some(a) = self.account() {
                        self.avatar(a.user_id.as_str(), &a.display_name, a.avatar.as_ref(), avatar)
                    } else {
                        div().flex_none().w(px(avatar))
                    })
                    .child(bubble)
            });
            grouped = true;
        }
        if self.desk.preparing.as_ref() == Some(room) {
            stack = stack.child(row().gap_2().child(icon("mic", 18., p.fg)).child(self.hint(t.sending)))
        }
        Some(stack)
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
                    s.restore(next, w, cx);
                    s.draft_changed();
                    s.composer.update(cx, |i, cx| i.focus(w, cx))
                }
            }))
        }
        if let Compose::RestoredReply(event) = &self.compose {
            let event = event.clone();
            wrap = wrap.child(
                row()
                    .p_2()
                    .gap_2()
                    .rounded(px(10.))
                    .bg(rgb(p.panel))
                    .child(self.btn("reply", t.draft_reply, move |s, _, _| s.jump(event.clone())).flex_1())
                    .child(self.tool("x", t.cancel, |s, w, cx| s.cancel_compose(w, cx))),
            );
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
                            .child(bold(
                                if matches!(self.compose, Compose::Edit(..)) {
                                    messages::edit_label(m, t).to_owned()
                                } else {
                                    m.sender.name.to_string()
                                },
                                14.,
                                p.fg,
                            ))
                            .child(self.hint(self.summary(m)).truncate()),
                    )
                    .child(self.tool("x", t.cancel, |s, w, cx| s.cancel_compose(w, cx))),
            )
        }
        if let Some(file) = &self.attachment {
            let remove = self
                .tool("x", t.discard, |s, _, cx| {
                    let next = if s.desk.extra.is_empty() { None } else { Some(s.desk.extra.remove(0)) };
                    s.set_attachment(next, cx)
                })
                .id("discard-file");
            let name = file.file_name.to_string();
            let size = file_size(file.bytes.len() as u64);
            let card = if let Some(image) = &self.attachment_preview {
                let h = if tight || self.height < 720. { 74. } else { 96. };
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
                                fill()
                                    .gap_1()
                                    .child(bold(name, 15., p.fg).truncate())
                                    .child(self.hint(size))
                                    .child(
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
                    .child(self.hint(size))
                    .child(remove)
            };
            wrap = wrap.child(card);
            if !self.desk.extra.is_empty() {
                wrap = wrap.child(col().id("extra-files").max_h(px(105.)).overflow_y_scroll().children(
                    self.desk.extra.iter().enumerate().map(|(i, file)| {
                        row()
                            .flex_none()
                            .gap_2()
                            .child(icon("paperclip", 16., p.sub))
                            .child(self.hint(file.file_name.to_string()).truncate().flex_1())
                            .child(self.hint(file_size(file.bytes.len() as u64)))
                            .child(
                                self.tool("x", t.discard, move |s, _, _| {
                                    s.desk.extra.remove(i);
                                })
                                .size(px(32.))
                                .id(("remove", i)),
                            )
                    }),
                ))
            }
        }
        let mut bar = row()
            .min_h(px(if tight { 52. } else { 64. }))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(if self.composer_focused { p.focus } else { p.line }))
            .px_2()
            .gap_1()
            .rounded(px(18.));
        if let Some(i) = self.desk.failed_voice.iter().position(|v| Some(&v.0) == self.chat.as_ref()) {
            wrap = wrap.child(self.btn("refresh-cw", t.record_failed, move |s, _, _| {
                let (id, rec, reply) = s.desk.failed_voice.remove(i);
                s.send_recording(id, rec, reply)
            }))
        }
        let recording = self.recorder.is_some() && self.desk.recording == self.chat;
        if self.recording_pending.is_some() {
            return wrap.child(
                bar.child(icon("mic", 18., p.accent))
                    .child(label(t.mic_request, 14., p.fg).truncate().flex_1().min_w_0())
                    .child(self.btn("", t.cancel, |s, _, _| s.cancel_mic_request())),
            );
        }
        if let Some(rec) = self.recorder.as_ref().filter(|_| recording) {
            bar = bar
                .child(self.tool("trash-2", t.cancel, |s, _, _| s.cancel_recorder()))
                .child(self.recording_tools())
                .child(self.recording_wave(rec.elapsed_ms(), rec.paused()))
        } else {
            if self.desk.formatting {
                wrap = wrap.child(self.format_bar(false, false));
            }
            let editing = matches!(self.compose, Compose::Edit(..));
            if !editing {
                bar = bar.child(self.tool("plus", t.chat_add, show(Dialog::AddToChat)))
            }
            bar = bar
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            Textarea::new(&self.composer)
                                .context_menu({
                                    let weak = self.weak.clone();
                                    move |menu, w, cx| {
                                        Self::text_context(&weak, None, w, cx);
                                        menu
                                    }
                                })
                                .appearance(false)
                                .bordered(false),
                        )
                        .id("composer-input")
                        .test_support(),
                )
                .when(!tight || editing, |d| {
                    let color = if self.desk.formatting { p.accent } else { p.sub };
                    d.child(self.tinted_tool("type", t.format_text, color, |s, w, cx| {
                        s.desk.formatting = !s.desk.formatting;
                        s.composer.update(cx, |i, cx| i.focus(w, cx));
                    }))
                })
                .child(self.tool("smile", t.emoji, show(Dialog::Emoji)))
        }
        let ready =
            recording || self.attachment.is_some() || !self.composer.read(cx).value().trim().is_empty();
        if !ready && matches!(self.compose, Compose::Edit(..)) {
            return wrap.child(bar);
        }
        if !ready && let Some(id) = &self.desk.recording {
            let id = id.clone();
            return wrap.child(bar.child(
                self.tool("mic", t.recording, move |s, w, cx| s.choose_destination(id.clone(), w, cx)),
            ));
        }
        wrap.children(self.suggestion_view(cx)).child(
            bar.child(
                self.tinted_tool(
                    if ready { "send-horizontal" } else { "mic" },
                    if ready { t.send } else { t.record },
                    INK,
                    move |s, w, cx| if ready { s.post(w, cx) } else { s.record(w, cx) },
                )
                .size(px(if tight { 34. } else { 40. }))
                .rounded_full()
                .bg(rgb(SUN)),
            ),
        )
    }
}
