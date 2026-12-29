//! Tags identify the current community. Badges describe contributions to
//! that community only. Neither belongs on a person's global profile.
use super::*;
mod catalog;

#[derive(Default)]
enum Mode {
    #[default]
    Overview,
    Details,
    Tag,
    Badges(Vec<CommunityBadge>),
    Design(catalog::Draft),
    Review(RecognitionChange),
}

pub(super) struct Panel {
    member: CommunityMember,
    pub active: bool,
    value: Option<Arc<Recognition>>,
    mode: Mode,
    reopen_catalog: bool,
}

impl Panel {
    fn focus(&mut self, eligible: bool, foreground: bool) -> Option<Command> {
        // Blur suspends requests, but must not remove a visible card or a
        // half-written tag. Loss of access invalidates even a paused card.
        if !eligible {
            self.value = None;
            self.mode = Mode::Overview;
        }
        let active = eligible && foreground;
        if self.active == active {
            return None;
        }
        self.active = active;
        Some(Command::WatchRecognition(active.then(|| self.member.clone())))
    }

    fn received(&mut self, value: Option<Arc<Recognition>>) {
        if (self.active || value.is_none()) && self.value != value {
            self.mode = match &value {
                Some(next)
                    if self.reopen_catalog
                        && next.tag.is_some()
                        && matches!(next.access, RecognitionAccess::Manage { badges: true, .. }) =>
                {
                    self.reopen_catalog = false;
                    Mode::Badges(next.badges.to_vec())
                }
                _ => Mode::Overview,
            };
            self.value = value;
        }
    }

    fn back(&mut self) {
        if let Mode::Design(draft) = &mut self.mode
            && draft.review.take().is_some()
        {
            return;
        }
        self.reopen_catalog = false;
        self.mode = match std::mem::take(&mut self.mode) {
            Mode::Design(_) | Mode::Review(RecognitionChange::ResetCatalog) => {
                Mode::Badges(self.value.as_ref().map(|v| v.badges.to_vec()).unwrap_or_default())
            }
            Mode::Review(RecognitionChange::SetBadges(next)) => Mode::Badges(next.to_vec()),
            Mode::Review(RecognitionChange::SetTag(_)) => Mode::Tag,
            _ => Mode::Overview,
        };
    }
}

// ICU otherwise permits a break immediately after the leading '!' of a
// long opaque room ID. Keep these extra wrap opportunities out of copies.
fn wrapped_id(id: &RoomId) -> String {
    let value = id.as_str();
    let mut display = String::with_capacity(value.len() + 3 * (value.len() / 8));
    for (index, ch) in value.chars().enumerate() {
        if index != 0 && index.is_multiple_of(8) {
            display.push('\u{200b}');
        }
        display.push(ch);
    }
    display
}

fn same_badges(a: &[CommunityBadge], b: &[CommunityBadge]) -> bool {
    a.len() == b.len() && a.iter().all(|badge| b.contains(badge))
}

impl Salve {
    fn origin(&self, source: &RoomId) -> Option<&Community> {
        self.space(source)
            .or_else(|| self.space(self.community.as_ref()?).filter(|s| s.has_channel(source)))
            .filter(|s| s.membership == Membership::Joined)
    }

    pub(super) fn recognition_context(&self, user: &UserId, source: &RoomId) -> Option<Panel> {
        let member = CommunityMember { space: self.origin(source)?.id.clone(), user: user.clone() };
        Some(Panel { member, active: false, value: None, mode: Mode::Overview, reopen_catalog: false })
    }

    pub(super) fn sync_recognition(&mut self, foreground: bool) {
        let Some(panel) = &self.form.recognition else { return };
        let eligible = self.connection == Connection::Online
            && matches!(&self.dialog,Some(Dialog::Person(v, Some(source))) if v.id == panel.member.user
                && self.origin(source).is_some_and(|s| s.id == panel.member.space))
            && !self.desk.ignored.iter().any(|p| p.id == panel.member.user);
        if let Some(panel) = &mut self.form.recognition
            && let Some(command) = panel.focus(eligible, foreground)
        {
            self.send(command);
        }
    }

    pub(super) fn received_recognition(&mut self, member: &CommunityMember, value: Option<Arc<Recognition>>) {
        if let Some(panel) = &mut self.form.recognition
            && panel.member == *member
        {
            panel.received(value);
        }
    }

    fn badge(
        &self,
        current: &Recognition,
        badge: CommunityBadge,
        size: f32,
    ) -> (Div, SharedString, SharedString) {
        let t = self.t;
        let (ic, name, help, color) = match badge {
            CommunityBadge::Mentor => ("heart", t.badge_mentor, t.badge_mentor_help, self.p.pink),
            CommunityBadge::Artist => ("palette", t.badge_artist, t.badge_artist_help, self.p.violet),
            CommunityBadge::Organizer => ("calendar", t.badge_organizer, t.badge_organizer_help, self.p.blue),
            CommunityBadge::Custom(id) => {
                let Some(b) = current.custom(id) else { return (div(), "".into(), "".into()) };
                let image = b.image.as_ref().and_then(|id| self.picture(id));
                return (
                    self.badge_icon(&b.design.name, b.design.color, image, size + 6.),
                    b.design.name.clone().into(),
                    b.design.description.clone().into(),
                );
            }
        };
        (center().flex_none().child(icon(ic, size, color)), name.into(), help.into())
    }

    fn recognition_mode(&mut self, mode: Mode, w: &mut Window, cx: &mut Cx) {
        if let Some(panel) = &mut self.form.recognition {
            // The button that held focus disappears on the next frame.
            // Keep Escape and Tab routed to the open card.
            self.layer.focus(w, cx);
            panel.mode = mode;
        }
    }

    fn edit_tag(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(panel) = &mut self.form.recognition
            && let Some(current) = &panel.value
        {
            panel.mode = Mode::Tag;
            let tag = current.tag.clone();
            self.set(Field::CommunityTag, tag.as_ref().map_or("", CommunityTag::as_str), w, cx);
            self.focus_field(Field::CommunityTag, w, cx);
        }
    }

    fn confirm_recognition(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(panel) = &mut self.form.recognition else { return };
        let Some(expected) = panel.value.as_ref().filter(|_| panel.active) else { return };
        let change = match &panel.mode {
            Mode::Design(draft) if let Some(change) = &draft.review => {
                panel.reopen_catalog = true;
                RecognitionChange::Catalog(Arc::clone(change))
            }
            Mode::Review(change) => change.clone(),
            _ => return,
        };
        let command = Command::UpdateRecognition {
            member: panel.member.clone(),
            expected: Arc::clone(expected),
            change,
        };
        self.layer.focus(w, cx);
        self.send(command);
    }

    fn community_row(&self, origin: &Community, tag: Option<&CommunityTag>) -> Div {
        let p = self.p;
        row()
            .gap_2()
            .child(self.community_avatar(origin, 34.))
            .child(
                fill()
                    .child(label(self.t.community, 12., p.sub))
                    .child(bold(self.name(&origin.id).to_owned(), 15., p.fg).truncate()),
            )
            .when_some(tag, |d, tag| d.child(pill(tag.as_str().to_owned(), p.accent, p.tint)))
    }

    pub(super) fn recognition_panel(&self) -> Option<Div> {
        let panel = self.form.recognition.as_ref()?;
        let current = panel.value.as_ref()?;
        let origin = self.space(&panel.member.space)?;
        let editable = match current.access {
            RecognitionAccess::Configure => true,
            RecognitionAccess::Manage { identity, badges } => identity || (badges && current.tag.is_some()),
            RecognitionAccess::View => false,
        };
        if origin.membership != Membership::Joined || (current.tag.is_none() && !editable) {
            return None;
        }
        let p = self.p;
        let t = self.t;
        let mut card = col().mx_2().my_1().p_2().gap_2().rounded(px(14.)).bg(rgb(p.side)).child(
            self.hit("community-details", t.recognition_details, |s, w, cx| {
                s.recognition_mode(Mode::Details, w, cx)
            })
            .px_2()
            .py_1()
            .gap_2()
            .child(self.community_row(origin, current.tag.as_ref()).flex_1())
            .child(icon("info", 16., p.sub)),
        );
        if !current.badges.is_empty() {
            card = card.child(
                row()
                    .px_2()
                    .gap_1()
                    .flex_wrap()
                    .children(current.badges.iter().take(3).enumerate().map(|(index, badge)| {
                        let (mark, name, help) = self.badge(current, *badge, 14.);
                        let button = self
                            .hit(format!("badge-{index}"), help.clone(), |s, w, cx| {
                                s.recognition_mode(Mode::Details, w, cx)
                            })
                            .gap_1()
                            .rounded_full()
                            .px_2()
                            .py_1()
                            .bg(rgb(p.panel))
                            .max_w_full()
                            .child(mark)
                            .child(bold(name, 12., p.fg).min_w_0().truncate());
                        self.with_tip(button, help)
                    }))
                    .when(current.badges.len() > 3, |d| {
                        d.child(
                            self.hit("more-badges", t.recognition_details, |s, w, cx| {
                                s.recognition_mode(Mode::Details, w, cx)
                            })
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .bg(rgb(p.panel))
                            .child(bold(
                                format!("+{}", current.badges.len() - 3),
                                12.,
                                p.accent,
                            )),
                        )
                    }),
            );
        }
        if self.pending(|cmd| matches!(cmd, Command::UpdateRecognition{member,..} if *member == panel.member))
        {
            return Some(card.child(self.hint(t.saving_changes).mx_2()));
        }
        let compact = |button: Button| button.flex_1().min_h(px(34.)).px_2().py_1().text_size(px(13.));
        match current.access {
            RecognitionAccess::Configure => {
                card = card.child(self.btn("shield-check", t.recognition_enable, |s, w, cx| {
                    s.recognition_mode(Mode::Review(RecognitionChange::RestrictToAdmins), w, cx);
                }));
            }
            RecognitionAccess::Manage { identity, badges } if editable => {
                let tag_action =
                    if current.tag.is_some() { t.recognition_edit } else { t.recognition_create };
                card = card.child(
                    row()
                        .gap_2()
                        .when(identity, |d| d.child(compact(self.btn("pencil", tag_action, Self::edit_tag))))
                        .when(badges && current.tag.is_some(), |d| {
                            d.child(compact(self.btn("heart", t.recognition_badges, |s, w, cx| {
                                if let Some(panel) = &mut s.form.recognition
                                    && let Some(current) = &panel.value
                                {
                                    s.layer.focus(w, cx);
                                    panel.mode = Mode::Badges(current.badges.to_vec());
                                }
                            })))
                        }),
                );
            }
            RecognitionAccess::View | RecognitionAccess::Manage { .. } => {}
        }
        Some(card)
    }

    fn review_button(&self, change: RecognitionChange) -> Button {
        let remove = matches!(change, RecognitionChange::SetTag(None));
        let review = move |s: &mut Salve, w: &mut Window, cx: &mut Cx| {
            s.recognition_mode(Mode::Review(change.clone()), w, cx);
        };
        if remove {
            self.colored_btn("trash-2", self.t.recognition_tag_remove, self.p.bad, review)
                .bg(rgb(self.p.risk))
        } else {
            self.primary("arrow-right", self.t.recognition_review, review)
        }
    }

    pub(super) fn preview_tag(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(Panel { mode: Mode::Tag, value: Some(current), .. }) = &self.form.recognition
            && let Some(tag) = CommunityTag::parse(&self.value(Field::CommunityTag, cx))
            && Some(&tag) != current.tag.as_ref()
        {
            self.recognition_mode(Mode::Review(RecognitionChange::SetTag(Some(tag))), w, cx);
        }
    }

    fn tag_form(&self, current: &Recognition, cx: &App) -> Div {
        let t = self.t;
        let entered = self.value(Field::CommunityTag, cx);
        let next = CommunityTag::parse(&entered);
        let invalid = !entered.is_empty() && next.is_none();
        let remove = current.tag.is_some() && (entered.trim().is_empty() || next == current.tag);
        col()
            .gap_3()
            .child(self.hint(t.recognition_scope).whitespace_normal())
            .child(self.field(Field::CommunityTag, "hash", ""))
            .child(
                label(t.recognition_example, 13., if invalid { self.p.bad } else { self.p.sub })
                    .whitespace_normal(),
            )
            .when_some(next.filter(|tag| Some(tag) != current.tag.as_ref()), |d, tag| {
                d.child(self.review_button(RecognitionChange::SetTag(Some(tag))))
            })
            .when(remove, |d| d.child(self.review_button(RecognitionChange::SetTag(None))))
    }

    fn badge_form(&self, current: &Recognition, selected: &[CommunityBadge]) -> Div {
        let p = self.p;
        let t = self.t;
        if current.catalog_unverified {
            return col().gap_3().child(self.hint(t.badge_unverified).whitespace_normal()).child(self.btn(
                "refresh-cw",
                t.badge_reset,
                |s, w, cx| {
                    s.recognition_mode(Mode::Review(RecognitionChange::ResetCatalog), w, cx);
                },
            ));
        }
        let changed = !same_badges(&current.badges, selected);
        let mut body = col().gap_2().child(self.hint(t.recognition_choose).whitespace_normal().mb_1());
        let action = if changed {
            self.review_button(RecognitionChange::SetBadges(selected.into()))
        } else {
            self.btn("plus", t.badge_new, |s, w, cx| s.open_designer(None, w, cx))
        };
        let above = !current.catalog.is_empty();
        let mut action = Some(action);
        if above {
            if !changed && current.catalog.len() >= BadgeDesign::LIMIT {
                body = body.child(self.hint(t.badge_limit).whitespace_normal());
                action = None;
            }
            body = body.children(action.take());
        }
        body.children(catalog::choices(current).enumerate().map(|(index, badge)| {
            let (mark, name, help) = self.badge(current, badge, 19.);
            let checked = selected.contains(&badge);
            let button = self
                .hit(format!("toggle-badge-{index}"), name.clone(), move |s, _, _| {
                    if let Some(Panel { mode: Mode::Badges(chosen), .. }) = &mut s.form.recognition {
                        if chosen.contains(&badge) {
                            chosen.retain(|item| *item != badge);
                        } else {
                            chosen.push(badge);
                        }
                    }
                })
                .flex_1()
                .min_w_0()
                .p_3()
                .when(above, |d| d.py_2())
                .gap_3()
                .border_1()
                .border_color(rgb(if checked { p.accent } else { p.line }))
                .bg(rgb(if checked { p.tint } else { p.side }))
                .child(mark)
                .child(
                    fill()
                        .min_w_0()
                        .child(bold(name, 14., p.fg).truncate())
                        .child(label(help, 13., p.sub).whitespace_normal()),
                )
                .child(icon(
                    if checked { "circle-check" } else { "circle" },
                    18.,
                    if checked { p.accent } else { p.edge },
                ));
            let mut line = row().gap_1().child(button);
            if !changed && let CommunityBadge::Custom(id) = badge {
                line = line.child(
                    self.tool("pencil", t.badge_edit, move |s, w, cx| s.open_designer(Some(id), w, cx))
                        .id(format!("edit-badge-{index}")),
                );
            }
            line
        }))
        .children(action)
    }

    fn recognition_review(&self, current: &Recognition, change: &RecognitionChange) -> Div {
        let p = self.p;
        let t = self.t;
        let mut body = col().gap_3();
        let warning = match change {
            RecognitionChange::RestrictToAdmins => {
                body = body
                    .child(label(t.recognition_setup, 15., p.fg).whitespace_normal())
                    .child(self.hint(t.recognition_policy).whitespace_normal());
                t.recognition_record
            }
            RecognitionChange::SetTag(next) => {
                let title = if next.is_some() { t.recognition_tag_save } else { t.recognition_tag_remove };
                body = body.child(
                    row()
                        .gap_2()
                        .child(bold(title, 16., p.fg).flex_1())
                        .when_some(next.as_ref().or(current.tag.as_ref()), |d, tag| {
                            d.child(pill(tag.as_str().to_owned(), p.accent, p.tint))
                        }),
                );
                if current.tag.is_some() {
                    body = body.child(label(t.recognition_replace, 14., p.bad).whitespace_normal());
                } else {
                    body = body.child(self.hint(t.recognition_scope).whitespace_normal());
                }
                t.recognition_record
            }
            RecognitionChange::SetBadges(next) => {
                for badge in catalog::choices(current) {
                    let add = next.contains(&badge);
                    if current.badges.contains(&badge) == add {
                        continue;
                    }
                    let (mark, name, _) = self.badge(current, badge, 18.);
                    body = body.child(
                        row()
                            .gap_2()
                            .child(mark)
                            .child(bold(name, 15., p.fg).flex_1().min_w_0().truncate())
                            .child(label(
                                if add { t.recognition_grant } else { t.recognition_revoke },
                                14.,
                                if add { p.ok } else { p.bad },
                            )),
                    );
                }
                t.recognition_history
            }
            RecognitionChange::ResetCatalog => {
                body = body.child(label(t.badge_reset_warning, 14., p.bad).whitespace_normal());
                t.recognition_record
            }
            RecognitionChange::Catalog(_) => return body,
        };
        body.child(
            row()
                .items_start()
                .gap_2()
                .p_3()
                .rounded(px(12.))
                .bg(rgb(p.side))
                .child(icon("info", 16., p.sub))
                .child(fill().child(label(warning, 13., p.sub).whitespace_normal())),
        )
        .child(
            row()
                .gap_2()
                .child(self.btn("", t.cancel, |s, w, cx| s.recognition_mode(Mode::Overview, w, cx)).flex_1())
                .child(self.primary("check", t.confirm, Self::confirm_recognition).flex_1()),
        )
    }

    pub(super) fn recognition_back(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(panel) = &mut self.form.recognition else { return false };
        if matches!(panel.mode, Mode::Overview) {
            return false;
        }
        let leaving_design = matches!(panel.mode, Mode::Design(_));
        panel.back();
        let tag = matches!(panel.mode, Mode::Tag);
        if leaving_design && !matches!(panel.mode, Mode::Design(_)) {
            self.drop_preview(cx);
        }
        if tag {
            self.focus_field(Field::CommunityTag, w, cx);
        } else {
            self.layer.focus(w, cx);
        }
        true
    }

    pub(super) fn recognition_editor(&self, person: &Person, cx: &App) -> Option<Div> {
        let panel = self.form.recognition.as_ref()?;
        let current = panel.value.as_ref()?;
        let origin = self.space(&panel.member.space)?;
        let t = self.t;
        let p = self.p;
        if self.pending(|cmd| matches!(cmd, Command::UpdateRecognition{member,..} if *member == panel.member))
        {
            return None;
        }
        let title = match &panel.mode {
            Mode::Overview => return None,
            Mode::Details => t.recognition_details,
            Mode::Tag => t.recognition_tag,
            Mode::Badges(_) => t.recognition_badges,
            Mode::Design(draft) => match draft.review.as_deref() {
                Some(CatalogChange::Delete(_)) => t.badge_delete,
                Some(CatalogChange::Save { .. }) => t.recognition_confirm,
                None if draft.id.is_some() => t.badge_edit,
                None => t.badge_new,
            },
            Mode::Review(RecognitionChange::ResetCatalog) => t.badge_reset,
            Mode::Review(RecognitionChange::RestrictToAdmins) => t.recognition_enable,
            Mode::Review(_) => t.recognition_confirm,
        };
        let mut body = col()
            .gap_3()
            .p_3()
            .child(
                row()
                    .gap_1()
                    .child(self.tool("arrow-left", t.back, |s, w, cx| {
                        s.recognition_back(w, cx);
                    }))
                    .child(self.title(title, 18.).min_w_0().flex_1().whitespace_normal()),
            )
            .when(!matches!(&panel.mode, Mode::Design(draft) if draft.review.is_none()), |d| {
                d.child(
                    self.community_row(origin, current.tag.as_ref()).p_3().rounded(px(12.)).bg(rgb(p.side)),
                )
            });
        if matches!(panel.mode, Mode::Badges(_) | Mode::Review(RecognitionChange::SetBadges(_))) {
            body = body.child(
                row().gap_2().child(self.face(person, 36.)).child(
                    fill()
                        .child(bold(person.name.to_string(), 15., p.fg).truncate())
                        .child(label(person.id.to_string(), 13., p.sub).whitespace_normal()),
                ),
            );
        }
        Some(match &panel.mode {
            Mode::Details => {
                let id = origin.id.clone();
                body.child(self.hint(t.recognition_source).whitespace_normal())
                    .children(current.badges.iter().map(|badge| {
                        let (mark, name, help) = self.badge(current, *badge, 18.);
                        row().gap_3().child(mark).child(
                            fill().child(bold(name, 14., p.fg)).child(self.hint(help).whitespace_normal()),
                        )
                    }))
                    .child(line(p.line))
                    .child(bold(t.recognition_id, 14., p.fg))
                    .child(
                        self.hit("copy-space-id", t.copy_space_id, move |s, _, cx| {
                            s.copy_text(id.to_string(), cx)
                        })
                        .gap_3()
                        .p_3()
                        .rounded(px(12.))
                        .bg(rgb(p.side))
                        .child(fill().child(label(wrapped_id(&origin.id), 13., p.sub).whitespace_normal()))
                        .child(icon("copy", 17., p.fg)),
                    )
            }
            Mode::Tag => body.child(self.tag_form(current, cx)),
            Mode::Badges(selected) => body.child(self.badge_form(current, selected)),
            Mode::Design(draft) => body.child(self.design_view(current, draft, cx)),
            Mode::Review(change) => body.child(self.recognition_review(current, change)),
            Mode::Overview => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Panel {
        Panel {
            member: CommunityMember {
                space: RoomId::new("!one:example.org"),
                user: UserId::new("@me:example.org"),
            },
            active: true,
            value: Some(Arc::new(Recognition {
                access: RecognitionAccess::Manage { identity: true, badges: true },
                catalog: Arc::default(),
                catalog_event: None,
                catalog_unverified: false,
                policy: EventId::new("$power"),
                tag: CommunityTag::parse("RIO"),
                badges: Arc::from([CommunityBadge::Mentor]),
                identity: Some(EventId::new("$id")),
                assignment: Some(EventId::new("$assignment")),
                membership: Some(EventId::new("$join")),
            })),
            mode: Mode::Tag,
            reopen_catalog: false,
        }
    }

    #[test]
    fn blur_keeps_the_visible_proof_and_draft_but_revocation_clears_both() {
        let mut panel = panel();
        let original = panel.value.clone();
        assert!(matches!(panel.focus(true, false), Some(Command::WatchRecognition(None))));
        assert_eq!(panel.value, original);
        assert!(matches!(panel.mode, Mode::Tag));
        assert!(panel.focus(true, false).is_none());
        assert!(
            matches!(panel.focus(true, true), Some(Command::WatchRecognition(Some(m))) if m == panel.member)
        );
        panel.received(original.clone());
        assert!(matches!(panel.mode, Mode::Tag));
        assert!(panel.focus(true, true).is_none());
        let _ = panel.focus(true, false);
        let _ = panel.focus(false, false);
        panel.received(original);
        assert!(panel.value.is_none());
        assert!(matches!(panel.mode, Mode::Overview));
    }

    #[test]
    fn badge_order_is_irrelevant_and_review_preserves_selection() {
        let mut panel = panel();
        let selection = [CommunityBadge::Artist, CommunityBadge::Organizer];
        assert!(same_badges(&selection, &[selection[1], selection[0]]));
        assert!(!same_badges(&selection, &[selection[1]]));
        panel.mode = Mode::Review(RecognitionChange::SetBadges(Arc::from(selection)));
        panel.back();
        assert!(matches!(panel.mode, Mode::Badges(values) if values == selection));
    }

    #[test]
    fn wrapping_an_opaque_id_does_not_change_the_copied_value() {
        let id = RoomId::new("!abcdefhijklmnopqrstuvwxyz:example.org");
        assert_eq!(wrapped_id(&id).replace('\u{200b}', ""), id.as_str());
    }
}
