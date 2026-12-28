//! Shared ordering rules for the sidebar and the community editor.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Section {
    Named,
    Text,
    Voice,
}

impl Section {
    pub(super) fn for_category(cat: &Category) -> &'static [Self] {
        if cat.id.is_some() { &[Self::Named] } else { &[Self::Text, Self::Voice] }
    }

    pub(super) fn includes(self, channel: &Channel) -> bool {
        match self {
            Self::Named => true,
            Self::Text => channel.kind != ChannelKind::Voice,
            Self::Voice => channel.kind == ChannelKind::Voice,
        }
    }

    pub(super) fn title<'a>(self, cat: &'a Category, t: &'a Texts) -> &'a str {
        match self {
            Self::Named => display_name(&cat.name, t.category),
            Self::Text => t.channels,
            Self::Voice => t.voices,
        }
    }
}

pub(super) fn symbol(channel: &Channel) -> &'static str {
    match channel.kind {
        ChannelKind::Text => "hash",
        ChannelKind::Announcements => "megaphone",
        ChannelKind::Voice => "volume-2",
    }
}

impl Salve {
    pub(super) fn new_in(&self, community: &RoomId, category: &Option<RoomId>) -> impl IntoElement + use<> {
        let id = community.clone();
        let cat = category.clone();
        self.tool("plus", self.t.new_channel, move |s, w, cx| {
            s.show(Dialog::Channel(id.clone()), w, cx);
            s.form.category = cat.clone();
        })
        .id(SharedString::from(format!("new-in-{category:?}")))
        .size(px(30.))
    }

    fn position_tools(
        &self,
        community: &RoomId,
        category: Option<&RoomId>,
        item: &RoomId,
        previous: Option<&RoomId>,
        next: Option<&RoomId>,
    ) -> Div {
        let mut controls = row().flex_none();
        for (button, label, neighbor, up) in
            [("chevron-up", self.t.move_up, previous, true), ("chevron-down", self.t.move_down, next, false)]
        {
            controls = controls.child(match neighbor {
                None => center()
                    .size(px(36.))
                    .opacity(0.25)
                    .child(icon(button, 18., self.p.sub))
                    .into_any_element(),
                Some(other) => {
                    let (later, earlier) = if up { (item, other) } else { (other, item) };
                    let command = Command::OrganizeSpace {
                        community: community.clone(),
                        change: SpaceChange::PlaceBefore {
                            category: category.cloned(),
                            later: later.clone(),
                            earlier: earlier.clone(),
                        },
                    };
                    self.tool(button, label, move |s, w, cx| s.submit_form(command.clone(), w, cx))
                        .id(SharedString::from(format!("position-{button}-{category:?}-{item}")))
                        .size(px(36.))
                        .into_any_element()
                }
            });
        }
        controls
    }

    fn move_to(&self, community: &Community, id: &RoomId, from: &Option<RoomId>) -> Div {
        let t = self.t;
        let p = self.p;
        let back = self
            .btn("arrow-left", t.back, |s, _, _| {
                s.form.moving = None;
                s.error = None;
            })
            .self_start();
        let Some(channel) = community
            .categories
            .iter()
            .find(|cat| &cat.id == from)
            .and_then(|cat| cat.channels.iter().find(|ch| ch.id == *id))
        else {
            return col().gap_2().child(back).child(self.hint(t.space_changed));
        };
        let mut d = col()
            .gap_3()
            .child(back)
            .child(row().gap_2().child(icon(symbol(channel), 18., p.accent)).child(
                bold(display_name(&channel.name, t.channel).to_owned(), 17., p.fg).min_w_0().truncate(),
            ))
            .child(self.hint(t.move_hint))
            .child(self.section(t.channel_destination));
        for (target, name) in std::iter::once((None, t.no_category)).chain(
            community
                .categories
                .iter()
                .filter_map(|c| c.id.as_ref().map(|id| (Some(id), display_name(&c.name, t.category)))),
        ) {
            if target == from.as_ref() {
                continue;
            }
            let command = Command::OrganizeSpace {
                community: community.id.clone(),
                change: SpaceChange::MoveChannel {
                    channel: id.clone(),
                    from: from.clone(),
                    to: target.cloned(),
                },
            };
            d = d.child(
                self.menu("folder-open", name.to_owned(), move |s, w, cx| {
                    s.submit_form(command.clone(), w, cx);
                })
                .id(SharedString::from(format!("choose-folder-{target:?}")))
                .bg(rgb(p.panel))
                .child(space())
                .child(icon("arrow-right", 16., p.sub)),
            );
        }
        d
    }

    pub(super) fn organize(&self, id: &RoomId) -> Div {
        let (p, t) = (self.p, self.t);
        let Some(community) = self.space(id).filter(|c| c.permissions.manage_channels) else {
            return self.hint(t.permission_hint);
        };
        if let Some((channel, from)) = &self.form.moving {
            return self.move_to(community, channel, from);
        }
        let can_move = community.categories.iter().any(|cat| cat.id.is_some());
        let mut body = col().gap_2().child(self.hint(t.organize_hint));
        for (i, cat) in community.categories.iter().enumerate() {
            for section in Section::for_category(cat) {
                let mut channels = cat.channels.iter().filter(|ch| section.includes(ch)).peekable();
                if cat.id.is_none() && channels.peek().is_none() {
                    continue;
                }
                let mut header = row().gap_1().mt_2().child(
                    bold(section.title(cat, t).to_owned(), 15., p.accent).truncate().flex_1().min_w_0(),
                );
                if let Some(cid) = &cat.id {
                    let previous = i.checked_sub(1).and_then(|k| community.categories[k].id.as_ref());
                    let next = community.categories.get(i + 1).and_then(|c| c.id.as_ref());
                    header = header
                        .child(self.new_in(id, &cat.id))
                        .child(self.position_tools(id, None, cid, previous, next));
                }
                body = body.child(header);
                if channels.peek().is_none() {
                    body = body.child(self.hint(t.empty_category));
                }
                let mut previous = None;
                while let Some(ch) = channels.next() {
                    let next = channels.peek().map(|c| &c.id);
                    let mut line = row()
                        .bg(rgb(p.panel))
                        .pl_2()
                        .pr_1()
                        .py_1()
                        .gap_1()
                        .rounded(px(12.))
                        .child(icon(symbol(ch), 16., p.sub))
                        .child(
                            label(display_name(&ch.name, t.channel).to_owned(), 15., p.fg)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        );
                    if can_move && ch.access == ChannelAccess::Joined {
                        let start = (ch.id.clone(), cat.id.clone());
                        line = line.child(
                            self.tool("folder-open", t.move_channel, move |s, _, _| {
                                s.form.moving = Some(start.clone());
                                s.error = None;
                            })
                            .id(SharedString::from(format!("move-{:?}-{}", cat.id, ch.id)))
                            .size(px(36.)),
                        );
                    }
                    body = body.child(line.child(self.position_tools(
                        id,
                        cat.id.as_ref(),
                        &ch.id,
                        previous,
                        next,
                    )));
                    previous = Some(&ch.id);
                }
            }
        }
        if community.categories.is_empty() {
            body = body.child(self.hint(t.no_channels));
        }
        body.child(
            row()
                .flex_wrap()
                .gap_2()
                .mt_2()
                .child(self.btn("hash", t.new_channel, show(Dialog::Channel(id.clone()))))
                .child(self.btn("plus", t.new_category, show(Dialog::Category(id.clone())))),
        )
    }
}
