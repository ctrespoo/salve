use super::*;
use gpui_kit::{MouseButton, MouseDownEvent, WindowControlArea};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pane {
    Thread,
    Threads,
    Search,
    Pins,
    Bookmarks,
    Shared(SharedFilter),
    Members,
}

pub(super) enum Jump {
    Waiting(EventId),
    Requested(EventId),
    Shown(EventId, i64),
}

#[derive(Clone, Copy)]
pub(super) enum ActionNotice {
    Copied,
    Forwarded,
    ContactQueued,
}

#[derive(Default)]
pub(super) struct Desk {
    // Resetting the desk invalidates callbacks even on a new login to the same account.
    session: Rc<()>,
    pub web_app: Option<WebApp>,
    pub width: f32,
    pub resizing: bool,
    pub formatting: bool,
    pub selected_messages: Vec<EventId>,
    pub revealed: Option<(MessageId, std::sync::Weak<str>)>,
    pub forward_reports: std::collections::VecDeque<Arc<[ForwardFailure]>>,
    pub reply_swipe: gestures::ReplySwipe,
    pub unsaved_preferences: HashMap<String, String>,
    pub maximized: bool,
    pub text_menu: Option<Option<Field>>,
    pub hide_tip_at: i64,
    pub tip: Option<(SharedString, f32, f32, i64)>,
    pub language_anchor: Rc<Cell<Option<Bounds<gpui_kit::Pixels>>>>,
    pub text_anchor: (f32, f32),
    pub anchor: (f32, f32),
    pub contacts: Arc<[UserId]>,
    pub ignored: Arc<[Person]>,
    pub profile: Option<Profile>,
    pub appearances: profile::Appearances,
    pub presence: Option<OwnPresence>,
    pub sharing: SocialSharing,
    pub interest: profile::Interest,
    pub signals: Arc<[ContactSignal]>,
    pub profile_editor: profile::Editor,
    pub art: profile::Art,
    pub pane: Option<Pane>,
    pub discussion: Option<threads::Discussion>,
    pub thread_list: thread_list::Index,
    pub thread_drafts: HashMap<ThreadId, SharedString>,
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
    pub failed_voice: Vec<(RoomId, Recording, Option<EventId>)>,
    pub preview_seq: u64,
    pub recording: Option<RoomId>,
    pub speed: usize,
    pub clip: Option<playback::Clip>,
    pub preparing: Option<RoomId>,
    pub levels: Vec<f32>,
    pub tone: usize,
    pub recent: Vec<String>,
    pub group: usize,
    pub suggestion: usize,
    pub suggestion_scroll: gpui_kit::ScrollHandle,
    pub inbox_scroll: gpui_kit::UniformListScrollHandle,
    pub channel_scroll: gpui_kit::ScrollHandle,
    pub reveal_chat: Cell<bool>,
    pub tagged: Vec<Person>,
    pub extra: Vec<Upload>,
    pub below: usize,
    pub scrolled: bool,
    pub banned: bool,
    pub zoom: f32,
    pub notice: Option<(ActionNotice, i64)>,
    pub saved_until: i64,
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
    pub fn session(&self) -> std::rc::Weak<()> {
        Rc::downgrade(&self.session)
    }

    /// Drops the pane results and invalidates replies still in flight.
    pub fn reset_results(&mut self) {
        self.query_id += 1;
        self.query.clear();
        self.next = None;
        self.results.clear();
        self.result_error = None;
        self.busy = false;
    }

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
            speed: p
                .read_setting("voice_speed")
                .and_then(|s| s.parse().ok())
                .filter(|&i| i < audio::SPEEDS.len())
                .unwrap_or_default(),
            tone: p.read_setting("tone").and_then(|s| s.parse().ok()).unwrap_or(0).min(5),
            group: if recent.is_empty() { 0 } else { 10 },
            recent,
            ..Default::default()
        }
    }
}
impl Salve {
    pub(super) fn caption_height(&self) -> f32 {
        match self.platform.kind() {
            PlatformKind::Windows => 34.,
            PlatformKind::Web => 0.,
        }
    }
}
pub(super) fn caption(view: &Salve, status: Option<Div>) -> Div {
    use WindowControlArea::*;
    let p = view.p;
    let t = view.t;
    let max = view.desk.maximized;
    let signed_in = view.account().is_some();
    let controls = if signed_in && !view.small() { 168. } else { 138. };
    let community = view.community.as_ref().and_then(|id| view.space(id)).filter(|_| {
        signed_in
            && status.is_none()
            && !matches!(view.page, Page::Settings(_))
            && view.width >= 2. * controls + 112.
    });
    row()
        .w_full()
        .flex_none()
        .h(px(view.caption_height()))
        .bg(rgb(p.rail))
        .child(
            row()
                .window_control_area(Drag)
                .h_full()
                .flex_1()
                .px_3()
                .gap_2()
                .when_some(community, |d, c| {
                    // Balance the controls so the title stays on the window's center line.
                    d.min_w_0()
                        .pl(px(controls + 12.))
                        .justify_center()
                        .child(view.community_avatar(c, 22.))
                        .child(bold(view.name(&c.id).to_owned(), 14., p.fg).min_w_0().truncate())
                })
                .when_some(status, |d, bar| {
                    d.child(
                        center()
                            .flex_1()
                            .overflow_hidden()
                            .child(bar.min_w_0().max_w_full().rounded_full().overflow_hidden()),
                    )
                }),
        )
        .when(signed_in && !view.small(), |d| {
            if view.dialog.is_some() {
                d.child(center().size(px(30.)).child(icon("search", 20., p.edge)))
            } else {
                d.child(view.tool("search", t.find_messages, show(Dialog::Finder)).size(px(30.)))
            }
        })
        .children(
            [
                (Min, "minus", t.minimize),
                (Max, if max { "copy" } else { "square" }, if max { t.restore_window } else { t.maximize }),
                (Close, "x", t.close),
            ]
            .into_iter()
            .map(move |(area, ic, title)| {
                let close = Rc::clone(&view.platform);
                center()
                    .id(ic)
                    .role(gpui_kit::Role::Button)
                    .aria_label(title)
                    .flex_none()
                    .when(ic == "x", |d| d.group("window-close"))
                    .w(px(46.))
                    .h_full()
                    .window_control_area(area)
                    .text_color(rgb(p.fg))
                    .hover(
                        move |d| {
                            if ic == "x" { d.bg(rgb(RED)).text_color(rgb(WHITE)) } else { d.bg(rgb(p.hover)) }
                        },
                    )
                    .on_click(move |_, w, _| match ic {
                        "minus" => w.minimize_window(),
                        "x" => {
                            if !close.hide_to_tray() {
                                w.remove_window()
                            }
                        }
                        _ => w.zoom_window(),
                    })
                    .child(
                        icon(ic, 16., p.fg)
                            .when(ic == "x", |d| d.group_hover("window-close", |d| d.text_color(rgb(WHITE)))),
                    )
            }),
        )
}

/// The same menu is available by mouse or by a deliberate touch long press.
/// GPUI's recognizer cancels the press on a pan. The ordinary click handler
/// must not run when lifting the finger after a long press.
pub(super) trait ContextActions: InteractiveElement + Styled + ParentElement + Sized {
    fn context_actions(self, view: &Salve, dialog: Dialog) -> Self {
        let mut element = self;
        if view.platform.kind() == PlatformKind::Web && view.dialog.is_none() {
            let weak = view.weak.clone();
            let menu = dialog.clone();
            element = element.child(
                canvas(
                    |bounds, w, _| w.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
                    move |_, hitbox, w, _| {
                        w.on_mouse_event(move |event: &gpui_kit::LongPressEvent, phase, w, cx| {
                            if !phase.bubble()
                                || event.phase != gpui_kit::TouchPhase::Started
                                || !hitbox.bounds.contains(&event.start_position)
                                || !hitbox.is_hovered_at(event.start_position, w)
                            {
                                return;
                            }
                            let _ = weak.update(cx, |view, cx| {
                                if view.dialog.is_none() && !view.saving() {
                                    w.prevent_default();
                                    cx.stop_propagation();
                                    view.show(menu.clone(), w, cx);
                                    cx.notify();
                                }
                            });
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        element.on_mouse_down(MouseButton::Right, context_menu(view.weak.clone(), dialog))
    }
}

impl<T: InteractiveElement + Styled + ParentElement> ContextActions for T {}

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
        self.member_button(person, id, None)
    }
    pub(super) fn member_button(&self, person: &Person, id: String, room: Option<&RoomId>) -> Button {
        let dialog = Dialog::Person(person.clone(), room.cloned());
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
            y = self.height - self.caption_height() - 99.;
        }

        if matches!(self.dialog, Some(Dialog::Language))
            && self.account().is_none()
            && !editing
            && let Some(b) = self.desk.language_anchor.get()
        {
            x = b.origin.x.into();
            y = f32::from(b.top()) - self.caption_height();
        }
        let left = x.min(self.width - width - 8.).max(8.);
        let available = self.height - self.caption_height();
        let above = emoji || y > available * 0.5 && y + height > available - 10.;
        let fixed = !editing
            && matches!(self.dialog, Some(Dialog::Forward(_) | Dialog::Person(..) | Dialog::React(_)));
        let height = if emoji {
            height.min((y - 11.).max(144.))
        } else if fixed {
            (available - 16.).min(if matches!(self.dialog, Some(Dialog::Person(..))) { 570. } else { 544. })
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
        col().children(Language::ALL.iter().copied().map(|l| {
            let name = if l.coverage() == 100 {
                SharedString::from(l.name())
            } else {
                SharedString::from(format!("{} · {}%", l.name(), l.coverage()))
            };
            self.menu(if l == self.lang { "check" } else { "globe" }, name, move |s, w, cx| {
                s.close(w, cx);
                if s.lang != l {
                    s.switch_lang(l, w, cx)
                }
            })
            .id(l.tag())
        }))
    }
}
