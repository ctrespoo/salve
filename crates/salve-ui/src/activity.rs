//! One notification inbox for private chats, groups and community rooms.

use super::*;
use pagination::{Pages, Step};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Filter {
    #[default]
    All,
    Unread,
    Highlights,
}

#[derive(Default)]
pub(super) struct Inbox {
    pub pages: Pages<ActivityItem>,
    pub newer: bool,
    filter: Filter,
}

impl Filter {
    fn includes(self, item: &ActivityItem) -> bool {
        match self {
            Self::All => true,
            Self::Unread => !item.read,
            Self::Highlights => item.highlighted,
        }
    }
}

impl Salve {
    pub(super) fn activity_button(&self) -> Button {
        let highlighted = self
            .rooms
            .iter()
            .filter(|r| r.membership == Membership::Joined && r.notify != NotifyMode::Muted)
            .map(|r| r.mentions)
            .fold(0u32, u32::saturating_add);
        self.tinted_tool("bell", self.t.activity_inbox, self.p.sub, show(Dialog::Activity)).relative().when(
            highlighted > 0,
            |d| {
                let value = if highlighted > 99 { "99+".into() } else { highlighted.to_string() };
                d.child(pill(value, WHITE, RED).absolute().right(px(-5.)).bottom(px(-2.)))
            },
        )
    }

    pub(super) fn load_activity(&mut self, step: Step) {
        let from = self.form.activity.pages.cursor(step);
        if matches!(step, Step::First) {
            self.form.activity.newer = false;
        }
        self.error = None;
        self.request(Command::LoadActivity { from }, Pending::Activity(step))
    }

    fn activity_entry(&self, item: &ActivityItem) -> Button {
        let p = self.p;
        let m = &item.message;
        let target = alerts::Target {
            room: item.room.clone(),
            event: Some(m.event.clone()),
            thread: item.thread.clone(),
        };
        let title = self.name(&item.room).to_owned();
        let direct = self.room(&item.room).is_some_and(|r| matches!(r.kind, RoomKind::Direct { .. }));
        let sender = m.sender.name.to_string();
        let when = self.when(m.timestamp_ms);
        let lead = if direct { sender.clone() } else { title };
        let text = self.preview_text(&m.content);
        let preview = if direct { text } else { format!("{sender} · {text}") };
        self.hit(format!("notice-{}-{}", item.room, m.event), lead.clone(), move |s, w, cx| {
            s.open_alert_target(target.clone(), w, cx)
        })
        .w_full()
        .flex_none()
        .gap_3()
        .p_3()
        .rounded(px(14.))
        .bg(rgb(if !item.read { p.tint } else { p.panel }))
        .child(self.face(&m.sender, if self.small() { 34. } else { 42. }))
        .child(
            fill()
                .gap_1()
                .child(
                    row()
                        .gap_2()
                        .child(bold(lead, 15., p.fg).flex_1().min_w_0().truncate())
                        .when(item.thread.is_some(), |d| d.child(icon("messages-square", 14., p.sub)))
                        .when(item.highlighted, |d| d.child(icon("bell", 15., p.accent)))
                        .child(label(when, 12., p.sub).flex_none()),
                )
                .child(
                    row()
                        .gap_2()
                        .min_w_0()
                        .child(
                            label(preview, 14., if item.read { p.sub } else { p.fg })
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .when(!item.read, |d| {
                            d.child(div().flex_none().size(px(8.)).rounded_full().bg(rgb(p.accent)))
                        }),
                ),
        )
    }

    pub(super) fn activity_view(&self) -> Div {
        let t = self.t;
        let p = self.p;
        let inbox = &self.form.activity;
        let pages = &inbox.pages;
        let filter = inbox.filter;
        let busy = self.pending(|cmd| matches!(cmd, Command::LoadActivity { .. }));
        let mut view = col()
            .gap_3()
            .child(
                row()
                    .gap_1()
                    .flex_wrap()
                    .children(
                        [
                            (Filter::All, t.activity_all),
                            (Filter::Unread, t.activity_unread),
                            (Filter::Highlights, t.activity_mentions),
                        ]
                        .into_iter()
                        .map(|(choice, text)| {
                            self.choice(text, filter == choice, move |s, _, _| {
                                s.form.activity.filter = choice
                            })
                        }),
                    )
                    .child(space())
                    .child(
                        self.tool("refresh-cw", t.activity_refresh, |s, _, _| s.load_activity(Step::First)),
                    ),
            )
            .child(self.hint(t.activity_hint));
        if inbox.newer {
            view = view.child(
                self.btn("refresh-cw", t.activity_new, |s, _, _| s.load_activity(Step::First)).self_start(),
            );
        }
        if busy {
            return view
                .child(center().gap_2().py_5().child(icon("clock", 18., p.sub)).child(self.hint(t.loading)));
        }
        let Some(items) = &pages.items else {
            return view
                .child(self.btn("refresh-cw", t.retry, |s, _, _| s.load_activity(Step::First)).self_start());
        };
        let mut matching = items
            .iter()
            .filter(|item| {
                filter.includes(item)
                    && self.room(&item.room).is_some_and(|room| room.membership == Membership::Joined)
                    && !self.desk.ignored.iter().any(|person| person.id == item.message.sender.id)
            })
            .peekable();
        let height = (self.height - 370.).clamp(153., 440.);
        if matching.peek().is_none() {
            view = view.child(
                col()
                    .h(px(height.min(230.)))
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(icon("bell", 28., p.sub))
                    .child(bold(t.activity_empty, 16., p.fg))
                    .child(self.hint(if filter != Filter::All {
                        t.activity_filtered
                    } else if pages.next.is_some() {
                        t.activity_more
                    } else {
                        t.activity_end
                    })),
            );
        } else {
            view = view.child(
                col()
                    .gap_2()
                    .h(px(height))
                    .min_h_0()
                    .flex_none()
                    .id(format!("inbox-{}-{}", pages.index(), filter as u8))
                    .overflow_y_scroll()
                    .children(matching.map(|item| self.activity_entry(item))),
            );
        }
        if pages.index() > 0 || pages.next.is_some() {
            view = view.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .justify_between()
                    .when(pages.index() > 0, |d| {
                        d.child(
                            self.btn("arrow-left", t.activity_newer, |s, _, _| {
                                s.load_activity(Step::Previous)
                            }),
                        )
                    })
                    .when(pages.next.is_some(), |d| {
                        d.child(
                            self.btn("arrow-right", t.activity_older, |s, _, _| s.load_activity(Step::Next)),
                        )
                    }),
            );
        }
        view
    }
}
