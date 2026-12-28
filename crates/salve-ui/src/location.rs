//! Share a single reviewed point. Map tiles and live tracking are never loaded.
use super::*;

#[derive(Default)]
pub(super) enum Position {
    #[default]
    Manual,
    Waiting(Rc<()>),
    Unavailable,
}

impl Salve {
    pub(super) fn clear_location(&self, w: &mut Window, cx: &mut Cx) {
        self.set(Field::Coordinates, "", w, cx);
        self.set(Field::PlaceLabel, "", w, cx);
    }

    fn use_position(&mut self, w: &mut Window, cx: &mut Cx) {
        if !matches!(self.dialog, Some(Dialog::Location(_)))
            || matches!(self.form.location, Position::Waiting(_))
            || !self.value(Field::Coordinates, cx).is_empty()
        {
            return;
        }
        self.layer.focus(w, cx);
        let request = Rc::new(());
        self.form.location = Position::Waiting(Rc::clone(&request));
        let task = self.platform.locate_once();
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |s, w, cx| {
                if !matches!(&s.form.location, Position::Waiting(current) if Rc::ptr_eq(current, &request)) {
                    return;
                }
                s.form.location = Position::Manual;
                if s.value(Field::Coordinates, cx).is_empty() {
                    if let Some(point) = result {
                        s.set(Field::Coordinates, &point.coordinates(), w, cx);
                    } else {
                        s.form.location = Position::Unavailable;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn share_location(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(Dialog::Location(room)) = &self.dialog else { return };
        if self.chat.as_ref() != Some(room)
            || !self.current().is_some_and(|r| r.permissions.send && r.membership == Membership::Joined)
            || matches!(self.compose, Compose::Edit(..))
        {
            return;
        }
        let Some(point) = GeoPoint::from_input(&self.value(Field::Coordinates, cx)) else { return };
        let label = self.text(Field::PlaceLabel, cx);
        if label.chars().count() > 100 {
            return;
        }
        let label = if label.is_empty() { self.t.location.into() } else { label };
        let place = Place { point, label };
        self.submit_form(
            Command::SendLocation { room: room.clone(), place, reply_to: self.compose.reply_id().cloned() },
            w,
            cx,
        );
    }

    pub(super) fn location_form(&self, room: &RoomId, cx: &App) -> Div {
        let t = self.t;
        let p = self.p;
        let Some(to) = self.current().filter(|r| r.id == *room && r.permissions.send) else {
            return self.hint(t.contact_unavailable);
        };
        let value = self.value(Field::Coordinates, cx);
        let point = GeoPoint::from_input(&value);
        let too_long = self.value(Field::PlaceLabel, cx).trim().chars().count() > 100;
        let protected = to.encryption == Encryption::Encrypted;
        let (symbol, color) =
            if protected { ("lock-keyhole", p.ok) } else { ("lock-keyhole-open", p.accent) };
        col()
            .gap_3()
            .child(
                row().gap_3().child(self.room_avatar(to, 40.)).child(
                    fill().child(bold(self.destination_name(to), 16., p.fg).truncate()).child(
                        row()
                            .gap_1()
                            .child(icon(symbol, 14., color))
                            .child(label(self.encryption(to.encryption), 13., color).min_w_0().flex_1()),
                    ),
                ),
            )
            .child(self.hint(t.location_once))
            .child(self.field(Field::Coordinates, "place", t.location_coordinates))
            .when(value.is_empty(), |d| {
                d.child(self.hint(t.location_help)).when(self.platform.supports_location(), |d| {
                    match self.form.location {
                        Position::Waiting(_) => d.child(self.hint(t.locating)),
                        Position::Manual | Position::Unavailable => d
                            .when(matches!(self.form.location, Position::Unavailable), |d| {
                                d.child(label(t.position_error, 14., p.bad))
                            })
                            .child(self.btn("place", t.use_position, Self::use_position).px_2()),
                    }
                })
            })
            .when(!value.is_empty() && point.is_none(), |d| d.child(label(t.location_invalid, 14., p.bad)))
            .child(self.field(Field::PlaceLabel, "type", t.location_label))
            .when(too_long, |d| d.child(label(t.location_name_limit, 14., p.bad)))
            .child(if point.is_some() && !too_long {
                self.footer(t.send, Self::share_location)
            } else {
                row().justify_end().child(self.cancel_form())
            })
    }

    pub(super) fn confirm_map(&self, point: GeoPoint) -> Div {
        col()
            .gap_3()
            .child(bold(point.coordinates(), 16., self.p.fg))
            .child(self.hint(self.t.map_privacy))
            .child(self.footer(self.t.open_browser, move |s, w, cx| {
                s.platform.open_url(&point.map_url());
                s.close(w, cx);
            }))
    }

    pub(super) fn place_card(&self, message: &Message, place: &Place, small: bool) -> Div {
        let t = self.t;
        let p = self.p;
        let point = place.point;
        let key = message.event.as_ref().map_or(message.id.as_str(), EventId::as_str);
        let width = if small { (self.width - 120.).clamp(172., 234.) } else { 268. };
        let name = if place.label.trim().is_empty() { t.location } else { &place.label };
        col()
            .w(px(width))
            .max_w_full()
            .rounded(px(14.))
            .bg(rgb(p.soft))
            .p_2()
            .gap_1()
            .child(
                row()
                    .gap_2()
                    .px_1()
                    .py_1()
                    .child(icon("place", 18., p.accent))
                    .child(bold(name.to_owned(), 15., p.fg).min_w_0().truncate()),
            )
            .child(label(point.coordinates(), 13., p.sub).px_1())
            .child(line(p.line))
            .child(
                row()
                    .gap_1()
                    .child(
                        self.hit(format!("map-{key}"), t.open_map, show(Dialog::OpenMap(point)))
                            .flex_1()
                            .justify_center()
                            .child(bold(t.open_map, 14., p.accent)),
                    )
                    .child(
                        self.tool("copy", t.copy_coordinates, move |s, _, cx| {
                            s.copy_text(point.coordinates(), cx)
                        })
                        .id(format!("coordinates-{key}")),
                    ),
            )
    }
}
