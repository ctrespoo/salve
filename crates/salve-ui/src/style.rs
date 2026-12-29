use super::*;

pub(super) fn presence_label(status: &'static str, color: u32) -> Div {
    row().gap_1().child(div().size(px(8.)).rounded_full().bg(rgb(color))).child(label(status, 13., color))
}
pub(super) const SUN: u32 = 0xffca38;
pub(super) const INK: u32 = 0x17181e;
pub(super) const RED: u32 = 0xc82e45;
pub(super) const WHITE: u32 = 0xffffff;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub rail: u32,
    pub side: u32,
    pub bg: u32,
    pub panel: u32,
    pub soft: u32,
    pub hover: u32,
    pub line: u32,
    pub edge: u32,
    pub fg: u32,
    pub sub: u32,
    pub accent: u32,
    pub tint: u32,
    pub mine: u32,
    pub ok: u32,
    pub good: u32,
    pub bad: u32,
    pub risk: u32,
    pub violet: u32,
    pub blue: u32,
    pub pink: u32,
    pub focus: u32,
}
impl Palette {
    fn button_hover(self, color: u32) -> (u32, u32) {
        match color {
            INK => (0xffda70, INK),
            WHITE => (0xac2137, WHITE),
            _ => (self.hover, self.fg),
        }
    }
    pub fn new(light: bool) -> Self {
        if light {
            Self {
                rail: 0xf0eff3,
                side: 0xf9f9fb,
                bg: WHITE,
                panel: 0xf2f2f6,
                soft: 0xe9e9f0,
                hover: 0xe2e2eb,
                line: 0xe2e2e9,
                edge: 0x858593,
                fg: 0x191a22,
                sub: 0x56596b,
                accent: 0x845100,
                tint: 0xfff2c6,
                mine: 0xffe9a4,
                ok: 0x096849,
                good: 0xdaf5e9,
                bad: 0xb01e38,
                risk: 0xffe7ea,
                violet: 0x7446b0,
                blue: 0x185ea1,
                pink: 0x9d376a,
                focus: 0x215bbb,
            }
        } else {
            Self {
                rail: 0x14151b,
                side: 0x1c1d25,
                bg: 0x22232c,
                panel: 0x2b2d38,
                soft: 0x333541,
                hover: 0x393b49,
                line: 0x383a46,
                edge: 0x696d80,
                fg: 0xf7f7fa,
                sub: 0xb2b4c4,
                accent: 0xffd052,
                tint: 0x463c27,
                mine: 0x514329,
                ok: 0x64dfb0,
                good: 0x203d38,
                bad: 0xff9394,
                risk: 0x492c35,
                violet: 0xc2abff,
                blue: 0x8bc8ff,
                pink: 0xffaecb,
                focus: 0x9ec8ff,
            }
        }
    }
}
pub(super) fn brand(light: bool, dense: bool) -> Div {
    let path = match (light, dense) {
        (true, true) => "brand/logo-light@2x.png",
        (true, false) => "brand/logo-light.png",
        (false, true) => "brand/logo-dark@2x.png",
        (false, false) => "brand/logo-dark.png",
    };
    div().w(px(132.)).h(px(39.)).flex_none().child(img(path).size_full())
}
pub(super) fn row() -> Div {
    div().flex().items_center().min_w_0()
}
pub(super) fn col() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
pub(super) fn fill() -> Div {
    col().flex_1()
}
pub(super) fn center() -> Div {
    row().justify_center()
}
pub(super) fn space() -> Div {
    div().flex_1()
}
pub(super) fn label(s: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div().text_size(px(size)).line_height(px((size * 1.4).round())).text_color(rgb(color)).child(s.into())
}
pub(super) fn bold(s: impl Into<SharedString>, size: f32, color: u32) -> Div {
    label(s, size, color).font_family("Salve Display").font_weight(FontWeight::NORMAL)
}
pub(super) fn icon(name: &str, size: f32, color: u32) -> Svg {
    svg().path(format!("icons/{name}.svg")).size(px(size)).flex_none().text_color(rgb(color))
}
pub(super) fn line(color: u32) -> Div {
    div().flex_none().h(px(1.)).bg(rgb(color))
}
pub(super) fn live(text: &'static str) -> Div {
    row()
        .flex_none()
        .px_2()
        .h(px(22.))
        .gap(px(5.))
        .bg(rgb(0xbc2340))
        .rounded_full()
        .child(div().size(px(7.)).rounded_full().bg(rgb(WHITE)))
        .child(bold(text, 11., WHITE))
}
pub(super) fn identity_hash(id: &str) -> u32 {
    let h = id.bytes().fold(2166136261u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(16777619));
    h ^ (h >> 16)
}
pub(super) fn author_color(p: Palette, id: &str) -> u32 {
    let hash = identity_hash(id);
    let colors = [
        p.ok,
        if p.bg == WHITE { 0x9e4d19 } else { 0xffba88 },
        p.violet,
        if p.bg == WHITE { 0x126071 } else { 0x8ee5f1 },
        if p.bg == WHITE { 0x457123 } else { 0xb7da86 },
        p.accent,
        p.blue,
        p.pink,
    ];
    colors[(hash & 7) as usize]
}
fn initials(name: &str) -> String {
    let mut words =
        name.split_whitespace().filter(|v| v.starts_with(char::is_alphanumeric) && !v.contains('\u{20e3}'));
    let first = words.next().and_then(|v| v.chars().next());
    let last = words.next_back().and_then(|v| v.chars().next());
    first.into_iter().chain(last).flat_map(char::to_uppercase).take(2).collect()
}
pub(super) fn pill(text: impl Into<SharedString>, fg: u32, bg: u32) -> Div {
    bold(text, 12., fg).flex_none().px_2().py_1().bg(rgb(bg)).rounded_full()
}

pub(super) type Button = Stateful<Div>;

pub(super) trait Click: Fn(&mut Salve, &mut Window, &mut Context<Salve>) + 'static {}
impl<F: Fn(&mut Salve, &mut Window, &mut Context<Salve>) + 'static> Click for F {}

pub(super) fn show(dialog: Dialog) -> impl Click {
    move |s, w, cx| s.show(dialog.clone(), w, cx)
}
pub(super) fn send(cmd: Command) -> impl Click {
    move |s, _, _| s.send(cmd.clone())
}
pub(super) fn submit(cmd: Command) -> impl Click {
    move |s, w, cx| {
        s.close(w, cx);
        s.send(cmd.clone())
    }
}
impl Salve {
    pub(super) fn title(&self, s: impl Into<SharedString>, size: f32) -> Div {
        bold(s, size, self.p.fg).line_height(px((size * 1.25).round()))
    }
    pub(super) fn hint(&self, s: impl Into<SharedString>) -> Div {
        label(s, 14., self.p.sub)
    }
    pub(super) fn section(&self, s: &str) -> Div {
        bold(s.to_uppercase(), 12., self.p.sub).mt_3().mb_1()
    }
    pub(super) fn hit(
        &self,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        action: impl Click,
    ) -> Button {
        self.selectable(id, name, false, action)
    }

    /// GPUI accepts a single hover style. Choose it together with the resting state.
    pub(super) fn selectable(
        &self,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        selected: bool,
        action: impl Click,
    ) -> Button {
        let p = self.p;
        let (bg, fg) = if selected { (p.tint, p.accent) } else { (p.hover, p.fg) };
        self.interactive(id, name, action)
            .when(selected, |d| d.bg(rgb(bg)).text_color(rgb(fg)))
            .hover(move |d| d.bg(rgb(bg)).text_color(rgb(fg)))
    }
    pub(super) fn interactive(
        &self,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        action: impl Click,
    ) -> Button {
        let weak = self.weak.clone();
        let p = self.p;
        row()
            .id(id.into())
            .role(gpui_kit::Role::Button)
            .aria_label(name.into())
            .tab_index(0)
            .cursor_pointer()
            .rounded(px(12.))
            .active(|d| d.opacity(0.84))
            .focus_visible(move |d| d.border_1().border_color(rgb(p.focus)))
            .on_click(move |event, w, cx| {
                // Dragging across text selects it without opening message actions.
                if let gpui_kit::ClickEvent::Mouse(mouse) = event {
                    let diff = mouse.up.position - mouse.down.position;
                    if diff.x.abs() > px(4.) || diff.y.abs() > px(4.) {
                        return;
                    }
                }
                cx.stop_propagation();
                let _ = weak.update(cx, |s, cx| {
                    if s.saving() {
                        return;
                    }
                    s.desk.tip = None;
                    action(s, w, cx);
                    cx.notify()
                });
            })
    }
    pub(super) fn btn(&self, ic: &str, text: impl Into<SharedString>, action: impl Click) -> Button {
        self.colored_btn(ic, text, self.p.fg, action)
    }
    pub(super) fn colored_btn(
        &self,
        ic: &str,
        text: impl Into<SharedString>,
        color: u32,
        action: impl Click,
    ) -> Button {
        let text = text.into();
        let (bg, fg) = self.p.button_hover(color);
        self.interactive(format!("{ic}-{text}"), text.clone(), action)
            .hover(move |d| d.bg(rgb(bg)).text_color(rgb(fg)))
            .flex_none()
            .min_h(px(40.))
            .px_4()
            .py_2()
            .gap_2()
            .justify_center()
            .bg(rgb(self.p.soft))
            .text_size(px(14.))
            .font_family("Salve Display")
            .when(!ic.is_empty(), |d| d.child(icon(ic, 17., color)))
            .child(text)
    }
    pub(super) fn danger(&self, ic: &str, text: impl Into<SharedString>, action: impl Click) -> Button {
        self.colored_btn(ic, text, WHITE, action).bg(rgb(RED)).text_color(rgb(WHITE))
    }
    pub(super) fn primary(&self, ic: &str, text: impl Into<SharedString>, action: impl Click) -> Button {
        self.colored_btn(ic, text, INK, action).bg(rgb(SUN)).text_color(rgb(INK))
    }
    pub(super) fn with_tip(&self, button: Button, name: SharedString) -> Button {
        let weak = self.weak.clone();
        button.on_hover(move |inside, w, cx| {
            let _ = weak.update(cx, |s, cx| {
                // An open dialog occludes what is behind it, so only its own controls get here.
                if *inside && !w.last_input_was_touch() {
                    let pos = w.mouse_position();
                    s.desk.tip = Some((name.clone(), pos.x.into(), pos.y.into(), s.platform.now_ms() + 420))
                } else if s.desk.tip.as_ref().is_some_and(|v| v.0 == name) {
                    s.desk.tip = None
                }
                cx.notify()
            });
        })
    }
    pub(super) fn text_context(weak: &WeakEntity<Salve>, field: Option<Field>, w: &mut Window, cx: &mut App) {
        let weak = weak.clone();
        w.defer(cx, move |w, cx| {
            let _ = weak.update(cx, |s, cx| {
                let p = w.mouse_position();
                s.desk.tip = None;
                s.desk.text_anchor = (p.x.into(), f32::from(p.y) - s.caption_height());
                s.desk.text_menu = Some(field);
                cx.notify()
            });
        });
    }
    pub(super) fn edit_menu(&self, key: Option<Field>) -> Div {
        use gpui_kit::component::input::{Copy, Cut, Paste, SelectAll};
        let mut items = col();
        let format = matches!(key, None | Some(Field::ThreadReply));
        if format {
            items = items.child(self.format_bar(key.is_some(), true));
        }
        for (n, title) in [self.t.cut, self.t.copy, self.t.paste, self.t.select_all].into_iter().enumerate() {
            if matches!(key, Some(Field::Password | Field::DevicePassword | Field::Token | Field::Key))
                && n < 2
            {
                continue;
            }
            items = items.child(self.menu("", title, move |s, w, cx| {
                s.desk.text_menu = None;
                if let Some(k) = key {
                    s.fields[&k].update(cx, |i, cx| i.focus(w, cx))
                } else {
                    s.composer.update(cx, |i, cx| i.focus(w, cx))
                }
                w.dispatch_action(
                    match n {
                        0 => Box::new(Cut),
                        1 => Box::new(Copy),
                        2 => Box::new(Paste),
                        _ => Box::new(SelectAll),
                    },
                    cx,
                )
            }))
        }
        self.popup_at("".into(), items, 220., if format { 270. } else { 220. }, true)
    }
    pub(super) fn tool(&self, ic: &str, name: impl Into<SharedString>, action: impl Click) -> Button {
        self.tinted_tool(ic, name, self.p.sub, action)
    }
    pub(super) fn tinted_tool(
        &self,
        ic: &str,
        name: impl Into<SharedString>,
        color: u32,
        action: impl Click,
    ) -> Button {
        let n = name.into();
        let (bg, _) = self.p.button_hover(color);
        self.interactive(format!("{ic}-{n}"), n.clone(), action)
            .hover(move |d| d.bg(rgb(bg)))
            .justify_center()
            .flex_none()
            .size(px(40.))
            .child(icon(ic, 20., color))
            .when(self.dialog.is_none(), |d| self.with_tip(d, n))
    }
    pub(super) fn choice(&self, text: impl Into<SharedString>, active: bool, action: impl Click) -> Button {
        let p = self.p;
        let text = text.into();
        self.interactive(format!("choice-{text}"), text.clone(), action)
            .hover(move |d| d.bg(rgb(if active { p.tint } else { p.hover })))
            .justify_center()
            .font_family("Salve Display")
            .child(text)
            .min_h(px(32.))
            .py_1()
            .px_3()
            .rounded_full()
            .text_size(px(13.))
            .bg(rgb(if active { p.tint } else { p.panel }))
            .text_color(rgb(if active { p.accent } else { p.sub }))
    }
    pub(super) fn field(&self, key: Field, ic: &str, title: &str) -> Div {
        let p = self.p;
        col()
            .gap_2()
            .flex_none()
            .when(!title.is_empty(), |d| d.child(bold(title.to_string(), 14., p.fg)))
            .child(
                row()
                    .h(px(if self.height < 812. && self.account().is_none() { 44. } else { 50. }))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(if self.focused_field == Some(key) { p.focus } else { p.edge }))
                    .px_4()
                    .gap_2()
                    .child(icon(ic, 18., p.sub))
                    .child(
                        Input::new(&self.fields[&key])
                            .context_menu({
                                let weak = self.weak.clone();
                                move |menu, w, cx| {
                                    Self::text_context(&weak, Some(key), w, cx);
                                    menu
                                }
                            })
                            .appearance(false)
                            .bordered(false)
                            .when(matches!(key, Field::Password | Field::Key), |d| d.mask_toggle()),
                    ),
            )
    }
    pub(super) fn avatar(&self, identity: &str, name: &str, media: Option<&MediaId>, sz: f32) -> Div {
        if let Some(image) = media.and_then(|id| self.picture(id)) {
            return center()
                .size(px(sz))
                .flex_none()
                .child(img(image).size_full().object_fit(ObjectFit::Cover).rounded_full());
        }
        self.avatar_fallback(identity, name, media, sz, false)
    }
    pub(super) fn avatar_fallback(
        &self,
        identity: &str,
        name: &str,
        media: Option<&MediaId>,
        sz: f32,
        space: bool,
    ) -> Div {
        let mut avatar = self.monogram(identity, name, sz, space);
        if let Some(id) = media.filter(|id| self.media.failed.contains(*id)) {
            let key = format!("avatar-{id}-{sz}");
            let id = id.clone();
            avatar = avatar.child(
                self.tool("refresh-cw", self.t.retry, move |s, _, _| {
                    s.media.failed.remove(&id);
                })
                .id(key)
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(19.))
                .bg(rgb(self.p.panel))
                .rounded_full(),
            )
        }
        avatar
    }
    fn monogram(&self, identity: &str, name: &str, sz: f32, space: bool) -> Div {
        // Key colors by identity to keep them stable across renames and distinguish namesakes.
        let factor = if space { 0xc2b2ae35 } else { 0x9e3779b9 };
        let hue = (identity_hash(identity).wrapping_mul(factor) >> 8) as f32 / 16_777_216.;
        let top = gpui_kit::hsla((hue + 0.065).fract(), 0.93, 0.86, 1.);
        let bottom = gpui_kit::hsla(hue, 0.92, 0.68, 1.);
        let r = if space { sz * 0.29 } else { sz * 0.5 };
        let name = name.trim_start_matches('@');
        let mut initial = initials(name);
        if initial.chars().count() == 1
            && sz >= 32.
            && let Some(c) = name.chars().nth(1).filter(|c| c.is_alphanumeric())
        {
            initial.extend(c.to_uppercase().take(1))
        }

        center()
            .relative()
            .size(px(sz))
            .flex_none()
            .rounded(px(r))
            .overflow_hidden()
            .bg(gpui_kit::linear_gradient(
                145.,
                gpui_kit::linear_color_stop(top, 0.),
                gpui_kit::linear_color_stop(bottom, 1.),
            ))
            .when(initial.is_empty(), |d| d.child(icon(if space { "users" } else { "user" }, sz * 0.51, INK)))
            .when(!initial.is_empty(), |d| d.child(bold(initial, sz * 0.39, INK)))
    }
    pub(super) fn room_avatar(&self, r: &Room, sz: f32) -> Div {
        if let RoomKind::Notes { isolated } = r.kind {
            return center().flex_none().size(px(sz)).rounded_full().bg(rgb(self.p.tint)).child(icon(
                if isolated { "notebook" } else { "shield-alert" },
                sz * 0.55,
                if isolated { self.p.accent } else { self.p.bad },
            ));
        }
        if let RoomKind::Direct { with, .. } = &r.kind {
            self.avatar(with.id.as_str(), self.name(&r.id), r.avatar.as_ref().or(with.avatar.as_ref()), sz)
        } else {
            self.avatar(r.id.as_str(), self.name(&r.id), r.avatar.as_ref(), sz)
        }
    }
    pub(super) fn face(&self, person: &Person, sz: f32) -> Div {
        self.avatar(person.id.as_str(), &person.name, person.avatar.as_ref(), sz)
    }
    pub(super) fn logo(&self) -> Div {
        brand(self.light(), self.dense)
    }
    pub(super) fn bar(&self) -> Div {
        row()
            .flex_none()
            .h(px(if self.small() { 60. } else { 80. }))
            .px(px(if self.small() { 10. } else { 24. }))
            .gap_2()
            .border_b_1()
            .border_color(rgb(self.p.line))
    }
    pub(super) fn divider(&self, text: &str, color: u32) -> Div {
        row()
            .w_full()
            .gap_4()
            .py_2()
            .child(line(self.p.line).flex_1())
            .child(label(text.to_owned(), 12., color))
            .child(line(self.p.line).flex_1())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initials_use_first_and_last_name() {
        assert_eq!(initials("  Ágata da Costa  "), "ÁC");
        assert_eq!(initials("rui"), "R");
        assert_eq!(initials("Pedal 👨‍👩‍👧‍👧"), "P");
        assert_eq!(initials("   "), "");
    }
    #[test]
    fn identifiers_with_the_same_byte_sum_can_have_different_colors() {
        for light in [true, false] {
            let palette = Palette::new(light);
            assert_ne!(author_color(palette, "@ab:test"), author_color(palette, "@ba:test"));
        }
    }
}
