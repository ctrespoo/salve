use super::*;

pub(super) fn active(w: &Window) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = w;
        web_sys::window()
            .and_then(|w| w.document())
            .is_some_and(|d| !d.hidden() && d.has_focus().unwrap_or(false))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        w.is_window_active()
    }
}
// A paginação pode chegar sem um quadro intermediário de carregamento.
// Uma mensagem ao vivo durante a busca não deve deslocar a âncora.
pub(super) fn prepended(old: &Timeline, new: &Timeline) -> bool {
    let Some(delta) = new.items.len().checked_sub(old.items.len()).filter(|n| *n > 0) else { return false };
    if let Some((index, id)) = old.items.iter().enumerate().find_map(|(i, v)| match v {
        TimelineItem::Message(m) => Some((i, &m.id)),
        _ => None,
    }) {
        return matches!(new.items.get(index+delta),Some(TimelineItem::Message(m)) if m.id==*id);
    }
    matches!(old.history, History::Loading)
}
impl MediaCache {
    fn fail(&mut self, id: MediaId) {
        self.requested.get_mut().remove(&id);
        self.failed.insert(id);
    }
    fn insert(&mut self, id: MediaId, bytes: &[u8], cx: &mut App) {
        let fmt = match image::guess_format(bytes) {
            Ok(image::ImageFormat::Png) => ImageFormat::Png,
            Ok(image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
            Ok(image::ImageFormat::Gif) => ImageFormat::Gif,
            Ok(image::ImageFormat::WebP) => ImageFormat::Webp,
            _ => return self.fail(id),
        };
        let Ok((width, height)) = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .and_then(|r| r.into_dimensions().map_err(std::io::Error::other))
        else {
            return self.fail(id);
        };
        let size =
            bytes.len().saturating_add((width as usize).saturating_mul(height as usize).saturating_mul(4));
        const LIMIT: usize = 128 * 1024 * 1024;
        if size > LIMIT {
            return self.fail(id);
        }
        self.requested.get_mut().remove(&id);
        while self.bytes + size > LIMIT {
            let Some(key) = self
                .pictures
                .iter()
                .filter(|(_, v)| v.used.get().saturating_add(1) < self.generation)
                .min_by_key(|(_, v)| v.used.get())
                .map(|(k, _)| k.clone())
            else {
                return self.fail(id);
            };
            if let Some(old) = self.pictures.remove(&key) {
                self.bytes -= old.size;
                gpui_kit::ImageSource::Image(old.image).remove_asset(cx)
            }
        }
        self.bytes += size;
        self.pictures.insert(
            id,
            Picture {
                image: Arc::new(Image::from_bytes(fmt, bytes.to_vec())),
                size,
                used: Cell::new(self.generation),
            },
        );
    }
    pub(super) fn clear(&mut self, cx: &mut App) {
        for (_, v) in self.pictures.drain() {
            gpui_kit::ImageSource::Image(v.image).remove_asset(cx)
        }
        *self = Self::default()
    }
}
impl Salve {
    pub(super) fn retry_picture(&self, id: &MediaId) -> Div {
        let key = id.clone();
        col().gap_2().items_center().child(self.hint(self.t.media_failed)).child(self.btn(
            "refresh-cw",
            self.t.retry,
            move |s, _, _| {
                s.media.failed.remove(&key);
            },
        ))
    }
}
impl Salve {
    // Depois do layout, inclusive ao voltar de um diálogo ou rolar até o fim.
    pub(super) fn read_visible(&mut self, w: &Window) {
        let Some(r) = self.current() else { return };
        if r.unread == 0 {
            self.read_marker = None;
            return;
        }
        if !self.chat_visible()
            || self.open_error.is_some()
            || !active(w)
            || r.membership != Membership::Joined
        {
            return;
        }
        let Some(t) = &self.timeline else { return };
        let Some(last) = t.items.last() else { return };
        let stamp = match last {
            TimelineItem::Message(m) => m.timestamp_ms,
            TimelineItem::Notice { timestamp_ms, .. } | TimelineItem::Day { timestamp_ms } => *timestamp_ms,
            TimelineItem::NewMessages => return,
        };
        if r.latest.as_ref().is_some_and(|v| v.timestamp_ms > stamp) {
            return;
        }
        let bounds = self.history.viewport_bounds();
        // Sem âncora explícita, ListAlignment::Bottom posiciona o cursor após o último item.
        let bottom = self.history.logical_scroll_top().item_ix == self.history.item_count();
        let visible = self
            .history
            .bounds_for_item(t.items.len())
            .is_some_and(|end| end.bottom() <= bounds.bottom() + px(1.) && end.bottom() > bounds.top());
        if bounds.size.height <= px(0.) || !(bottom || visible) {
            return;
        }
        let key = (r.id.clone(), r.unread, stamp);
        if self.read_marker.as_ref() != Some(&key) {
            self.send(Command::MarkRead(r.id.clone()));
            self.read_marker = Some(key)
        }
    }
}
impl Salve {
    pub(super) fn event(&mut self, e: Event, w: &mut Window, cx: &mut Cx) {
        match e {
            Event::Session(state) => {
                let was_signed_in = self.account().is_some();
                self.unreadable_session = matches!(self.session, SessionState::Restoring)
                    && matches!(&state, SessionState::SignedOut {reason: Some(f)} if f.kind == FailureKind::Storage);
                self.session = state;
                match self.session.clone() {
                    SessionState::SignedOut { reason } => {
                        if was_signed_in {
                            self.reset(w, cx)
                        } else {
                            if matches!(self.dialog, Some(Dialog::Waiting)) {
                                self.close(w, cx)
                            }
                            for key in [Field::Password, Field::Token, Field::Key] {
                                self.set(key, "", w, cx)
                            }
                        }
                        if self.provider.is_none() {
                            self.send(Command::DiscoverProvider { server: self.server.clone() })
                        }
                        self.error = reason.map(|v| v.kind).filter(|_| !self.unreadable_session)
                    }
                    SessionState::WaitingBrowser { ref url } => {
                        self.browser_opened = self.platform.kind() == PlatformKind::Windows;
                        if self.browser_opened {
                            self.platform.open_url(url)
                        }
                        self.show(Dialog::Waiting, w, cx)
                    }
                    SessionState::SignedIn(_) => {
                        if !was_signed_in {
                            self.close(w, cx);
                        }
                        self.set(Field::Password, "", w, cx);
                        self.set(Field::Token, "", w, cx);
                    }
                    SessionState::Restoring | SessionState::SigningIn => {}
                }
            }
            Event::Connection(v) => {
                if v == Connection::Online && self.connection != v {
                    self.media.failed.clear()
                }
                self.connection = v
            }
            Event::Security(v) => self.security = Some(v),
            Event::Verification(v) => {
                self.verification = v;
                if self.verification.is_some() {
                    self.show(Dialog::Verify, w, cx)
                } else if matches!(self.dialog, Some(Dialog::Verify)) {
                    self.close(w, cx)
                }
            }
            Event::Rooms(rooms) => {
                if self.chat.as_ref().is_some_and(|id| !rooms.iter().any(|r| &r.id == id && r.unread > 0)) {
                    self.read_marker = None;
                }
                let old = self.current().map(|r| (r.id.clone(), r.membership.clone()));
                if self.rooms.is_empty()
                    && !rooms.is_empty()
                    && self.narrow()
                    && self.chat.is_none()
                    && self.page == Page::Chat
                {
                    self.drawer = true;
                }
                self.rooms = rooms;
                if let Some((id, member)) = old {
                    if self.room(&id).is_none() {
                        self.select_chat(None, w, cx)
                    } else if matches!(member, Membership::Invited { .. })
                        && self.room(&id).is_some_and(|r| r.membership == Membership::Joined)
                    {
                        self.send(Command::OpenTimeline(id))
                    }
                }
                if self.chat.is_none()
                    && self.community.is_none()
                    && !self.narrow()
                    && let Some(room) = self
                        .rooms
                        .iter()
                        .find(|r| matches!(r.kind, RoomKind::Direct { .. } | RoomKind::Group))
                {
                    self.select_chat(Some(room.id.clone()), w, cx)
                }
            }
            Event::Communities(v) => {
                self.communities = v;
                if self.community.as_ref().is_some_and(|id| self.space(id).is_none()) {
                    self.home(w, cx);
                    return;
                }
                if let Some(id) = &self.chat
                    && self.space(id).is_some()
                {
                    self.choose_space(id.clone(), w, cx)
                }
            }
            Event::Members { room, members } => {
                if self.page == Page::Members(room) {
                    self.members = Some(members)
                }
            }
            Event::Timeline(t) => {
                if self.chat.as_ref() == Some(&t.room) {
                    self.raw_history = Some(t.clone());
                    let t = messages::project(t, self.expanded_activity);
                    self.open_error = None;
                    if let Some(old) = self.timeline.as_ref() {
                        let before = old.items.len();
                        let after = t.items.len();
                        if before != after {
                            if after > before && prepended(old, &t) {
                                let top = self.history.logical_scroll_top();
                                self.history.splice(1..1, after - before);
                                if top.item_ix == 0 && before > 0 {
                                    self.history.scroll_to(gpui_kit::ListOffset {
                                        item_ix: after - before
                                            + 1
                                            + old
                                                .items
                                                .iter()
                                                .position(|v| matches!(v, TimelineItem::Message(_)))
                                                .unwrap_or(0),
                                        offset_in_item: px(0.),
                                    });
                                }
                            } else {
                                self.history
                                    .splice(before.min(after) + 1..before + 1, after.saturating_sub(before));
                            }
                        }
                    } else {
                        self.history.reset(t.items.len() + 1)
                    }

                    if let Some(m) = t.items.iter().rev().find_map(|i| match i {
                        TimelineItem::Message(m) => Some(m),
                        _ => None,
                    }) && m.mine
                    {
                        self.receipts.insert(t.room.clone(), (m.timestamp_ms, m.delivery.clone()));
                    } else {
                        self.receipts.remove(&t.room);
                    }
                    self.last_locked = t.items.iter().rposition(messages::locked);
                    self.timeline = Some(t);
                }
            }
            Event::Notify(n) => {
                if self.room(&n.room).is_some_and(|r| r.muted) {
                    return;
                }
                if active(w) && self.chat.as_ref() == Some(&n.room) && self.chat_visible() {
                    self.read_marker = None;
                    return;
                }
                let now = self.platform.now_ms();
                if now - self.last_message >= 800 {
                    self.play(Sound::Message);
                    self.last_message = now;
                }
                if self.notify && !active(w) {
                    self.platform.notify(
                        &n.room_name,
                        &format!("{} · {}", n.sender.name, self.preview_text(&n.content)),
                    )
                }
            }
            Event::CallNotAnswered { room, reason } => self.unanswered = Some((room, reason)),
            Event::Call(call) => self.call_changed(call, w, cx),
            Event::IncomingCall(v) => {
                if let Some(call) = &v
                    && self.incoming.as_ref() != Some(call)
                    && self.notify
                    && !active(w)
                {
                    self.platform.notify(self.t.incoming, &call.from.name)
                }
                self.incoming = v;
                if self.incoming.is_some() {
                    self.show(Dialog::Incoming, w, cx)
                } else if matches!(self.dialog, Some(Dialog::Incoming)) {
                    self.close(w, cx)
                }
                self.ringing()
            }
            Event::SharePicker(picker) => self.refresh_picker(picker, cx),
            Event::MediaDevices(v) => self.devices = v,
            Event::Finished { request, result } => {
                let Some(pending) = self.requests.finish(request) else { return };
                match result {
                    Ok(v) => self.outcome(pending, v, w, cx),
                    Err(f) => match pending {
                        Pending::Media(id) => self.media.fail(id),
                        Pending::Open(room) => {
                            if self.chat.as_ref() == Some(&room) {
                                self.open_error = Some(f.kind)
                            }
                        }
                        Pending::Post(room, draft) => {
                            self.failed_post(room, draft, w, cx);
                            self.error = Some(f.kind)
                        }
                        _ => self.error = Some(f.kind),
                    },
                }
            }
        }
    }

    fn reset(&mut self, w: &mut Window, cx: &mut Cx) {
        self.close(w, cx);
        self.requests.pending.borrow_mut().clear();
        self.unanswered = None;
        self.stream_ended = false;
        self.chat = None;
        self.community = None;
        self.page = Page::Chat;
        self.drafts.clear();
        self.failed_posts.clear();
        self.read_marker = None;
        self.receipts.clear();
        self.rooms = Arc::default();
        self.communities = Arc::default();
        self.members = None;
        self.security = None;
        self.verification = None;
        self.timeline = None;
        self.raw_history = None;
        self.call = None;
        self.incoming = None;
        self.ringing();
        self.platform.player().pause();
        self.cancel_recorder();
        self.media.clear(cx);
        self.compose = Compose::New;
        self.set_attachment(None, cx);
        self.composer.update(cx, |i, cx| i.set_value(String::new(), w, cx));
        for key in self.fields.keys() {
            self.set(*key, "", w, cx)
        }
    }

    fn outcome(&mut self, op: Pending, v: Outcome, w: &mut Window, cx: &mut Cx) {
        match v {
            Outcome::Done => match op {
                Pending::Recovery if matches!(self.dialog, Some(Dialog::Recover)) => self.close(w, cx),
                Pending::Deafen(v) => self.deafened = v,
                Pending::Post(room, _) if self.chat.as_ref() == Some(&room) => self.history.scroll_to_end(),
                _ => {}
            },
            Outcome::Provider(p) => {
                self.server = p.server.clone();
                self.user_hint(w, cx);
                self.provider = Some(p);
                if matches!(
                    self.error,
                    Some(FailureKind::ProviderNotFound | FailureKind::ProviderUnsupported)
                ) {
                    self.error = None;
                }
            }
            Outcome::Room(_) | Outcome::Link(_)
                if !matches!(op, Pending::Navigate(_)) || matches!(self.dialog, Some(Dialog::Key(_))) => {}
            Outcome::Room(id) => {
                self.close(w, cx);
                if self.space(&id).is_some() {
                    self.choose_space(id, w, cx)
                } else {
                    let Pending::Navigate(parent) = op else { return };
                    self.community = parent.or_else(|| {
                        self.communities
                            .iter()
                            .find(|s| s.categories.iter().any(|cat| cat.channels.iter().any(|c| c.id == id)))
                            .map(|s| s.id.clone())
                    });
                    self.open_chat(id, w, cx)
                }
            }
            Outcome::People(v) => {
                self.form.people = v;
                self.form.searched = true;
            }
            Outcome::RecoveryKey(key) => self.show(Dialog::Key(key), w, cx),
            Outcome::Link(link) => self.show(Dialog::Link(link), w, cx),
            Outcome::Media(bytes) => match op {
                Pending::Media(id) => {
                    self.media.insert(id, &bytes, cx);
                }
                Pending::Save(media) => {
                    let save = self.platform.save_file(Upload {
                        file_name: media.file_name,
                        mime: media.mime,
                        bytes,
                    });
                    cx.spawn(async move |this, cx| {
                        if let Err(e) = save.await {
                            let _ = this.update(cx, |s, cx| {
                                s.error = Some(e.kind);
                                cx.notify()
                            });
                        }
                    })
                    .detach()
                }
                Pending::Play(media, video) => {
                    let player = self.platform.player();
                    if video {
                        player.open_video(media.id.as_str(), &media.mime, bytes)
                    } else {
                        let position = player
                            .status()
                            .filter(|s| {
                                s.id.as_ref() == media.id.as_str() && Some(s.position_ms) < media.duration_ms
                            })
                            .map_or(0, |s| s.position_ms);
                        player.play_audio(media.id.as_str(), &media.mime, bytes, position)
                    }
                }
                _ => {}
            },
        }
    }
    pub(super) fn picture(&self, id: &MediaId) -> Option<Arc<Image>> {
        if let Some(img) = self.media.pictures.get(id) {
            img.used.set(self.media.generation);
            return Some(img.image.clone());
        }
        if !self.media.failed.contains(id) && self.media.requested.borrow_mut().insert(id.clone()) {
            self.request(Command::LoadMedia(id.clone()), Pending::Media(id.clone()));
        }
        None
    }
    pub(super) fn failure(&self, e: FailureKind) -> String {
        use FailureKind::*;
        let t = self.t;
        match e {
            Offline => t.offline,
            ProviderNotFound => t.provider_missing,
            ProviderUnsupported => t.provider_old,
            WrongCredentials => t.wrong_login,
            AccountDisabled => t.disabled,
            UserNameTaken => t.taken,
            InvalidUserName => t.invalid,
            WeakPassword => t.weak,
            RegistrationClosed => t.closed,
            RegistrationTokenInvalid => t.bad_token,
            SessionExpired => t.expired,
            Cancelled => t.cancelled,
            RateLimited { retry_after_secs: Some(n) } => return t.wait_seconds.replace("{}", &n.to_string()),
            RateLimited { retry_after_secs: None } => t.wait,
            PermissionDenied => t.denied,
            NotFound => t.missing,
            FileTooLarge { limit_bytes: Some(n) } => {
                return format!("{} {:.1} MB", t.too_large, n as f64 / 1e6);
            }
            FileTooLarge { limit_bytes: None } => t.too_large,
            WrongRecoveryKey => t.wrong_key,
            VerificationMismatch => t.mismatch,
            CallsUnavailable => t.no_calls,
            MicrophoneDenied => t.no_mic,
            CameraDenied => t.no_camera,
            CaptureDenied => t.no_capture,
            DeviceNotFound => t.no_device,
            ShareSourceClosed => t.source_closed,
            ConnectionLost => t.lost,
            Storage => t.storage,
            Unexpected => t.unexpected,
        }
        .to_owned()
    }
    pub(super) fn error_bar(&self, e: FailureKind) -> Div {
        row()
            .flex_none()
            .bg(rgb(self.p.risk))
            .px_4()
            .gap_2()
            .child(icon("circle-alert", 18., self.p.bad))
            .child(label(self.failure(e), 14., self.p.bad).flex_1().min_w_0())
            .child(self.tool("x", self.t.close, |s, _, _| s.error = None))
    }
    pub(super) fn play(&self, s: Sound) {
        if !self.muted.contains(&s) && self.ring.is_none() {
            self.platform.play_sound(s)
        }
    }
    pub(super) fn ringing(&mut self) {
        let next = if self.incoming.is_some() {
            Some(Sound::IncomingCall)
        } else if self.call.as_ref().is_some_and(|c| c.phase == CallPhase::Ringing) {
            Some(Sound::Calling)
        } else {
            None
        };
        let next = next.filter(|s| !self.muted.contains(s));
        if self.ring != next {
            if let Some(old) = self.ring.take() {
                self.platform.stop_sound(old)
            }
            if let Some(sound) = next {
                if let Some((preview, _)) = self.preview_sound.take() {
                    self.platform.stop_sound(preview)
                }
                self.platform.play_sound(sound)
            }
            self.ring = next;
        }
    }
}
