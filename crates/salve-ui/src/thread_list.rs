//! Browse thread roots without moving the chat's scroll position.

use super::*;
use pagination::{Pages, Step};

#[derive(Default)]
pub(super) struct Index {
    pub room: Option<RoomId>,
    pub pages: Pages<ThreadEntry>,
    filter: ThreadFilter,
    retry: Option<Step>,
}

impl Index {
    pub fn sync(&mut self, items: &[TimelineItem]) {
        let Some(page) = &mut self.pages.items else { return };
        let entries = Arc::make_mut(page);
        for (id, body) in messages::confirmed_changes(items) {
            for entry in entries.iter_mut() {
                for message in std::iter::once(&mut entry.root).chain(entry.latest.as_mut()) {
                    if &message.event == id {
                        messages::update_result(message, body);
                    }
                }
            }
        }
    }
}

impl Salve {
    pub(super) fn load_threads(&mut self, step: Step) {
        let Some(room) = self.chat.clone() else { return };
        let index = &mut self.desk.thread_list;
        index.room = Some(room.clone());
        index.retry = Some(step);
        let filter = index.filter;
        let from = index.pages.cursor(step);
        self.desk.query_id += 1;
        self.desk.busy = true;
        self.desk.result_error = None;
        self.request(
            Command::ListThreads { room: room.clone(), filter, from },
            Pending::Threads(room, self.desk.query_id, step),
        );
    }

    fn thread_card(&self, room: &RoomId, entry: &ThreadEntry) -> Button {
        let root = &entry.root;
        let id = ThreadId { room: room.clone(), root: root.event.clone() };
        let t = self.t;
        let p = self.p;
        let count = if entry.replies == 1 {
            t.thread_one.into()
        } else {
            t.thread_count.replace("{}", &entry.replies.to_string())
        };
        let latest = entry
            .latest
            .as_ref()
            .filter(|reply| !self.desk.ignored.iter().any(|person| person.id == reply.sender.id));
        let date = self.when(latest.unwrap_or(root).timestamp_ms);
        self.hit(format!("thread-{}", root.event), t.thread_open, move |s, w, cx| {
            s.show_discussion(id.clone(), w, cx);
        })
        .flex_col()
        .items_start()
        .w_full()
        .min_w_0()
        .flex_none()
        .gap_2()
        .p_3()
        .rounded(px(14.))
        .bg(rgb(p.panel))
        .child(
            row()
                .w_full()
                .gap_2()
                .child(self.face(&root.sender, 26.))
                .child(bold(root.sender.name.to_string(), 14., p.fg).min_w_0().flex_1().truncate())
                .child(label(date, 12., p.sub).flex_none()),
        )
        .child(label(self.preview_text(&root.content), 15., p.fg).w_full().truncate())
        .when_some(latest, |d, reply| {
            d.child(
                row().w_full().gap_2().child(icon("reply", 14., p.sub)).child(
                    label(
                        format!("{} · {}", reply.sender.name, self.preview_text(&reply.content)),
                        13.,
                        p.sub,
                    )
                    .truncate()
                    .min_w_0()
                    .flex_1(),
                ),
            )
        })
        .child(
            row()
                .w_full()
                .gap_2()
                .child(icon("messages-square", 16., p.accent))
                .child(bold(count, 13., p.accent).flex_1().min_w_0().truncate())
                .child(icon("arrow-right", 15., p.sub)),
        )
    }

    pub(super) fn thread_list_panel(&self, mut panel: Div) -> Div {
        let t = self.t;
        let index = &self.desk.thread_list;
        let pages = &index.pages;
        let Some(room) = self.chat.as_ref() else { return panel };
        let mut tabs = row().px_3().py_2().gap_1().flex_none();
        for (filter, label) in
            [(ThreadFilter::All, t.activity_all), (ThreadFilter::Participated, t.thread_joined)]
        {
            tabs = tabs.child(
                self.choice(label, filter == index.filter, move |s, _, _| {
                    if s.desk.thread_list.filter != filter {
                        s.desk.thread_list = Index { filter, ..Index::default() };
                        s.load_threads(Step::First);
                    }
                })
                .flex_1()
                .px_1(),
            );
        }
        panel = panel.child(tabs.child(self.tool("refresh-cw", t.threads_refresh, |s, _, _| {
            if !s.desk.busy {
                s.load_threads(Step::First);
            }
        })));
        if self.desk.busy {
            return panel.child(center().p_4().child(self.hint(t.loading)));
        }
        if let Some(kind) = self.desk.result_error {
            let retry = index.retry.unwrap_or(Step::First);
            return panel.child(col().p_3().gap_3().child(self.hint(self.failure(kind))).child(self.btn(
                "refresh-cw",
                t.retry,
                move |s, _, _| s.load_threads(retry),
            )));
        }
        let mut entries = pages
            .items
            .iter()
            .flat_map(|page| page.iter())
            .filter(|entry| !self.desk.ignored.iter().any(|p| p.id == entry.root.sender.id))
            .peekable();
        if entries.peek().is_none() {
            let tip = match index.filter {
                ThreadFilter::All => t.threads_hint,
                ThreadFilter::Participated => t.threads_mine_empty,
            };
            panel = panel.child(
                col()
                    .p_4()
                    .gap_2()
                    .child(icon("messages-square", 28., self.p.accent))
                    .child(bold(t.threads_empty, 16., self.p.fg))
                    .child(self.hint(tip)),
            );
        } else {
            panel = panel.child(
                fill()
                    .gap_2()
                    .p_3()
                    .id(format!("threads-{}-{:?}-{}", room, index.filter, pages.index()))
                    .overflow_y_scroll()
                    .children(entries.map(|entry| self.thread_card(room, entry))),
            );
        }
        if pages.index() > 0 || pages.next.is_some() {
            panel = panel.child(
                row()
                    .flex_wrap()
                    .flex_none()
                    .justify_between()
                    .gap_1()
                    .p_2()
                    .when(pages.index() > 0, |d| {
                        d.child(
                            self.btn("arrow-left", t.threads_newer, |s, _, _| s.load_threads(Step::Previous)),
                        )
                    })
                    .when(pages.next.is_some(), |d| {
                        d.child(
                            self.btn("arrow-right", t.threads_older, |s, _, _| s.load_threads(Step::Next)),
                        )
                    }),
            );
        }
        panel
    }
}
