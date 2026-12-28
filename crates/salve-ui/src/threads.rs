//! Side-by-side Matrix discussion. The room keeps its composer, scroll
//! position and history while the thread uses a separate input and list.
use super::*;

pub(super) enum Task {
    Open,
    Reply(SharedString),
    Read(EventId),
    Earlier,
}

#[derive(Clone, Copy)]
enum Issue {
    Load(FailureKind),
    Post(FailureKind),
}

pub(super) struct Discussion {
    id: ThreadId,
    list: ListState,
    parent: Option<Arc<Message>>,
    replies: Vec<Arc<Message>>,
    pub(super) items: Arc<[TimelineItem]>,
    history: History,
    error: Option<Issue>,
    loaded: bool,
    read: Option<EventId>,
    retry: i64,
}

impl Discussion {
    pub(super) fn remeasure(&self) {
        self.list.remeasure();
    }

    fn new(id: ThreadId, parent: Option<Arc<Message>>) -> Self {
        Self {
            id,
            list: ListState::new(0, ListAlignment::Top, px(380.)),
            parent,
            replies: Vec::new(),
            items: Arc::default(),
            history: History::Loading,
            error: None,
            loaded: false,
            read: None,
            retry: 0,
        }
    }

    fn replace(&mut self, timeline: &Timeline) {
        self.items = Arc::clone(&timeline.items);
        let mut replies = Vec::with_capacity(timeline.items.len());
        for item in timeline.items.iter() {
            let TimelineItem::Message(m) = item else { continue };
            if m.event.as_ref() == Some(&self.id.root) {
                self.parent = Some(Arc::clone(m));
            } else {
                replies.push(Arc::clone(m));
            }
        }
        let previous = self.replies.len();
        let count = replies.len();
        let bottom = self.at_bottom();
        if !self.loaded || previous == 0 || bottom {
            self.list.reset(count);
            self.list.scroll_to_end();
        } else if count > previous
            && self
                .replies
                .first()
                .is_some_and(|first| messages::same_message(first, &replies[count - previous]))
        {
            self.list.splice(0..0, count - previous);
        } else {
            self.list.splice(count.min(previous)..previous, count.saturating_sub(previous));
            self.list.remeasure();
        }
        self.history = timeline.history.clone();
        self.replies = replies;
        self.loaded = true;
        if matches!(self.error, Some(Issue::Load(_))) {
            self.error = None;
        }
    }

    fn at_bottom(&self) -> bool {
        let count = self.list.item_count();
        let bounds = self.list.viewport_bounds();
        count == 0
            || self.list.logical_scroll_top().item_ix == count
            || self
                .list
                .bounds_for_item(count - 1)
                .is_some_and(|last| last.bottom() <= bounds.bottom() + px(1.) && last.bottom() > bounds.top())
    }
}

impl Salve {
    pub(super) fn thread_link(&self, message: &Message, index: usize, overlay: bool) -> Option<Button> {
        let Some(ThreadRelation::Reply { root }) = &message.thread else { return None };
        let id = ThreadId { room: self.chat.clone()?, root: root.clone() };
        Some(
            self.with_tip(
                self.hit(format!("thread-link-{index}"), self.t.thread_open, move |s, w, cx| {
                    s.show_discussion(id.clone(), w, cx)
                })
                .px_1()
                .h(px(20.))
                .child(icon(
                    "messages-square",
                    15.,
                    if overlay { WHITE } else { self.p.accent },
                )),
                self.t.thread_open.into(),
            ),
        )
    }

    pub(super) fn discussion(&self, message: &Message) -> Option<(ThreadId, String)> {
        let room = self.current()?;
        let event = message.event.as_ref()?;
        let (root, label) = match &message.thread {
            Some(ThreadRelation::Reply { root }) => (root, self.t.thread_open.to_owned()),
            Some(ThreadRelation::Root { replies }) => (
                event,
                if *replies == 1 {
                    self.t.thread_one.into()
                } else {
                    self.t.thread_count.replace("{}", &replies.to_string())
                },
            ),
            None if room.permissions.send
                && matches!(room.kind, RoomKind::Group | RoomKind::Text | RoomKind::Announcements)
                && message.reply_to.is_none()
                && messages::sent(message)
                && !matches!(message.body, Body::Undecryptable | Body::Unsupported) =>
            {
                (event, self.t.thread_start.to_owned())
            }
            None => return None,
        };
        Some((ThreadId { room: room.id.clone(), root: root.clone() }, label))
    }

    pub(super) fn close_panel(&mut self) {
        if let Some(view) = self.desk.discussion.take() {
            self.send(Command::CloseThread(view.id));
        }
        self.desk.pane = None;
    }

    pub(super) fn show_discussion(&mut self, id: ThreadId, w: &mut Window, cx: &mut Cx) {
        if self.chat.as_ref() != Some(&id.room) {
            return;
        }
        self.toggle_pane(Pane::Thread, w, cx);
        let parent = self.timeline.as_ref().and_then(|t| {
            t.items.iter().find_map(|item| match item {
                TimelineItem::Message(m) if m.event.as_ref() == Some(&id.root) => Some(Arc::clone(m)),
                _ => None,
            })
        });
        self.desk.discussion = Some(Discussion::new(id.clone(), parent));
        let draft = self.desk.thread_drafts.get(&id).map_or("", |s| s.as_ref());
        self.set(Field::ThreadReply, draft, w, cx);
        self.fields[&Field::ThreadReply].update(cx, |i, cx| i.set_placeholder(self.t.thread_prompt, w, cx));
        self.request(Command::OpenThread(id.clone()), Pending::Thread(id, Task::Open));
        if !w.last_input_was_touch() && self.current().is_some_and(|r| r.permissions.send) {
            self.focus_field(Field::ThreadReply, w, cx);
        }
    }

    pub(super) fn update_thread(&mut self, root: &EventId, timeline: &Timeline, w: &mut Window, cx: &mut Cx) {
        if let Some(view) = &mut self.desk.discussion
            && view.id.room == timeline.room
            && &view.id.root == root
        {
            view.replace(timeline);
            if let Some(Dialog::Info(current, InfoKind::ThreadReply)) = &mut self.dialog
                && let Some(updated) = view.replies.iter().find(|next| messages::same_message(next, current))
            {
                if updated.body == Body::Deleted {
                    self.close(w, cx);
                } else {
                    *current = Arc::clone(updated);
                }
            }
        }
    }

    pub(super) fn thread_edited(&mut self, cx: &App) {
        if let Some(view) = &self.desk.discussion {
            let value = self.value(Field::ThreadReply, cx);
            if value.is_empty() {
                self.desk.thread_drafts.remove(&view.id);
            } else {
                self.desk.thread_drafts.insert(view.id.clone(), value);
            }
        }
    }

    fn thread_sending(&self, id: &ThreadId) -> bool {
        self.requests
            .pending
            .borrow()
            .values()
            .any(|op| matches!(op, Pending::Thread(thread, Task::Reply(_)) if thread == id))
    }

    pub(super) fn post_thread(&mut self, _: &mut Window, cx: &mut Cx) {
        let Some(view) = &self.desk.discussion else { return };
        if !view.loaded
            || self.thread_sending(&view.id)
            || !self.current().is_some_and(|r| r.permissions.send && r.id == view.id.room)
        {
            return;
        }
        let value = self.value(Field::ThreadReply, cx);
        if value.trim().is_empty() {
            return;
        }
        self.request(
            Command::ReplyInThread { thread: view.id.clone(), text: value.trim().into() },
            Pending::Thread(view.id.clone(), Task::Reply(value)),
        );
    }

    pub(super) fn thread_finished(
        &mut self,
        id: ThreadId,
        task: Task,
        failure: Option<FailureKind>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if let Task::Reply(sent) = &task
            && failure.is_none()
            && self.desk.thread_drafts.get(&id) == Some(sent)
        {
            self.desk.thread_drafts.remove(&id);
        }
        let Some(view) = self.desk.discussion.as_mut().filter(|v| v.id == id) else {
            if failure.is_some() && matches!(task, Task::Reply(_)) {
                self.error = failure;
            }
            return;
        };
        match task {
            Task::Open | Task::Earlier => {
                if let Some(error) = failure.filter(|e| *e != FailureKind::Cancelled) {
                    view.error = Some(Issue::Load(error));
                }
            }
            Task::Reply(sent) => {
                view.error = failure.map(Issue::Post);
                if failure.is_none() {
                    view.list.scroll_to_end();
                    if self.value(Field::ThreadReply, cx) == sent {
                        self.set(Field::ThreadReply, "", w, cx);
                    }
                }
            }
            Task::Read(event) => {
                if failure.is_some() && view.read.as_ref() == Some(&event) {
                    view.read = None;
                    view.retry = self.platform.now_ms() + 5000;
                }
            }
        }
    }

    pub(super) fn read_discussion(&mut self, w: &Window) {
        let Some(view) = self.desk.discussion.as_mut() else { return };
        if self.page != Page::Chat
            || self.drawer
            || self.dialog.is_some()
            || self.desk.pane != Some(Pane::Thread)
            || self.connection != Connection::Online
            || !events::active(w)
            || view.retry > self.platform.now_ms()
            || view.list.viewport_bounds().size.height <= px(0.)
            || !view.at_bottom()
        {
            return;
        }
        let Some(m) = view.replies.last() else { return };
        let Some(event) = m.event.as_ref().filter(|e| view.read.as_ref() != Some(e)) else { return };
        if m.mine
            || m.body == Body::Undecryptable
            || !matches!(&m.thread, Some(ThreadRelation::Reply { root }) if *root == view.id.root)
        {
            return;
        }
        let thread = view.id.clone();
        view.read = Some(event.clone());
        let event = event.clone();
        self.request(
            Command::ReadThread { thread: thread.clone(), event: event.clone() },
            Pending::Thread(thread, Task::Read(event)),
        );
    }

    fn discussion_row(&self, index: usize) -> Div {
        let Some(view) = &self.desk.discussion else { return div() };
        let Some(m) = view.replies.get(index) else { return div() };
        let first_of_day = index == 0
            || self.local_day(view.replies[index - 1].timestamp_ms) != self.local_day(m.timestamp_ms);
        let p = self.p;
        let bad = matches!(m.delivery, Delivery::Failed(_));
        let mut header = row()
            .gap_2()
            .child(self.face(&m.sender, 26.))
            .child(
                bold(m.sender.name.to_string(), 14., if m.mine { p.accent } else { p.fg })
                    .flex_1()
                    .truncate(),
            )
            .child(label(self.time(m.timestamp_ms), 12., p.sub).flex_none());
        if m.mine && messages::sent(m) {
            let (name, color) = match m.delivery {
                Delivery::Read { .. } => ("check-check", p.accent),
                Delivery::Delivered => ("check-check", p.sub),
                Delivery::Sent | Delivery::Sending { .. } | Delivery::Queued | Delivery::Failed(_) => {
                    ("check", p.sub)
                }
            };
            header = header.child(
                self.hit(
                    format!("thread-reader-{index}"),
                    self.t.message_info,
                    show(Dialog::Info(Arc::clone(m), InfoKind::ThreadReply)),
                )
                .size(px(26.))
                .justify_center()
                .child(icon(name, 16., color)),
            );
        }
        if let Some(event) = m.event.clone() {
            header = header.child(
                self.tool("arrow-right", self.t.thread_original, move |s, _, _| {
                    s.jump(event.clone());
                })
                .id(("thread-jump", index))
                .size(px(25.)),
            );
        }
        col()
            .w_full()
            .gap_1()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(rgb(p.line))
            .when(
                first_of_day
                    && (index != 0
                        || self.local_day(m.timestamp_ms) != self.local_day(self.platform.now_ms())),
                |d| d.child(center().pb_2().child(self.hint(self.day(m.timestamp_ms)))),
            )
            .child(header)
            .when_some(m.reply_to.as_ref(), |d, r| {
                d.child(
                    self.hint(
                        r.preview.as_ref().map_or_else(|| self.t.reply.into(), |v| self.preview_text(v)),
                    )
                    .truncate(),
                )
            })
            .child(div().id(("thread-content", index)).child(self.message_body(m, index, true)))
            .when(m.edited, |d| d.child(self.hint(self.t.edited)))
            .when(m.mine && m.event.is_none(), |d| {
                d.child(icon(
                    if bad { "circle-alert" } else { "clock" },
                    15.,
                    if bad { p.bad } else { p.sub },
                ))
            })
    }

    pub(super) fn discussion_panel(&self, mut panel: Div, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let Some(view) = &self.desk.discussion else { return panel.child(self.hint(t.thread_closed).p_4()) };
        if let Some(m) = &view.parent {
            let event = view.id.root.clone();
            panel = panel.child(
                self.hit("thread-root", t.thread_original, move |s, _, _| s.jump(event.clone()))
                    .gap_2()
                    .px_4()
                    .py_3()
                    .rounded_none()
                    .bg(rgb(p.tint))
                    .child(icon("messages-square", 18., p.accent))
                    .child(
                        fill()
                            .gap_1()
                            .child(bold(m.sender.name.to_string(), 14., p.fg).truncate())
                            .child(self.hint(self.summary(m)).truncate()),
                    )
                    .child(icon("arrow-right", 16., p.accent)),
            );
        }
        if let Some(Issue::Load(kind)) = view.error {
            let id = view.id.clone();
            panel = panel.child(col().gap_2().p_3().child(label(self.failure(kind), 14., p.bad)).child(
                self.btn("refresh-cw", t.reopen, move |s, w, cx| s.show_discussion(id.clone(), w, cx)),
            ));
        }
        if !view.loaded && view.error.is_none() {
            panel = panel.child(self.hint(t.loading).p_4());
        } else if view.loaded {
            match view.history {
                History::Idle | History::Failed(_) => {
                    let id = view.id.clone();
                    panel = panel.child(
                        self.btn("chevron-up", t.thread_more, move |s, _, _| {
                            s.request(
                                Command::LoadThreadHistory(id.clone()),
                                Pending::Thread(id.clone(), Task::Earlier),
                            );
                        })
                        .mx_3()
                        .mt_2(),
                    );
                }
                History::Loading => panel = panel.child(self.hint(t.loading).p_3()),
                History::Complete => {}
            }
        }
        if view.loaded && view.replies.is_empty() && matches!(view.history, History::Complete) {
            panel = panel.child(self.hint(t.thread_begin).p_4());
        }
        let weak = self.weak.clone();
        let items = list(view.list.clone(), move |index, _, cx| {
            weak.upgrade().map_or_else(div, |s| s.read(cx).discussion_row(index)).into_any_element()
        })
        .size_full();
        panel = panel.child(fill().overflow_hidden().child(items));
        if !view.at_bottom() {
            let list = view.list.clone();
            panel = panel.child(
                self.btn("chevron-down", t.thread_new, move |_, _, cx| {
                    list.scroll_to_end();
                    cx.notify();
                })
                .mx_3(),
            );
        }
        if let Some(Issue::Post(kind)) = view.error {
            panel = panel.child(
                col()
                    .px_3()
                    .pt_2()
                    .gap_1()
                    .child(label(t.thread_send_failure, 14., p.bad))
                    .child(self.hint(self.failure(kind))),
            );
        }
        if self.current().is_some_and(|r| r.permissions.send) {
            let posting = self.thread_sending(&view.id);
            let ready = !posting && view.loaded && !self.value(Field::ThreadReply, cx).trim().is_empty();
            panel = panel.child(
                row()
                    .flex_none()
                    .p_3()
                    .gap_2()
                    .child(fill().child(self.field(Field::ThreadReply, "reply", "")))
                    .child(
                        self.tinted_tool(
                            if posting { "clock" } else { "send-horizontal" },
                            t.send,
                            if ready { INK } else { p.sub },
                            Self::post_thread,
                        )
                        .id("thread-send")
                        .rounded_full()
                        .bg(rgb(if ready { SUN } else { p.panel })),
                    ),
            );
        }
        panel
    }
}
