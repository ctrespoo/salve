//! Interface compartilhada pelos executáveis do Salve.
mod assets;
mod audio;
mod panels;
mod picker;
mod surface;
use surface::{Desk, Jump, Pane, context_menu};
mod call;
mod chat;
mod dialogs;
mod entry;
mod events;
mod feedback;
mod links;
mod manage;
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
        titlebar: Some(TitlebarOptions {
            title: Some("Salve".into()),
            appears_transparent: true,
            ..Default::default()
        }),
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
    PaletteQuery,
    MemberQuery,
    DisplayName,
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
    Account,
    Stage,
    RoleFilter,
    Language,
    Person(Person),
    React(MessageId),
    Info(Arc<Message>, bool),
    Forward(EventId),
    Report(RoomId, Option<EventId>),
    Jump,
    Devices(bool),
    CategoryMenu(RoomId, Option<RoomId>, String),
    Protection(RoomId),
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
    extra: Vec<Upload>,
    tagged: Vec<Person>,
}
type Communities = Arc<[Arc<Community>]>;
#[derive(Default)]
struct Form {
    failed: bool,
    pending: Vec<RequestId>,
    settings: manage::Section,
    discard: bool,
    history: Option<HistoryAccess>,
    notify: Option<NotifyMode>,
    remove_photo: bool,
    preview: Option<Arc<Image>>,
    destinations: Vec<RoomId>,
    searched: bool,
    search_after: Option<i64>,
    creating: Option<Arc<str>>,
    previous_rooms: Option<Arc<[Arc<Room>]>>,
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
#[derive(Clone, Copy)]
enum Mutation {
    Edit,
    Delete,
    Reaction,
    Forward,
}
impl Mutation {
    fn failed(self, t: &Texts) -> &'static str {
        match self {
            Self::Edit => t.edit_failed,
            Self::Delete => t.delete_failed,
            Self::Reaction => t.reaction_failed,
            Self::Forward => t.forward_failed,
        }
    }
}
enum Pending {
    Change(Mutation),
    Forward,
    Page(RoomId, bool),
    Results(RoomId, u64),
    LeaveCall,
    JoinCall(RoomId),
    JoinLink(EventId),
    SeekEvent(RoomId, EventId),
    Live(RoomId),
    Pin(RoomId),
    Profile(UserId),
    CopyLink,
    Seek(Media, u64),
    Voice(RoomId, Recording, Option<MessageId>),
    Provider,
    People,
    Open(RoomId),
    Members(RoomId),
    Media(MediaId),
    Save(Media),
    Play(Media, bool),
    Post(RoomId, Draft),
    Navigate(Option<RoomId>),
    Recovery,
    Other,
}
#[derive(Default)]
struct Requests {
    jobs: RefCell<Vec<feedback::Job>>,
    previews: RefCell<HashMap<RequestId, Arc<Image>>>,
    echoed: HashSet<RequestId>,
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
            if matches!(op, Pending::Play(..) | Pending::Seek(..)) {
                pending.retain(|_, v| !matches!(v, Pending::Play(..) | Pending::Seek(..)));
            }
            if matches!(
                op,
                Pending::Navigate(_)
                    | Pending::JoinCall(_)
                    | Pending::SeekEvent(..)
                    | Pending::JoinLink(_)
                    | Pending::People
                    | Pending::Provider
                    | Pending::Open(_)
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
        self.pending.borrow_mut().retain(|_, op| {
            !matches!(op, Pending::People | Pending::Recovery | Pending::Navigate(_) | Pending::JoinLink(_))
        });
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
struct LastDelivery {
    at: i64,
    delivery: Delivery,
    voice_ms: Option<u64>,
}
impl LastDelivery {
    fn matches(&self, preview: &Preview) -> bool {
        if self.at == preview.timestamp_ms {
            return true;
        }
        // O áudio pode receber outro horário ao terminar o upload. Use só o
        // último áudio confirmado, com a mesma duração exata, no trecho ao vivo.
        !preview.pending
            && preview.mine
            && self.at.abs_diff(preview.timestamp_ms) < 60_000
            && matches!(self.delivery, Delivery::Read { .. })
            && matches!(preview.content, PreviewContent::Voice { duration_ms } if duration_ms != 0 && self.voice_ms == Some(duration_ms))
    }
}

struct Salve {
    read_marker: Option<(RoomId, u32, i64)>,
    stream_ended: bool,
    browser_opened: bool,
    failed_posts: HashMap<RoomId, Vec<Draft>>,
    desk: Desk,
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
    communities: Communities,
    members: Option<Arc<[Member]>>,
    role_filter: Option<Role>,
    page: Page,
    drawer: bool,
    filter: Filter,
    community: Option<RoomId>,
    chat: Option<RoomId>,
    timeline: Option<Arc<Timeline>>,
    history: ListState,
    receipts: HashMap<RoomId, LastDelivery>,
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
    unanswered: Option<(RoomId, NotAnswered, i64)>,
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
        for field in [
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
            PaletteQuery,
            MemberQuery,
            DisplayName,
        ] {
            let state = cx.new(|cx| InputState::new(w, cx).masked(matches!(field, Password | Key)));
            cx.subscribe_in(&state, w, move |this, _, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::Change)
                    && field == History
                    && this.desk.pane == Some(Pane::Search)
                {
                    this.desk.query_id += 1;
                    this.desk.query.clear();
                    this.desk.next = None;
                    this.desk.results.clear();
                    this.desk.result_error = None;
                    this.desk.busy = false;
                }
                if field == Query
                    && matches!(event, InputEvent::Change)
                    && matches!(this.dialog, Some(Dialog::NewChat | Dialog::Group | Dialog::Invite(_)))
                {
                    // Invalide o pedido anterior antes da pausa na digitação.
                    this.requests.pending.get_mut().retain(|_, op| !matches!(op, Pending::People));
                    this.form.searched = false;
                    this.form.people = Arc::default();
                    this.form.search_after = Some(this.platform.now_ms() + 250);
                    this.error = None;
                }
                if matches!(event, InputEvent::Change) && field == PaletteQuery {
                    this.desk.emoji_hover = None;
                    this.desk.destination = 0
                }
                if matches!(event, InputEvent::Change) && matches!(field, Name | Topic | Reason) {
                    this.form.required = false;
                }
                if !this.saving() && matches!(event, InputEvent::PressEnter { .. }) {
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
                        Query if this.dialog.is_some() => this.find_people(cx),
                        History => this.find_message(w, cx),
                        Topic if matches!(this.dialog, Some(Dialog::Community)) => this.join_address(w, cx),
                        PaletteQuery if matches!(this.dialog, Some(Dialog::Jump | Dialog::Forward(_))) => {
                            if matches!(this.dialog, Some(Dialog::Jump))
                                && this.visit_link(&this.value(PaletteQuery, cx), w, cx)
                            {
                                cx.notify();
                                return;
                            }
                            if let Some(room) = this
                                .jump_rooms(cx, matches!(this.dialog, Some(Dialog::Forward(_))))
                                .get(this.desk.destination)
                            {
                                this.choose_destination(room.id.clone(), w, cx)
                            }
                        }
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
                InputEvent::Change => {
                    this.expand_shortcode(w, cx);
                    this.desk.suggestion = 0;
                    this.typing(cx)
                }
                _ => {}
            }
            cx.notify()
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let updater = platform.updater();
        let mut s = Self {
            read_marker: Default::default(),
            stream_ended: Default::default(),
            browser_opened: Default::default(),
            failed_posts: Default::default(),
            desk: Desk::new(&*platform),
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
            // O salto centralizado precisa das alturas medidas de meia tela antes do alvo.
            history: ListState::new(0, ListAlignment::Bottom, (w.viewport_size().height * 0.5).max(px(540.))),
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
        s.send(Command::RefreshMediaDevices);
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
                if s.account().is_none() {
                    s.error = Some(FailureKind::ConnectionLost);
                }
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
    fn focus_field(&self, field: Field, w: &mut Window, cx: &mut App) {
        use gpui_kit::component::input::RopeExt as _;
        self.fields[&field].update(cx, |i, cx| {
            i.focus(w, cx);
            let end = i.text().offset_to_position(i.text().len());
            i.set_cursor_position(end, w, cx)
        })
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
    fn send(&self, cmd: Command) {
        if matches!(cmd, Command::SetDeafened(_)) && self.call.is_none() {
            return;
        }
        if let Command::JoinCall { room, ring, microphone, camera } = &cmd {
            self.desk.last_call.replace(Some((room.clone(), *ring, *microphone, *camera)));
        }
        let op = match &cmd {
            Command::LeaveCall => Pending::LeaveCall,
            Command::Forward { .. } => Pending::Forward,
            Command::DeleteMessage { .. } => Pending::Change(Mutation::Delete),
            Command::ToggleReaction { .. } => Pending::Change(Mutation::Reaction),
            Command::JoinCall { room, .. } => Pending::JoinCall(room.clone()),
            Command::SetPinned { room, .. } => Pending::Pin(room.clone()),
            Command::StartDirect(_)
            | Command::CreateGroup { .. }
            | Command::CreateCommunity { .. }
            | Command::Join(_)
            | Command::MakeInviteLink(_) => Pending::Navigate(None),
            Command::JoinByAddress(url) => links::message_link(url)
                .map_or(Pending::Navigate(None), |(_, event)| Pending::JoinLink(event)),
            Command::CreateCategory { community, .. } | Command::CreateChannel { community, .. } => {
                Pending::Navigate(Some(community.clone()))
            }
            Command::DiscoverProvider { .. } => Pending::Provider,
            Command::FindPeople { .. } => Pending::People,
            Command::Recover { .. } => Pending::Recovery,
            Command::WatchMembers(id) => Pending::Members(id.clone()),
            Command::OpenTimeline(id) => Pending::Open(id.clone()),
            Command::FocusLatest(id) => Pending::Live(id.clone()),
            _ => Pending::Other,
        };
        self.request(cmd, op)
    }
    fn tick(&mut self, w: &mut Window, cx: &mut Cx) {
        self.update_feedback(cx);
        if self.desk.network_until != 0 && self.platform.now_ms() >= self.desk.network_until {
            self.desk.network_until = 0;
            cx.notify()
        }
        if self.desk.rejected.is_some_and(|(_, _, until)| self.platform.now_ms() >= until) {
            self.desk.rejected = None;
            cx.notify()
        }
        if self.unanswered.as_ref().is_some_and(|(_, _, until)| self.platform.now_ms() >= *until) {
            self.unanswered = None;
            cx.notify()
        }
        if !self.saving() && self.form.search_after.is_some_and(|at| self.platform.now_ms() >= at) {
            self.find_people(cx);
            cx.notify();
        }
        if self.dialog.is_none() && self.incoming.is_some() {
            self.show(Dialog::Incoming, w, cx);
            cx.notify()
        }
        if self.dialog.is_none()
            && let Some((id, parent)) = &self.desk.arriving
            && self.destination_ready(id, parent.as_ref())
            && let Some((id, parent)) = self.desk.arriving.take()
        {
            self.outcome(Pending::Navigate(parent), Outcome::Room(id), w, cx);
            cx.notify()
        }
        if let Some((_, _, _, until)) = &mut self.desk.tip
            && *until != 0
            && *until <= self.platform.now_ms()
        {
            *until = 0;
            self.desk.hide_tip_at = self.platform.now_ms() + 2100;
            cx.notify()
        }
        if self.desk.tip.as_ref().is_some_and(|v| v.3 == 0) && self.platform.now_ms() >= self.desk.hide_tip_at
        {
            self.desk.tip = None;
            cx.notify()
        }
        if self.desk.drag_until > 0 && self.platform.now_ms() > self.desk.drag_until {
            self.desk.drag_until = 0;
            cx.notify()
        }
        self.read_visible(w);
        self.scroll_history(cx);
        if let Some(rec) = &self.recorder
            && !rec.paused()
        {
            self.desk.levels.push(rec.level().clamp(0., 1.))
        }
        if self.chat_visible()
            && let Some(t) = &self.timeline
            && !t.items.is_empty()
            && self.history.viewport_bounds().size.height > px(0.)
        {
            let bottom = self.history.logical_scroll_top().item_ix == self.history.item_count()
                || self
                    .history
                    .bounds_for_item(t.items.len())
                    .is_some_and(|b| b.bottom() <= self.history.viewport_bounds().bottom() + px(1.));
            if bottom == self.desk.scrolled {
                self.desk.scrolled = !bottom;
                if bottom {
                    self.desk.below = 0
                }
                cx.notify()
            }
        }
        let now = self.platform.now_ms();
        if self.desk.ready_until > 0 && now >= self.desk.ready_until {
            self.desk.ready_until = 0;
            cx.notify()
        }
        if self.stream_ended && now >= self.desk.stream_end_until {
            self.stream_ended = false;
            cx.notify()
        }
        if matches!(self.desk.jump,Some(Jump::Shown(_,until)) if until<=now) {
            self.desk.jump = None;
            cx.notify()
        }
        if self.desk.copied_until != 0 && self.desk.copied_until <= now {
            self.desk.copied_until = 0;
            cx.notify()
        }
        if self.desk.leave_at.is_some_and(|at| at <= now) {
            self.desk.leave_at = None;
            self.play(Sound::LeaveRoom)
        }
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
        self.suspend_recording();
        self.desk.maximized = w.is_maximized();
        self.update_placeholder(w, cx);
        self.media.generation += 1;
        self.video.begin(self.platform.now_ms(), cx);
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
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.desk.tip = None;
                    cx.notify()
                }),
            )
            .capture_action(cx.listener(Self::paste_image))
            .capture_action(cx.listener(|s, _: &gpui_kit::component::input::MoveUp, w, cx| {
                if s.suggestion_key("up", w, cx) || s.edit_last(w, cx) {
                    cx.stop_propagation();
                    cx.notify()
                }
            }))
            .capture_action(cx.listener(|s, _: &gpui_kit::component::input::MoveDown, w, cx| {
                if s.suggestion_key("down", w, cx) {
                    cx.stop_propagation();
                    cx.notify()
                }
            }))
            .capture_action(cx.listener(|s, _: &gpui_kit::component::input::Escape, w, cx| {
                if !s.suggestion_key("escape", w, cx) {
                    s.back(w, cx)
                }
                cx.stop_propagation();
                cx.notify()
            }))
            .capture_action(cx.listener(|s, action: &gpui_kit::component::input::Enter, w, cx| {
                if !action.shift && s.suggestion_key("enter", w, cx) {
                    cx.stop_propagation();
                    cx.notify()
                }
            }))
            .on_mouse_move(cx.listener(|s, e: &gpui_kit::MouseMoveEvent, _, cx| {
                if s.desk.resizing {
                    s.desk.width = (f32::from(e.position.x) - 80.).clamp(240., 430.);
                    cx.notify()
                }
            }))
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    if s.desk.resizing {
                        s.desk.resizing = false;
                        s.platform.write_setting("sidebar", &s.desk.width.to_string())
                    }
                }),
            )
            .capture_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, w, cx| s.keyboard(e, w, cx)));
        let mut status = None;
        if !signed {
            root = root.child(self.entry(cx))
        } else {
            let offline = self.connection == Connection::Offline || self.desk.network_until != 0;
            if offline {
                status = Some(
                    center()
                        .flex_none()
                        .py_2()
                        .px_4()
                        .gap_3()
                        .bg(rgb(p.tint))
                        .child(icon("wifi-off", 18., p.accent))
                        .child(bold(self.t.offline, 14., p.accent))
                        .when(self.width >= 870., |d| {
                            d.child(label(self.t.offline_hint, 13., p.fg).truncate())
                        }),
                )
            }
            if self.dialog.is_none()
                && let Some(err) = self.error
                && !matches!(err, FailureKind::Offline | FailureKind::ConnectionLost)
            {
                root = root.child(self.error_bar(err))
            }
            if let Some(partial) = &self.desk.partial {
                let message = self.t.partial_space.replace("{channel}", &partial.missing).replacen(
                    "{}",
                    &partial.name,
                    1,
                );
                root = root.child(
                    row()
                        .flex_none()
                        .gap_2()
                        .px_4()
                        .py_2()
                        .bg(rgb(p.tint))
                        .child(icon("circle-alert", 18., p.accent))
                        .child(label(message, 14., p.fg).flex_1().min_w_0())
                        .child(
                            self.tool("x", self.t.close, |s, _, _| s.desk.partial = None)
                                .id("dismiss-partial"),
                        ),
                );
            }
            if let Some((id, reason, _)) = &self.unanswered {
                let message = match reason {
                    NotAnswered::Declined => self.t.declined_call,
                    NotAnswered::TimedOut => self.t.unanswered_call,
                };
                status = Some(
                    center()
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
            if let Some((room, reason)) = &self.desk.failure {
                root = root.child(self.call_failure(room, reason))
            }
            if let Some(room) = &self.desk.recording
                && (!self.chat_visible() || self.chat.as_ref() != Some(room))
                && self.dialog.is_none()
            {
                let id = room.clone();
                root = root.child(
                    self.menu(
                        "mic",
                        format!("{} · {}", self.t.recording, self.name(room)),
                        move |s, w, cx| s.choose_destination(id.clone(), w, cx),
                    )
                    .bg(rgb(p.tint)),
                )
            }
            root = root.child(self.workspace(cx));
            if let Some((action, reason, _)) = self.desk.rejected {
                let detail = match reason {
                    FailureKind::PermissionDenied => self.t.request_refused.to_owned(),
                    FailureKind::Unexpected => self.t.no_confirmation.to_owned(),
                    other => self.failure(other),
                };
                let text = format!("{} {detail}", action.failed(self.t));
                root = root.child(self.rejection_notice(&text))
            } else if !offline && self.platform.kind() == PlatformKind::Windows && self.waiting_on_mutation()
            {
                status = Some(
                    center().gap_2().child(icon("clock", 16., p.accent)).child(
                        label(
                            if self.small() { self.t.waiting_short } else { self.t.still_waiting },
                            13.,
                            p.fg,
                        )
                        .truncate(),
                    ),
                );
            }
        }
        if self.desk.copied_until > 0 {
            status = Some(center().flex_none().bg(rgb(p.panel)).child(
                row().px_4().py_1().gap_2().child(icon("circle-check", 18., p.ok)).child(bold(
                    if self.desk.forwarded { self.t.forwarded } else { self.t.copied },
                    14.,
                    p.fg,
                )),
            ));
        }
        if let Some(dialog) = &self.dialog {
            use gpui_kit::{Animation, AnimationExt as _};
            let modal = self.modal(dialog, cx);
            root = if self.reduced || matches!(dialog, Dialog::Language | Dialog::Provider) {
                root.child(modal)
            } else {
                root.child(modal.with_animation(
                    "show-modal",
                    Animation::new(Duration::from_millis(160)),
                    |d, t| d.opacity(t),
                ))
            };
        }
        if self.saving() {
            root = root.child(div().absolute().inset_0().size_full().occlude().cursor_default())
        }
        if status.is_none() {
            status = self.feedback()
        }
        if self.platform.kind() != PlatformKind::Windows
            && self.desk.rejected.is_none()
            && (!self.waiting_on_mutation()
                || self.connection != Connection::Online
                || self.desk.network_until != 0)
            && let Some(bar) = status.take()
        {
            root = root.child(self.notice_container().child(bar.rounded(px(12.)).shadow_md()));
        }
        if let Some(key) = self.desk.text_menu {
            root = root.child(self.edit_menu(key))
        }
        if let Some((name, x, y, 0)) = &self.desk.tip
            && self.dialog.is_none()
            && self.desk.text_menu.is_none()
        {
            let rail = *x < 80.;
            let y = y - if self.platform.kind() == PlatformKind::Windows { 34. } else { 0. };
            let top = if rail {
                y - 17.
            } else if y < 100. {
                y + 32.
            } else {
                y - 69.
            };
            root = root.child(
                div().absolute().inset_0().on_children_prepainted(self.video.rounded_cover(9)).child(
                    row()
                        .absolute()
                        .top(px(top.max(4.)))
                        .when(rail, |d| d.left(px(if self.small() { 65. } else { 81. })))
                        .when(!rail && *x > self.width * 0.5, |d| d.right(px((self.width - x - 20.).max(6.))))
                        .when(!rail && *x <= self.width * 0.5, |d| d.left(px(x - 12.)))
                        .bg(rgb(p.panel))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .shadow_lg()
                        .py_1()
                        .px_3()
                        .max_w(px(275.))
                        .child(bold(name.clone(), 13., p.fg)),
                ),
            )
        }
        self.video.end(w, cx);
        if self.platform.kind() == PlatformKind::Windows {
            col()
                .size_full()
                .child(surface::caption(p, self.t, Some(self.desk.maximized), status))
                .child(root.flex_1().min_h_0())
        } else {
            root
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_receipt_survives_server_timestamp_but_not_a_different_preview() {
        let last = LastDelivery { at: 20_000, delivery: Delivery::Read { by: 1 }, voice_ms: Some(3021) };
        let mut v = Preview {
            timestamp_ms: 22000,
            pending: false,
            mine: true,
            sender: None,
            content: PreviewContent::Voice { duration_ms: 3021 },
        };
        assert!(last.matches(&v));
        v.pending = true;
        assert!(!last.matches(&v));
        v.pending = false;
        v.timestamp_ms = 120000;
        assert!(!last.matches(&v));
        v.timestamp_ms = 22000;
        v.content = PreviewContent::Voice { duration_ms: 3020 };
        assert!(!last.matches(&v));
        v.content = PreviewContent::Image;
        assert!(!last.matches(&v));
    }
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
