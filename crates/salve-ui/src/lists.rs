//! Personal inbox filters backed by Matrix user tags. Selection is local
//! until save. Only memberships that changed in this editor are submitted.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Editor {
    initial: BTreeSet<RoomId>,
    selected: BTreeSet<RoomId>,
    /// Rooms sent in earlier saves. A failed save may have changed any of them.
    attempted: BTreeSet<RoomId>,
    submitted: Option<ChatList>,
}

impl Editor {
    fn toggle(&mut self, room: &RoomId) {
        if !self.selected.remove(room) {
            self.selected.insert(room.clone());
        }
    }

    fn changes(&mut self, list: ChatList) -> Command {
        let unsettled = |id: &&RoomId| !self.initial.contains(*id) || self.attempted.contains(*id);
        let add: Vec<_> = self.selected.iter().filter(unsettled).cloned().collect();
        let remove: Vec<_> =
            self.initial.union(&self.attempted).filter(|id| !self.selected.contains(*id)).cloned().collect();
        self.attempted.extend(add.iter().chain(&remove).cloned());
        Command::EditChatList { list, add, remove }
    }
}

impl Salve {
    fn list_choices(&self) -> impl Iterator<Item = &Room> {
        self.rooms
            .iter()
            .map(Arc::as_ref)
            .filter(|room| room.membership == Membership::Joined && self.list_chat(room))
    }

    pub(super) fn active_chat_list(&self, list: &ChatList) -> Div {
        let t = self.t;
        let p = self.p;
        row()
            .gap_1()
            .child(
                self.hit("active-list", t.chat_list_filter, show(Dialog::ChatLists(None)))
                    .min_w_0()
                    .flex_1()
                    .gap_2()
                    .rounded_full()
                    .h(px(32.))
                    .px_3()
                    .bg(rgb(p.tint))
                    .child(icon("chat-lists", 16., p.accent))
                    .child(bold(list.name().to_owned(), 14., p.accent).flex_1().truncate())
                    .child(icon("chevron-down", 14., p.accent)),
            )
            .child(
                self.tool(
                    "pencil",
                    t.chat_list_edit,
                    show(Dialog::EditList { list: Some(list.clone()), room: None }),
                )
                .size(px(32.)),
            )
            .child(self.tool("x", t.all, Self::reset_chat_filters).size(px(32.)))
    }

    pub(super) fn chat_lists(&self, room: Option<&RoomId>) -> Div {
        let t = self.t;
        let p = self.p;
        let mut counts = BTreeMap::new();
        for chat in self.list_choices() {
            for tag in chat.lists.iter() {
                *counts.entry(tag).or_insert(0usize) += 1;
            }
        }
        let mut panel = col()
            .gap_3()
            .child(self.hint(if room.is_some() { t.chat_list_room } else { t.chat_list_tip }))
            .child(self.primary(
                "plus",
                t.chat_list_new,
                show(Dialog::EditList { list: None, room: room.cloned() }),
            ));
        if !counts.is_empty() {
            panel = panel.child(self.rule());
        }
        for (index, (name, count)) in counts.into_iter().enumerate() {
            let selected = match room {
                Some(id) => self.room(id).is_some_and(|r| r.lists.contains(name)),
                None => matches!(&self.filter, Filter::List(list) if name == list),
            };
            let label = name.name().to_owned();
            let list = name.clone();
            let target = room.cloned();
            let choice = self
                .hit(format!("chat-list-{index}"), label.clone(), move |s, w, cx| {
                    if let Some(id) = &target {
                        let Some(chat) = s.room(id) else { return };
                        if chat.lists.contains(&list) != selected {
                            return;
                        }
                        let ids = vec![id.clone()];
                        let (add, remove) = if selected { (vec![], ids) } else { (ids, vec![]) };
                        s.submit_form(Command::EditChatList { list: list.clone(), add, remove }, w, cx);
                    } else {
                        s.close(w, cx);
                        s.reset_chat_filters(w, cx);
                        s.filter = Filter::List(list.clone());
                    }
                })
                .flex_1()
                .min_w_0()
                .px_2()
                .h(px(46.))
                .gap_3()
                .when(selected, |d| d.bg(rgb(p.tint)))
                .child(icon(
                    if selected {
                        "circle-check"
                    } else if room.is_some() {
                        "circle"
                    } else {
                        "chat-lists"
                    },
                    19.,
                    if selected { p.accent } else { p.sub },
                ))
                .child(self.title(label, 15.).flex_1().truncate())
                .child(pill(count.to_string(), p.sub, p.soft));
            panel = panel.child(row().gap_2().child(choice).when(room.is_none(), |d| {
                d.child(
                    self.tool(
                        "pencil",
                        t.chat_list_edit,
                        show(Dialog::EditList { list: Some(name.clone()), room: None }),
                    )
                    .id(format!("edit-list-{index}")),
                )
            }));
        }
        panel
    }

    pub(super) fn prepare_chat_list(
        &mut self,
        list: Option<&ChatList>,
        room: Option<&RoomId>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.set(Field::Name, "", w, cx);
        self.set(Field::PaletteQuery, "", w, cx);
        self.fields[&Field::PaletteQuery].update(cx, |i, cx| i.set_placeholder(self.t.search, w, cx));
        let initial: BTreeSet<_> = self
            .list_choices()
            .filter(|chat| list.is_some_and(|list| chat.lists.contains(list)))
            .map(|chat| chat.id.clone())
            .collect();
        let mut selected = initial.clone();
        if let Some(id) = room {
            selected.insert(id.clone());
        }
        self.form.list = Editor { initial, selected, ..Default::default() };
    }

    fn new_list(&self, cx: &App) -> Result<ChatList, String> {
        let list = ChatList::new(self.value(Field::Name, cx).trim())
            .ok_or_else(|| self.t.chat_list_invalid.replace("{}", &ChatList::MAX_CHARS.to_string()))?;
        if self.form.list.submitted.as_ref() != Some(&list)
            && self.list_choices().any(|r| r.lists.contains(&list))
        {
            return Err(self.t.chat_list_duplicate.to_owned());
        }
        Ok(list)
    }

    pub(super) fn save_chat_list(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(Dialog::EditList { list, .. }) = &self.dialog else { return };
        let list = match list {
            Some(list) => list.clone(),
            None => {
                self.form.required = true;
                let Ok(list) = self.new_list(cx) else { return };
                if self.form.list.selected.is_empty() {
                    return;
                }
                list
            }
        };
        // The core rejects the whole change if it names a room we left since the failed attempt.
        let mut attempted = std::mem::take(&mut self.form.list.attempted);
        attempted.retain(|id| self.room(id).is_some_and(|room| room.membership == Membership::Joined));
        self.form.list.attempted = attempted;
        if self.form.list.attempted.is_empty() && self.form.list.initial == self.form.list.selected {
            return self.close(w, cx);
        }
        self.form.list.submitted = Some(list.clone());
        let changes = self.form.list.changes(list);
        self.submit_form(changes, w, cx);
    }

    pub(super) fn chat_list_saved(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(list) = self.form.list.submitted.take() {
            if self.form.list.selected.is_empty() {
                if matches!(&self.filter, Filter::List(current) if current == &list) {
                    self.reset_chat_filters(w, cx);
                }
            } else if matches!(self.dialog, Some(Dialog::EditList { room: None, .. })) {
                self.reset_chat_filters(w, cx);
                self.filter = Filter::List(list);
            }
        }
        self.close(w, cx);
    }

    fn list_member(&self, room: &Room) -> Button {
        let p = self.p;
        let t = self.t;
        let chosen = self.form.list.selected.contains(&room.id);
        let name = self.chat_title(room);
        let id = room.id.clone();
        self.hit(format!("list-room-{id}"), name.clone(), move |s, _, _| s.form.list.toggle(&id))
            .w_full()
            .px_2()
            .h(px(52.))
            .gap_3()
            .when(chosen, |d| d.bg(rgb(p.tint)))
            .child(self.room_avatar(room, 34.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(self.title(name, 15.).truncate())
                    .when(room.archived, |d| d.child(label(t.archived_chats, 12., p.sub))),
            )
            .child(icon(
                if chosen { "circle-check" } else { "circle" },
                20.,
                if chosen { p.accent } else { p.sub },
            ))
    }

    pub(super) fn chat_list_editor(&self, list: Option<&ChatList>, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        let n = self.form.list.selected.len();
        let removing = n == 0 && list.is_some();
        let query = picker::fold(self.value(Field::PaletteQuery, cx).trim());
        let choices: Vec<_> = self
            .rooms
            .iter()
            .filter(|room| room.membership == Membership::Joined && self.list_chat(room))
            .filter(|room| query.is_empty() || picker::fold(&self.chat_title(room)).contains(&query))
            .cloned()
            .collect();
        let mut body = col().gap_3().child(match list {
            Some(name) => self.title(name.name().to_owned(), 18.).truncate(),
            None => self.field(Field::Name, "chat-lists", t.chat_list_name),
        });
        if self.form.failed {
            body = body.child(self.hint(t.chat_list_partial))
        }
        if list.is_none() && self.form.required {
            if let Err(issue) = self.new_list(cx) {
                body = body.child(label(issue, 14., p.bad));
            } else if n == 0 {
                body = body.child(label(t.chat_list_pick, 14., p.bad));
            }
        }
        if !query.is_empty() || choices.len() > 5 {
            body = body.child(self.field(Field::PaletteQuery, "search", ""));
        }
        body = body.child(
            row()
                .h(px(32.))
                .child(self.hint(if n == 1 {
                    t.selected_chat.to_owned()
                } else {
                    t.selected_count.replace("{}", &n.to_string())
                }))
                .child(space())
                .when(n > 0, |d| {
                    d.child(
                        self.tool("x-circle", t.chat_list_clear, |s, _, _| s.form.list.selected.clear())
                            .size(px(32.)),
                    )
                }),
        );
        if choices.is_empty() {
            body = body.child(self.hint(if query.is_empty() { t.empty_inbox } else { t.none }).py_2());
        } else {
            let weak = self.weak.clone();
            let rows = ((self.height - 430.) / 52.).floor().clamp(2., 7.) as usize;
            let height = px(52. * rows.min(choices.len()) as f32);
            body = body.child(
                gpui_kit::uniform_list("list-rooms", choices.len(), move |range, _, cx| {
                    let Some(view) = weak.upgrade() else { return vec![] };
                    let s = view.read(cx);
                    range.map(|i| s.list_member(&choices[i])).collect()
                })
                .w_full()
                .h(height)
                .flex_none(),
            );
        }
        let save = if removing {
            body = body.child(self.hint(t.chat_list_no_chats));
            self.danger("", t.chat_list_remove, Self::save_chat_list)
        } else {
            self.primary("check", if list.is_some() { t.save } else { t.create }, Self::save_chat_list)
        };
        body.child(row().flex_wrap().gap_2().justify_end().child(self.cancel_form()).child(save))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_edited_conversations_are_sent_to_matrix() {
        let mut editor = Editor::default();
        let (a, b, c, d) = (RoomId::new("a"), RoomId::new("b"), RoomId::new("c"), RoomId::new("d"));
        editor.initial.extend([a.clone(), b.clone()]);
        editor.selected = editor.initial.clone();
        for id in [&a, &b, &b, &c, &d, &d] {
            editor.toggle(id);
        }
        let list = ChatList::new("Amigos").unwrap();
        assert_eq!(
            editor.changes(list.clone()),
            Command::EditChatList { list, add: vec![c], remove: vec![a] }
        );
    }

    #[test]
    fn a_retry_settles_every_room_from_the_failed_save() {
        let mut editor = Editor::default();
        let (a, b, c) = (RoomId::new("a"), RoomId::new("b"), RoomId::new("c"));
        editor.initial.insert(c.clone());
        editor.selected.extend([a.clone(), b.clone()]);
        let list = ChatList::new("Amigos").unwrap();
        editor.changes(list.clone());
        editor.toggle(&a);
        editor.toggle(&c);
        assert_eq!(
            editor.changes(list.clone()),
            Command::EditChatList { list, add: vec![b, c], remove: vec![a] }
        );
    }
}
