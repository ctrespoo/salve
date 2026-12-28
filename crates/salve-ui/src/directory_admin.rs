//! Public discovery is separate from joining. Require confirmation for each
//! change, including registering an address on an otherwise unlisted room.

use super::*;
use DirectoryChange::*;

#[derive(Default)]
pub(super) enum Editor {
    #[default]
    Closed,
    Loading,
    Registering(RoomDirectory),
    Taken(RoomDirectory),
    Ready(RoomDirectory),
    Confirm(RoomDirectory, DirectoryChange),
    Failed(FailureKind),
}

fn propose(change: DirectoryChange) -> impl Click {
    move |s, w, cx| {
        if matches!(s.form.directory_admin, Editor::Ready(_) | Editor::Taken(_))
            && let Editor::Ready(info) | Editor::Taken(info) = std::mem::take(&mut s.form.directory_admin)
        {
            s.layer.focus(w, cx);
            s.form.directory_admin = Editor::Confirm(info, change.clone());
        }
    }
}

impl Salve {
    pub(super) fn change_directory(&mut self, room: RoomId, change: DirectoryChange) {
        if !self.editable_group(&room)
            || !matches!(&self.dialog, Some(Dialog::Settings(id)) if *id == room)
            || matches!(self.form.directory_admin, Editor::Loading | Editor::Registering(_))
        {
            return;
        }
        self.error = None;
        let op = if matches!(change, CopyAlias(_)) {
            Pending::CopyLink
        } else {
            self.form.directory_admin = match std::mem::take(&mut self.form.directory_admin) {
                Editor::Confirm(info, AddAlias(_)) => Editor::Registering(info),
                _ => Editor::Loading,
            };
            Pending::RoomDirectory
        };
        self.request(Command::ManageDirectory { room, change }, op);
    }

    pub(super) fn directory_failed(&mut self, kind: FailureKind, w: &mut Window, cx: &mut Cx) {
        if kind == FailureKind::AliasTaken
            && let Editor::Registering(info) = std::mem::take(&mut self.form.directory_admin)
        {
            self.form.directory_admin = Editor::Taken(info);
            if self.form.settings == manage::Section::Directory {
                self.focus_field(Field::RoomAlias, w, cx);
            }
        } else {
            self.form.directory_admin = Editor::Failed(kind);
        }
    }

    fn confirm_directory(&self, room: &RoomId, info: &RoomDirectory, change: &DirectoryChange) -> Div {
        let t = self.t;
        let (title, hint, address) = match change {
            SetListed(true) => (t.directory_publish, t.directory_publish_info, info.server.to_string()),
            SetListed(false) => (t.directory_unpublish, t.directory_unpublish_info, info.server.to_string()),
            AddAlias(name) => (t.alias_add, t.alias_add_hint, format!("#{name}:{}", info.server)),
            SetPrimary { address, primary: true } => {
                (t.alias_advertise, t.alias_change_info, address.to_string())
            }
            SetPrimary { address, primary: false } => (t.alias_stop, t.alias_stop_info, address.to_string()),
            RemoveAlias(address) => (t.alias_remove, t.alias_remove_info, address.to_string()),
            CopyAlias(_) | Inspect => return div(),
        };
        let id = room.clone();
        let request = change.clone();
        let accept = move |s: &mut Salve, _: &mut Window, _: &mut Cx| {
            s.change_directory(id.clone(), request.clone());
        };
        col()
            .gap_3()
            .p_4()
            .rounded(px(16.))
            .bg(rgb(self.p.panel))
            .child(self.title(title, 18.))
            .child(bold(address, 15., self.p.accent))
            .child(self.hint(hint))
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(self.btn("", t.cancel, |s, _, _| {
                        if let Editor::Confirm(details, _) = std::mem::take(&mut s.form.directory_admin) {
                            s.form.directory_admin = Editor::Ready(details);
                        }
                    }))
                    .child(if matches!(change, RemoveAlias(_)) {
                        self.danger("trash-2", t.alias_remove, accept)
                    } else {
                        self.primary("check", t.confirm, accept)
                    }),
            )
    }

    pub(super) fn room_directory(&self, room: &RoomId, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let mut body = col().gap_3().flex_none();
        let id = room.clone();
        let reload = self
            .btn("refresh-cw", t.directory_reload, move |s, _, _| {
                s.change_directory(id.clone(), Inspect);
            })
            .self_start();
        let info = match &self.form.directory_admin {
            Editor::Closed => return body.child(reload),
            Editor::Loading | Editor::Registering(_) => return body.child(self.hint(t.loading)),
            Editor::Failed(kind) => {
                return body
                    .child(label(self.failure(*kind), 15., p.bad))
                    .child(self.hint(t.directory_failure))
                    .child(reload);
            }
            Editor::Confirm(info, change) => return self.confirm_directory(room, info, change),
            Editor::Ready(info) | Editor::Taken(info) => info,
        };
        let open = matches!(self.access(room), Some(Access::Public | Access::Request));
        let mut listing = col()
            .gap_2()
            .p_4()
            .rounded(px(16.))
            .bg(rgb(p.panel))
            .child(
                row()
                    .gap_2()
                    .child(icon(if info.listed { "globe" } else { "lock-keyhole" }, 18., p.accent))
                    .child(
                        bold(if info.listed { t.directory_listed } else { t.directory_hidden }, 16., p.fg)
                            .flex_1(),
                    ),
            )
            .child(self.hint(t.directory_scope.replace("{}", &info.server)));
        if !open {
            listing = listing.child(self.hint(t.directory_require_access));
        }
        if info.listed || open {
            let title = if info.listed { t.directory_unpublish } else { t.directory_publish };
            listing = listing.child(self.btn("globe", title, propose(SetListed(!info.listed))).self_start());
        }
        body = body.child(listing).child(self.section(t.alias_list)).child(self.hint(t.alias_list_hint));
        if let Some(aliases) = &info.aliases {
            for (i, alias) in aliases.iter().enumerate() {
                let address = &alias.address;
                let primary = info.primary.as_ref() == Some(address);
                let dest = room.clone();
                let value = address.clone();
                let mut buttons = row().flex_wrap().gap_2();
                if open || primary {
                    buttons = buttons.child(
                        self.btn(
                            "hash",
                            if primary { t.alias_stop } else { t.alias_advertise },
                            propose(SetPrimary { address: address.clone(), primary: !primary }),
                        )
                        .id(format!("primary-{i}")),
                    );
                }
                if !primary && !alias.alternate {
                    buttons = buttons.child(
                        self.btn("trash-2", t.alias_remove, propose(RemoveAlias(address.clone())))
                            .id(format!("release-{i}")),
                    );
                }
                body = body.child(
                    col()
                        .gap_2()
                        .p_3()
                        .rounded(px(14.))
                        .bg(rgb(p.panel))
                        .child(
                            row()
                                .gap_1()
                                .child(fill().gap_1().child(bold(address.to_string(), 15., p.fg)).when(
                                    primary || alias.alternate,
                                    |d| {
                                        d.child(label(
                                            if primary { t.alias_primary } else { t.alias_alternate },
                                            13.,
                                            p.accent,
                                        ))
                                    },
                                ))
                                .child(
                                    self.tool("copy", t.copy, move |s, _, _| {
                                        s.change_directory(dest.clone(), CopyAlias(value.clone()));
                                    })
                                    .id(format!("address-{i}")),
                                ),
                        )
                        .child(buttons),
                );
            }
            if open {
                let typed = self.text(Field::RoomAlias, cx);
                body = body.child(self.field(Field::RoomAlias, "hash", t.alias_name));
                if matches!(self.form.directory_admin, Editor::Taken(_)) {
                    body = body.child(label(t.alias_taken, 14., p.bad));
                } else if valid_alias_name(&typed) {
                    body = body
                        .child(self.hint(format!("#{typed}:{}", info.server)))
                        .child(self.btn("plus", t.alias_add, propose(AddAlias(typed))).self_start());
                } else {
                    body = body.child(self.hint(t.alias_name_hint));
                }
            }
        } else {
            body = body.child(self.hint(t.alias_missing));
        }
        body.child(line(p.line)).child(reload)
    }
}
