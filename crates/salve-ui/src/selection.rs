//! Selection holds stable event identifiers, never row indices or message
//! contents. Resolve them in display order when the user takes an action.

use super::*;

pub(super) fn selectable(m: &Message) -> bool {
    messages::sent(m)
        && matches!(
            m.body,
            Body::Text(_)
                | Body::Spoiler { .. }
                | Body::Image(_)
                | Body::Video(_)
                | Body::File(_)
                | Body::Voice { .. }
                | Body::Sticker(_)
        )
}

pub(super) fn ordered<'a>(timeline: &'a Timeline, ids: &'a [EventId]) -> impl Iterator<Item = &'a Message> {
    timeline.items.iter().filter_map(move |entry| {
        let TimelineItem::Message(m) = entry else { return None };
        (selectable(m) && ids.contains(m.event.as_ref()?)).then_some(m.as_ref())
    })
}

impl Salve {
    pub(super) fn clear_selection(&mut self) {
        if !self.desk.selected_messages.is_empty() {
            self.desk.selected_messages.clear();
            self.history.remeasure();
        }
    }

    pub(super) fn toggle_selection(&mut self, event: &EventId, w: &mut Window, cx: &mut Cx) {
        if self.recorder.is_some() {
            return;
        }
        if self.dialog.is_some() {
            self.close(w, cx);
        }
        if let Some(index) = self.desk.selected_messages.iter().position(|id| id == event) {
            self.desk.selected_messages.remove(index);
        } else if self.desk.selected_messages.len() < MAX_SELECTION
            && self
                .timeline
                .as_ref()
                .is_some_and(|timeline| ordered(timeline, std::slice::from_ref(event)).next().is_some())
        {
            if self.desk.selected_messages.is_empty() {
                self.stop_typing();
                self.close_panel();
                self.focus.focus(w, cx);
                self.desk.reply_swipe = Default::default();
            }
            self.desk.selected_messages.push(event.clone());
        }
        self.history.remeasure();
    }

    pub(super) fn reconcile_selection(&mut self, timeline: &Timeline, w: &mut Window, cx: &mut Cx) {
        if let Some(Dialog::Forward(events)) = &self.dialog
            && ordered(timeline, events).count() != events.len()
        {
            self.close(w, cx);
            self.error = Some(FailureKind::NotFound);
        }
        if self.desk.selected_messages.is_empty() {
            return;
        }
        let count = ordered(timeline, &self.desk.selected_messages).count();
        if count != self.desk.selected_messages.len() {
            self.desk.selected_messages =
                ordered(timeline, &self.desk.selected_messages).filter_map(|m| m.event.clone()).collect();
            self.history.remeasure();
        }
    }

    fn selected_events(&self) -> Vec<EventId> {
        let Some(tl) = &self.timeline else { return vec![] };
        ordered(tl, &self.desk.selected_messages).filter_map(|m| m.event.clone()).collect()
    }

    fn copy_selection(&mut self, _: &mut Window, cx: &mut Cx) {
        let Some(tl) = &self.timeline else { return };
        let mut text = String::new();
        for m in ordered(tl, &self.desk.selected_messages) {
            if !text.is_empty() {
                text.push('\n');
            }
            if self.desk.selected_messages.len() > 1 {
                text.push('[');
                text.push_str(&self.time(m.timestamp_ms));
                text.push_str("] ");
                text.push_str(&m.sender.name);
                text.push_str(" · ");
            }
            text.push_str(&self.summary(m));
        }
        if !text.is_empty() {
            self.copy_text(text, cx);
            self.clear_selection();
        }
    }

    pub(super) fn message_count(&self, n: usize) -> String {
        if n == 1 {
            self.t.selected_one_message.into()
        } else {
            self.t.selected_messages.replace("{}", &n.to_string())
        }
    }

    pub(super) fn selection_bar(&self, side: bool) -> Div {
        let t = self.t;
        let p = self.p;
        let selected = &self.desk.selected_messages;
        let all_saved =
            self.current().is_some_and(|room| selected.iter().all(|event| room.bookmarks.contains(event)));
        let n = selected.len();
        let compact = side || self.width < 520.;
        let title = if n >= MAX_SELECTION {
            t.selection_limit.replace("{}", &MAX_SELECTION.to_string())
        } else {
            self.message_count(n)
        };
        self.bar()
            .bg(rgb(p.tint))
            .when(compact, |d| d.px_2().gap_1())
            .child(self.tool("x", t.cancel, |s, _, _| s.clear_selection()))
            .child(
                bold(if compact { format!("{n} / {MAX_SELECTION}") } else { title }, 15., p.fg)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(self.tool("copy", t.copy, Self::copy_selection))
            .child(self.tinted_tool(
                "bookmark",
                if all_saved { t.unbookmark } else { t.save_for_me },
                if all_saved { p.accent } else { p.fg },
                move |s, _, _| {
                    let Some(room) = s.chat.clone() else { return };
                    let events = s.selected_events();
                    if !events.is_empty() {
                        s.send(Command::SetBookmarks { room, events, saved: !all_saved });
                        s.clear_selection()
                    }
                },
            ))
            .child(self.tinted_tool("arrow-right", t.forward, p.accent, |s, w, cx| {
                let events = s.selected_events();
                if !events.is_empty() {
                    s.show(Dialog::Forward(events.into()), w, cx);
                }
            }))
    }

    pub(super) fn selection_overlay(&self, item: Div, m: &Message, index: usize) -> Div {
        if self.desk.selected_messages.is_empty() {
            return item;
        }
        let Some(event) = m.event.as_ref().filter(|_| selectable(m)) else {
            return item.opacity(0.6).relative().child(div().absolute().inset_0().size_full().occlude());
        };
        let selected = self.desk.selected_messages.contains(event);
        let available = selected || self.desk.selected_messages.len() < MAX_SELECTION;
        let event = event.clone();
        let p = self.p;
        let name = if selected { self.t.unselect_message } else { self.t.select_messages };
        let activate = self
            .interactive(format!("select-{index}"), name, move |s, w, cx| s.toggle_selection(&event, w, cx))
            .absolute()
            .inset_0()
            .size_full()
            .occlude()
            .pl_2()
            .when(!available, |d| d.opacity(0.4).cursor_default())
            .child(
                center()
                    .size(px(23.))
                    .rounded_full()
                    .border_1()
                    .bg(rgb(if selected { SUN } else { p.panel }))
                    .border_color(rgb(if selected { SUN } else { p.edge }))
                    .when(selected, |d| d.child(icon("check", 16., INK))),
            );
        item.relative().pl(px(40.)).when(selected, |d| d.bg(rgb(p.tint))).child(activate)
    }

    pub(super) fn forward_selected(&mut self, events: &[EventId], w: &mut Window, cx: &mut Cx) {
        let Some(timeline) = self.timeline.as_ref() else { return };
        if self.chat.as_ref() != Some(&timeline.room) || self.form.destinations.is_empty() {
            return;
        }
        let messages: Vec<_> = ordered(timeline, events).map(|m| m.id.clone()).collect();
        if messages.len() != events.len() || messages.is_empty() {
            self.error = Some(FailureKind::NotFound);
            return;
        }
        let from = timeline.room.clone();
        let to = std::mem::take(&mut self.form.destinations);
        self.close(w, cx);
        self.clear_selection();
        self.send(Command::Forward { from, messages, to });
    }

    pub(super) fn forward_report(&self, failures: &[ForwardFailure]) -> Div {
        let t = self.t;
        let p = self.p;
        col()
            .gap_3()
            .child(self.hint(t.forward_issues_hint))
            .children(failures.iter().map(|failure| {
                let positions = failure.positions.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
                col()
                    .gap_1()
                    .p_3()
                    .bg(rgb(p.panel))
                    .rounded(px(12.))
                    .child(bold(self.name(&failure.room).to_owned(), 15., p.fg).truncate())
                    .child(label(format!("{} · {positions}", t.forward_failed_positions), 14., p.accent))
                    .child(self.hint(self.failure(failure.first_problem)))
            }))
            .child(self.btn("check", t.close, Self::close).self_end())
    }
}
