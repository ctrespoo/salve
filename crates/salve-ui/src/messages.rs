use super::*;
use chat::duration;

pub(super) struct Links(pub Rc<dyn Platform>);
impl gpui_kit::Global for Links {}
fn allowed(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    if rest.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" | "http" => rest.strip_prefix("//").is_some_and(|s| !s.is_empty() && !s.starts_with('/')),
        "matrix" => true,
        _ => false,
    }
}
fn markdown(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for token in text.split_inclusive(char::is_whitespace) {
        let url = token.trim_end_matches(|c: char| c.is_whitespace() || ".,;!?".contains(c));
        if allowed(url) && !url.contains(['<', '>']) {
            result.push('<');
            result.push_str(url);
            result.push('>');
            result.push_str(&token[url.len()..])
        } else {
            result.push_str(token)
        }
    }
    result
}
fn setup(item: &TimelineItem) -> bool {
    matches!(
        item,
        TimelineItem::Notice {
            notice: Notice::Created
                | Notice::Joined
                | Notice::RoomRenamed(_)
                | Notice::TopicChanged(_)
                | Notice::EncryptionEnabled
                | Notice::ProfileChanged,
            ..
        }
    )
}
pub(super) fn locked(item: &TimelineItem) -> bool {
    matches!(item,TimelineItem::Message(m) if m.body==Body::Undecryptable)
}
pub(super) fn project(t: Arc<Timeline>, expanded: bool) -> Arc<Timeline> {
    let last_message = t.items.iter().rposition(|v| matches!(v, TimelineItem::Message(_)));
    let trailing_marker = |i, v: &TimelineItem| {
        matches!(v, TimelineItem::NewMessages) && last_message.is_none_or(|last| i > last)
    };
    if !t.items.iter().enumerate().any(|(i, v)| locked(v) || setup(v) || trailing_marker(i, v)) {
        return t;
    }
    let mut items = Vec::new();
    for (i, item) in t.items.iter().enumerate() {
        if trailing_marker(i, item) {
            continue;
        }
        if let Some(prev) = items.last_mut()
            && ((locked(prev) && locked(item)) || (!expanded && setup(prev) && setup(item)))
        {
            *prev = item.clone()
        } else {
            items.push(item.clone())
        }
    }
    Arc::new(Timeline {
        items: items.into(),
        room: t.room.clone(),
        typing: t.typing.clone(),
        history: t.history.clone(),
    })
}
fn consecutive(previous: &TimelineItem, current: &Message) -> bool {
    let TimelineItem::Message(before) = previous else {
        return false;
    };
    before.sender.id == current.sender.id
        && !current.edited
        && !before.edited
        && (!current.mine
            || (before.delivery == current.delivery
                && matches!(current.delivery, Delivery::Sent | Delivery::Read { .. })))
        && (0..300_000).contains(&current.timestamp_ms.saturating_sub(before.timestamp_ms))
}

impl Salve {
    fn activity(&self, idx: usize) -> impl IntoElement {
        self.btn(
            if self.expanded_activity { "chevron-up" } else { "chevron-down" },
            if self.expanded_activity { self.t.less_activity } else { self.t.activity },
            |s, _, _| {
                s.expanded_activity = !s.expanded_activity;
                if let Some(t) = &s.raw_history {
                    let visible = project(t.clone(), s.expanded_activity);
                    s.history.reset(visible.items.len() + 1);
                    s.last_locked = visible.items.iter().rposition(locked);
                    s.timeline = Some(visible)
                }
            },
        )
        .id(("activity", idx))
        .text_color(rgb(self.p.sub))
        .bg(rgb(self.p.panel))
        .rounded_full()
    }
    pub(super) fn unlock(&self) -> Div {
        let t = self.t;
        let p = self.p;
        col()
            .max_w(px(510.))
            .rounded(px(20.))
            .bg(rgb(p.panel))
            .p_5()
            .gap_3()
            .child(icon("lock-keyhole", 26., p.accent))
            .child(self.title(t.old_messages, 20.))
            .child(self.hint(t.unlock_help))
            .child(self.primary(
                "shield-check",
                t.verify_elsewhere,
                send(Command::StartVerification { with: VerificationTarget::OwnDevices }),
            ))
            .child(self.btn("key-round", t.use_key, show(Dialog::Recover)))
    }
    pub(super) fn item(&self, index: usize, side: bool, direct: bool) -> Div {
        let Some(tl) = &self.timeline else { return div() };
        let p = self.p;
        let t = self.t;
        let inset = if side || self.small() { 18. } else { 44. };
        let mut item = col().w_full().px(px(inset)).py(px(if direct { 6. } else { 11. }));
        if index == 0 {
            let action = send(Command::LoadOlder(tl.room.clone()));
            return item.items_center().child(match &tl.history {
                History::Idle => div().child(self.btn("", t.older, action)),
                History::Loading => self.hint(t.loading),
                History::Failed(f) => col().child(self.hint(self.failure(f.kind))).child(self.btn(
                    "refresh-cw",
                    t.retry,
                    action,
                )),
                History::Complete => div(),
            });
        }
        let Some(entry) = tl.items.get(index - 1) else { return div() };
        if setup(entry) && !self.expanded_activity {
            let mut d = col().gap_3().items_center();
            if !direct
                && index <= 2
                && let Some(r) = self.current()
            {
                d = d
                    .child(img("arte/messages-square.svg").w(px(148.)).h(px(110.)))
                    .child(self.title(t.welcome_room.replace("{}", &self.chat_title(r)), 22.).text_center())
                    .child(self.hint(t.first_message))
            }
            return item.items_center().child(d.child(self.activity(index)));
        }
        if locked(entry) {
            if self.last_locked == Some(index - 1) {
                return item.items_center().child(self.unlock());
            }
            return item.child(self.hint(t.hidden_history));
        }
        match entry {
            TimelineItem::Day { timestamp_ms } => item.child(self.divider(&self.day(*timestamp_ms), p.sub)),
            TimelineItem::NewMessages => item.child(self.divider(t.new_messages, p.accent)),
            TimelineItem::Notice { who, notice, .. } => {
                let (template, extra) = match notice {
                    Notice::Created => (t.created, ""),
                    Notice::Joined => (t.joined, ""),
                    Notice::Left => (t.left, ""),
                    Notice::Invited(v) => (t.did_invite, v.name.as_ref()),
                    Notice::Removed(v) => (t.removed, v.name.as_ref()),
                    Notice::Banned(v) => (t.did_ban, v.name.as_ref()),
                    Notice::RoomRenamed(n) => (t.renamed, n.as_ref()),
                    Notice::TopicChanged(n) => (t.changed, n.as_ref()),
                    Notice::EncryptionEnabled => (t.secured, ""),
                    Notice::CallStarted => (t.started, ""),
                    Notice::ProfileChanged => (t.profile_changed, ""),
                };
                item.when(setup(entry) && (index == 1 || !setup(&tl.items[index - 2])), |d| {
                    d.child(self.activity(index))
                })
                .child(self.hint(format!("{} {extra}", template.replace("{}", &who.name))))
            }
            TimelineItem::Message(m) => {
                let small = side || self.small();
                let mut inner = col().gap_1();
                if index == tl.items.len() {
                    item = item.pb(px(if side { 34. } else { 38. }))
                }
                let color = author_color(p, m.sender.id.as_str());
                let scale = f32::from(self.scale) / 100.;
                let size = (if small { 14. } else { 16. }) * scale;
                let compact_status = matches!(m.delivery, Delivery::Read { .. } | Delivery::Sent);
                let overlay = direct
                    && matches!(&m.body, Body::Image(media)|Body::Video(media) if media.caption.is_none() && self.media.pictures.contains_key(media.thumbnail.as_ref().unwrap_or(&media.id)))
                    && (!m.mine || compact_status);
                let grouped = !direct && index > 1 && consecutive(&tl.items[index - 2], m);
                if grouped {
                    item = item.pt_0();
                }
                let mut receipt = Some(self.status(m, index, direct, overlay));
                if direct {
                    item = if m.mine { item.items_end() } else { item.items_start() };
                    inner = inner
                        .relative()
                        .bg(rgb(if m.mine { p.mine } else { p.panel }))
                        .rounded(px(18.))
                        .px_4()
                        .py(px(10.))
                        .when(overlay, |d| d.p(px(6.)))
                        .when(m.mine, |d| d.rounded_br(px(5.)))
                        .when(!m.mine, |d| d.rounded_bl(px(5.)))
                        .max_w(px(if small {
                            if side { (self.width - 52.).min(248.) } else { (self.width * 0.83).min(410.) }
                        } else {
                            ((self.width - 450.) * 0.72).clamp(340., 620.)
                        }));
                } else {
                    inner = inner.flex_1();
                    if !grouped {
                        let mut header = row()
                            .gap_2()
                            .child(
                                bold(m.sender.name.to_string(), if small { 14. } else { 16. }, color)
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(label(self.time(m.timestamp_ms), 12., p.sub).flex_none());
                        if compact_status && (m.mine || m.edited) {
                            header = header.children(receipt.take());
                        }
                        inner = inner.child(header);
                    }
                }
                if let Some(reply) = &m.reply_to {
                    let target =
                        tl.items.iter().position(|i| matches!(i,TimelineItem::Message(m) if m.id==reply.id));
                    inner = inner.child(
                        self.hit(format!("quote-{index}"), t.reply, move |s, _, _| {
                            if let Some(i) = target {
                                s.history.scroll_to_reveal_item(i + 1)
                            } else {
                                s.error = Some(FailureKind::NotFound)
                            }
                        })
                        .border_l_2()
                        .border_color(rgb(p.accent))
                        .rounded(px(5.))
                        .bg(rgba(0x00000016))
                        .p_2()
                        .child(
                            col()
                                .when_some(reply.sender.as_ref(), |d, a| {
                                    d.child(bold(a.name.to_string(), 13., p.accent))
                                })
                                .child(
                                    label(
                                        reply
                                            .preview
                                            .as_ref()
                                            .map(|v| self.preview_text(v))
                                            .unwrap_or_else(|| t.message.into()),
                                        13. * scale,
                                        p.fg,
                                    )
                                    .truncate(),
                                ),
                        ),
                    )
                }
                let content = match &m.body {
                    Body::Text(text) => div()
                        .min_w_0()
                        .max_w_full()
                        .text_color(rgb(p.fg))
                        .text_size(px(size))
                        .line_height(px(size * 1.35))
                        .child(
                            gpui_kit::component::text::TextView::markdown(
                                format!("text-{}", m.id),
                                markdown(text),
                            )
                            .selectable(true)
                            .scrollable(false)
                            .image_source(|_| gpui_kit::ImageSource::from("icones/image.svg"))
                            .link(|link, _| allowed(&link.url).then(|| link.clone()))
                            .on_link_click(|url, _, _, cx| {
                                cx.stop_propagation();
                                if allowed(url) {
                                    cx.global::<Links>().0.open_url(url)
                                }
                            }),
                        ),
                    Body::Image(v) | Body::Video(v) | Body::Voice { media: v, .. } | Body::File(v) => {
                        self.media_view(v, &m.body, small, index)
                    }
                    Body::Deleted | Body::Unsupported | Body::Undecryptable => self.hint(self.summary(m)),
                };
                inner = inner.child(content);
                if !grouped
                    && (direct || m.edited || m.mine)
                    && let Some(status) = receipt
                {
                    inner = inner.child(if overlay {
                        status
                            .absolute()
                            .bottom(px(13.))
                            .right(px(14.))
                            .bg(rgba(0x101119d9))
                            .rounded_full()
                            .px_2()
                            .py(px(2.))
                    } else {
                        status
                    });
                }
                let avatar = if small { 32. } else { 40. };
                let block = self
                    .interactive(format!("message-{index}"), t.more, show(Dialog::Message(m.clone())))
                    .hover(move |d| if direct { d.opacity(0.89) } else { d.bg(rgb(p.panel)) })
                    .items_start()
                    .gap_3()
                    .max_w_full()
                    .when(!direct, |d| {
                        d.w_full().child(if grouped {
                            div().w(px(avatar)).flex_none()
                        } else {
                            self.face(&m.sender, avatar)
                        })
                    })
                    .child(inner);
                let quick = !small && self.dialog.is_none();
                item = item.when(quick, |d| d.group("message")).child(block.relative().when(quick, |d| {
                    d.child(
                        self.shortcuts(m, index)
                            .when(direct && m.mine, |d| d.right(gpui_kit::relative(1.)).mr_2())
                            .when(direct && !m.mine, |d| d.left(gpui_kit::relative(1.)).ml_2())
                            .when(!direct, |d| d.right_0().top(px(-10.))),
                    )
                }));
                if !m.reactions.is_empty() {
                    let reactions = row()
                        .gap_1()
                        .flex_wrap()
                        .max_w_full()
                        .when(direct, |d| d.mt(px(-9.)).mx_3())
                        .when(!direct, |d| d.ml(px(avatar + 12.)).mt_2())
                        .children(m.reactions.iter().enumerate().map(|(i, r)| {
                            let heart = matches!(r.key.as_ref(), "❤" | "❤️");
                            let text = format!("{}  {}", r.key, r.count);
                            self.hit(
                                format!("reaction-{index}-{i}"),
                                text.clone(),
                                send(Command::ToggleReaction {
                                    room: tl.room.clone(),
                                    message: m.id.clone(),
                                    key: r.key.clone(),
                                }),
                            )
                            .gap_1()
                            .px(px(11.))
                            .h(px(30.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(if r.mine { p.accent } else { p.bg }))
                            .bg(rgb(if r.mine { p.tint } else { p.soft }))
                            .when(heart, |d| d.child(icon("heart", 16., p.bad)))
                            .child(bold(
                                if heart { r.count.to_string() } else { text },
                                13.,
                                if r.mine { p.accent } else { p.fg },
                            ))
                        }));
                    item = item.child(reactions);
                }
                item
            }
        }
    }
    fn status(&self, m: &Message, index: usize, direct: bool, overlay: bool) -> Div {
        let t = self.t;
        let p = self.p;
        let mut status = row().gap_1().when(direct, |d| d.justify_end()).flex_wrap();
        if m.edited {
            status = status.child(label(t.edited, 12., p.sub))
        }
        if direct {
            status = status.child(label(self.time(m.timestamp_ms), 12., if overlay { WHITE } else { p.sub }))
        }
        if m.mine {
            status = match &m.delivery {
                Delivery::Sent => status.child(icon("check", 14., if overlay { WHITE } else { p.sub })),
                Delivery::Read { by } => status.child(
                    div()
                        .id(("read", index))
                        .child(icon("check-check", 15., if overlay { SUN } else { p.accent }))
                        .when(self.dialog.is_none(), |d| {
                            d.tooltip({
                                let text = t.read.replace("{}", &by.to_string());
                                move |w, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                                }
                            })
                        }),
                ),
                Delivery::Queued => {
                    status.child(icon("clock", 14., p.sub)).child(label(t.queued, 12., p.sub))
                }
                Delivery::Sending { progress_percent } => status.child(label(
                    progress_percent.map(|n| format!("{n}%")).unwrap_or_else(|| t.sending.into()),
                    12.,
                    p.sub,
                )),
                Delivery::Failed(f) => status.child(label(self.failure(f.kind), 12., p.bad)),
            }
        }

        status
    }
    fn media_view(&self, v: &Media, body: &Body, small: bool, index: usize) -> Div {
        let t = self.t;
        let p = self.p;
        let media = v.clone();
        let mut view = col().gap_1();
        match body {
            Body::Image(_) | Body::Video(_) => {
                let video = matches!(body, Body::Video(_));
                let key = v.thumbnail.as_ref().unwrap_or(&v.id);
                let picture = self.picture(key);
                if self.media.failed.contains(key) && !video {
                    return self.retry_picture(key);
                }
                let width = if small { 196. } else { 308. };
                let h = width * v.height.unwrap_or(9) as f32 / v.width.unwrap_or(16).max(1) as f32;
                view = view.child(
                    self.hit(format!("media-{index}"), t.play, move |s, w, cx| {
                        if video {
                            s.request(
                                Command::LoadMedia(media.id.clone()),
                                Pending::Play(media.clone(), true),
                            )
                        } else {
                            s.show(Dialog::Image(media.clone()), w, cx)
                        }
                    })
                    .w(px(width))
                    .max_w_full()
                    .h(px(h.clamp(100., 320.)))
                    .relative()
                    .overflow_hidden()
                    .justify_center()
                    .bg(rgb(p.side))
                    .when(picture.is_none() && !video, |d| d.child(self.hint(t.loading)))
                    .when_some(picture, |d, i| {
                        d.child(img(i).size_full().object_fit(ObjectFit::Contain).rounded(px(12.)))
                    })
                    .when(video, |d| {
                        d.child(
                            center()
                                .absolute()
                                .gap_2()
                                .p_2()
                                .rounded_full()
                                .bg(rgb(INK))
                                .child(icon("play", 18., WHITE))
                                .child(label(duration(v.duration_ms.unwrap_or(0)), 12., WHITE)),
                        )
                    }),
                )
            }
            Body::Voice { waveform, .. } => {
                let state = self.platform.player().status().filter(|s| s.id.as_ref() == v.id.as_str());
                let playing = state.as_ref().is_some_and(|s| s.playing);
                let total = v.duration_ms.unwrap_or_default();
                let pos = state.as_ref().map_or(0, |s| s.position_ms);
                let bars = if small { 28 } else { 56 };
                view = view.child(
                    row()
                        .gap_2()
                        .py_1()
                        .child(
                            self.tinted_tool(
                                if playing { "pause" } else { "play" },
                                if playing { t.pause } else { t.play },
                                INK,
                                move |s, _, _| {
                                    if playing {
                                        s.platform.player().pause()
                                    } else {
                                        s.request(
                                            Command::LoadMedia(media.id.clone()),
                                            Pending::Play(media.clone(), false),
                                        )
                                    }
                                },
                            )
                            .id((if playing { "pause" } else { "play" }, index))
                            .bg(rgb(SUN))
                            .text_color(rgb(INK)),
                        )
                        .child(row().gap(px(2.)).children((0..bars).map(|i| {
                            let n = waveform.get(i * waveform.len() / bars).copied().unwrap_or(32);
                            div().rounded_full().w(px(2.)).h(px(4. + f32::from(n) / 10.)).bg(rgb(
                                if total > 0 && pos as f64 / total as f64 > i as f64 / bars as f64 {
                                    p.accent
                                } else {
                                    p.sub
                                },
                            ))
                        })))
                        .child(label(duration(if playing { pos } else { total }), 12., p.sub)),
                )
            }
            Body::File(_) => {
                view = view.child(
                    self.hit(format!("file-{index}"), t.save_file, move |s, _, _| {
                        s.request(Command::LoadMedia(media.id.clone()), Pending::Save(media.clone()))
                    })
                    .bg(rgb(p.soft))
                    .p_3()
                    .gap_3()
                    .child(icon("file-text", 28., p.accent))
                    .child(
                        col()
                            .child(bold(v.file_name.to_string(), 14., p.fg))
                            .when_some(v.size_bytes, |d, n| {
                                d.child(self.hint(format!("{:.1} KB", n as f64 / 1024.)))
                            }),
                    )
                    .child(icon("download", 18., p.sub)),
                )
            }
            _ => {}
        }
        view.when_some(v.caption.as_ref(), |d, c| {
            d.child(label(
                c.to_string(),
                (if small { 14. } else { 16. }) * f32::from(self.scale) / 100.,
                p.fg,
            ))
        })
    }

    fn focus_composer(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.dialog.is_some() {
            self.close(w, cx);
        }
        let room = self.chat.clone();
        // A faixa de resposta muda a altura da lista. Conclua o foco depois
        // que a linha clicada e seus atalhos tiverem sido reposicionados.
        cx.on_next_frame(w, move |s, w, cx| {
            if s.chat == room && s.chat_visible() && !matches!(s.compose, Compose::New) {
                s.composer.update(cx, |i, cx| i.focus(w, cx));
            }
        });
    }
    fn reply_to(message: &Arc<Message>) -> impl Click + use<> {
        let message = message.clone();
        move |s, w, cx| {
            s.cancel_compose(w, cx);
            s.compose = Compose::Reply(message.clone());
            s.focus_composer(w, cx)
        }
    }
    fn edit_message(message: &Arc<Message>) -> impl Click + use<> {
        let msg = message.clone();
        move |s, w, cx| {
            let Body::Text(text) = &msg.body else { return };
            if matches!(s.compose, Compose::Edit(..)) {
                s.cancel_compose(w, cx)
            }
            s.compose = Compose::Edit(msg.clone(), Box::new(s.draft(cx)));
            s.set_attachment(None, cx);
            s.focus_composer(w, cx);
            s.composer.update(cx, |i, cx| {
                use gpui_kit::component::input::RopeExt as _;
                i.set_value(text.to_string(), w, cx);
                let end = i.text().offset_to_position(i.text().len());
                i.set_cursor_position(end, w, cx)
            })
        }
    }
    fn shortcut(&self, index: usize, ic: &str, name: &'static str, action: impl Click) -> Button {
        self.hit(format!("quick-{ic}-{index}"), name, action)
            .size(px(32.))
            .justify_center()
            .child(icon(ic, 17., self.p.fg))
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(name).build(w, cx))
    }
    fn shortcuts(&self, m: &Arc<Message>, index: usize) -> Div {
        let p = self.p;
        let t = self.t;
        row()
            .absolute()
            .top_0()
            .p_1()
            .bg(rgb(p.panel))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_md()
            .invisible()
            .group_hover("message", |d| d.visible())
            .when(self.current().is_some_and(|r| r.permissions.send), |d| {
                d.child(self.shortcut(index, "reply", t.reply, Self::reply_to(m)))
            })
            .when(m.can_edit && matches!(m.body, Body::Text(_)), |d| {
                d.child(self.shortcut(index, "pencil", t.edit, Self::edit_message(m)))
            })
            .child(self.shortcut(index, "ellipsis", t.more, show(Dialog::Message(m.clone()))))
    }
    pub(super) fn actions(&self, m: &Arc<Message>) -> Div {
        let t = self.t;
        let p = self.p;
        let Some(room) = self.current() else { return self.hint(t.missing) };
        let id = room.id.clone();
        let mut d = col()
            .gap_3()
            .child(bold(m.sender.name.to_string(), 16., p.fg))
            .child(self.hint(self.summary(m)).truncate());
        if let Delivery::Failed(f) = &m.delivery {
            d = d
                .child(
                    label(self.failure(f.kind), 14., self.p.bad).p_3().rounded(px(10.)).bg(rgb(self.p.risk)),
                )
                .child(self.primary(
                    "refresh-cw",
                    t.retry,
                    submit(Command::RetrySend { room: id.clone(), message: m.id.clone() }),
                ))
                .child(self.btn(
                    "trash-2",
                    t.discard,
                    submit(Command::DiscardFailed { room: id.clone(), message: m.id.clone() }),
                ));
        }
        if room.permissions.send {
            d = d.child(self.emoji(Some(m))).child(self.btn("reply", t.reply, Self::reply_to(m)));
        }
        if m.can_edit && matches!(m.body, Body::Text(_)) {
            d = d.child(self.btn("pencil", t.edit, Self::edit_message(m)))
        }
        if let Body::Text(text) = &m.body {
            let text = text.clone();
            d = d.child(self.btn("copy", t.copy, move |s, w, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                s.close(w, cx)
            }))
        }
        if let Body::Image(v) | Body::Video(v) | Body::Voice { media: v, .. } | Body::File(v) = &m.body {
            let v = v.clone();
            d = d.child(self.btn("download", t.save_file, move |s, w, cx| {
                s.request(Command::LoadMedia(v.id.clone()), Pending::Save(v.clone()));
                s.close(w, cx)
            }))
        }
        if m.can_delete {
            d = d.child(
                self.btn(
                    "trash-2",
                    t.delete,
                    show(Dialog::Confirm {
                        title: t.delete.into(),
                        detail: format!("{} · {}\n{}", self.chat_title(room), m.sender.name, self.summary(m)),
                        action: Command::DeleteMessage { room: id, message: m.id.clone(), reason: None },
                    }),
                )
                .text_color(rgb(p.bad)),
            )
        }
        d
    }
    pub(super) fn emoji(&self, msg: Option<&Message>) -> Div {
        center().flex_wrap().gap_2().children(
            ["❤️", "🔥", "👍", "😂", "👏", "🎮", "🙌", "😁", "👀", "🎉", "💛", "😢"].into_iter().map(|key| {
                let id = msg.map(|m| m.id.clone());
                self.btn("", key, move |s, w, cx| {
                    if let (Some(id), Some(room)) = (&id, &s.chat) {
                        s.send(Command::ToggleReaction {
                            room: room.clone(),
                            message: id.clone(),
                            key: key.into(),
                        })
                    } else {
                        s.composer.update(cx, |i, cx| i.set_value(format!("{}{key}", i.value()), w, cx))
                    }
                    s.close(w, cx)
                })
                .text_size(px(20.))
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_are_limited_to_web_and_matrix() {
        for link in ["https://salve.test", "http://example.org", "matrix:u/ana:matrix.org"] {
            assert!(allowed(link))
        }
        for link in [
            "mailto:ana@test",
            "javascript:alert(1)",
            "file:///test",
            "https:/",
            "matrix:",
            " https://example.org",
            "https://x\nfoo",
        ] {
            assert!(!allowed(link))
        }
        assert_eq!(markdown("**olá** https://matrix.org!"), "**olá** <https://matrix.org>!");
    }
    #[test]
    fn protected_messages_and_setup_do_not_hide_readable_text() {
        let mut msg = example();
        let readable = TimelineItem::Message(Arc::new(msg.clone()));
        msg.body = Body::Undecryptable;
        let setup = TimelineItem::Notice {
            id: MessageId::new("notice"),
            who: msg.sender.clone(),
            timestamp_ms: 0,
            notice: Notice::Created,
        };
        let locked = TimelineItem::Message(Arc::new(msg));
        let raw = Arc::new(Timeline {
            room: RoomId::new("r"),
            items: Arc::from([setup.clone(), setup, locked.clone(), locked, readable.clone()]),
            history: History::Complete,
            typing: Arc::default(),
        });
        let collapsed = project(raw.clone(), false);
        assert_eq!(collapsed.items.len(), 3);
        assert_eq!(collapsed.items.last(), Some(&readable));
        assert_eq!(project(raw, true).items.len(), 4);
    }
    #[test]
    fn markers_require_a_message_below() {
        let msg = TimelineItem::Message(Arc::new(example()));
        let day = TimelineItem::Day { timestamp_ms: 1 };
        let raw = Arc::new(Timeline {
            room: RoomId::new("r"),
            items: Arc::from([TimelineItem::NewMessages, msg, TimelineItem::NewMessages, day.clone()]),
            history: History::Complete,
            typing: Arc::default(),
        });
        let visible = project(raw, false);
        assert_eq!(visible.items.len(), 3);
        assert_eq!(visible.items[0], TimelineItem::NewMessages);
        assert_eq!(visible.items[2], day);
    }
    #[test]
    fn pagination_not_confused_with_new_messages() {
        let message = |id: &str| {
            TimelineItem::Message(Arc::new(Message { id: MessageId::new(id.to_owned()), ..example() }))
        };
        let timeline = |items: Vec<TimelineItem>| Timeline {
            room: RoomId::new("r"),
            items: items.into(),
            history: History::Loading,
            typing: Arc::default(),
        };
        let old = timeline(vec![message("1")]);
        assert!(events::prepended(&old, &timeline(vec![message("0"), message("1")])));
        assert!(!events::prepended(&old, &timeline(vec![message("1"), message("2")])));
    }
    fn example() -> Message {
        Message {
            id: MessageId::new("one"),
            sender: Person { id: UserId::new("@a:test"), name: "A".into(), avatar: None },
            mine: false,
            timestamp_ms: 0,
            body: Body::Text("a".into()),
            reply_to: None,
            reactions: Arc::default(),
            edited: false,
            delivery: Delivery::Sent,
            can_edit: false,
            can_delete: false,
        }
    }
    #[test]
    fn grouping_respects_sender_time_and_read_marker() {
        let mut msg = example();
        let previous = TimelineItem::Message(Arc::new(msg.clone()));
        msg.timestamp_ms = 299_999;
        assert!(consecutive(&previous, &msg));
        assert!(!consecutive(&TimelineItem::NewMessages, &msg));
        msg.timestamp_ms = 300_000;
        assert!(!consecutive(&previous, &msg));
        msg.timestamp_ms = 100;
        msg.sender.id = UserId::new("@b:test");
        assert!(!consecutive(&previous, &msg));
    }
}
