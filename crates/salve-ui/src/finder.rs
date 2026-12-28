//! Cross-room message search. Typing alone never starts a history request.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Area {
    #[default]
    All,
    Chats,
    Channels,
    Saved,
}

impl Area {
    fn includes(self, room: &Room) -> bool {
        room.membership == Membership::Joined
            && match self {
                Self::All => true,
                Self::Chats => room.kind.is_chat(),
                Self::Channels => !room.kind.is_chat(),
                Self::Saved => !room.bookmarks.is_empty(),
            }
    }
}

#[derive(Default)]
pub(super) struct Finder {
    area: Area,
    query: Option<Arc<str>>,
    term: String,
    items: Vec<MessageMatch>,
    seen: HashSet<(RoomId, EventId)>,
    next: Option<u64>,
    checked: usize,
    total: usize,
    unavailable: usize,
}

impl Finder {
    pub fn merge(&mut self, page: MatchPage) {
        self.checked = page.checked;
        self.total = page.total;
        self.unavailable = page.unavailable;
        self.next = page.next;
        // A provider may repeat a boundary event between history pages.
        self.items.extend(
            page.items
                .into_iter()
                .filter(|item| self.seen.insert((item.room.clone(), item.message.event.clone()))),
        );
        self.items.sort_by_key(|item| std::cmp::Reverse(item.message.timestamp_ms));
    }

    pub fn sync(&mut self, timeline: &Timeline) {
        if self.items.is_empty() {
            return;
        }
        for (id, body) in messages::confirmed_changes(&timeline.items) {
            let Some(i) =
                self.items.iter().position(|item| item.room == timeline.room && item.message.event == *id)
            else {
                continue;
            };
            let message = &mut self.items[i].message;
            if messages::update_result(message, body) && !keeps_match(&self.term, &message.content) {
                // Keep the ID in seen so a stale duplicate from a later page cannot bring it back.
                self.items.remove(i);
            }
        }
    }

    pub fn retain_visible(&mut self, rooms: &[Arc<Room>], ignored: &[Person]) {
        if self.items.is_empty() {
            return;
        }
        let eligible: HashMap<_, _> =
            rooms.iter().filter(|r| self.area.includes(r)).map(|r| (&r.id, r)).collect();
        self.items.retain(|item| {
            eligible
                .get(&item.room)
                .is_some_and(|room| self.area != Area::Saved || room.bookmarks.contains(&item.message.event))
                && !ignored.iter().any(|p| p.id == item.message.sender.id)
        });
    }
}

fn keeps_match(term: &str, content: &PreviewContent) -> bool {
    term.is_empty()
        || matches!(content, PreviewContent::Text(text) | PreviewContent::File(text) if picker::fold(text).contains(term))
}

impl Salve {
    fn reset_finder(&mut self, area: Area) {
        if self.form.finder.query.is_some() {
            self.requests.pending.get_mut().retain(|_, op| !matches!(op, Pending::Find));
            self.send(Command::FindMessages(FindRequest::Close));
        }
        self.form.finder = Finder { area, ..Finder::default() };
        self.error = None;
    }

    pub(super) fn end_finder(&mut self, w: &mut Window, cx: &mut Cx) {
        self.reset_finder(Area::All);
        self.set(Field::Find, "", w, cx);
    }

    pub(super) fn finder_changed(&mut self, cx: &App) {
        if let Some(needle) = &self.form.finder.query
            && needle.as_ref() != self.value(Field::Find, cx).trim()
        {
            self.reset_finder(self.form.finder.area);
        }
    }

    pub(super) fn find_from_search(&mut self, w: &mut Window, cx: &mut Cx) {
        let text = self.value(Field::Search, cx);
        self.show(Dialog::Finder, w, cx);
        self.set(Field::Find, &text, w, cx);
        self.focus_field(Field::Find, w, cx);
        self.find_across(false, cx);
    }

    fn finding(&self) -> bool {
        self.requests.pending.borrow().values().any(|op| matches!(op, Pending::Find))
    }

    pub(super) fn find_across(&mut self, more: bool, cx: &App) {
        if self.finding() || !matches!(self.dialog, Some(Dialog::Finder)) {
            return;
        }
        let request = if more {
            let Some(next) = self.form.finder.next else { return };
            FindRequest::Next(next)
        } else {
            let area = self.form.finder.area;
            let text = self.text(Field::Find, cx);
            if text.is_empty() && area != Area::Saved {
                return;
            }
            let source = if area == Area::Saved { SearchSource::Bookmarks } else { SearchSource::History };
            let mut rooms: Vec<_> = self.rooms.iter().filter(|r| area.includes(r)).collect();
            rooms.sort_by_key(|room| std::cmp::Reverse(room.active_ms));
            let rooms = rooms.into_iter().map(|room| room.id.clone()).collect();
            self.form.finder = Finder {
                area,
                term: picker::fold(&text),
                query: Some(Arc::clone(&text)),
                ..Finder::default()
            };
            FindRequest::Start { rooms, text, source }
        };
        self.error = None;
        self.request(Command::FindMessages(request), Pending::Find);
    }

    fn result_card(&self, index: usize) -> Div {
        let Some(item) = self.form.finder.items.get(index) else { return div() };
        let Some(room) = self.room(&item.room).filter(|room| self.form.finder.area.includes(room)) else {
            return div();
        };
        let m = &item.message;
        if self.desk.ignored.iter().any(|p| p.id == m.sender.id) {
            return div();
        }
        let event = m.event.clone();
        let title = self.destination_name(room);
        let target = room.id.clone();
        let p = self.p;
        let name = if matches!(room.kind,RoomKind::Direct { ref with,.. } if with.id ==m.sender.id)
            || room.kind.is_notes()
        {
            title
        } else {
            format!("{} · {}", title, m.sender.name)
        };
        let query = self.form.finder.query.as_deref().unwrap_or_default();
        div().h(px(78.)).w_full().pb_2().child(
            self.hit(format!("match-{index}"), self.t.go_to, move |s, w, cx| {
                s.open_alert_target(
                    alerts::Target { room: target.clone(), event: Some(event.clone()), thread: None },
                    w,
                    cx,
                );
            })
            .gap_2()
            .p_3()
            .size_full()
            .rounded(px(14.))
            .bg(rgb(p.panel))
            .child(self.face(&m.sender, if self.small() { 28. } else { 36. }))
            .child(
                fill()
                    .gap_1()
                    .child(
                        row()
                            .gap_2()
                            .child(bold(name, 14., p.fg).min_w_0().flex_1().truncate())
                            .child(label(self.when(m.timestamp_ms), 12., p.sub).flex_none()),
                    )
                    .child(self.search_snippet(&m.content, query).w_full().truncate()),
            ),
        )
    }

    pub(super) fn finder_view(&self, cx: &App) -> Div {
        let t = self.t;
        let current = &self.form.finder;
        let busy = self.finding();
        let mut tabs = row().gap_1().flex_wrap();
        for (area, name) in [
            (Area::All, t.find_everywhere),
            (Area::Chats, t.chats),
            (Area::Channels, t.find_channels),
            (Area::Saved, t.tab_bookmarks),
        ] {
            tabs = tabs.child(
                self.choice(name, current.area == area, move |s, _, cx| {
                    if s.form.finder.area != area {
                        s.reset_finder(area);
                        s.find_across(false, cx);
                    }
                })
                .px_2(),
            );
        }
        let mut body = col()
            .gap_3()
            .child(
                row().gap_2().child(fill().child(self.field(Field::Find, "search", ""))).child(
                    self.tinted_tool("arrow-right", t.search, INK, |s, _, cx| s.find_across(false, cx))
                        .id("find-across")
                        .bg(rgb(SUN))
                        .when(
                            busy || (current.area != Area::Saved
                                && self.value(Field::Find, cx).trim().is_empty()),
                            |d| d.opacity(0.45).cursor_default(),
                        ),
                ),
            )
            .child(tabs);
        let n = current.items.len();
        if n > 0 {
            let weak = self.weak.clone();
            body = body.child(
                gpui_kit::uniform_list(format!("all-results-{:?}", current.area), n, move |range, _, cx| {
                    let Some(view) = weak.upgrade() else { return vec![] };
                    let view = view.read(cx);
                    range.map(|i| view.result_card(i)).collect()
                })
                .w_full()
                .h(px((self.height - 410.).clamp(110., 395.).min(n as f32 * 78.))),
            );
        } else if !busy {
            let started = current.query.is_some();
            let label = if started { t.none } else { t.find_ready };
            let detail = match (current.area, started) {
                (Area::Saved, true) if current.total == 0 => t.find_no_saved,
                (Area::Saved, _) => t.find_saved_help,
                (_, true) if current.next.is_some() => t.no_recent_matches,
                _ => t.find_guide,
            };
            body =
                body.child(col().p_3().gap_2().child(bold(label, 16., self.p.fg)).child(self.hint(detail)));
        }
        if busy {
            body = body.child(self.hint(t.searching_now));
        } else if self.error.is_some() {
            body = body.child(self.btn("refresh-cw", t.retry, |s, _, cx| s.find_across(false, cx)));
        } else if current.query.is_some() {
            if current.total > 0 {
                body = body.child(
                    self.hint(
                        t.find_progress
                            .replacen("{}", &current.checked.to_string(), 1)
                            .replace("{}", &current.total.to_string()),
                    ),
                );
            }
            if current.unavailable > 0 {
                body = body.child(self.hint(t.find_missing.replace("{}", &current.unavailable.to_string())));
            }
            if current.next.is_some() {
                let more = if current.checked < current.total { t.find_more } else { t.find_earlier };
                body = body.child(self.btn("arrow-right", more, |s, _, cx| s.find_across(true, cx)));
            } else if current.unavailable > 0 {
                body = body.child(self.btn("refresh-cw", t.retry, |s, _, cx| s.find_across(false, cx)));
            }
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_cannot_leave_an_unrelated_hit_in_a_search() {
        assert!(keeps_match("verao", &PreviewContent::Text("Meu verão".into())));
        assert!(!keeps_match("verao", &PreviewContent::Text("Outono".into())));
        assert!(!keeps_match("verao", &PreviewContent::Deleted));
        assert!(keeps_match("", &PreviewContent::Deleted));
    }
}
