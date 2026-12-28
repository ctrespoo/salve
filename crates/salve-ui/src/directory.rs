//! Explicit Matrix directory searches. Typing here must not trigger the people
//! search or send queries before the user submits them.
use super::*;

use pagination::{Pages, Step};

impl Pages<DirectoryRoom> {
    pub(super) fn set_requested(&mut self, id: &RoomId, requested: bool) {
        if let Some(items) = self.items.as_mut()
            && let Some(room) = Arc::make_mut(items).iter_mut().find(|r| r.id == *id)
        {
            room.action = if requested { DirectoryAction::Requested } else { DirectoryAction::RequestInvite };
        }
    }
}

impl Salve {
    pub(super) fn browse_directory(&mut self, step: Step, cx: &App) {
        let from = self.form.directory.cursor(step);
        let query = self.text(Field::DirectoryQuery, cx);
        self.error = None;
        self.request(Command::BrowseDirectory { query, from }, Pending::Directory(step));
    }
    fn directory_entry(&self, room: &DirectoryRoom) -> Div {
        let t = self.t;
        let p = self.p;
        let address = room.alias.as_deref().unwrap_or_else(|| room.id.as_str());
        let title = if room.name.is_empty() { address } else { &room.name };
        let action = if self.room(&room.id).is_some_and(|r| r.membership == Membership::Joined)
            || self.space(&room.id).is_some_and(|c| c.membership == Membership::Joined)
        {
            DirectoryAction::Open
        } else {
            room.action
        };
        let card = col()
            .gap_2()
            .rounded(px(16.))
            .bg(rgb(p.soft))
            .p_3()
            .child(
                row()
                    .gap_2()
                    .child(icon(if room.space { "users" } else { "hash" }, 18., p.accent))
                    .child(bold(title.to_owned(), 16., p.fg).truncate().flex_1()),
            )
            .when(!room.name.is_empty(), |d| d.child(label(address.to_owned(), 13., p.sub).truncate()))
            .when(!room.topic.is_empty(), |d| d.child(self.hint(room.topic.to_string())))
            .when(action == DirectoryAction::RequestInvite, |d| d.child(label(t.request_hint, 13., p.sub)));
        let mut bottom = row().gap_2().flex_wrap().justify_between().child(label(
            format!(
                "{} · {}",
                if room.space { t.community } else { t.directory_room },
                self.member_count(room.members)
            ),
            13.,
            p.sub,
        ));
        let id = room.id.clone();
        let busy = self.pending(|cmd| matches!(cmd,Command::SetInviteRequest{room,..} if room==&id));
        if busy {
            bottom = bottom.child(self.hint(t.submitting));
        } else {
            let (ic, name) = match action {
                DirectoryAction::Open => ("arrow-right", t.directory_open),
                DirectoryAction::Join => ("arrow-right", t.join),
                DirectoryAction::RequestInvite => ("user", t.request_join),
                DirectoryAction::Requested => ("x", t.cancel_request),
                DirectoryAction::Unavailable => return card.child(bottom.child(self.hint(t.invite_only))),
            };
            let uid = format!("directory-{}", id.as_str());
            bottom = bottom.child(
                self.btn(ic, name, move |s, w, cx| match action {
                    DirectoryAction::Open => {
                        s.outcome(Pending::Navigate(None), Outcome::Room(id.clone()), w, cx)
                    }
                    DirectoryAction::Join => s.submit_form(Command::JoinByAddress(id.as_str().into()), w, cx),
                    DirectoryAction::RequestInvite | DirectoryAction::Requested => {
                        let requested = action == DirectoryAction::RequestInvite;
                        s.error = None;
                        s.request(
                            Command::SetInviteRequest { room: id.clone(), requested },
                            Pending::InviteRequest(id.clone(), requested),
                        );
                    }
                    DirectoryAction::Unavailable => {}
                })
                .id(uid),
            );
        }
        card.child(bottom)
    }
    pub(super) fn directory_form(&self) -> Div {
        let t = self.t;
        let state = &self.form.directory;
        let busy = self.pending(|c| matches!(c, Command::BrowseDirectory { .. }));
        let form = col().gap_3().child(self.hint(t.directory_hint)).child(
            row()
                .gap_2()
                .items_end()
                .child(fill().child(self.field(Field::DirectoryQuery, "search", "")))
                .child(
                    self.tool("arrow-right", t.search, |s, _, cx| s.browse_directory(Step::First, cx))
                        .bg(rgb(self.p.tint)),
                ),
        );
        let mut content = col().gap_2().h(px((self.height - 330.).clamp(185., 472.))).flex_none();
        if busy {
            return form.child(content.child(self.hint(t.searching_now)));
        }
        let Some(items) = state.items.as_deref() else {
            return form.child(content.child(if self.error.is_some() {
                self.btn("refresh-cw", t.retry, |s, _, cx| s.browse_directory(Step::First, cx))
            } else {
                self.btn("search", t.search, |s, _, cx| s.browse_directory(Step::First, cx))
            }));
        };
        if items.is_empty() {
            content = content.child(self.hint(t.directory_empty));
        } else {
            content = content.child(
                fill()
                    .id(format!("directory-page-{}", state.index()))
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_2()
                    .children(items.iter().map(|room| self.directory_entry(room).flex_none())),
            );
        }
        if state.index() > 0 || state.next.is_some() {
            content = content.child(
                row()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .when(state.index() > 0, |d| {
                        d.child(self.btn("arrow-left", t.directory_prev, |s, _, cx| {
                            s.browse_directory(Step::Previous, cx)
                        }))
                    })
                    .when(state.next.is_some(), |d| {
                        d.child(self.btn("arrow-right", t.directory_next, |s, _, cx| {
                            s.browse_directory(Step::Next, cx)
                        }))
                    }),
            );
        }
        form.child(content)
    }
}
