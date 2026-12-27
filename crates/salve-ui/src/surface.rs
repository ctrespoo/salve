use super::*;
use gpui_kit::{MouseButton, MouseDownEvent, WindowControlArea};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pane {
    Search,
    Pins,
    Members,
}

pub(super) enum Jump {
    Waiting(EventId),
    Requested(EventId),
    Shown(EventId, i64),
}

#[derive(Default)]
pub(super) struct Desk {
    pub width: f32,
    pub resizing: bool,
    pub maximized: bool,
    pub text_menu: Option<Option<Field>>,
    pub hide_tip_at: i64,
    pub tip: Option<(SharedString, f32, f32, i64)>,
    pub selector: [Rc<Cell<Option<Bounds<gpui_kit::Pixels>>>>; 2],
    pub text_anchor: (f32, f32),
    pub anchor: (f32, f32),
    pub ignored: Arc<[Person]>,
    pub profile: Option<Profile>,
    pub pane: Option<Pane>,
    pub member_room: Option<RoomId>,
    pub results: Vec<FoundMessage>,
    pub next: Option<Arc<str>>,
    pub query_id: u64,
    pub output_applied: bool,
    pub busy: bool,
    pub query: String,
    pub jump: Option<Jump>,
    pub to_live: bool,
    pub result_error: Option<FailureKind>,
    pub collapsed: HashSet<(RoomId, Option<RoomId>, String)>,
    pub failure: Option<(RoomId, Failure)>,
    pub share_recovery: Option<call::ShareRecovery>,
    pub syncing_channels: Option<RoomId>,
    pub network_until: i64,
    pub rejected: Option<(Mutation, FailureKind, i64)>,
    pub partial: Option<events::PartialSpace>,
    pub failed_voice: Vec<(RoomId, Recording, Option<MessageId>)>,
    pub preview_seq: u64,
    pub recording: Option<RoomId>,
    pub speed: usize,
    pub preparing: Option<RoomId>,
    pub levels: Vec<f32>,
    pub tone: usize,
    pub recent: Vec<String>,
    pub group: usize,
    pub suggestion: usize,
    pub tagged: Vec<Person>,
    pub extra: Vec<Upload>,
    pub below: usize,
    pub scrolled: bool,
    pub banned: bool,
    pub zoom: f32,
    pub copied_until: i64,
    pub saved_until: i64,
    pub forwarded: bool,
    pub stream_end_until: i64,
    pub paging: Option<(RoomId, bool)>,
    pub center_event: Option<EventId>,
    pub drag_until: i64,
    pub tone_open: bool,
    pub emoji_hover: Option<(&'static str, &'static str)>,
    pub destination: usize,
    pub previous_voice: Option<Arc<Call>>,
    pub arriving: Option<(RoomId, Option<RoomId>)>,
    pub member_error: Option<FailureKind>,
    pub leaving: Option<Arc<Call>>,
    pub left_room: Option<RoomId>,
    pub ready_until: i64,
    pub voice_pending: bool,
    pub last_call: RefCell<Option<(RoomId, bool, bool, bool)>>,
    pub leave_at: Option<i64>,
    pub disconnected: bool,
    pub expanded: HashSet<MessageId>,
    pub last_channel: HashMap<RoomId, RoomId>,
    pub quiet_modes: HashMap<RoomId, NotifyMode>,
}
impl Desk {
    pub fn new(p: &dyn Platform) -> Self {
        let recent: Vec<_> = p
            .read_setting("recent")
            .unwrap_or_default()
            .split_whitespace()
            .take(32)
            .map(String::from)
            .collect();
        Self {
            width: p
                .read_setting("sidebar")
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| (240.0..=430.0).contains(v))
                .unwrap_or(318.),
            tone: p.read_setting("tone").and_then(|s| s.parse().ok()).unwrap_or(0).min(5),
            group: if recent.is_empty() { 0 } else { 10 },
            recent,
            ..Default::default()
        }
    }
}
pub(super) fn caption(p: Palette, t: &'static Texts, max: Option<bool>, status: Option<Div>) -> Div {
    use WindowControlArea::*;
    row()
        .w_full()
        .flex_none()
        .h(px(34.))
        .bg(rgb(p.side))
        .child(
            row()
                .window_control_area(Drag)
                .h_full()
                .flex_1()
                .pl_4()
                .gap_2()
                .min_w_0()
                .child(bold("Salve", 14., p.fg))
                .children(status.map(|bar| bar.min_w_0().flex_1().overflow_hidden())),
        )
        .children(
            [
                (Min, "minus", t.minimize),
                (
                    Max,
                    if max == Some(true) { "minimize" } else { "square" },
                    if max == Some(true) { t.restore_window } else { t.maximize },
                ),
                (Close, "x", t.close),
            ]
            .into_iter()
            .filter(move |(area, _, _)| max.is_some() || !matches!(area, Max))
            .map(move |(area, ic, title)| {
                center()
                    .id(ic)
                    .aria_label(title)
                    .w(px(46.))
                    .h_full()
                    .window_control_area(area)
                    .hover(move |d| d.bg(rgb(if ic == "x" { RED } else { p.hover })))
                    .on_click(move |_, w, _| match ic {
                        "minus" => w.minimize_window(),
                        "x" => w.remove_window(),
                        _ => w.zoom_window(),
                    })
                    .child(icon(ic, 15., p.fg))
            }),
        )
}

pub(super) fn context_menu(
    weak: WeakEntity<Salve>,
    dialog: Dialog,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |_, w, cx| {
        cx.stop_propagation();
        let _ = weak.update(cx, |s, cx| {
            s.show(dialog.clone(), w, cx);
            cx.notify()
        });
    }
}

impl Salve {
    pub(super) fn rule(&self) -> Div {
        line(self.p.line).mx_2().my_1()
    }
    pub(super) fn menu(&self, ic: &str, text: impl Into<SharedString>, action: impl Click) -> Button {
        let text = text.into();
        let p = self.p;
        let dangerous = matches!(ic, "trash-2" | "log-out" | "shield-alert") || text == self.t.ignore;
        self.interactive(format!("item-{ic}-{text}"), text.clone(), action)
            .when(dangerous, |d| d.text_color(rgb(p.bad)))
            .hover(move |d| d.bg(rgb(if dangerous { p.risk } else { p.hover })))
            .flex_none()
            .min_h(px(35.))
            .rounded(px(8.))
            .px_3()
            .py_1()
            .gap_3()
            .text_size(px(14.))
            .child(icon(ic, 17., if dangerous { p.bad } else { p.sub }))
            .child(div().min_w_0().truncate().child(text))
    }
    pub(super) fn person_button(&self, person: &Person, id: String) -> Button {
        let dialog = Dialog::Person(person.clone());
        self.interactive(id, person.name.to_string(), show(dialog.clone()))
            .on_mouse_down(MouseButton::Right, context_menu(self.weak.clone(), dialog))
    }
    pub(super) fn popup(&self, name: SharedString, body: Div, width: f32, height: f32) -> Div {
        self.popup_at(name, body, width, height, false)
    }
    pub(super) fn popup_at(
        &self,
        name: SharedString,
        body: Div,
        width: f32,
        height: f32,
        editing: bool,
    ) -> Div {
        let p = self.p;
        let width = width.min(self.width - 16.);
        let height = height.min(self.height - 56.);
        let (mut x, mut y) = if editing { self.desk.text_anchor } else { self.desk.anchor };
        let emoji = !editing && matches!(self.dialog, Some(Dialog::Emoji));
        if emoji {
            x = self.width - width - 16.;
            y = self.height - if self.platform.kind() == PlatformKind::Windows { 133. } else { 99. };
        }

        if matches!(self.dialog, Some(Dialog::Provider | Dialog::Language))
            && self.account().is_none()
            && !editing
            && let Some(b) =
                self.desk.selector[usize::from(matches!(self.dialog, Some(Dialog::Provider)))].get()
        {
            x = b.origin.x.into();
            y = f32::from(if matches!(self.dialog, Some(Dialog::Language)) { b.top() } else { b.bottom() })
                - if self.platform.kind() == PlatformKind::Windows { 34. } else { 0. };
        }
        let left = x.min(self.width - width - 8.).max(8.);
        let available = self.height - if self.platform.kind() == PlatformKind::Windows { 34. } else { 0. };
        let above = emoji || y > available * 0.5 && y + height > available - 10.;
        let fixed = !editing
            && matches!(self.dialog, Some(Dialog::Forward(_) | Dialog::Person(_) | Dialog::React(_)));
        let height = if emoji {
            height.min((y - 11.).max(144.))
        } else if fixed {
            (available - 16.).min(if matches!(self.dialog, Some(Dialog::Person(_))) { 570. } else { 544. })
        } else {
            height
        };
        let y = if above { y.max(height + 11.) } else { y.min(available - height - 11.) };
        let weak = self.weak.clone();
        let cancel = move |_: &MouseDownEvent, w: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let _ = weak.update(cx, |s, cx| {
                if s.desk.text_menu.take().is_none() {
                    s.dismiss(w, cx);
                }
                cx.notify()
            });
        };
        div()
            .on_children_prepainted(self.video.rounded_cover(15))
            .absolute()
            .inset_0()
            .size_full()
            .occlude()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .on_mouse_down(MouseButton::Left, cancel.clone())
                    .on_mouse_down(MouseButton::Right, cancel),
            )
            .child(
                col()
                    .id(if editing { "edit-popup" } else { "popup" })
                    .track_focus(&self.layer)
                    .tab_group()
                    .absolute()
                    .occlude()
                    .left(px(left))
                    .when(above && !fixed, |d| d.bottom(px(available - y + 3.)))
                    .when(above && fixed, |d| d.top(px(y - height - 3.)))
                    .when(!above, |d| d.top(px(y + 3.)))
                    .w(px(width))
                    .max_h(px(height))
                    .bg(rgb(p.panel))
                    .shadow_xl()
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded(px(15.))
                    .p_2()
                    .when(!name.is_empty(), |d| {
                        d.child(self.title(name, 16.).truncate().mx_3().my_2().flex_none())
                    })
                    .child(
                        col()
                            .id(if editing { "edit-content" } else { "popup-content" })
                            .overflow_y_scroll()
                            .child(body.flex_none()),
                    )
                    .when_some(self.error, |d, e| d.child(self.error_bar(e))),
            )
    }
    pub(super) fn languages(&self) -> Div {
        col().children([Language::Portuguese, Language::English].into_iter().map(|l| {
            self.menu(if l == self.lang { "check" } else { "globe" }, l.name(), move |s, w, cx| {
                s.close(w, cx);
                if s.lang != l {
                    s.switch_lang(w, cx)
                }
            })
        }))
    }
}
