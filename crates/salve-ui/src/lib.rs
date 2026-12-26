//! Interface compartilhada pelos executáveis do Salve.
mod assets;
mod call;
mod chat;
mod dialogs;
mod entry;
mod events;
mod messages;
mod navigation;
mod paste;
mod people;
mod settings;
mod sharing;
mod splash;
mod style;
pub use splash::{SplashState, open_splash};

pub use assets::Assets;
use futures_util::StreamExt;
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Image, ImageFormat,
    ListAlignment, ListState, ObjectFit, RenderImage, SharedString, Stateful, Svg, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowOptions, canvas,
    component::{
        Theme, ThemeMode,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
    },
    div, img, list,
    prelude::*,
    px, rgb, rgba, size, svg,
};
use salve_api::*;
use salve_i18n::{Language, Texts};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use style::*;

type Cx<'a> = Context<'a, Salve>;

/// Registra os recursos e assume o ciclo da janela principal e a fila de eventos.
/// A aplicação deve ser iniciada com [Assets].
pub fn open(platform: Rc<dyn Platform>, connected: Connected, cx: &mut App) {
    splash::initialize(cx);
    let splash = cx.global_mut::<splash::Ui>().splash.take();
    let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("Salve".into()), ..Default::default() }),
        window_min_size: Some(size(px(340.), px(440.))),
        ..Default::default()
    };
    let opening =
        gpui_kit::open_window(options, cx, move |w, cx| cx.new(|cx| Salve::new(platform, connected, w, cx)));
    cx.spawn(async move |cx| {
        if let Err(error) = opening.await {
            log::error!("Salve: {error}");
        }
        // GPUI encerra o processo quando a última janela fecha. Aguarde a nova.
        if let Some(handle) = splash {
            let _ = handle.update(cx, |_, w, _| w.remove_window());
        }
    })
    .detach();
    cx.activate(true);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Field {
    User,
    Password,
    Server,
    Token,
    Key,
    Name,
    Topic,
    Query,
    Search,
    Reason,
    History,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Profile,
    Security,
    Notifications,
    Appearance,
    Devices,
    Sounds,
    Shortcuts,
    About,
}
#[derive(Clone, PartialEq, Eq)]
enum Page {
    Chat,
    Call,
    Settings(Tab),
    Members(RoomId),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Unread,
    Groups,
}
#[derive(Clone)]
enum Dialog {
    PasswordHelp,
    Provider,
    Register,
    Waiting,
    NewChat,
    Group,
    Community,
    Invite(RoomId),
    Channel(RoomId),
    Category(RoomId),
    Room(RoomId),
    Settings(RoomId),
    Moderate(RoomId, UserId),
    Confirm { title: String, detail: String, action: Command },
    Message(Arc<Message>),
    Emoji,
    Search,
    Image(Media),
    AttachmentPreview,
    Link(Arc<str>),
    Verify,
    Recover,
    Key(Secret),
    Rename(DeviceId),
    Update,
    Incoming,
    Picker,
    CallOptions,
    Volume(UserId, DeviceId),
    Restricted,
}
#[derive(Clone, Default)]
enum Compose {
    #[default]
    New,
    Reply(Arc<Message>),
    Edit(Arc<Message>, Box<Draft>),
}
#[derive(Clone, Default)]
struct Draft {
    text: SharedString,
    mode: Compose,
    file: Option<Upload>,
}
#[derive(Default)]
struct Form {
    searched: bool,
    required: bool,
    original: Option<(Arc<str>, Arc<str>)>,
    people: Arc<[Person]>,
    selected: Vec<Person>,
    photo: Option<Upload>,
    defaults: bool,
    access: Option<Access>,
    kind: Option<ChannelKind>,
    category: Option<RoomId>,
}
enum Pending {
    Provider,
    People,
    Open(RoomId),
    Media(MediaId),
    Save(Media),
    Play(Media, bool),
    Post(RoomId, Draft),
    Navigate(Option<RoomId>),
    Deafen(bool),
    Recovery,
    Other,
}
#[derive(Default)]
struct Requests {
    seq: Cell<u64>,
    pending: RefCell<HashMap<RequestId, Pending>>,
}
impl Requests {
    fn start(&self, op: Pending) -> RequestId {
        let id = RequestId(self.seq.get() + 1);
        self.seq.set(id.0);
        {
            let mut pending = self.pending.borrow_mut();
            // A última pesquisa substitui a anterior mesmo se a resposta nova chegar primeiro.
            if matches!(
                op,
                Pending::Navigate(_)
                    | Pending::People
                    | Pending::Provider
                    | Pending::Open(_)
                    | Pending::Play(..)
                    | Pending::Deafen(_)
                    | Pending::Recovery
            ) {
                pending.retain(|_, earlier| std::mem::discriminant(earlier) != std::mem::discriminant(&op));
            }
            pending.insert(id, op);
        }
        id
    }
    fn finish(&self, id: RequestId) -> Option<Pending> {
        self.pending.borrow_mut().remove(&id)
    }
    fn clear_dialog(&self) {
        self.pending
            .borrow_mut()
            .retain(|_, op| !matches!(op, Pending::People | Pending::Recovery | Pending::Navigate(_)));
    }
}

struct Picture {
    image: Arc<Image>,
    size: usize,
    used: Cell<u64>,
}
#[derive(Default)]
struct MediaCache {
    pictures: HashMap<MediaId, Picture>,
    requested: RefCell<HashSet<MediaId>>,
    failed: HashSet<MediaId>,
    bytes: usize,
    generation: u64,
}
struct Salve {
    read_marker: Option<(RoomId, u32, i64)>,
    stream_ended: bool,
    browser_opened: bool,
    failed_posts: HashMap<RoomId, Vec<Draft>>,
    expanded_activity: bool,
    raw_history: Option<Arc<Timeline>>,
    last_locked: Option<usize>,
    weak: WeakEntity<Salve>,
    platform: Rc<dyn Platform>,
    backend: Rc<dyn Backend>,
    requests: Requests,
    p: Palette,
    t: &'static Texts,
    lang: Language,
    theme: String,
    scale: u16,
    reduced: bool,
    dense: bool,
    focused_field: Option<Field>,
    composer_focused: bool,
    width: f32,
    height: f32,
    focus: FocusHandle,
    layer: FocusHandle,
    previous: Option<FocusHandle>,
    fields: HashMap<Field, Entity<InputState>>,
    composer: Entity<TextareaState>,
    placeholder: String,
    session: SessionState,
    provider: Option<Provider>,
    server: Arc<str>,
    connection: Connection,
    security: Option<Security>,
    verification: Option<Verification>,
    rooms: Arc<[Arc<Room>]>,
    communities: Arc<[Arc<Community>]>,
    members: Option<Arc<[Member]>>,
    role_filter: Option<Role>,
    page: Page,
    drawer: bool,
    filter: Filter,
    community: Option<RoomId>,
    chat: Option<RoomId>,
    timeline: Option<Arc<Timeline>>,
    history: ListState,
    receipts: HashMap<RoomId, (i64, Delivery)>,
    drafts: HashMap<RoomId, Draft>,
    compose: Compose,
    attachment: Option<Upload>,
    attachment_preview: Option<Arc<Image>>,
    typing_until: Option<i64>,
    recorder: Option<Box<dyn Recorder>>,
    recording_pending: bool,
    media: MediaCache,
    dialog: Option<Dialog>,
    form: Form,
    error: Option<FailureKind>,
    unreadable_session: bool,
    unanswered: Option<(RoomId, NotAnswered)>,
    open_error: Option<FailureKind>,
    call: Option<Arc<Call>>,
    call_clock: call::CallClock,
    incoming: Option<IncomingCall>,
    devices: MediaDevices,
    picker: SharePicker,
    source: Option<ShareSourceId>,
    screens: bool,
    audio: ShareAudio,
    thumbs: HashMap<ShareSourceId, Arc<RenderImage>>,
    deafened: bool,
    preview: bool,
    side_chat: bool,
    expanded: bool,
    problem_hidden: bool,
    watch_user: Option<UserId>,
    video: call::Video,
    updater: Option<Rc<dyn Updater>>,
    update: UpdateState,
    deferred: Option<Arc<str>>,
    muted: HashSet<Sound>,
    ring: Option<Sound>,
    last_message: i64,
    last_room: i64,
    notify: bool,
    preview_sound: Option<(Sound, i64)>,
}
impl Salve {
    fn new(platform: Rc<dyn Platform>, connected: Connected, w: &mut Window, cx: &mut Cx) -> Self {
        let Connected { backend, mut events } = connected;
        let lang = if platform.read_setting("language").as_deref() == Some("en") {
            Language::English
        } else {
            Language::Portuguese
        };
        let theme = platform.read_setting("theme").unwrap_or_else(|| "dark".into());
        let mut fields = HashMap::new();
        use Field::*;
        for field in [User, Password, Server, Token, Key, Name, Topic, Query, Search, Reason, History] {
            let state = cx.new(|cx| InputState::new(w, cx).masked(matches!(field, Password | Key)));
            cx.subscribe_in(&state, w, move |this, _, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::Change) && matches!(field, Name | Topic) {
                    this.form.required = false;
                }
                if matches!(event, InputEvent::PressEnter { .. }) {
                    match field {
                        User if this.provider.as_ref().is_some_and(|p| p.password) => {
                            this.fields[&Password].update(cx, |i, cx| i.focus(w, cx))
                        }
                        Password if this.dialog.is_none() => this.login(w, cx),
                        Password | Token if matches!(this.dialog, Some(Dialog::Register)) => {
                            this.register(w, cx)
                        }
                        Key if matches!(this.dialog, Some(Dialog::Recover)) => {
                            this.send(Command::Recover { key: Secret::new(this.value(Key, cx).as_str()) })
                        }
                        Server => this.discover(w, cx),
                        Query => this.find_people(cx),
                        History => this.find_message(w, cx),
                        _ => {}
                    }
                }
                cx.notify()
            })
            .detach();
            fields.insert(field, state);
        }
        let composer = cx.new(|cx| TextareaState::new(w, cx).auto_grow(1, 6).submit_on_enter(true));
        cx.subscribe_in(&composer, w, |this, _, event: &InputEvent, w, cx| {
            match event {
                InputEvent::PressEnter { shift: false, .. } if this.dialog.is_none() => this.post(w, cx),
                InputEvent::Change => this.typing(cx),
                _ => {}
            }
            cx.notify()
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let updater = platform.updater();
        cx.set_global(messages::Links(platform.clone()));
        let mut s = Self {
            read_marker: Default::default(),
            stream_ended: Default::default(),
            browser_opened: Default::default(),
            failed_posts: Default::default(),
            expanded_activity: Default::default(),
            raw_history: None,
            last_locked: None,
            weak: cx.weak_entity(),
            video: call::Video::new(backend.video()),
            backend,
            requests: Requests::default(),
            lang,
            t: lang.texts(),
            theme,
            p: Palette::new(false),
            scale: platform
                .read_setting("scale")
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(100)
                .clamp(80, 200),
            reduced: platform.read_setting("reduced").as_deref() == Some("1"),
            notify: platform.read_setting("notify").as_deref() != Some("0"),
            muted: settings::sounds()
                .into_iter()
                .filter(|v| platform.read_setting(&format!("sound.{v:?}")).as_deref() == Some("0"))
                .collect(),
            platform,
            focus,
            layer: cx.focus_handle(),
            previous: None,
            dense: w.scale_factor() > 1.25,
            focused_field: None,
            composer_focused: false,
            width: w.viewport_size().width.into(),
            height: w.viewport_size().height.into(),
            fields,
            composer,
            placeholder: String::new(),
            session: SessionState::Restoring,
            provider: None,
            server: "matrix.org".into(),
            connection: Connection::Connecting,
            security: None,
            verification: None,
            rooms: Arc::default(),
            communities: Arc::default(),
            members: None,
            role_filter: None,
            page: Page::Chat,
            drawer: false,
            filter: Filter::All,
            community: None,
            chat: None,
            timeline: None,
            history: ListState::new(0, ListAlignment::Bottom, px(200.)),
            receipts: HashMap::new(),
            drafts: HashMap::new(),
            compose: Compose::New,
            attachment: None,
            attachment_preview: None,
            typing_until: None,
            recorder: None,
            recording_pending: false,
            media: MediaCache::default(),
            dialog: None,
            form: Form::default(),
            error: None,
            unreadable_session: false,
            unanswered: None,
            open_error: None,
            call: None,
            call_clock: Default::default(),
            incoming: None,
            devices: MediaDevices::default(),
            picker: SharePicker::Loading,
            source: None,
            screens: false,
            audio: ShareAudio::None,
            thumbs: HashMap::new(),
            deafened: false,
            preview: false,
            side_chat: false,
            expanded: false,
            problem_hidden: false,
            watch_user: None,
            updater,
            update: UpdateState::Disabled,
            deferred: None,
            ring: None,
            last_message: 0,
            last_room: 0,
            preview_sound: None,
        };
        cx.observe_window_activation(w, |s, w, cx| {
            s.read_visible(w);
            cx.notify()
        })
        .detach();
        cx.on_release(|s, cx| {
            s.media.clear(cx);
            s.set_attachment(None, cx);
        })
        .detach();
        #[cfg(target_arch = "wasm32")]
        paste::listen(w, cx);
        s.apply_theme(cx);
        s.localize(w, cx);
        cx.spawn_in(w, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update_in(cx, |s, w, cx| {
                        s.event(event, w, cx);
                        cx.notify()
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |s, cx| {
                s.connection = Connection::Offline;
                s.error = Some(FailureKind::ConnectionLost);
                cx.notify()
            });
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                if this.update_in(cx, |s, w, cx| s.tick(w, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            loop {
                let Ok(playing) = this.update_in(cx, |s, _, cx| {
                    if s.video.changed() {
                        cx.notify()
                    }
                    s.call.is_some()
                }) else {
                    break;
                };
                cx.background_executor().timer(Duration::from_millis(if playing { 32 } else { 250 })).await;
            }
        })
        .detach();
        s
    }
    fn small(&self) -> bool {
        self.width < 720.
    }
    fn narrow(&self) -> bool {
        self.width < 960.
    }
    fn value(&self, k: Field, cx: &App) -> SharedString {
        self.fields[&k].read(cx).value()
    }
    fn text(&self, k: Field, cx: &App) -> Arc<str> {
        self.value(k, cx).trim().into()
    }
    fn set(&self, k: Field, v: &str, w: &mut Window, cx: &mut Cx) {
        self.fields[&k].update(cx, |i, cx| i.set_value(v.to_owned(), w, cx))
    }
    fn account(&self) -> Option<&Account> {
        if let SessionState::SignedIn(a) = &self.session { Some(a) } else { None }
    }
    fn room(&self, id: &RoomId) -> Option<&Room> {
        self.rooms.iter().find(|r| r.id == *id).map(AsRef::as_ref)
    }
    fn current(&self) -> Option<&Room> {
        self.room(self.chat.as_ref()?)
    }
    fn space(&self, id: &RoomId) -> Option<&Community> {
        self.communities.iter().find(|r| r.id == *id).map(AsRef::as_ref)
    }
    fn name(&self, id: &RoomId) -> &str {
        if let Some(space) = self.space(id) {
            return display_name(&space.name, self.t.community);
        }
        let room = self.room(id);
        if let Some(name) = room.map(|r| display_name(&r.name, "")).filter(|s| !s.is_empty()) {
            return name;
        }
        if let Some(channel) = self
            .communities
            .iter()
            .flat_map(|c| c.categories.iter())
            .flat_map(|cat| cat.channels.iter())
            .find(|c| &c.id == id)
        {
            return display_name(&channel.name, self.t.channel);
        }
        room.and_then(|r| match &r.kind {
            RoomKind::Direct { with, .. } => Some(with.name.as_ref()),
            _ => None,
        })
        .unwrap_or(self.t.conversation)
    }
    fn permissions(&self, id: &RoomId) -> Permissions {
        self.room(id)
            .map(|r| r.permissions)
            .or_else(|| self.space(id).map(|r| r.permissions))
            .unwrap_or_default()
    }
    fn request(&self, cmd: Command, op: Pending) {
        let id = self.requests.start(op);
        self.backend.send(id, cmd)
    }
    fn send(&self, cmd: Command) {
        let op = match &cmd {
            Command::StartDirect(_)
            | Command::CreateGroup { .. }
            | Command::CreateCommunity { .. }
            | Command::CreateCategory { .. }
            | Command::Join(_)
            | Command::JoinByAddress(_)
            | Command::MakeInviteLink(_) => Pending::Navigate(None),
            Command::CreateChannel { community, .. } => Pending::Navigate(Some(community.clone())),
            Command::DiscoverProvider { .. } => Pending::Provider,
            Command::FindPeople { .. } => Pending::People,
            Command::Recover { .. } => Pending::Recovery,
            Command::SetDeafened(b) => Pending::Deafen(*b),
            Command::OpenTimeline(id) => Pending::Open(id.clone()),
            _ => Pending::Other,
        };
        self.request(cmd, op)
    }
    fn tick(&mut self, w: &mut Window, cx: &mut Cx) {
        self.read_visible(w);
        let now = self.platform.now_ms();
        if self.typing_until.is_some_and(|t| now >= t) {
            self.stop_typing()
        }
        if let Some((sound, until)) = self.preview_sound
            && until <= now
        {
            if self.ring != Some(sound) {
                self.platform.stop_sound(sound);
            }
            self.preview_sound = None;
        }
        if let Some(u) = &self.updater {
            let next = u.state();
            if self.update != next {
                self.update = next;
                cx.notify()
            }
            if let UpdateState::Ready { version, .. } = &self.update
                && self.deferred.as_ref() != Some(version)
                && self.dialog.is_none()
                && self.call.is_none()
                && self.incoming.is_none()
                && self.account().is_some()
            {
                self.deferred = Some(version.clone());
                self.show(Dialog::Update, w, cx);
                cx.notify()
            }
        }
        if self.theme == "system" && (self.p.bg == WHITE) != self.light() {
            self.apply_theme(cx);
            cx.notify()
        }
        if self.recorder.is_some()
            || self.call.is_some()
            || self.platform.player().status().is_some_and(|s| s.playing)
        {
            cx.notify()
        }
    }
}
fn display_name<'a>(name: &'a str, fallback: &'a str) -> &'a str {
    let name = name.trim();
    if name.is_empty() || name.starts_with('!') && !name.contains(char::is_whitespace) {
        fallback
    } else {
        name
    }
}

impl Render for Salve {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let size = w.viewport_size();
        self.dense = w.scale_factor() > 1.25;
        self.focused_field =
            self.fields.iter().find_map(|(&key, state)| state.focus_handle(cx).is_focused(w).then_some(key));
        self.composer_focused = self.composer.focus_handle(cx).is_focused(w);
        self.width = size.width.into();
        self.height = size.height.into();
        if !self.chat_visible() && (self.recording_pending || self.recorder.is_some()) {
            self.cancel_recorder()
        }
        self.update_placeholder(w, cx);
        self.media.generation += 1;
        self.video.begin(self.dialog.is_some(), self.platform.now_ms(), cx);
        let p = self.p;
        let signed = self.account().is_some();
        let mut root = col()
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family("Salve Text")
            .font_weight(FontWeight::NORMAL)
            .text_size(px(15.))
            .line_height(px(22.))
            .bg(rgb(p.bg))
            .text_color(rgb(p.fg))
            .track_focus(&self.focus)
            .capture_action(cx.listener(Self::paste_image))
            .on_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, w, cx| s.keyboard(e, w, cx)));
        if !signed {
            root = root.child(self.entry(cx))
        } else {
            if self.connection == Connection::Offline {
                root = root.child(
                    row()
                        .flex_none()
                        .py_2()
                        .px_4()
                        .gap_3()
                        .bg(rgb(p.tint))
                        .child(icon("wifi-off", 18., p.accent))
                        .child(bold(self.t.offline, 14., p.accent))
                        .when(!self.small(), |d| d.child(self.t.offline_hint)),
                )
            }
            if self.dialog.is_none()
                && let Some(err) = self.error
            {
                root = root.child(self.error_bar(err))
            }
            if let Some((id, reason)) = &self.unanswered {
                let message = match reason {
                    NotAnswered::Declined => self.t.declined_call,
                    NotAnswered::TimedOut => self.t.unanswered_call,
                };
                root = root.child(
                    row()
                        .flex_none()
                        .bg(rgb(p.tint))
                        .px_4()
                        .gap_2()
                        .child(icon("phone-off", 18., p.accent))
                        .child(bold(message, 14., p.accent).flex_none())
                        .child(label("·", 14., p.sub))
                        .child(label(self.name(id).to_string(), 14., p.fg).min_w_0().flex_1().truncate())
                        .child(
                            self.tool("x", self.t.close, |s, _, _| s.unanswered = None).id("close-missed"),
                        ),
                );
            }
            root = root.child(self.workspace(cx));
        }
        if let Some(dialog) = &self.dialog {
            use gpui_kit::{Animation, AnimationExt as _};
            let modal = self.modal(dialog);
            root = if self.reduced {
                root.child(modal)
            } else {
                root.child(modal.with_animation(
                    "show-modal",
                    Animation::new(Duration::from_millis(160)),
                    |d, t| d.opacity(t),
                ))
            };
        }
        self.video.end(w, cx);
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn technical_room_ids_are_not_titles() {
        for name in ["", "  ", "!chat:matrix.org", "!opaque"] {
            assert_eq!(display_name(name, "Grupo"), "Grupo");
        }
        assert_eq!(display_name("! Grupo de jogos", "Grupo"), "! Grupo de jogos");
    }
    #[test]
    fn channel_retains_parent_before_next_sync() {
        let requests = Requests::default();
        let space = RoomId::new("!turma:test");
        let request = requests.start(Pending::Navigate(Some(space.clone())));
        assert!(matches!(requests.finish(request), Some(Pending::Navigate(Some(id))) if id == space));
    }
    #[test]
    fn ignores_stale_search_results_without_losing_parallel_posts() {
        let requests = Requests::default();
        let old = requests.start(Pending::People);
        let post = || requests.start(Pending::Post(RoomId::new("!chat:test"), Draft::default()));
        let first = post();
        let last = requests.start(Pending::People);
        let second = post();
        assert!(matches!(requests.finish(last), Some(Pending::People)));
        assert!(requests.finish(old).is_none());
        for id in [second, first] {
            assert!(matches!(requests.finish(id), Some(Pending::Post(..))));
            assert!(requests.finish(id).is_none());
        }
    }

    #[test]
    fn closed_dialog_cannot_override_next_form() {
        let requests = Requests::default();
        let search = requests.start(Pending::People);
        let recovery = requests.start(Pending::Recovery);
        let nav = requests.start(Pending::Navigate(Some(RoomId::new("!space:test"))));
        let open = requests.start(Pending::Open(RoomId::new("!chat:test")));
        requests.clear_dialog();
        assert!(requests.finish(search).is_none());
        assert!(requests.finish(recovery).is_none());
        assert!(requests.finish(nav).is_none());
        assert!(matches!(requests.finish(open), Some(Pending::Open(_))));
    }
}
