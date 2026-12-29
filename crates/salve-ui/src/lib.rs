//! Shared interface for Salve clients.
mod activity;
mod alerts;
mod assets;
mod attachments;
mod audio;
mod panels;
mod picker;
mod playback;
mod polls;
mod profile;
mod surface;
use surface::{ActionNotice, ContextActions, Desk, Jump, Pane, context_menu};
mod calendar;
mod call;
mod chat;
mod chat_art;
mod contact_cards;
mod dialogs;
mod directory;
mod directory_admin;
mod drafts;
mod entry;
mod events;
mod feedback;
mod finder;
mod formatting;
mod gestures;
mod guide;
mod keywords;
mod links;
mod lists;
mod location;
mod manage;
mod messages;
mod navigation;
mod organize;
mod pagination;
mod paste;
mod people;
mod photos;
mod qr;
mod quiet;
mod recognition;
mod selection;
mod settings;
mod shared;
mod sharing;
mod shortcuts;
mod splash;
mod stickers;
mod style;
mod talk;
mod thread_list;
mod threads;
mod typing;
pub use splash::{SplashState, open_splash};

pub use assets::{Assets, SOUNDS, sound_bytes};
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

/// Register resources and take over the main window and event loop. Initialize the application with
/// [Assets].
pub fn open(platform: Rc<dyn Platform>, connected: Connected, cx: &mut App) {
    open_with_window(platform, connected, cx, |_| {});
}

/// Like [`open`], with a hook for native integration after the window is created.
pub fn open_with_window(
    platform: Rc<dyn Platform>,
    connected: Connected,
    cx: &mut App,
    ready: impl FnOnce(&Window) + 'static,
) {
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
        match opening.await {
            Ok((handle, _)) => {
                if let Err(error) = handle.update(cx, |_, window, _| ready(window)) {
                    log::warn!("Could not configure the main window: {error}");
                }
            }
            Err(error) => log::error!("Salve: {error}"),
        }
        // GPUI exits when its last window closes. Wait until the new window is open.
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
    DevicePassword,
    Server,
    Token,
    Key,
    Name,
    Topic,
    Query,
    DirectoryQuery,
    Find,
    RoomAlias,
    Nickname,
    Keyword,
    Search,
    Reason,
    History,
    StickerDescription,
    Coordinates,
    PlaceLabel,
    Status,
    ThreadReply,
    PaletteQuery,
    MemberQuery,
    DisplayName,
    Bio,
    ProfileLine1,
    ProfileLine2,
    CommunityTag,
    BadgeName,
    BadgeDescription,
    PollQuestion,
    PollOption(usize),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Profile,
    Security,
    Privacy,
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
#[derive(Clone, PartialEq, Eq)]
enum Filter {
    All,
    Unread,
    Groups,
    Favourites,
    Archived,
    List(ChatList),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum DeviceStep {
    Review,
    Password,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InfoKind {
    Message,
    ThreadReply,
    Reactions,
}

#[derive(Clone)]
enum Dialog {
    AddToChat,
    ChooseContact(RoomId),
    ShareContact(Person),
    ConfirmContact {
        person: Person,
        room: RoomId,
    },
    Stickers(RoomId),
    Availability,
    Quiet,
    Keywords,
    NewPoll(RoomId),
    Account,
    Stage,
    RoleFilter,
    Language,
    /// Only a real channel sender or member entry supplies a room for Space recognition.
    Person(Person, Option<RoomId>),
    React(MessageId),
    Info(Arc<Message>, InfoKind),
    Forward(Arc<[EventId]>),
    ForwardReport(Arc<[ForwardFailure]>),
    Report(RoomId, Option<EventId>),
    Jump,
    Devices(bool),
    CategoryMenu(RoomId, Option<RoomId>, String),
    Protection(RoomId),
    PasswordHelp,
    Guide(guide::Topic),
    Provider(entry::ProviderFlow),
    Register,
    Waiting,
    NewChat,
    ChatLists(Option<RoomId>),
    EditList {
        list: Option<ChatList>,
        room: Option<RoomId>,
    },
    Directory,
    Finder,
    Calendar(calendar::Picker),
    Activity,
    Group,
    Community,
    Invite(RoomId),
    Channel(RoomId),
    Organize(RoomId),
    Category(RoomId),
    Room(RoomId),
    Settings(RoomId),
    Moderate(RoomId, UserId),
    Confirm {
        title: String,
        detail: String,
        action: Command,
    },
    Message(Arc<Message>),
    Emoji,
    Search,
    Image(Media),
    AttachmentPreview,
    Location(RoomId),
    OpenMap(GeoPoint),
    Link(Arc<str>),
    Verify,
    Recover,
    Key(Secret),
    Rename(DeviceId),
    Revoke(DeviceId, DeviceStep),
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
    RestoredReply(EventId),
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
#[derive(Default)]
struct Form {
    failed: bool,
    pending: Vec<RequestId>,
    settings: manage::Section,
    profile_tab: profile::Section,
    recognition: Option<recognition::Panel>,
    discard: bool,
    history: Option<HistoryAccess>,
    notify: Option<NotifyMode>,
    availability: Availability,
    remove_photo: bool,
    photo_copy: photos::CopyState,
    location: location::Position,
    web_invite: Option<Arc<str>>,
    use_web_invite: bool,
    link_share: links::ShareSheet,
    preview: Option<Arc<Image>>,
    destinations: Vec<RoomId>,
    list: lists::Editor,
    searched: bool,
    search_after: Option<i64>,
    creating: Option<Arc<str>>,
    previous_rooms: Option<Arc<[Arc<Room>]>>,
    required: bool,
    original: Option<(Arc<str>, Arc<str>)>,
    nickname: Option<Arc<str>>,
    keywords: Option<Arc<[AlertWord]>>,
    people: Arc<[Person]>,
    contacts: people::Contacts,
    directory: pagination::Pages<DirectoryRoom>,
    activity: activity::Inbox,
    finder: finder::Finder,
    directory_admin: directory_admin::Editor,
    selected: Vec<Person>,
    photo: Option<Upload>,
    defaults: bool,
    poll_entries: usize,
    poll_multiple: bool,
    poll_hidden: bool,
    poll_issue: Option<PollIssue>,
    access: Option<Access>,
    kind: Option<ChannelKind>,
    category: Option<RoomId>,
    moving: Option<(RoomId, Option<RoomId>)>,
    stickers: stickers::Picker,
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
    Thread(ThreadId, threads::Task),
    ReadDrafts,
    WriteDraft,
    Reading(RoomId),
    Change(Mutation),
    Page(RoomId, bool),
    Results(RoomId, u64),
    Threads(RoomId, u64, pagination::Step),
    LeaveCall,
    JoinCall(RoomId),
    JoinLink(EventId),
    SeekEvent(RoomId, EventId),
    Live(RoomId),
    Pin(RoomId),
    Profile(UserId),
    ProfileImage(ProfileSlot, ProfileMediaId),
    SaveStyle,
    CopyLink,
    Voice(RoomId, Recording, Option<EventId>),
    Provider,
    People,
    Directory(pagination::Step),
    Activity(pagination::Step),
    Date,
    Find,
    RoomDirectory,
    StickerPacks,
    Keywords,
    AddedKeyword,
    EnablePack(StickerPackId, bool),
    SendContact(RoomId),
    InlineMessage(RoomId),
    InviteRequest(RoomId, bool),
    Open(RoomId),
    Members(RoomId),
    Media(MediaId),
    Save(Media),
    Listen,
    Video(Media),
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
    fn discovering(&self) -> bool {
        self.pending.borrow().values().any(|op| matches!(op, Pending::Provider))
    }

    fn cancel_playback(&self) {
        self.pending.borrow_mut().retain(|_, v| !matches!(v, Pending::Listen | Pending::Video(_)));
    }

    fn start(&self, op: Pending) -> RequestId {
        let id = RequestId(self.seq.get() + 1);
        self.seq.set(id.0);
        {
            let mut pending = self.pending.borrow_mut();
            // Each search supersedes the last one, even when the newer response arrives first.
            if matches!(
                op,
                Pending::Navigate(_)
                    | Pending::JoinCall(_)
                    | Pending::SeekEvent(..)
                    | Pending::JoinLink(_)
                    | Pending::People
                    | Pending::Date
                    | Pending::Directory(_)
                    | Pending::Find
                    | Pending::Activity(_)
                    | Pending::RoomDirectory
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
            !matches!(
                op,
                Pending::People
                    | Pending::Profile(_)
                    | Pending::Date
                    | Pending::Find
                    | Pending::Directory(_)
                    | Pending::Activity(_)
                    | Pending::RoomDirectory
                    | Pending::Keywords
                    | Pending::AddedKeyword
                    | Pending::StickerPacks
                    | Pending::InviteRequest(..)
                    | Pending::Recovery
                    | Pending::Navigate(_)
                    | Pending::JoinLink(_)
            )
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
    event: Option<EventId>,
    at: i64,
    delivery: Delivery,
    voice_ms: Option<u64>,
}
impl LastDelivery {
    fn matches(&self, preview: &Preview) -> bool {
        if let (Some(id), Some(actual)) = (&self.event, &preview.event) {
            return id == actual;
        }
        if self.at == preview.timestamp_ms {
            return true;
        }
        // Upload completion can change a voice message's timestamp. Match only the latest confirmed
        // recording of exactly the same duration in the live timeline.
        !preview.pending
            && preview.mine
            && self.at.abs_diff(preview.timestamp_ms) < 60_000
            && matches!(self.delivery, Delivery::Read { .. })
            && matches!(preview.content, PreviewContent::Voice { duration_ms } if duration_ms != 0 && self.voice_ms == Some(duration_ms))
    }
}

struct Salve {
    read_marker: Option<(RoomId, events::ReadTarget)>,
    read_retry_at: i64,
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
    placeholder: SharedString,
    web_client: Option<String>,
    launch_link: Option<String>,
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
    receipts: HashMap<RoomId, LastDelivery>,
    drafts: HashMap<RoomId, Draft>,
    local_drafts: drafts::Persistence,
    compose: Compose,
    attachment: Option<Upload>,
    attachment_preview: Option<Arc<Image>>,
    writing: typing::Typing,
    recorder: Option<Box<dyn Recorder>>,
    recording_pending: Option<Rc<RoomId>>,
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
    watch_user: Option<(RoomId, UserId)>,
    video: call::Video,
    updater: Option<Rc<dyn Updater>>,
    update: UpdateState,
    deferred: Option<Arc<str>>,
    muted: HashSet<Sound>,
    ring: Option<Sound>,
    last_message: i64,
    last_room: i64,
    show_badge: bool,
    notify: bool,
    alerts: alerts::Alerts,
    quiet: quiet::Quiet,
    privacy: ChatPrivacy,
    notify_preview: bool,
    hide_inbox_previews: bool,
    stream_privacy: bool,
    wallpaper: bool,
    art: chat_art::Art,
    talk: talk::Talk,
    preview_sound: Option<(Sound, i64)>,
}
impl Salve {
    fn new(platform: Rc<dyn Platform>, connected: Connected, w: &mut Window, cx: &mut Cx) -> Self {
        let Connected { backend, mut events } = connected;
        let lang = Language::from_setting(platform.read_setting("language").as_deref());
        let theme = platform.read_setting("theme").unwrap_or_else(|| "dark".into());
        let mut fields = HashMap::new();
        use Field::*;
        for field in [
            User,
            Password,
            DevicePassword,
            Server,
            Token,
            Key,
            Name,
            Topic,
            Query,
            DirectoryQuery,
            Find,
            RoomAlias,
            Nickname,
            Keyword,
            Search,
            Reason,
            History,
            StickerDescription,
            Coordinates,
            PlaceLabel,
            Status,
            ThreadReply,
            PaletteQuery,
            MemberQuery,
            DisplayName,
            Bio,
            ProfileLine1,
            ProfileLine2,
            CommunityTag,
            BadgeName,
            BadgeDescription,
            PollQuestion,
        ]
        .into_iter()
        .chain((0..NewPoll::MAX_OPTIONS).map(PollOption))
        {
            let state =
                cx.new(|cx| InputState::new(w, cx).masked(matches!(field, Password | DevicePassword | Key)));
            cx.subscribe_in(&state, w, move |this, _, event: &InputEvent, w, cx| {
                if field == ThreadReply && matches!(event, InputEvent::Change) {
                    this.thread_edited(cx);
                }
                if matches!(event, InputEvent::Change)
                    && field == History
                    && this.desk.pane == Some(Pane::Search)
                {
                    this.desk.reset_results();
                }
                if field == RoomAlias
                    && matches!(event, InputEvent::Change)
                    && matches!(this.form.directory_admin, directory_admin::Editor::Taken(_))
                    && let directory_admin::Editor::Taken(info) =
                        std::mem::take(&mut this.form.directory_admin)
                {
                    this.form.directory_admin = directory_admin::Editor::Ready(info);
                }
                if field == DirectoryQuery
                    && matches!(event, InputEvent::Change)
                    && matches!(this.dialog, Some(Dialog::Directory))
                {
                    this.requests.pending.get_mut().retain(|_, op| !matches!(op, Pending::Directory(_)));
                    this.form.directory = Default::default();
                    this.error = None;
                }
                if field == Query
                    && matches!(event, InputEvent::Change)
                    && matches!(
                        this.dialog,
                        Some(Dialog::NewChat | Dialog::Group | Dialog::Invite(_) | Dialog::ChooseContact(_))
                    )
                {
                    this.people_changed(cx);
                    this.error = None;
                }
                if field == Find
                    && matches!(event, InputEvent::Change)
                    && matches!(this.dialog, Some(Dialog::Finder))
                {
                    this.finder_changed(cx);
                }
                if matches!(event, InputEvent::Change) && field == PaletteQuery {
                    this.desk.emoji_hover = None;
                    this.desk.destination = 0
                }
                if matches!(event, InputEvent::Change) && matches!(field, PollQuestion | PollOption(_)) {
                    this.form.poll_issue = None;
                }
                if matches!(event, InputEvent::Change) && matches!(field, Name | Topic | Reason) {
                    this.form.required = false;
                }
                if !this.saving() && matches!(event, InputEvent::PressEnter { .. }) {
                    match field {
                        User if this.provider.as_ref().is_some_and(|p| p.password) => {
                            if this.dialog.is_some() || this.login_user(w, cx).is_some() {
                                this.fields[&Password].update(cx, |i, cx| i.focus(w, cx))
                            }
                        }
                        Password if this.dialog.is_none() => this.login(w, cx),
                        DevicePassword => this.submit_device_sign_out(w, cx),
                        Status => this.save_presence(w, cx),
                        CommunityTag => this.preview_tag(w, cx),
                        BadgeName => this.focus_field(BadgeDescription, w, cx),
                        BadgeDescription => this.preview_badge(w, cx),
                        StickerDescription => this.post_sticker_image(w, cx),
                        Coordinates if matches!(this.dialog, Some(Dialog::Location(_))) => {
                            this.focus_field(PlaceLabel, w, cx)
                        }
                        PlaceLabel if matches!(this.dialog, Some(Dialog::Location(_))) => {
                            this.layer.focus(w, cx)
                        }
                        Password | Token if matches!(this.dialog, Some(Dialog::Register)) => {
                            this.register(w, cx)
                        }
                        Key if matches!(this.dialog, Some(Dialog::Recover)) => {
                            let key = Secret::new(this.value(Key, cx).as_str());
                            this.submit_form(Command::Recover { key }, w, cx)
                        }
                        PollQuestion => this.focus_field(PollOption(0), w, cx),
                        PollOption(index) if index + 1 < this.form.poll_entries => {
                            this.focus_field(PollOption(index + 1), w, cx)
                        }
                        PollOption(_) if this.form.poll_entries < NewPoll::MAX_OPTIONS => {
                            this.add_poll_option(w, cx)
                        }
                        Server => this.discover(w, cx),
                        Name if matches!(this.dialog, Some(Dialog::EditList { .. })) => {
                            this.save_chat_list(w, cx)
                        }
                        DirectoryQuery if matches!(this.dialog, Some(Dialog::Directory)) => {
                            this.browse_directory(pagination::Step::First, cx)
                        }
                        Query if matches!(this.dialog, Some(Dialog::ChooseContact(_))) => {
                            this.choose_first_contact(w, cx)
                        }
                        Query => this.find_people(cx),
                        Search if this.dialog.is_none() => this.find_from_search(w, cx),
                        Find if matches!(this.dialog, Some(Dialog::Finder)) => this.find_across(false, cx),
                        History => this.find_message(w, cx),
                        ThreadReply if this.dialog.is_none() && this.desk.pane == Some(Pane::Thread) => {
                            this.post_thread(w, cx)
                        }
                        Keyword if matches!(this.dialog, Some(Dialog::Keywords)) => this.add_keyword(w, cx),
                        Nickname if this.form.settings == manage::Section::Nickname => {
                            if let Some(Dialog::Settings(id)) = this.dialog.as_ref() {
                                this.save_settings(&id.clone(), w, cx);
                            }
                        }
                        Topic if matches!(this.dialog, Some(Dialog::Community)) => this.join_address(w, cx),
                        PaletteQuery
                            if matches!(
                                this.dialog,
                                Some(Dialog::Jump | Dialog::Forward(_) | Dialog::ShareContact(_))
                            ) =>
                        {
                            if matches!(this.dialog, Some(Dialog::Jump))
                                && this.visit_link(&this.value(PaletteQuery, cx), w, cx)
                            {
                                cx.notify();
                                return;
                            }
                            if let Some(room) = this.jump_rooms(cx).get(this.desk.destination) {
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
                    this.draft_changed();
                    this.expand_shortcode(w, cx);
                    this.desk.suggestion = 0;
                    this.desk.suggestion_scroll.scroll_to_top_of_item(0);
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
            read_marker: None,
            read_retry_at: 0,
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
            talk: talk::Talk::load(&*platform),
            art: chat_art::Art::load(platform.read_setting("chat_art").as_deref()),
            wallpaper: platform.read_setting("wallpaper").as_deref() != Some("0"),
            privacy: platform.chat_privacy(),
            notify_preview: platform.read_setting("notify_preview").as_deref() != Some("0"),
            hide_inbox_previews: platform.read_setting("hide_inbox_previews").as_deref() == Some("1"),
            stream_privacy: platform.read_setting("stream_privacy").as_deref() != Some("0"),
            alerts: Default::default(),
            quiet: quiet::Quiet::restore(platform.read_setting("quiet").as_deref(), platform.now_ms()),
            show_badge: platform.read_setting("show_badge").as_deref() != Some("0"),
            notify: platform.read_setting("notify").as_deref() != Some("0"),
            muted: SOUNDS
                .iter()
                .copied()
                .filter(|v| platform.read_setting(&format!("sound.{v:?}")).as_deref() == Some("0"))
                .collect(),
            web_client: platform.web_client_url(),
            launch_link: platform.take_launch_link(),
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
            placeholder: SharedString::default(),
            session: SessionState::Restoring,
            provider: None,
            // Isolated desktop tests must not contact public homeservers on startup.
            server: if cfg!(feature = "driver")
                && let Ok(host @ ("localhost:18008" | "127.0.0.1:18018")) =
                    std::env::var("SALVE_E2E").as_deref()
            {
                host.into()
            } else {
                entry::DEFAULT_PROVIDER.into()
            },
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
            // Centering the jump requires measured row heights for half a screen before the target.
            history: ListState::new(0, ListAlignment::Bottom, (w.viewport_size().height * 0.5).max(px(540.))),
            receipts: HashMap::new(),
            drafts: HashMap::new(),
            local_drafts: Default::default(),
            compose: Compose::New,
            attachment: None,
            attachment_preview: None,
            writing: Default::default(),
            recorder: None,
            recording_pending: None,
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
            if !w.is_window_active() {
                s.release_talk(None);
                s.hide_spoiler();
                // Permission prompts can briefly take focus. Pause only an existing capture.
                s.pause_recording();
            }
            let foreground = events::active(w);
            s.social_focus(foreground);
            s.sync_recognition(foreground);
            s.read_visible(w);
            cx.notify()
        })
        .detach();
        cx.on_release(|s, cx| {
            s.release_talk(None);
            s.flush_draft(cx);
            s.cancel_recorder();
            s.stop_playback();
            s.media.clear(cx);
            s.set_attachment(None, cx);
        })
        .detach();
        #[cfg(target_arch = "wasm32")]
        paste::listen(w, cx);
        #[cfg(target_arch = "wasm32")]
        talk::listen(cx);
        #[cfg(target_arch = "wasm32")]
        profile::listen(cx);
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
    fn direct_chat(&self) -> bool {
        self.current().is_some_and(|r| r.kind.is_direct() && r.membership == Membership::Joined)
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
        if let Some(RoomKind::Notes { isolated }) = room.map(|r| &r.kind) {
            return if *isolated { self.t.personal_notes } else { self.t.notes_changed };
        }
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
            // Apply local preferences even after signing out or accepting a call from a notification.
            self.request(Command::SetMicrophoneProcessing(self.talk.processing), Pending::Other);
            self.desk.last_call.replace(Some((room.clone(), *ring, *microphone, *camera)));
        }
        let op = match &cmd {
            Command::KeywordAlerts(KeywordChange::Add(_)) => Pending::AddedKeyword,
            Command::KeywordAlerts(_) => Pending::Keywords,
            Command::SetProfileStyle(_) | Command::SetDeviceStyle(_) => Pending::SaveStyle,
            Command::SendText { room, .. } if matches!(self.dialog, Some(Dialog::ConfirmContact { .. })) => {
                Pending::SendContact(room.clone())
            }
            Command::SendSticker { room, .. } | Command::SendLocation { room, .. } => {
                Pending::InlineMessage(room.clone())
            }
            Command::SetStickerPackEnabled { pack, enabled, .. } => {
                Pending::EnablePack(pack.clone(), *enabled)
            }
            Command::LeaveCall => Pending::LeaveCall,
            Command::Forward { .. } => Pending::Change(Mutation::Forward),
            Command::DeleteMessage { .. } => Pending::Change(Mutation::Delete),
            Command::ToggleReaction { .. } => Pending::Change(Mutation::Reaction),
            Command::JoinCall { room, .. } => Pending::JoinCall(room.clone()),
            Command::SetPinned { room, .. } => Pending::Pin(room.clone()),
            Command::StartDirect(_)
            | Command::CreateGroup { .. }
            | Command::CreateCommunity { .. }
            | Command::Join(_)
            | Command::MakeInviteLink(_) => Pending::Navigate(None),
            Command::JoinByAddress(url) => links::room_link(url)
                .and_then(|link| link.event)
                .map_or(Pending::Navigate(None), Pending::JoinLink),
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
        if self.platform.take_back_request() {
            self.browser_back(w, cx);
            cx.notify();
        }
        self.update_feedback(cx);
        let now = self.platform.now_ms();
        self.desk.appearances.prune(now);
        self.desk.art.expire(now, cx);
        self.refresh_quiet(cx);
        self.refresh_badge(w);
        self.handle_alert_click(w, cx);
        if self.page == Page::Chat
            && self.dialog.is_none()
            && self.account().is_some()
            && let Some(url) = self.launch_link.take()
            && let Some(link) = links::invite(&url)
        {
            self.confirm_room_link(&link, &url, w, cx);
            cx.notify();
        }
        if self.page == Page::Settings(Tab::About) {
            let state = self.platform.web_app();
            if state != self.desk.web_app {
                self.desk.web_app = state;
                cx.notify();
            }
        }
        if self.local_drafts.due(self.platform.now_ms()) {
            self.flush_draft(cx);
        }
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
        if self.dialog.is_none()
            && self.incoming.is_none()
            && let Some(report) = self.desk.forward_reports.pop_front()
        {
            self.show(Dialog::ForwardReport(report), w, cx);
            cx.notify();
        }
        if self.dialog.is_none() && self.incoming.is_some() && !self.alerts_paused() {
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
        if self.desk.notice.is_some_and(|(_, until)| until <= now) {
            self.desk.notice = None;
            cx.notify()
        }
        if self.desk.leave_at.is_some_and(|at| at <= now) {
            self.desk.leave_at = None;
            self.play(Sound::LeaveRoom)
        }
        if self.writing.expire(now) {
            cx.notify()
        }
        if self.writing.idle(now) {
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
        if self.update_playback() || self.recorder.is_some() || self.call.is_some() {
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
        if self.page == Page::Chat {
            if !self.narrow() {
                self.drawer = false;
            } else if self.chat.is_none()
                && self.community.is_none()
                && !self.rooms.is_empty()
                && self.desk.arriving.is_none()
                && self.joining().is_none()
            {
                self.drawer = true;
            }
        }
        let foreground = events::active(w);
        self.social_focus(foreground);
        self.sync_profile_media(foreground, cx);
        self.sync_recognition(foreground);
        self.platform.set_back_steps(self.back_steps());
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
            // The text component can dispatch Tab as an indentation action
            // before the normal key listener receives it.
            .capture_action(cx.listener(|s, _: &gpui_kit::component::input::IndentInline, w, cx| {
                if s.suggestion_key("tab", w, cx) {
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify()
                }
            }))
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
                    s.release_talk(Some(talk::Input::Mouse));
                    if s.desk.resizing {
                        s.desk.resizing = false;
                        s.save_preference("sidebar", &s.desk.width.to_string())
                    }
                }),
            )
            .capture_key_up(cx.listener(|s, e: &gpui_kit::KeyUpEvent, _, _| {
                if e.keystroke.key == "f8" {
                    s.release_talk(Some(talk::Input::Key));
                }
            }))
            .capture_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, w, cx| s.keyboard(e, w, cx)));
        let mut status = None;
        if !signed {
            root = root.child(self.entry())
        } else {
            let offline = self.connection == Connection::Offline || self.desk.network_until != 0;
            if offline {
                let bar = center()
                    .flex_none()
                    .py_1()
                    .px_4()
                    .gap_3()
                    .bg(rgb(p.tint))
                    .child(icon("wifi-off", 18., p.accent))
                    .child(bold(self.t.offline, 14., p.accent).flex_none())
                    .when(self.width >= 870., |d| d.child(label(self.t.offline_hint, 13., p.fg)));
                if self.platform.kind() == PlatformKind::Windows {
                    status = Some(bar);
                } else {
                    // Persistent connection status gets its own row. The Web
                    // client has no title bar above the conversation controls.
                    root = root.child(bar);
                }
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
            let playback = self.playback_bar();
            // Round the inside corner only where the title bar meets the rail.
            let corner = self.platform.kind() == PlatformKind::Windows
                && !self.expanded
                && (!self.small() || self.drawer)
                && self.error.is_none()
                && self.desk.partial.is_none()
                && self.desk.failure.is_none()
                && self.desk.recording.is_none()
                && playback.is_none();
            root = root.children(playback).child(self.workspace(cx)).when(corner, |d| {
                // The same inside curve meets the sidebar or the chat at narrow widths.
                d.child(icon("rail-corner", 18., p.rail).absolute().top_0().left(px(self.rail_width())))
            });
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
        if let Some((notice, _)) = self.desk.notice {
            status = Some(center().flex_none().bg(rgb(p.panel)).child(
                row().px_4().py_1().gap_2().child(icon("circle-check", 18., p.ok)).child(bold(
                    match notice {
                        ActionNotice::Copied => self.t.copied,
                        ActionNotice::Forwarded => self.t.forwarded,
                        ActionNotice::ContactQueued => self.t.contact_queued,
                    },
                    14.,
                    p.fg,
                )),
            ));
        }
        if let Some(dialog) = &self.dialog {
            use gpui_kit::{Animation, AnimationExt as _};
            let modal = self.modal(dialog, cx);
            root = if self.reduced || cx.reduce_motion() || matches!(dialog, Dialog::Language) {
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
            && self.desk.text_menu.is_none()
        {
            let rail = self.dialog.is_none() && *x < 80.;
            let y = y - self.caption_height();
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
        self.video.end(cx);
        if self.platform.kind() == PlatformKind::Windows {
            col().size_full().child(surface::caption(self, status)).child(root.flex_1().min_h_0())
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
        let last = LastDelivery {
            event: None,
            at: 20_000,
            delivery: Delivery::Read { by: 1 },
            voice_ms: Some(3021),
        };
        let mut v = Preview {
            event: None,
            receipt: None,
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
    fn event_ids_take_precedence_over_matching_timestamps() {
        let last = LastDelivery {
            event: Some(EventId::new("$a")),
            at: 42,
            delivery: Delivery::Read { by: 1 },
            voice_ms: None,
        };
        let mut preview = Preview {
            event: Some(EventId::new("$b")),
            receipt: None,
            mine: true,
            timestamp_ms: 42,
            pending: false,
            sender: None,
            content: PreviewContent::Image,
        };
        assert!(!last.matches(&preview));
        preview.event = last.event.clone();
        preview.timestamp_ms = 68;
        assert!(last.matches(&preview));
    }
    #[test]
    fn technical_room_ids_are_not_titles() {
        for name in ["", "  ", "!chat:matrix.org", "!opaque"] {
            assert_eq!(display_name(name, "Group"), "Group");
        }
        assert_eq!(display_name("! Games group", "Group"), "! Games group");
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
    fn stopping_a_download_never_starts_a_newer_voice_note_with_older_bytes() {
        let requests = Requests::default();
        let old = requests.start(Pending::Listen);
        let image = requests.start(Pending::Media(MediaId::new("photo")));
        requests.cancel_playback();
        let current = requests.start(Pending::Listen);
        assert!(requests.finish(old).is_none());
        assert!(matches!(requests.finish(image), Some(Pending::Media(_))));
        assert!(matches!(requests.finish(current), Some(Pending::Listen)));
    }

    #[test]
    fn ending_the_session_invalidates_outstanding_media_callbacks() {
        let desk = Desk::default();
        let callback = desk.session();
        assert_eq!(callback.strong_count(), 1);
        drop(desk);
        let next = Desk::default();
        assert_eq!(callback.strong_count(), 0);
        assert_eq!(next.session().strong_count(), 1);
    }

    #[test]
    fn provider_loading_ends_with_the_latest_attempt_even_if_the_error_is_dismissed() {
        let requests = Requests::default();
        let old = requests.start(Pending::Provider);
        let current = requests.start(Pending::Provider);
        requests.clear_dialog();
        assert!(requests.finish(old).is_none());
        assert!(requests.discovering());
        assert!(matches!(requests.finish(current), Some(Pending::Provider)));
        assert!(!requests.discovering());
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
