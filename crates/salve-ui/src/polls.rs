use super::*;

impl Salve {
    pub(super) fn chat_actions(&self) -> Div {
        let attach = |filter| {
            move |s: &mut Self, w: &mut Window, cx: &mut Cx| {
                s.close(w, cx);
                s.pick(chat::Pick::Attachment(filter), cx);
            }
        };
        col()
            .when_some(self.chat.as_ref(), |d, room| {
                d.child(self.menu("place", self.t.location, show(Dialog::Location(room.clone()))))
            })
            .when(self.narrow() && self.platform.kind() == PlatformKind::Web, |d| {
                d.child(self.menu("camera", self.t.camera, attach(FileFilter::Camera))).child(self.menu(
                    "image",
                    self.t.shared_media,
                    attach(FileFilter::ImagesAndVideos),
                ))
            })
            .when_some(self.chat.as_ref(), |d, room| {
                d.child(self.menu("user", self.t.share_contact, show(Dialog::ChooseContact(room.clone()))))
            })
            .child(self.menu("paperclip", self.t.attach, attach(FileFilter::Any)))
            .when_some(self.chat.as_ref(), |d, room| {
                d.child(self.menu("smile", self.t.stickers, show(Dialog::Stickers(room.clone()))))
                    .child(self.menu("poll", self.t.make_poll, show(Dialog::NewPoll(room.clone()))))
            })
            .child(self.menu("type", self.t.format_text, |s, w, cx| {
                s.close(w, cx);
                s.desk.formatting = true;
                s.composer.update(cx, |i, cx| i.focus(w, cx));
            }))
    }

    pub(super) fn add_poll_option(&mut self, w: &mut Window, cx: &mut Cx) {
        let index = self.form.poll_entries;
        if index < NewPoll::MAX_OPTIONS {
            self.form.poll_entries += 1;
            self.focus_field(Field::PollOption(index), w, cx);
        }
    }

    fn remove_poll_option(&mut self, index: usize, w: &mut Window, cx: &mut Cx) {
        if index >= self.form.poll_entries || self.form.poll_entries <= 2 {
            return;
        }
        self.form.poll_entries -= 1;
        for next in index..self.form.poll_entries {
            let text = self.value(Field::PollOption(next + 1), cx);
            self.set(Field::PollOption(next), &text, w, cx);
        }
        self.set(Field::PollOption(self.form.poll_entries), "", w, cx);
        self.focus_field(Field::PollOption(index.min(self.form.poll_entries - 1)), w, cx);
    }

    pub(super) fn poll_form(&self) -> Div {
        let t = self.t;
        col()
            .gap_3()
            .child(self.field(Field::PollQuestion, "poll", t.poll_question))
            .children((0..self.form.poll_entries).map(|i| {
                let name = t.poll_option.replace("{}", &(i + 1).to_string());
                row()
                    .flex_none()
                    .items_end()
                    .gap_2()
                    .child(self.field(Field::PollOption(i), "minus", &name).flex_1().min_w_0())
                    .when(self.form.poll_entries > 2, |d| {
                        d.child(
                            self.tool("x", t.poll_remove, move |s, w, cx| s.remove_poll_option(i, w, cx))
                                .id(("remove-poll-option", i))
                                .mb_1(),
                        )
                    })
            }))
            .when(self.form.poll_entries < NewPoll::MAX_OPTIONS, |d| {
                d.child(self.btn("plus", t.poll_add, Self::add_poll_option).self_start())
            })
            .child(self.toggle(t.poll_multiple, self.form.poll_multiple, |s, _, _| {
                s.form.poll_multiple = !s.form.poll_multiple;
            }))
            .child(self.toggle(t.poll_hidden, self.form.poll_hidden, |s, _, _| {
                s.form.poll_hidden = !s.form.poll_hidden;
            }))
            .child(self.hint(t.poll_warning))
    }

    pub(super) fn poll_footer(&self, room: &RoomId) -> Div {
        let room = room.clone();
        self.footer(self.t.make_poll, move |s, w, cx| {
            if s.chat.as_ref() != Some(&room) || !s.permissions(&room).send {
                s.error = Some(FailureKind::PermissionDenied);
                return;
            }
            let poll = NewPoll {
                question: s.text(Field::PollQuestion, cx),
                options: (0..s.form.poll_entries)
                    .map(|i| s.text(Field::PollOption(i), cx))
                    .filter(|option| !option.is_empty())
                    .collect(),
                multiple: s.form.poll_multiple,
                hide_results: s.form.poll_hidden,
            };
            if let Err(issue) = poll.validate() {
                s.form.poll_issue = Some(issue);
                return;
            }
            s.submit_form(Command::CreatePoll { room: room.clone(), poll }, w, cx);
        })
        .flex_none()
    }

    fn poll_pending(&self, target: &EventId) -> bool {
        self.pending(|cmd| {
            matches!(cmd,
            Command::Vote { event, .. } | Command::EndPoll { event, .. } if event == target)
        })
    }

    fn cast_vote(&self, target: &EventId, option: &str) {
        if self.connection != Connection::Online || self.poll_pending(target) {
            return;
        }
        let Some(room) = &self.chat else { return };
        let timeline = self.timeline.as_ref().filter(|t| t.room == *room);
        let main = timeline.map(|t| &t.items);
        // The thread pane can show a reply that the main timeline does not hold.
        let thread = self.desk.discussion.as_ref().map(|view| &view.items);
        // A focused timeline gets no live updates, so its copy of a poll goes stale.
        let focused = timeline.is_some_and(|t| t.focus.is_some());
        let copies = if focused { [thread, main] } else { [main, thread] };
        let answers = copies.into_iter().flatten().flat_map(|items| items.iter()).find_map(|item| {
            if let TimelineItem::Message(message) = item
                && message.event.as_ref() == Some(target)
                && let Body::Poll(poll) = &message.body
            {
                return poll.toggle(option);
            }
            None
        });
        if let Some(answers) = answers {
            self.send(Command::Vote { room: room.clone(), event: target.clone(), answers });
        }
    }

    pub(super) fn poll_card(&self, message: &Message, poll: &Poll, small: bool) -> Div {
        let p = self.p;
        let t = self.t;
        let can_send = self.current().is_some_and(|room| room.permissions.send);
        let online = self.connection == Connection::Online;
        let pending = message.event.as_ref().is_some_and(|id| self.poll_pending(id));
        let interactive = can_send && !poll.closed && online && !pending;
        let selected = poll.options.iter().filter(|option| option.selected).count();
        let limit = if poll.max_selections == 1 {
            t.poll_one.to_owned()
        } else {
            t.poll_max.replace("{}", &poll.max_selections.to_string())
        };
        let mut card = col()
            .gap_2()
            .w(px(if small { 275. } else { 384. }))
            .max_w_full()
            .min_w_0()
            .py_1()
            .child(row().gap_2().child(icon("poll", 18., p.accent)).child(bold(
                if poll.closed { t.poll_closed } else { t.poll },
                13.,
                p.accent,
            )))
            .child(self.title(poll.question.to_string(), if small { 16. } else { 18. }))
            .when(!poll.closed, |d| d.child(self.hint(limit)));
        for (index, option) in poll.options.iter().enumerate() {
            let id = format!("poll-{}-{index}", message.id);
            let enabled = option.selected || poll.max_selections == 1 || selected < poll.max_selections;
            let info = row()
                .gap_2()
                .w_full()
                .child(icon(
                    if option.selected { "circle-check" } else { "circle" },
                    17.,
                    if option.selected { p.accent } else { p.sub },
                ))
                .child(label(option.text.to_string(), 14., p.fg).flex_1().min_w_0())
                .when_some(option.votes, |d, votes| d.child(bold(votes.to_string(), 14., p.fg)));
            let line = col().w_full().px_3().py_2().gap_1().child(info).when_some(
                option.votes.zip(poll.voters),
                |d, (count, total)| {
                    let ratio = count as f32 / total.max(1) as f32;
                    d.child(div().h(px(4.)).w_full().rounded_full().bg(rgb(p.edge)).when(count > 0, |d| {
                        d.child(
                            div()
                                .h_full()
                                .w(gpui_kit::relative(ratio.clamp(0., 1.)))
                                .rounded_full()
                                .bg(rgb(if option.selected { p.accent } else { p.sub })),
                        )
                    }))
                },
            );
            let bg = if option.selected { p.tint } else { p.soft };
            card = if let Some(event) = message.event.as_ref().filter(|_| interactive && enabled) {
                let target = event.clone();
                let choice = Arc::clone(&option.id);
                card.child(
                    self.hit(id, option.text.to_string(), move |s, _, _| {
                        s.cast_vote(&target, &choice);
                    })
                    .bg(rgb(bg))
                    .child(line),
                )
            } else {
                card.child(line.rounded(px(12.)).bg(rgb(bg)))
            };
        }
        card = card.child(self.hint(match poll.voters {
            Some(count) => t.poll_people.replace("{}", &count.to_string()),
            None => t.poll_results_later.to_owned(),
        }));
        if !poll.closed && can_send {
            let hint = if pending {
                t.submitting
            } else if !online {
                t.poll_offline
            } else {
                t.poll_tap
            };
            card = card.child(label(hint, 12., p.sub));
        }
        if message.mine
            && interactive
            && let (Some(room), Some(event)) = (&self.chat, &message.event)
        {
            let action =
                Command::EndPoll { room: room.clone(), event: event.clone(), fallback: t.poll_closed.into() };
            card = card.child(
                self.btn(
                    "check",
                    t.poll_end,
                    show(Dialog::Confirm {
                        title: t.poll_end.into(),
                        detail: t.poll_end_detail.into(),
                        action,
                    }),
                )
                .id(format!("poll-end-{}", message.id))
                .self_start(),
            );
        }
        card
    }
}
