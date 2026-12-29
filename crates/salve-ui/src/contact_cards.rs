//! Share an ordinary Matrix permalink. Only the recipient's own local data
//! supplies the display name and avatar. Fetch the public profile on click.
use super::*;

impl Salve {
    pub(super) fn contact_identity(&self, person: &Person) -> Div {
        row().gap_3().flex_1().min_w_0().child(self.face(person, 42.)).child(
            fill()
                .child(bold(person.name.to_string(), 15., self.p.fg).truncate())
                .child(label(person.id.to_string(), 13., self.p.sub).truncate()),
        )
    }

    pub(super) fn contact_preview(&self, person: &Person) -> Div {
        row().rounded(px(14.)).p_3().bg(rgb(self.p.soft)).child(self.contact_identity(person))
    }

    /// Lock and encryption label for a send confirmation. Callers set the gap.
    pub(super) fn encryption_line(&self, encryption: Encryption, size: f32) -> Div {
        let (symbol, color) = if encryption == Encryption::Encrypted {
            ("lock-keyhole", self.p.ok)
        } else {
            ("lock-keyhole-open", self.p.accent)
        };
        row()
            .child(icon(symbol, size + 1., color))
            .child(label(self.encryption(encryption), size, color).min_w_0().flex_1())
    }

    pub(super) fn contact_message(&self, id: &UserId, message: &Message, small: bool) -> Div {
        let person = self.contact_person(id);
        let key = message.event.as_ref().map_or(message.id.as_str(), EventId::as_str);
        let action = self.hit(
            format!("contact-{key}"),
            format!("{} · {} · {id}", self.t.open_profile, person.name),
            show(Dialog::Person(person.clone(), None)),
        );
        let width = if small { (self.width - 132.).clamp(155., 212.) } else { 264. };
        div().max_w_full().child(
            action
                .w(px(width))
                .max_w_full()
                .flex_col()
                .items_stretch()
                .gap_2()
                .rounded(px(12.))
                .bg(rgb(self.p.soft))
                .p_2()
                .child(self.contact_identity(&person).flex_none())
                .child(line(self.p.line))
                .child(center().gap_2().child(icon("user", 15., self.p.accent)).child(bold(
                    self.t.open_profile,
                    14.,
                    self.p.accent,
                ))),
        )
    }

    pub(super) fn confirm_contact(&self, person: &Person, room: &RoomId) -> Div {
        let t = self.t;
        let Some(to) = self.room(room).filter(|r| {
            r.membership == Membership::Joined && r.permissions.send && r.kind != RoomKind::Voice
        }) else {
            return self.hint(t.contact_unavailable);
        };
        let Some(link) =
            links::share_profile(&person.id).filter(|_| !self.desk.ignored.iter().any(|v| v.id == person.id))
        else {
            return self.hint(t.missing);
        };
        let room = room.clone();
        let text: Arc<str> = link.into();
        col()
            .gap_2()
            .child(self.contact_preview(person))
            .child(self.hint(t.contact_privacy))
            .child(self.section(t.sending_to))
            .child(row().gap_3().child(self.room_avatar(to, 40.)).child(
                fill().child(bold(self.destination_name(to), 16., self.p.fg).whitespace_normal()).when_some(
                    match &to.kind {
                        RoomKind::Direct { with, .. } => Some(&with.id),
                        _ => None,
                    },
                    |d, id| d.child(self.hint(id.to_string()).truncate()),
                ),
            ))
            .child(self.encryption_line(to.encryption, 14.).gap_2())
            .child(self.footer(t.send, move |s, w, cx| {
                s.submit_form(
                    Command::SendText {
                        room: room.clone(),
                        text: Arc::clone(&text),
                        mentions: Mentions::default(),
                        reply_to: None,
                    },
                    w,
                    cx,
                )
            }))
    }
}
